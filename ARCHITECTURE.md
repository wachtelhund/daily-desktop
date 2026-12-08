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
  agentlink/  daily-agentlink  first-run handshake, unix-socket control protocol, client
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
| updater | `crates/updater/src/*.rs` | `UpdateSource` (`latest`, `download`), `Updater`, stage/swap/rollback, watchdog, `scripts/{bundle,release,update-e2e}.sh` | Owned by the `daily-update` agent. |
| app | `crates/app/src/{ui,runtime,theme,main}.rs` | integration (lead) | UI pages, wiring, CLI. |

All trait methods are **blocking** and are called only from worker threads.

## Threading model

```
main thread (iced event loop, UI only)
  boot(): Store::open + load_snapshot  -> first frame already has cached data
          runtime::start()             -> spawns the threads below (spawns only, ~0 ms)

daily-sync      owns its own Store; loop { sync enabled sources; persist; emit SyncEvent;
                wait SYNC_INTERVAL (5 min) or a SyncRequest }
daily-update    sleeps 2 s (window is up), writes the health marker, checks + stages releases,
                then every 30 min or on request; install = swap, start watchdog, exit
daily-control   unix socket accept loop; one short thread per connection;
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

1. With no setup done (kv `setup_complete != 1`), the window shows exactly **one button**: "Connect your
   local agent".
2. Clicking it (off the UI thread) writes `~/.daily/SETUP.md` (step-by-step instructions for the agent) and
   copies a one-line prompt to the clipboard with `pbcopy`. A single line of feedback then appears under the
   button.
3. The user pastes the prompt into their agent. The agent runs:
   `daily status` → `daily sources enable github|ai|calendar|mail` → `daily sync` → `daily setup --complete`.
4. `SetupComplete` flips the UI to the overview live; no restart is needed.

The CLI talks to the running app over the socket. If the app is not running, it works directly on the store
(and `daily sync` runs one sync pass inline). Output is always JSON.

## Local control interface

- **Transport**: a unix domain socket at `~/Library/Application Support/Daily/daily.sock`, file mode `0600`
  (owner only). No TCP and no network listener. A stale socket is removed only if nothing answers on it, and a
  second app instance refuses to start its server.
- **Framing**: one JSON object per line in each direction.
- **Requests** (`agentlink::Request`, tagged by `cmd`):

| `cmd` | Fields | Effect |
| --- | --- | --- |
| `status` | | version, `app_running`, `setup_complete`, sources, update state |
| `sources` | | list of `SourceStatus` |
| `set_source` | `source: mail\|calendar\|github\|ai`, `enabled: bool` | enable/disable; enabling queues a sync of that source |
| `sync` | `source?` | queue a sync (all or one) |
| `setup_complete` | | leave the first-run screen |
| `update` | `action: check\|install\|status\|rollback` | self-update control |

- **Response**: `{"ok": true, "data": …}` or `{"ok": false, "error": "…"}`.
- **CLI**: `daily setup [--complete] | status | sources [list|enable X|disable X] | sync [X] | update [check|install|status|rollback]`.
  Two hidden development commands, `daily dev seed-fixtures` and `daily dev reset`, load or clear fictional
  demo data.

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

Owned by the `daily-update` agent: crate `daily-updater` (`lib.rs` versions/sources/verify, `local.rs`,
`install.rs`, `health.rs`, `worker.rs`) and `scripts/{bundle,release,update-e2e}.sh`.

- **Bundle**: `scripts/bundle.sh [--out DIR]` builds the release binary and writes `Daily.app` with
  `scripts/Info.plist.in` (`dev.wachtelhund.daily`, version from Cargo, Calendar/Apple Events usage
  descriptions), then signs it ad hoc (`codesign -s -`). Other agents add Info.plist keys to the template only.
- **Releases**: `scripts/release.sh <version>` bumps nothing: the version must equal the Cargo workspace
  version (or be passed explicitly as `DAILY_BUILD_VERSION`, which is compiled in). It bundles, zips with
  `ditto` to `dist/Daily-<ver>-aarch64.zip`, writes `….zip.sha256`, signs with minisign when
  `DAILY_MINISIGN_KEY` points at a key kept outside the repo, and prints the `gh release create` command for
  the operator.
- **Check**: the `daily-update` thread starts 2 s after launch, writes the health marker, checks
  `GET https://api.github.com/repos/<repo>/releases/latest` (no auth; system `curl`, `--proto =https`,
  timeouts; 404 = no release), then every 30 min or on request. Semver against `CURRENT_VERSION`. A version
  that was rolled back is never offered again (newer ones are). `DAILY_UPDATE_DIR=<dir>` swaps in a local
  release directory (`LocalDirSource`, used by tests and the e2e).
