# Daily Desktop: architecture

Daily is a local macOS app written in pure Rust with a native GPU UI. It has no webview, no server and no
accounts. The product rules are in [COMMON.md](COMMON.md); this document explains how the code follows them.

## Vision (what every decision serves)

- **It opens at once.** The first frame comes from the local SQLite cache, which is read in one transaction
  before the window opens. No blocking spinner, ever.
- **Live data streams in.** Background workers sync the sources and push updates to the UI as they arrive.
  All IO and AI run off the UI thread.
- **One button on first run.** "Connect your local agent" hands setup to the user's own agent (Claude Code,
  Codex, …). The agent configures sources with the `daily` CLI and asks the user to grant macOS permissions.
  After that Daily syncs by itself.
- **No logins, API keys or OAuth. Ever.** Every source is local: the Mail store, EventKit, the `gh` CLI and
  the `claude` CLI, each already signed in by the user.
- **Read-only by default.** Daily writes nothing to Mail, Calendar or GitHub unless a feature explicitly
  needs it and Hampus asked for it.

## UI toolkit: iced 0.14

The UI uses `iced` (the default named in COMMON.md); we did not switch to `gpui`. Reasons:

- It is published on crates.io with stable releases. `gpui` is consumed as a git dependency of the Zed repo,
  with no semver and a large dependency tree.
- Its GPU renderer (wgpu on Metal) is fast enough for this app: a few hundred text rows per frame. The
  cold-start budget depends on our own startup path (store read, font load), not on the toolkit.
- It uses an Elm-style model: `boot`, `update(Message)`, `view(&State)`, plus subscriptions. That matches our
  data flow (snapshot plus events), and update stays a pure state change.
- Default features are trimmed to `wgpu`, `tiny-skia` (software fallback), `thread-pool` and `crisp`, with no
  X11 or Wayland.

Revisit this only if measurements show `iced` missing the 150 ms budget.

## Workspace and crate boundaries

```
crates/
  core/       daily-core       domain types, source traits, SyncEvent, fixtures, bounded subprocess helper
  store/      daily-store      SQLite (WAL) cache, migrations, instant-load Snapshot
  mail/       daily-mail       MailSource: LocalMail (Envelope Index + .emlx), FixtureMail
  calendar/   daily-calendar   CalendarSource: EventKitCalendar (objc2), FixtureCalendar
  github/     daily-github     GithubSource: GhCli (gh search … --json), FixtureGithub
  ai/         daily-ai         AiEngine: ClaudeCli (claude -p, JSON, timeouts), FixtureAi
  agentlink/  daily-agentlink  first-run state + handshake, unix-socket JSON-RPC control, MCP stdio
  updater/    daily-updater    self-update: UpdateSource trait, GithubReleases, verify, health marker
  app/        daily-app        binary `daily`: iced UI + CLI + background runtime + theme
```

Package names carry a `daily-` prefix because a crate named `core` would shadow Rust's built-in `core`, which
derive macros rely on. Directory names follow the brief.

Dependency rule: everything depends on `daily-core`. Only `app` depends on more than one crate. Source crates
never depend on each other or on `store`.

### Contracts (the parts other agents implement)

| Crate | File | Implement | Notes |
| --- | --- | --- | --- |
| mail | `crates/mail/src/lib.rs` | `impl daily_core::MailSource for LocalMail` (`recent`, `body`) | Read-only copy of `~/Library/Mail/V*/MailData/Envelope Index` (`?immutable=1`), `.emlx` bodies, `osascript` fallback. Map EPERM to `Error::PermissionDenied { FullDiskAccess }`. |
| calendar | `crates/calendar/src/lib.rs` | `impl daily_core::CalendarSource for EventKitCalendar` (`events(Window)`) | `objc2-event-kit`; request full access once; recurring occurrences get unique ids. |
| github | `crates/github/src/lib.rs` | extend `GhCli` (`pull_requests`, `issues`) | Add CI/review state for authored PRs. Parse functions stay pure and tested with fixtures. |
| ai | `crates/ai/src/lib.rs` | extend `ClaudeCli` (`prioritize`, `draft_reply`, `brief`) | Every call bounded by `timeout`. Cache results by content hash in `store`. |
| store | `crates/store/src/lib.rs` | `Store` API (`load_snapshot`, `put_*`, `source_statuses`, kv) | Add migrations by appending to `MIGRATIONS`; never edit an old one. |
| agentlink | `crates/agentlink/src/lib.rs` | `Request` / `Response`, `ControlHandler`, `handshake` | New commands are new `Request` variants, handled in `app/src/runtime.rs`. |
| updater | `crates/updater/src/lib.rs` | `UpdateSource` (`latest`, `download`), `install`, `rollback`, `scripts/release.sh` | Owned by the `daily-update` agent. |
| app | `crates/app/src/{ui,runtime,theme,main}.rs` | integration (lead) | UI pages, wiring, CLI. |

All trait methods are **blocking** and are called only from worker threads.

## Threading model

```
main thread (iced event loop, UI only)
  boot(): Store::open + load_snapshot  -> first frame already has cached data
          runtime::start()             -> spawns the threads below (spawns only, ~0 ms)

daily-sync      owns its own Store; loop { sync enabled sources; persist; emit SyncEvent;
                wait SYNC_INTERVAL (5 min) or a SyncRequest }
daily-update    sleeps 2 s (window is up), writes the health marker, checks releases,
                then every 30 min or on request
daily-control   unix socket (~/.daily/daily.sock) accept loop; one short thread per connection;
                its own Store connection
daily-bus       bridges the std mpsc Bus channel into the iced subscription stream
child processes gh / claude / osascript / curl via core::process::run (hard timeout, pipes drained)
```

SQLite runs in WAL mode, so the UI's one read at boot and the workers' writes never block each other. Each
thread opens its own `rusqlite::Connection`.

## Data flow: store first, then background sync, then UI events

1. **Boot**: `Store::load_snapshot()` returns a `Snapshot` (setup flag, mail, events, PRs, issues, insights,
   brief, source statuses). The first frame renders it.
2. **Sync**: a worker calls a source, **persists to the store first**, then sends
   `SyncEvent::{Mail, Events, PullRequests, Issues, Insights, Brief, SourceStatus}`. A crash therefore never
   loses what the UI showed.
3. **UI**: the subscription turns `Bus::Sync(event)` into `Message::Bus`, and `update` calls
   `snapshot.apply(event)`, an in-place patch with no re-query.
4. **Errors** never blank the UI. The source's status becomes `Error` or `NeedsPermission`, and the cached data
   stays on screen.

Each source's status is `Off`, `Syncing`, `Ok`, `NeedsPermission { permission }` or `Error { message }`. A
source with `enabled = false` is never called.

## First run and the agent handshake

Code: `crates/agentlink/src/{state,setup}.rs`, wired in `app/src/ui.rs`.

1. With no setup done (kv `setup_complete != 1`), the window shows exactly **one button**: "Connect your
   local agent". The UI tracks a small state machine (`agentlink::SetupPhase`):
   `FirstRun → PromptReady → AgentConnected → Complete`. Only `Complete` is persisted.
2. Clicking it (off the UI thread) writes `~/.daily/SETUP.md` (step-by-step instructions for the agent) and
   `~/.daily/setup.json` (the same, machine-readable: CLI, socket, steps, sources, permissions, methods),
   both `0600` in a `0700` directory, with home paths written as `~`. It copies a short Swedish + English
   prompt to the clipboard with `pbcopy`. One line of feedback appears under the button, plus three quiet
   open-agent actions: **Open Claude Code in Terminal** (writes `~/.daily/connect-claude.command` and runs
   `open -a Terminal` on it, so no Automation permission is needed), **Copy for Codex**, **Copy for Grok Bot**.
3. The user pastes the prompt into their agent. The agent runs:
   `daily setup` → `daily status` → `daily sources enable github|ai|calendar|mail` (+ `daily sources test X`,
   `daily permissions request X`) → `daily sync` → `daily status` until `ready` → `daily setup --complete`.
   `daily status` lists `next_steps`, so the agent always knows what is left.
4. The first request on the socket moves the screen to `AgentConnected`, which shows live progress
   ("Agent connected 2/4 sources ready"). `SetupComplete` flips the UI to the overview live; no restart.

The CLI talks to the running app over the socket. If the app is not running, it works directly on the store
(and `daily sync` runs one sync pass inline). Output is text; `--json` gives JSON.

## Local control interface

Code: `crates/agentlink/src/{protocol,server,mcp}.rs`; handled in `app/src/runtime.rs` (`Control`), with
the CLI fallback and shared helpers in `app/src/{cli,link}.rs`.

- **Transport**: a unix domain socket at `~/.daily/daily.sock` (follows `DAILY_HOME`), file mode `0600`
  (owner only) in a `0700` directory. No TCP and no network listener. A stale socket is removed only if
  nothing answers on it, and a second app instance refuses to start its server. Lines over 64 KiB are refused.
- **Framing**: one JSON object per line in each direction. Two forms share the socket:
  the command form `{"cmd": …}` (what the CLI sends) and **JSON-RPC 2.0**
  (`{"jsonrpc":"2.0","id":1,"method":"sources.configure","params":{"source":"github"}}`).