- **Stage**: when the build runs from an installed bundle (or `DAILY_INSTALL_PATH` is set) a newer release is
  downloaded to `<data>/updates/<ver>/`, verified (SHA256; minisign required when the build has
  `DAILY_UPDATE_PUBKEY`), unpacked with `ditto` to `.Daily.app.staged/` next to the install, and checked
  (one `.app`, no symlinks, bundle id, version = release). State `ready`; nothing in the install changed. A
  `cargo run` build only reports `available`.
- **Install** ("Starta om" or `daily update install`): rename `Daily.app` → `Daily.app.previous`, staged →
  `Daily.app` (same directory, so atomic; the first rename is undone if the second fails). The install is
  recorded as pending in `<data>/update-state.json`. The previous binary is started detached as the
  **watchdog** (`daily __update-watchdog`), the app exits, the watchdog launches the new bundle with `open -n`
  and waits `HEALTH_GRACE` (20 s, `DAILY_HEALTH_GRACE_SECS`) for `healthy-version` = new version.
- **Rollback**: no marker in time → the watchdog stops the new process, swaps `Daily.app` and
  `Daily.app.previous` back and launches the restored version. A **startup guard** (first thing on every GUI
  launch, one small file) rolls back a pending version that starts more than 3 times without getting healthy.
  `daily update rollback` does the same swap on demand. Both versions are always kept.
- **Install location**: `DAILY_INSTALL_PATH`, else the bundle the binary runs from, else
  `~/Applications/Daily.app`. Auto-restart into a staged update after 10 idle minutes only with
  `DAILY_UPDATE_AUTO_RESTART=1`.
- **UI**: `Bus::Update(UpdateState)` (`checking`, `up_to_date`, `available`, `downloading`, `ready`,
  `installing`, `rolled_back`, `failed`). The header pill shows "Ny version vX" / "Uppdatering redo vX" with
  "Starta om".
- **Control**: `daily update check|install|status|rollback` talks to the running app; with no app listening
  it works directly (install/rollback without relaunch). `status` includes installed/previous versions,
  pending install, health marker and skipped version.
- **Tests / e2e**: unit tests use fabricated bundles in temp dirs (version compare, checksum failure, bundle
  checks, swap, rollback, watchdog without marker, crash loop). `scripts/update-e2e.sh [--fast] [--gui]`
  builds v0.0.1 and v0.0.2 and runs the whole flow against a local release directory in a temp dir;
  `--gui` also lets a running v0.0.1 update itself to a healthy v0.0.2.
- **Acceptance** (operator): on the mini, release v0.0.1, install it, publish v0.0.2, and confirm that v0.0.1
  updates itself to v0.0.2.

## Secrets and the public repo

- The repo is public. Never commit tokens or keys, email addresses, internal names or URLs, hostnames, local
  usernames or absolute home paths (write `~`), or real mail/calendar content. Fixtures are fabricated
  (`example.com`).
- Three layers: (1) a gitleaks pre-commit hook (`core.hooksPath`, never `--no-verify`); (2) `scripts/gate.sh`
  runs `gitleaks detect --redact` over the full history; (3) GitHub secret scanning with push protection.
- Runtime data lives only in `~/Library/Application Support/Daily` (override: `DAILY_DATA_DIR`) and
  `~/.daily/SETUP.md` (override: `DAILY_HOME`). Nothing is stored inside the repo.
- Daily never reads `gh` or `claude` credentials; those CLIs handle their own authentication.

## Gate

`scripts/gate.sh` runs `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`,
`cargo test --workspace` and `gitleaks detect --redact`. Tests use fixtures and mocks only; they never touch
the real mailbox, calendar, GitHub or network.