- **Requests** (`agentlink::Request`):

| JSON-RPC method | `cmd` | Fields | Effect |
| --- | --- | --- | --- |
| `status` | `status` | | version, `app_running`, `setup_complete`, sources, `permissions`, `ready`, `progress`, `next_steps`, update state |
| `sources.list` | `sources` | | list of `SourceStatus` |
| `sources.configure` | `set_source` | `source`, `enabled` (default true) | enable/disable; enabling queues a sync of that source |
| `sources.test` | `test_source` | `source` | probe: `gh auth status` / `claude --version` exit codes, Mail store readable, Calendar grant; never content |
| `permissions.check` | `permissions` | | Calendar / Full Disk Access / Automation: grant, binary that must hold it, how |
| `permissions.request` | `request_permission` | `permission` | Calendar: queue a calendar sync so EventKit prompts; otherwise open the System Settings pane. The user clicks. |
| `sync.now` | `sync` | `source?` | queue a sync (all or one) |
| `setup.complete` | `setup_complete` | | leave the first-run screen |
| `update.check\|install\|status\|rollback` | `update` | `action` | self-update control |

- **Response**: command form `{"ok": true, "data": …}` / `{"ok": false, "error": "…"}`; JSON-RPC form
  `result` / `error {code, message}` (`-32601` unknown method, `-32602` bad params, `-32000` app error).
  Notifications (no `id`) get no reply.
- **CLI** (all take `--json`): `daily setup [--complete] [--copy] | status | sources [list|enable X|disable X|configure X [--disable]|test X]
  | permissions [check|request calendar|full_disk_access|automation] | sync [X] | update [check|install|status|rollback] | mcp`.
  `sources test` exits 1 when the source cannot work. Two hidden development commands, `daily dev seed-fixtures`
  and `daily dev reset`, load or clear fictional demo data.
- **MCP**: `daily mcp` is a minimal MCP server over stdio (protocol `2025-06-18`, tools only). Tool names are the
  method names with `_` for `.` (`sources_configure`, …); calls go to the same dispatcher as the CLI.

## macOS permissions (TCC)

Daily never tries to bypass TCC. When a permission is missing, the source reports
`NeedsPermission { permission }` and the agent asks the user to grant it.

| Permission | Needed by | Binary that must hold it | Why |
| --- | --- | --- | --- |
| Calendar (full access) | calendar | `Daily.app` (or the `daily` binary when run from a terminal, which then attributes it to the terminal app) | EventKit read. The bundle needs `NSCalendarsFullAccessUsageDescription`. |
| Full Disk Access | mail | `Daily.app`, or the terminal app when `daily` runs inside it | Read `~/Library/Mail/…/Envelope Index` and `.emlx`. |
| Automation → Mail | mail (fallback only) | `Daily.app` / the terminal | `osascript` fallback when the store cannot be read. |
| (none) | github, ai | n/a | `gh` and `claude` are already signed in; Daily never touches their credentials. |
| (none) | updater | n/a | Public HTTPS, no auth. |

## Performance budget

- **Cold start: under 150 ms to the first frame** (process start → first `view`). Measure it with
  `DAILY_TRACE_STARTUP=1 scripts/launch.sh`, which prints `startup: first view after N ms`. The tracer marks
  the first `view` call; presenting the frame adds about one more frame.
- Startup does only this: parse args, open the store and read the snapshot (one transaction), register
  bundled fonts (5 files, about 1.8 MB, parsed lazily), and spawn the workers.
- On the UI thread: no IO, no subprocesses, no JSON parsing of source data. Workers send already-parsed values.
- Lists: the overview shows at most 6 rows per card. Full pages must become virtualised (lazy rows) once real
  data arrives.
- `release` profile: `opt-level=3`, `lto="fat"`, `codegen-units=1`, `panic="abort"`, `strip="symbols"`.
  `dev` builds dependencies at `opt-level=2`, so debug runs stay responsive.

## Theme: CYBERPUNK

Every design token lives in **one module: `crates/app/src/theme.rs`**. No colour, radius, spacing, font size
or glow value is hard-coded anywhere else.

| Token group | Values |
| --- | --- |
| Base (dark only) | `BG #0d0221`, `BG_RAISED #150734`, `SURFACE #1f0f45`, `SURFACE_HOVER #2a1659`, `SURFACE_ACTIVE #2f1862`, `BORDER #3a2370` |
| Text | `TEXT #f4ecff`, `TEXT_MUTED #b9a8e0`, `TEXT_ON_ACCENT #0d0221` |
| Accents | `MAGENTA #ff2bd6` (primary/key), `CYAN #00f0ff` (numbers, ok/live, focus), `VIOLET #8a2bff` (selection), `ORANGE #ff7a1a` (warnings/urgent only) |
| Radius | `SM 6`, `MD 10`, `LG 16`, `PILL` |
| Spacing | `XXS 2` … `XXL 32`, `RAIL 200` |
| Type sizes | `CAPTION 12`, `SMALL 13`, `BODY 15`, `TITLE 18`, `HEADLINE 26`, `DISPLAY 34`, `KPI 30` |
| Glow | `BLUR 14`, `ALPHA 0.35`, `ALPHA_STRONG 0.55` (only the primary call to action) |
| Motion | `HOVER_MS 100` |

Rules:

- Glow (a soft outer shadow in the accent colour, low alpha) appears **only** on focus, on active/selected
  elements (the selected nav item), and on key accents (the primary button, the update indicator). It never
  goes on body text or whole cards.
- Hover is a discreet colour/border change. No lift, no scale, no stagger.
- Fonts are bundled under the SIL Open Font License (`crates/app/assets/fonts/`). Inter is used for UI text.
  JetBrains Mono (`theme::MONO`) is used for numbers, times, timestamps, counts, versions and shortcuts.
- Contrast: a unit test checks that every text token used on every surface reaches at least 4.5:1 (WCAG AA).
  Violet is never used as text.

## Self-update (milestone 1)

Owned by the `daily-update` agent. The scaffold provides the crate, the trait, the CLI surface and the UI
indicator.

- **Releases**: `scripts/release.sh <version>` (to be written by daily-update) builds the release, bundles
  `Daily.app` (ad-hoc codesign) and zips it as `Daily-<ver>-macos.zip`. It also writes `….zip.sha256` and,
  if feasible, a detached minisign/ed25519 signature; the signing key is kept locally and never committed.
  The operator publishes these with `gh release create vX.Y.Z` on the public repo.
- **Check**: in a background thread, 2 s after launch (after the first frame), then every 30 minutes and on
  `daily update check`. It calls `GET https://api.github.com/repos/<repo>/releases/latest` over plain HTTPS
  with no auth and no tokens, using the system `curl` with `--proto =https` and a timeout. The release
  version is compared as semver against the build version (`CARGO_PKG_VERSION`). A 404 means "no release
  yet".
- **Install**: download → verify the SHA256 (and the signature if present) → unpack next to the install →
  atomically swap by rename (`Daily.app` → `Daily.app.previous`, staged → `Daily.app`) → relaunch. Asset names
  are reduced to a bare file name, so they cannot write outside the staging directory.
- **UI**: a small pill with a soft cyan glow in the header: "Ny version vX" or "Uppdatering redo vX" with a
  "Starta om" action. It never blocks the UI. Auto-restart when idle happens only if enabled.
- **Rollback**: the previous bundle is kept. Once startup succeeds, the app writes
  `healthy-version` in the data directory. If the new version writes no marker within `HEALTH_GRACE` (20 s), or
  crash-loops, the previous bundle is restored. `daily update rollback` does the same on demand.
- **Control**: `daily update check|install|status|rollback`, plus `update` in `daily status`.
- **Status today**: `Version`, `UpdateSource`, `GithubReleases` (`latest`/`download`), `check`, `verify_sha256`
  and the health marker are implemented and tested. `install`, `rollback`, `release.sh` and the launcher-side
  rollback watchdog are stubs for daily-update.
- **Acceptance**: on the mini, release v0.0.1, install it, publish v0.0.2, and confirm that v0.0.1 updates
  itself to v0.0.2.

## Secrets and the public repo

- The repo is public. Never commit tokens or keys, email addresses, internal names or URLs, hostnames, local
  usernames or absolute home paths (write `~`), or real mail/calendar content. Fixtures are fabricated
  (`example.com`).
- Three layers: (1) a gitleaks pre-commit hook (`core.hooksPath`, never `--no-verify`); (2) `scripts/gate.sh`
  runs `gitleaks detect --redact` over the full history; (3) GitHub secret scanning with push protection.
- Runtime data lives only in `~/Library/Application Support/Daily` (override: `DAILY_DATA_DIR`) and
  `~/.daily/` (`SETUP.md`, `setup.json`, `daily.sock`; override: `DAILY_HOME`). Nothing is stored inside the repo.
- Daily never reads `gh` or `claude` credentials; those CLIs handle their own authentication.

## Gate

`scripts/gate.sh` runs `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`,
`cargo test --workspace` and `gitleaks detect --redact`. Tests use fixtures and mocks only; they never touch
the real mailbox, calendar, GitHub or network.
