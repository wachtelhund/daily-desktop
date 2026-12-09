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
  connection/ daily-connection agent connection: agent.json, auth modes, Keychain secret, migration, ping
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
| agentlink | `crates/agentlink/src/lib.rs` | `Request` / `Response`, `ControlHandler`, `handshake` | New commands are new `Request` variants, handled in `app/src/runtime/control.rs`. |
| updater | `crates/updater/src/*.rs` | `UpdateSource` (`latest`, `download`), `Updater`, stage/swap/rollback, watchdog, `scripts/{bundle,release,update-e2e}.sh` | Owned by the `daily-update` agent. |
| app | `crates/app/src/{ui,runtime,theme,main}.rs` | integration (lead) | UI pages, wiring, CLI. |

All trait methods are **blocking** and are called only from worker threads.

## Threading model

```
main thread (iced event loop, UI only)
  main(): startup::begin, startup::prewarm  -> helper threads start at t=0:
            daily-fonts     font database (cosmic-text system font scan + bundled fonts)
            daily-snapshot  Store::open + load_snapshot
  boot(): joins daily-snapshot (already done), runtime::start() (spawns only)
  first redraw -> startup::first_frame() releases every worker below

daily-sync          owns a Store; sync scheduler: each SyncTask on its own interval
                    (mail 2 min, calendar on EventKit change or 5 min, github 5 min, ai when inputs change)
                    or on request; requests are coalesced
daily-update        writes the health marker, checks + stages releases, then every 30 min /
                    on request; install = swap, start watchdog, exit
daily-control-init  opens a Store, binds the unix socket (~/.nod/nod.sock); one short thread per connection
daily-bus           bridges the std mpsc Bus channel into the iced subscription stream
child processes     gh / claude / osascript / curl via core::process::run (hard timeout)
```

No worker does anything before the first frame (`startup::wait_first_frame`, max 3 s).
SQLite runs in WAL mode; each thread has its own connection. All connections in the process
share one `store::Changes` hub, so a write by any thread is visible to listeners (the AI task
uses it to re-run only when mail, events, PRs or issues changed).

## Integration seams (where branches land)

| Owner | Files in `crates/app` | Contract |
| --- | --- | --- |
| dd-mail | `src/runtime/sync/mail.rs` | `task(fixtures) -> Box<dyn SyncTask>`; `run` = source → `store` → `emit` |
| dd-cal | `src/runtime/sync/calendar.rs` | same |
| dd-gh | `src/runtime/sync/github.rs` | same |
| dd-ai | `src/runtime/sync/ai.rs` | same; `wants_run` gates runs on input changes |
| dd-link | `src/runtime/control.rs`, `src/cli.rs`, `src/link.rs` | `ControlHandler` mapping `Request` → store/scheduler/UI; CLI + fallback |
| dd-update | `src/runtime/update.rs` | update thread, `check_update`, health marker |
| dd-ui | `src/ui.rs`, `src/theme.rs` | reads `Snapshot` first, patches it with `Bus` events |

`src/runtime/sync/mod.rs` (`SyncTask`, `run_pass`, `run_scheduler`), `src/runtime/mod.rs`
and `src/startup.rs` belong to the integration lead. The CLI reuses `sync::run_pass` when the
app is not running.

## Store

- One `items` table of JSON documents keyed by `(kind, id)`, plus typed query columns: `ts`
  (main time), `ts_end` (event end), `hot` (needs reply/flagged mail, review-requested PRs).
  Indexes: `(kind, ts)`, `(kind, ts_end)`, and a partial index on `(kind, ts)` where `hot = 1`.
  Migrations are append-only (`MIGRATIONS`); a newer database than the build is refused.
- **Bounded snapshot** (`Limits`): the newest 200 mail plus up to 200 older hot ones; events
  overlapping `[now - 1 d, now + 14 d)`; up to 300 PRs and 300 issues; the newest 500
  insights. Full lists page with `mail_page(before, n)` and `events_between(window, n)`.
- Rows are decoded straight from SQLite's borrowed text (no per-row `String`); statements
  are cached.
- Writes are batched, one transaction each: `replace` (full sync result), `upsert`
  (incremental), `delete`. The `put_*` names are kept for the full-sync collections. Every
  committed write notifies `Changes`.
- Budget: the snapshot must take **< 5 ms with 5k mail + 2k events**. A timed test enforces
  this; median ≈ 1 ms.

## Data flow: store first, then background sync, then UI events

1. **Boot**: the prewarmed `Store::load_snapshot()` is joined, and the first frame renders it.
2. **Sync**: a `SyncTask` calls its source, **persists to the store first**, then emits
   `SyncEvent::{Mail, Events, PullRequests, Issues, Insights, Brief, SourceStatus}`. A crash
   therefore never loses what the UI showed.
3. **UI**: the subscription turns `Bus::Sync(event)` into `Message::Bus`, and `update` calls
   `snapshot.apply(event)`, an in-place patch with no re-query.
4. **Errors** never blank the UI. The source's status becomes `PermissionNeeded`, `SetupNeeded`
   or `Error` (`SourceState::from_error`), and the cached data stays on screen.

Each source's status (`core::SourceState`, JSON tag `state`) is one of:

| State | Fields | Set when | Source emits |
| --- | --- | --- | --- |
| `off` | | not enabled yet | |
| `syncing` | | a sync is running | |
| `ok` | | last sync succeeded | |
| `permission_needed` | `permission` (`calendar`, `full_disk_access`, `automation`), `binary` | macOS (TCC) blocks access; `binary` is the app that must hold the grant (`Daily.app`, or the terminal running `daily`; home paths shown as `~`) | `Error::PermissionDenied { permission, binary }` |
| `setup_needed` | `tool` (`gh`, `claude`, `mail`), `hint` | a tool or account is missing: gh not installed / signed out, claude missing / signed out, Mail without an account | `Error::SetupNeeded { tool, hint }` |
| `error` | `message` | anything else; retried on the next interval | any other `Error` |

`describe_en()` / `describe_sv()` give one plain line for each state (CLI and UI). Statuses stored
before the rename load as `permission_needed` (`needs_permission` is a serde alias). A source with
`enabled = false` is never called.

## First run and the agent handshake

Code: `crates/agentlink/src/{state,setup}.rs`, wired in `app/src/ui.rs`.

1. With no setup done (kv `setup_complete != 1`), the window shows exactly **one button**: "Connect your
   local agent". The UI tracks a small state machine (`agentlink::SetupPhase`):
   `FirstRun → PromptReady → AgentConnected → Complete`. Only `Complete` is persisted.
2. Clicking it (off the UI thread) writes `~/.nod/SETUP.md` (step-by-step instructions for the agent) and
   `~/.nod/setup.json` (the same, machine-readable: CLI, socket, steps, sources, permissions, methods),
   both `0600` in a `0700` directory, with home paths written as `~`. It copies a short Swedish + English
   prompt to the clipboard with `pbcopy`. One line of feedback appears under the button, plus three quiet
   open-agent actions: **Open Claude Code in Terminal** (writes `~/.nod/connect-claude.command` and runs
   `open -a Terminal` on it, so no Automation permission is needed), **Copy for Codex**, **Copy for Grok Bot**.
3. The user pastes the prompt into their agent. The agent runs:
   `daily setup` → `daily status` → `daily sources enable github|ai|calendar|mail` (+ `daily sources test X`,
   `daily permissions request X`) → `daily sync` → `daily status` until `ready` → `daily setup --complete`.
   `daily status` lists `next_steps`, so the agent always knows what is left.
4. The first request on the socket moves the screen to `AgentConnected`. The button and actions go away
   and only a live checklist remains: "Your agent is setting up Daily 2/4" and one row per source with
   its state in plain words (`checklist[].en`). Nothing on it is clickable; no other setup UI exists. `SetupComplete` flips the UI to the overview live; no restart.

The CLI talks to the running app over the socket. If the app is not running, it works directly on the store
(and `daily sync` runs one sync pass inline). Output is text; `--json` gives JSON.

## Local control interface

Code: `crates/agentlink/src/{protocol,server,mcp}.rs`; handled in `app/src/runtime/control.rs` (`Control`), with
the CLI fallback and shared helpers in `app/src/{cli,link}.rs`.

- **Transport**: a unix domain socket at `~/.nod/nod.sock` (follows `DAILY_HOME`), file mode `0600`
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

### `daily status --json`

The same object the `status` method returns (socket, JSON-RPC, MCP `status` tool). Fields are only
added, never renamed; agents should ignore unknown fields.

```jsonc
{
  "version": "0.2.0",              // build version (semver)
  "app_running": true,             // false: the CLI answered from the store directly
  "setup_complete": false,         // first-run screen left?
  "ready": false,                  // every source enabled and ok
  "progress": "2/4",               // green sources / all sources
  "fixtures": false,               // DAILY_FIXTURES=1 demo data
  "data_dir": "~/Library/Application Support/Nod",
  "socket": "~/.nod/nod.sock",
  "sources": [                     // core::SourceStatus, one per source, order mail, calendar, github, ai
    { "kind": "mail", "enabled": true, "item_count": 0, "last_sync": null,
      "state": { "state": "setup_needed", "tool": "mail",
                 "hint": "Mail has no account: open Mail and add an account" } }
  ],
  "checklist": [                   // the same, in plain words (what the first-run screen shows)
    { "source": "mail", "provider": "agent-bridge", "enabled": true, "green": false,
      "needs_action": true,
      "text": "setup needed: waiting for the agent's first push: fetch mail with your own connection and run `daily ingest mail --json <file>` (see ~/.nod/SETUP.md)" }
  ],
  "providers": {                   // mail/calendar only
    "mail": { "provider": "agent-bridge", "available": ["agent-bridge", "macos-local"],
              "last_ingest": "2026-12-08T09:31:00Z", "age_minutes": 4, "stale": false,
              "stale_after_hours": 6, "source": "gmail", "batches": 12,
              "last_batch": { "received": 3, "new": 2, "deleted": 0 }, "items": 240 },
    "calendar": { "provider": "agent-bridge", "available": ["agent-bridge", "macos-local"],
                  "last_ingest": null, "stale": false }
  },
  "permissions": [                 // + "needed": true only for sources on macos-local
    { "permission": "full_disk_access", "grant": "granted",   // granted | denied | unknown
      "needed_by": ["mail"], "binary": "Daily.app",
      "how": "The user adds Daily.app under System Settings > …",
      "settings_url": "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles" }
  ],
  "next_steps": [                  // ordered; empty when ready and setup is complete
    "mail: Mail has no account: open Mail and add an account; then `daily sources test mail` and `daily sync mail`",
    "daily setup --complete"
  ],
  "update": { "state": "up_to_date", "checked": "2026-12-08T10:00:00Z" }  // updater::UpdateState
}
```

Exit code: `daily status` exits 0 whenever it could answer; check `ready`. `daily sources test X`
exits 1 when the source cannot work.

## Data providers and agent-bridge ingest

Code: `core::ProviderId`, `core::{MailProvider, CalendarProvider}`, `agentlink/src/ingest.rs` (schema,
validation), `app/src/{providers,ingest}.rs` (registry, freshness, writes).

- Mail and calendar each have a **provider**, stored in kv `provider.<source>`:
  `agent-bridge` (default) or `macos-local` (opt-in: `daily sources enable mail --provider macos-local`).
  Switching clears that source's cached items, so two providers' data never mix. GitHub and AI have no choice.
- **agent-bridge**: the user's agent fetches Gmail / Google Calendar with its own connections and pushes
  them: `daily ingest mail|calendar --json <file|->`, JSON-RPC `ingest.mail` / `ingest.calendar`
  (params = the payload), MCP `ingest_mail` / `ingest_calendar`. No credentials enter Daily; Daily never
  contacts Google. The sync scheduler only checks freshness (`providers::Routed`): never pushed →
  `setup_needed` ("waiting for the agent's first push"), no push for `STALE_AFTER_HOURS` (6, env
  `DAILY_STALE_HOURS`) → `setup_needed` ("stale: …").
- **Schema `v1`** (full text and examples in the generated `~/.nod/SETUP.md`):
  `{schema:"v1", source?, mode?: merge|replace, items:[…], deleted?:[id], window?:{from,to}}`.
  Mail item: `id, thread_id?, from{name?,email}, to?, subject, snippet?, body_text?, date, unread, starred,
  labels, needs_reply?` (default: `unread`, but `false` for automated senders such as `noreply@`,
  `notifications@`, `newsletter@`, `mailer-daemon@` and Gmail's PROMOTIONS/UPDATES/FORUMS/SOCIAL categories).
  HTML entities in subject, snippet, body, sender name, title and location are decoded at ingest
  (`daily_core::text::decode_entities`, double-encoding included). Event: `id, calendar, title, start, end, all_day, location?,
  attendees_count?, meeting_url? (https), color? (#hex), response?`. Unknown fields are rejected; errors
  carry JSON paths (`items[3].date: …`); a bad batch writes nothing.
- **Limits**: 16 MiB payload (the socket line limit follows it), 5,000 items, 20,000 tombstones per batch;
  bodies over 256 KiB and over-long subjects/titles are cut with a warning.
- **Absent = keep**: a field an item leaves out keeps the stored value (mail `body_text`, `needs_reply`,
  labels; event `response`, `attendees_count`, colour); an explicit value replaces it. New mail without
  `needs_reply` gets the default heuristic.
- **Writes**: one transaction per collection. `merge` upserts by id (idempotent) and deletes `deleted`;
  `replace` makes the batch the whole set (calendar: only inside `window`). Bodies live in kv
  `bridge.body.mail.<id>`, the extra v1 fields (labels, recipient count, colour, attendees, source) in
  `bridge.meta.<mail|event>.<id>`, push statistics in `bridge.stats.<source>`. Core types do not carry
  the extra fields yet; adding `color`/`attendees_count`/`labels` to core is a follow-up for the UI.
- **Live refresh**: pushes over the socket emit at once; a push written to the cache by another
  process (`daily ingest` falling back to the store) is picked up by `runtime/watch.rs`, which polls
  the push statistics every 400 ms and emits the same events (`writer_pid` tells them apart).
  `DAILY_TRACE_BUS=1` prints the data events the open UI applies (counts only).
- **Events**: each push emits `SyncEvent::Removed { feed, ids }` (if any), then
  `SyncEvent::MailUpserted` / `EventsUpserted { items, new }`, where `new` lists the ids the cache had not
  seen (the UI animates exactly those), then the source's status. The store's change hub fires on the
  write, so the AI task re-runs at once.

## The user's agent: signed webhook out, `daily ingest agent` back (v0.3.0)

Code: `agentlink/src/webhook.rs` (config, secret, signature, request bodies),
`agentlink/src/ingest.rs` (`parse_agent`, `merge_result`), `app/src/agent.rs` (API, outbox worker),
`store` v3 tables `outbox`, `mail_marks`, `agent_results`.

Daily's AI features (reply drafts, Fix, ask) and read/unread sync go to the **user's own agent**; the
local `claude -p` path only keeps priority/insight badges.

- **Config** (local only, never in the repo or logs): `~/.nod/agent.json`
  `{"webhook_url": "https://...", "agent_name"?: "..."}` (strict; https, or http to loopback only).
  Missing = the views show "Connect your agent"; requests wait in the outbox (`not_configured`) and go
  out as soon as the file appears. `~/.nod/agent-webhook-secret`: 32 random bytes as hex, created on
  first delivery, dir 700 / file 600; status says only "present".
- **Request**: POST, `Content-Type: application/json`,
  `X-Daily-Signature: t=<unix>,v1=hex(HMAC-SHA256(<secret file text>, "<t>.<raw body>"))`.
  Body `{schema: "v1", request_id: <uuid v4>, kind, ...}`, unknown fields rejected:
  `mark_read`/`mark_unread` `mail_ids`; `draft_reply` `mail_id, thread_id?, instruction?`;
  `ask` `prompt, item?`; `fix` `item {type: mail|event|pr|issue|arc, id}, prompt?`;
  `act` `item, prompt` (what the user typed; answered with a proposal like `fix`);
  `approve {request_id, action_id, edited_text?, action}` (`action` = the stored action object verbatim,
  incl. `exec`, minus status/link/error; `null` if Daily no longer has it: each agent run is isolated and
  must be able to execute from the body alone); `dismiss {request_id, action_id?}`.
- **Outbox**: persistent (survives restart and offline). 2xx = delivered; otherwise retry after 5 s,
  doubling, capped at 5 min. Marks are coalesced per mail (last wins) and flushed at most every 5 s in
  batches of 500. Delivery uses the system curl; the URL and headers go in a curl config on stdin and the
  body in a 0600 temp file, so neither appears in argv, logs or errors. Delivered entries are pruned
  after 7 days.
- **Results**: `daily ingest agent --json <file|->` / JSON-RPC `ingest.agent`:
  `{schema: "v1", source?: "agent", items: [{request_id, kind, status: pending|running|done|failed|ok|error,
  summary?, draft?, error?, link?, actions?: [{title, detail, tag}], proposal?: {summary,
  actions: [{action_id, type: send_mail|reply_mail|forward_mail|start_agents|arc_note|calendar_reply|other,
  title, preview, editable_text?, to?, cc?, subject?, target?, exec? (opaque object <= 32 KiB, depth <= 8), status: proposed|approved|running|sending|sent|
  done|failed|dismissed, link?, error?, error_code?}]}, error_code?, matter_id?}]}`. Each action is also kept
  exactly as received (`ProposalAction.wire`, later updates merged key by key). Upsert by `request_id`, then `action_id` (absent fields keep
  their value; a new action needs type/title/preview, a new `send_mail` also `to` and `editable_text`; at
  most 3). Links https only. Unknown request ids: warning, ignored.
- **Live action states (v0.5.0)**: an action moves on both channels: per-action upserts on the
  original fix/act/do_it `request_id` + `action_id`, and the result of the separate approve/dismiss
  request (`agent::propagate`: approve done -> `sent` for mail actions, else `done`, with its link;
  failed -> `failed` with error/error_code; dismiss ok -> `dismissed`). Approve/Dismiss set the action
  `approved` / `dismissed` locally at once (persisted). A later agent status wins, except nothing goes back
  to `proposed`. Status aliases are accepted: action `ok`=done, `error`=failed, `pending`=running,
  `needs_you`=proposed; request `sent`/`dismissed`=done, `sending`=running, `proposed`/`approved`=pending.
  Rejected or ignored results are kept 24 h (`agent::ingest_warnings`, `ActivityEntry.warning`).
- **Tray state**: failed request -> failed; with a proposal: `needs_you` while any action is proposed
  (not "Already replied"), `done` when all are terminal (sent/done/dismissed/failed), else `running`,
  whatever the request-level status says; otherwise pending/running -> running, needs_you, done/ok,
  failed/error. approve/dismiss/step/mark/sync complete on any terminal result.
- **Reopen**: `agent::existing_request(kind, Target::{Item, Matter})` is the request to show again
  (unresolved, or resolved within 24 h); only "Run again" starts a new one.
- **Matter progress**: when an action reaches done/sent, the step named by the result's `step_id` (else
  the request's `matter.step_id`) is ticked locally (no step_done request: the agent did it); without a
  step the matter's `updated_at` becomes now. Matters accept `merge` pushes (`deleted` removes).
- **Sync state**: `agent::sync_state() -> Idle | Running{since} | Done{at} | Failed{at, error}` from the
  store, so the button and the tray survive restarts; no answer within 30 min counts as failed.
- **Tray rows (v0.5.3 bugs)**: `activity_in` derives "Answered later" on every read (so stuck rows
  clear at startup): a needs-you row becomes `Done` + `answered_later` (seen, not counted for the badge)
  when the same request later finished (flagged on ingest, kv `agent.answered`) or a later act/ask/do_it/fix
  result on the same matter arrived with done/ok/needs_you. Rows the user dismisses are hidden locally
  (kv `agent.dismissed_rows`, 8 days; `agent::dismiss_row`, `agent::clear_finished`); a row with proposed
  actions also sends the usual `dismiss`. Each row has a `target` (`RowTarget`: matter chat at the request,
  item card, the origin's card for approve/dismiss, sync health).
- **Dismiss never locks a matter**: `existing_request` reuses only unresolved requests. A dismiss carries
  the matter and an optional `comment` (<= 500) and adds the user turn `Dismissed "<label>"[: <comment>]`
  to the matter's chat. do_it and matter act requests carry `previous_dismissed` (`proposal_id`,
  `action_id`, `comment?`; last 7 days, max 20, newest last; omitted when none).
- **Agent-defined actions (v0.5.3)**: `ProposalAction` is the agent's own action: `id` (Rust
  `action_id`), free `kind`, `label`, `description`, `params` (opaque, returned unchanged), `fields`
  (`ActionField`, max 5), `confirm_text`, `danger`, status/link/error/error_code. Nod never branches on `kind`.
  `ingest::parse_actions` reads both shapes for `proposal.actions[]` and matters' `actions[]` (a bad action is
  a warning, the rest kept; mixing legacy and new keys is refused); `upsert_action` merges by id (status-only
  pushes allowed; never back to proposed). Legacy actions keep `legacy_type`/`title`/`preview`/... and
  `ProposalAction::normalize` (core, the only place that reads legacy types) derives the new fields; it runs on
  ingest and on every read (`normalized_actions` on `Proposal.actions` / `Matter.actions`), so stored
  proposals keep working. Legacy-only behaviour: "Already replied", approve done -> `sent` for mail types,
  `edited_text`. Approve body `{action_id, kind, params, inputs, matter_id, request_id, action}` (+ legacy
  `edited_text`), filled by `agent::fill_approve` from the stored action (required fields checked); dismiss
  `{action_id, request_id, matter_id}`. `Request::ApproveAction {owner: ActionOwner::{Request, Matter},
  action_id, inputs}` and `Request::DismissMatterAction`; optimistic state and approve/dismiss results
  move the action wherever it lives (`agent::Moved`). serde_json runs with `preserve_order`, so `params` keep
  the agent's key order byte for byte (numbers are re-printed by serde_json).
- **Act chat and matter memory (v0.5.2)**: `daily_store::memory::MemoryDb` is a separate SQLite file,
  `<NOD_HOME or ~/.nod>/memory.sqlite` (dir 0700, file 0600, WAL, own `user_version` migrations), with
  tables `turns`, `decisions`, `facts` keyed by `matter_id` (memory may exist for a matter not pushed yet);
  `crate::memory` is the app API. Turn `{role: user|agent, text, ts, request_id}`: a user turn when a matter
  act (or do_it) is queued; the agent turn for that `request_id` is upserted from results (summary or error,
  then `[<action_id> <type>: <status>] <title>` per action, rewritten as statuses move); at most 200 per
  matter. Requests: act/ask/do_it/fix about a matter carry top-level `matter_id` and `memory: {decisions,
  facts}` (newest 50 each, newest last); act also `thread` (the last <= 20 turns before the message, texts
  cut to 4000 + "…", `[]` first; the new message only in `prompt`). Results' `memory_add` (upsert by id; new
  `d-`/`f-<uuid>`; same fact key replaces; identical decision text deduped; ts/source/request_id filled) and
  `memory_remove` apply to the result's matter, else the request's; bad entries are warnings (also on the
  request in the tray), never a rejection. `nod ingest memory` (schema 1, merge) and `nod memory show` run
  in the CLI process. UI API: `agent::{send_act, thread, memory}`, `memory::{add_decision, add_fact,
  edit_decision, edit_fact, delete, revision}`. Texts are never logged. SETUP.md: "Act chat thread" and
  "Matter memory".
- **Sync now (v0.4.1)**: request kind `sync`, body exactly `{schema: "v1", request_id, kind: "sync",
  title: "Syncing everything", scope: "all"}` (`scope` is accepted for `sync` only and must be `"all"`),
  over the same signed webhook and persistent outbox. The agent refreshes everything it feeds Daily
  (mail, calendar, Arc, matters) and answers with `daily ingest agent` `{request_id, kind: "sync",
  status}`. Activity: `queued` until delivered, then `running` until a `done`/`ok` or `failed`/`error`
  result (`pending`/`running` keep it running). API `agent::sync_now() -> Result<request_id,
  SyncRefused>`: `InFlight {request_id, since}` while the last sync has no final result, `TooSoon
  {request_id, since, retry_at}` within 2 min of the last one (`SYNC_MIN_INTERVAL_SECS`), `Error`.
  The last sync is persisted (kv `agent.sync.last`), so both limits hold across restarts; a sync the
  agent never answers stops blocking after 30 min (`SYNC_STALE_SECS`).
- **Reply dedupe ("Already replied")**: the user's own addresses live in kv `mail.me` (`daily sources
  configure mail --me <email>` repeatable, `--clear-me`; JSON-RPC `sources.configure {source: mail, me}`;
  never in the repo). A proposed `reply_mail` / `send_mail` action is checked against its thread's newest
  known message (`exec.thread_id`, else the thread of `target` / the request's mail;
  `Store::latest_in_thread`): from a `me` address -> `ReplyGuard::RepliedByYou`, newer than
  `Proposal.proposed_at` -> `NewerMessage`. Daily sets `ProposalAction.reply_guard` (`agent::
  apply_reply_guards`) when a result arrives, after each mail push and when the list changes
  (`refresh_reply_guards`, re-emitted as `AgentResult`); the views show "Already replied" (disabled,
  `ReplyGuard::label/reason`), `approve` is refused, and a guarded action does not make an entry `needs_you`.
- **Expired proposals**: a failed result or action with `error_code: "proposal_expired"` (or error text
  "Proposal expired") marks the activity entry `expired`; `agent::retry(request_id)` re-sends the original
  fix/act/do_it (same body, new request id, same title) and links them (`retried_as` / `retry_of`, kv
  `agent.retry.<old id>`). An approve answered only through the proposal's action status takes that state.
- **Mail sends only when the user approves**: mail actions (`ActionType::sends_mail`) show "Approve &
  send" with the exact recipients and text, editable; the agent reports `sending` -> `sent` (link) or
  `failed`.
- **App API** (`crate::agent`): `request(Request::{Ask, DraftReply, Fix, Act, DoIt, Approve, Dismiss}) -> request_id`,
  `mark(ids, read)`, `pending(id) -> Pending{kind, delivery, result}`, `agent_name()`, `configured()`.
  Events: `SyncEvent::AgentRequest{request_id, kind, state: queued|delivered|retrying|not_configured|
  answered}` and `SyncEvent::AgentResult(AgentResult)` (merged). Pushes from another process reach the
  open UI through `runtime/watch.rs` (kv `agent.last_push`).
- **CLI**: `daily agent status` (config/secret presence, outbox counts, last delivery), `daily agent
  outbox` (counts), `daily agent test` (one signed `ask` ping now; exit 1 if not delivered).

## Agent connection: Keychain secret, auth modes, ping (v0.6.0)

`crates/connection` (daily-connection; owner daily-update) owns how Nod reaches the user's agent;
`app/src/agent.rs` only asks it for the connection, the secret and the auth headers.

- **Connection** = webhook URL + auth. `~/.nod/agent.json` (0600, dir 0700) keeps `webhook_url`,
  `agent_name`, and for header mode `auth: "header"` + `header_name` (hmac writes neither key, so
  0.5.x still reads the file). The secret (HMAC key or header value) is ONLY in the Keychain,
  service `dev.wachtelhund.nod`, account `agent-webhook`.
- **Auth**: `hmac` sends `X-Daily-Signature` and `X-Nod-Signature` (same value, the 0.5.x format);
  `header` sends `<header_name>: <secret>` (e.g. `Authorization: Bearer …`). Transport headers and
  the signature names are refused as header names.
- **Keychain access** goes through `/usr/bin/security` (`SecretStore` trait; `MemoryStore` in tests).
  Writes go through `security -i` on stdin (value as hex, never in argv) and are read back, because
  `security -i` exits 0 on failure. Debug builds honour `NOD_SECURITY_BIN` (the e2e's stub).
- **No default connection**: nothing is configured until `nod agent connect` / onboarding. A
  connection whose Keychain item is gone waits like an unconfigured one.
- **Migration** (agent worker start, every start until done): `agent-webhook-secret` → Keychain
  (hmac), read back, THEN the file is deleted. Keychain unavailable (locked, ssh): the file stays,
  keeps signing, and status says `secret file (migration pending)`; a different secret already in
  the Keychain is never overwritten. Never logged.
- **Ping**: `{"schema":"v1","request_id":…,"kind":"ping","title":"Connection test"}`, signed like
  any request; the agent answers 2xx and takes no action. Only on an explicit click / `nod agent
  ping`; the result is `{ok, http, latency_ms, error?}`.
- **CLI**: `nod agent connect --url U --auth hmac|header [--header-name N] [--name A]
  --secret-stdin|--generate-secret` (a generated secret is printed once), `nod agent disconnect`,
  `nod agent ping`; `nod agent status` adds `connected`, `auth`, `header_name`, `secret_state` and
  `secret` ("secret in Keychain" / "secret file (migration pending)").
- **UI API** (Settings > Agent, onboarding): `daily_connection::{load, connect, disconnect,
  generate_hmac_secret, migration_pending, secret_state, ping}` with `agent::secret_store()` and
  `daily_connection::transport::curl_send`; or `crate::connect::{connect, disconnect, ping}`
  returning the CLI's JSON.
- **e2e**: `scripts/connection-e2e.sh` (temp HOME, stub Keychain, local verifying receiver): a 0.5.x
  data dir keeps delivering while the Keychain is locked, migrates on the next start and delivers
  with the migrated secret; ping, header mode and disconnect.

### Clean-install e2e (v0.8.0)

`scripts/clean-e2e.sh` (in the gate, a few seconds) runs a fresh debug `nod` headless (`nod dev headless`:
the background threads and control socket, no window) in a temp HOME and data dir with a stub Keychain:
link -> `nod agent pair --code-stdin` by a local stub agent -> signed ping -> `ingest sources/mail/calendar/
items/matters` -> `ready`, counts, a `{source_id, id}` chip resolving to its item -> `nod dev request do_it`
reaches the stub signed, with `memory` (and `preferences` once daily-link's v0.8.0 work lands; the gate marks
`preferences` and `ping_result` pending until then) -> the stub's results are accepted. It refuses to run
against the real home. `nod dev headless|request` exist only in debug builds.

The first run found a store bug, fixed in `daily-store`: two processes opening a new database at once could
both migrate, and the late one set `user_version` back to 1 over the finished schema, so every later open
failed ("duplicate column name"). Migrations now run under one `BEGIN IMMEDIATE` (`migrate_conn`, also for
`memory.sqlite`), opens retry while the new file is locked, and a database stuck at a regressed version is
repaired (a step whose objects exist was applied in full).

### Connection link pairing (v0.7.0)

"Copy connection link" puts `<setup url>#nod-pair=NODP-XXXX-XXXX-XXXX-XXXX` on the clipboard
(`daily_connection::pair::SETUP_URL`, overridable by `NOD_SETUP_URL`). The code is 16 Crockford base32
characters (80 bits from `/dev/urandom`); the link holds no webhook URL, secret or name of this Mac.

- **Store** `~/.nod/pairing.json` (0600): SHA-256(per-code salt ‖ code), expiry (15 min), wrong attempts
  (5 burn the code), and after use who paired (agent name, URL host). One code at a time: a new link
  replaces the old. Every change happens under an exclusive lock on `pairing.lock`.
- **Exchange** (by the agent, on the Mac): `nod agent pair --code-stdin --url U [--auth hmac|header
  --header-name N] [--name A] [--secret-stdin]`; stdin line 1 = the code (or the whole link), line 2 =
  the secret when `--secret-stdin` is given too (v0.7.1). The 0.7.0 positional `<CODE>` still works but
  is deprecated and warns on stderr (an argument is visible in the process list). Argument errors cost no attempt. hmac without stdin: Nod
  generates the secret and prints it once (`secret` in the JSON). The connection is saved (Keychain +
  agent.json) inside the locked redeem; the code is consumed only if that worked. Then one signed `ping`;
  the output carries `{ok, http, latency_ms}`. Exit 1 when the code is refused (the JSON says why).
- **UI / RPC**: `pair.start` → `{link, expires_at, valid_secs}`, `pair.status` → `{state: none | waiting
  (expires_at) | connected (agent_name, host, at) | expired (burned)}` (`crate::connect::{pair_start,
  pair_status}` in process). Both are socket methods but not MCP tools or SETUP.md methods
  (`protocol::agent_facing`): the link is the user's act. `nod agent link` prints a new link;
  `nod agent status` includes `pairing`.
- **e2e**: `scripts/pair-e2e.sh` (temp HOME, stub Keychain, recording receiver): happy path with the
  ping verified against the printed secret, 5 wrong codes, expiry, replacement, reuse, header mode via
  stdin, no code or secret in argv/agent.json/pairing.json.

## Matters and activity (v0.4.0)

Daily is an abstraction layer over the user's agent, not a mirror of mail, GitHub or Arc. Its home
("Ongoing") shows **matters**: what is going on, abstracted by the agent from its own research (mail
threads, issues, sites, chat). The underlying items stay in the secondary "Sources" views.

- **Ingest**: `daily ingest matters --json <file|->` / JSON-RPC `ingest.matters` (`agentlink`
  `parse_matters`, app `ingest::apply_matters`). `{schema: "v1", source?: "agent", mode?: merge|replace,
  generated_at?, items: [{id, title (<= 200), status (one line, <= 300), state: active|waiting|blocked|done,
  priority (1 = most important), phase?, progress? (0..1), blocking?, waiting_on?, next_steps?: [{id, text,
  done, do_it?}] (<= 20), do_it?: {label, preview}, due? (YYYY-MM-DD or RFC 3339), updated_at,
  sources?: [{type: mail|thread|pr|issue|arc|event|discord|doc|other, ref, label, url? (https)}] (<= 30),
  tags?}] (<= 200), deleted?}`, unknown fields rejected. `replace` replaces the whole set (no window).
- **Model** (`core::matters`): `Matter` (progress kept as per-mille so `Snapshot` stays `Eq`;
  `Matter::progress()` gives the fraction), `sort_matters` (priority, then newest `updated_at`, then id),
  `Matter::visible_at` (done fades after 24 h). Stored as `Collection::Matters`; `Snapshot.matters` in
  agent order; events `SyncEvent::MattersUpserted{items, new}` and `Removed{feed: matters}`; pushes from
  another process reach the UI through the watcher (kv `matters.last_push`).
- **Next-step ticks are local state**: store v4 table `matter_steps` (matter id + step id -> done) is
  applied over every push (`Store::matters`, `apply_step_ticks`) and pruned when a matter disappears.
  `agent::tick_step(matter, step, done)` records it at once and queues `step_done` / `step_undone`
  (table `step_marks`, last tick per step wins), flushed like read marks (at most every 5 s).
- **Requests**: `do_it {matter: {id, step_id?}, prompt?}` ("Do it for me"; answered like `fix`), `act` with
  `item {type: "matter"}`, `step_done` / `step_undone {matter: {id, step_id}}`. Every body carries a human
  `title` (`agent::title_for`: kind + item/matter title + the prompt's first words, e.g. "Drafting reply to
  Example Energy", "Do it for me: Example depot grid connection"), also stored in `outbox.title`.
- **Results** may carry `matter_id` (else the request's matter is used) and `status: needs_you` (a question
  or an approval for the user; not final).
- **Activity** (`crate::agent`): `activity() -> Vec<ActivityEntry>` (newest first) built from `outbox` +
  `agent_results`, so it survives closing a modal and restarting. Entry: request_id, title, kind,
  created_at, state (`queued` undelivered | `sent` delivered, no result | `running` pending/running or an
  approved action in motion | `needs_you` needs_you or a proposal waiting for approval | `done` | `failed`),
  finished_at, delivery_error, link, summary, item, matter_id, has_proposal, seen. Read marks and step
  ticks are bookkeeping and not listed; finished entries drop out 24 h after they finished.
  `activity_counts()` (`ActivityCounts`: per state + `unseen` = finished or needs_you not seen since it
  changed; the dock badge), `mark_seen(Some(ids) | None)` (`outbox.seen_at`). The UI refreshes the list on
  `SyncEvent::AgentRequest` / `AgentResult`.

## Arc source (v0.3.0)

Read-only projects and sites pushed by the agent: `daily ingest arc --json <file|->` / `ingest.arc`,
`{schema: "v1", source?: "arc", mode?: merge|replace, items: [{id, kind: project|site, name, status?,
phase?, next_step?, due? (YYYY-MM-DD or RFC 3339), owner?, site?, updated_at?, url}], deleted?}`.
Every `url` must start with the Arc base URL configured on this Mac (`daily sources configure arc
--base-url https://<host>/`, kv `arc.base_url`); other items are rejected with a warning, and nothing is
accepted until it is set. The host is never in the repo (docs use `https://arc.example.invalid/`).
Stored as `Collection::Arc`, `Snapshot.arc` sorted by due then name, `SyncEvent::ArcUpserted{items, new}`
and `Removed{feed: arc}`. Arc is optional: it joins setup progress and the checklist only once enabled;
stale after 26 h.

## Rename Daily -> Nod (v0.5.0): data, socket and CLI compatibility

Code: `core/src/migrate.rs`, `agentlink::setup::{setup_dir, prefer_nod}`, `agentlink::server`
(`SOCKET_NAME`, `LEGACY_SOCKET_NAME`), `store::data_dir`, `app/src/main.rs`.

- **Migration** (first thing in `main`, app and CLI alike; idempotent and cheap): `~/.daily` -> `~/.nod`
  and `~/Library/Application Support/Daily` -> `.../Nod`, each by one `rename` (atomic; the webhook
  secret keeps 0600 and the directory 0700), then the old name becomes a relative symlink to the new one.
  An old name that is already a symlink is left alone. If both directories exist, entries the new one
  lacks are moved over one by one, nothing is overwritten, and leftovers stay in `<old>.pre-nod`: the
  secret, `agent.json` and the outbox are never lost. Stale sockets are dropped. Explicit overrides
  (`NOD_HOME` / `DAILY_HOME`, `NOD_DATA_DIR` / `DAILY_DATA_DIR`) are used as given and never migrated.
  The database file keeps its name (`daily.sqlite`, with its WAL). SETUP.md / setup.json are rewritten
  with the new names by the handshake on start.
- **Socket**: `~/.nod/nod.sock`; the server links `daily.sock -> nod.sock` next to it, and clients fall
  back to `daily.sock` when nothing answers on `nod.sock` (a pre-0.5 app still running).
- **CLI**: the cargo binary is `nod`. In the bundle `Contents/MacOS/daily` links to `nod`; invoked under
  that name it behaves identically (stdout untouched) and prints one note on stderr. SETUP.md and status
  hints always name `nod` (`prefer_nod`). Unchanged on purpose: the webhook header
  `X-Daily-Signature`, `DAILY_*` environment variables, and crate names.

## macOS permissions (TCC)

Only the `macos-local` providers need permissions; `daily status` marks each permission `needed`.

Daily never tries to bypass TCC. When a permission is missing, the source reports
`PermissionNeeded { permission, binary }` and the agent asks the user to grant it to that binary.

| Permission | Needed by | Binary that must hold it | Why |
| --- | --- | --- | --- |
| Calendar (full access) | calendar | `Daily.app` (or the `daily` binary when run from a terminal, which then attributes it to the terminal app) | EventKit read. The bundle needs `NSCalendarsFullAccessUsageDescription`. |
| Full Disk Access | mail | `Daily.app`, or the terminal app when `daily` runs inside it | Read `~/Library/Mail/…/Envelope Index` and `.emlx`. |
| Automation → Mail | mail (fallback only) | `Daily.app` / the terminal | `osascript` fallback when the store cannot be read. |
| (none) | github, ai | n/a | `gh` and `claude` are already signed in; Daily never touches their credentials. |
| (none) | updater | n/a | Public HTTPS, no auth. |

`scripts/bundle.sh` builds `dist/Nod.app` from the release binary with `packaging/Info.plist.in` (the usage
strings TCC needs before it will show a prompt) and an ad-hoc signature; `scripts/release.sh` should reuse it.
The calendar crate's `build.rs` embeds the same plist in its examples (`-sectcreate __TEXT __info_plist`).
Calendar access is requested in the background by the first sync that finds it undetermined; the sync never
waits for the answer. `EventBackend::subscribe` fires on `EKEventStoreChangedNotification` (also sent when
access is granted); the calendar task polls that stream every 3 s through `wants_run`, so an edit or a grant
is synced within seconds, and it re-syncs every 5 min regardless.

## Performance budget

### Cold start: under 150 ms to the first frame

- **How to measure:**
  - `daily --bench-startup` opens the window, prints
    `first_frame_ms=… first_frame_unix_us=…` after the first redraw, and exits. The Unix
    timestamp lets a launcher add the time before `main`; that measured about 4 ms (exec,
    dyld, page-in).
  - `DAILY_TRACE_STARTUP=1` prints our timeline. `DAILY_TRACE_STARTUP=2` also timestamps the
    iced, wgpu and winit log lines.
  - Bench modes start no sync or update workers, so they measure the UI alone and never touch
    real data or the network.
- **Where the time goes** (quiet machine, Apple M4, about 86–95 ms in total):

| Phase | ms |
| --- | --- |
| `main` → `boot` (NSApplication event loop, executor) | ~20 |
| `boot` → window created → Metal instance (NSWindow creation) | ~40 |
| adapter + shader pipelines (wgpu) | ~4 |
| first `view` + layout | ~15 |
| text pipeline, glyph rasterisation, first present | ~15 |

  The cache snapshot (1–6 ms) and the font database (system font scan plus bundled fonts,
  7–35 ms warm, much longer on a cold disk) run on helper threads from `main`, off the
  critical path. Prewarming text shaping on that thread made no measurable difference, so
  it isn't done.
- **Thread QoS.** The UI thread runs at `USER_INTERACTIVE` (what LaunchServices gives an
  app's main thread; a terminal launch does not get it). First-frame helpers run at
  `USER_INITIATED` and background workers at `UTILITY`. Under 12 busy loops on 10 cores,
  this cut the median first frame from **170 ms to 93 ms** (p90 180 → 95). The earlier
  400–900 ms outliers all came with every phase slowing down at once, including the font
  scan on its own thread. That is CPU contention from parallel builds, not first-launch
  work. `DAILY_NO_QOS=1` turns QoS off for A/B tests.
- **GPU choice.** `WGPU_POWER_PREF` defaults to `low`: iced asks for `HighPerformance`,
  which on Macs with a discrete GPU wakes it (slow first frame, battery) for a light UI. A
  value the user sets still wins. Apple Silicon has only the integrated GPU, so there it
  makes no difference.
- MSAA is off (`antialiasing(false)`): only canvas/mesh widgets use it, and we have none.
- **Measured 2026-12-08** (release, existing cache, fixtures, other agents compiling):
  first-frame median 87–93 ms over 5–30 runs.

### Raw items

- There are no list pages for raw items (v0.4.1). Raw items are evidence: a matter's
  source chip opens one item read-only (`ui/pages/evidence.rs`), with a way back to the
  matter. Sync and ingest still store every item.

### Agent-declared sources in the UI (v0.6.0)

- Nod has no built-in source list. `ui/sources.rs` is the UI's view of the agent's
  declaration (`nod ingest sources`, schema in the docs): id, label, kind, icon from the
  fixed set (`ui/icons.rs`: mail, calendar, code, ticket, folder, doc, chat, people,
  bolt, dot; monochrome line drawings, unknown names draw a dot), status ok / error /
  stale, item count, synced at, error, url.
- Settings > Sources, the top-bar sync label, the onboarding checklist and matter chips
  read only `sources::declared(app)`. With no declaration they say "Your agent hasn't
  declared any sources yet." The list is `Snapshot::declared` from the store registry
  (before the agent declares, the store derives it from enabled local sources), kept
  current by `SyncEvent::SourcesDeclared`; cited items are `Snapshot::evidence`.
- Matter refs are `{source_id, id, label}`. Legacy `{type, ref}` refs map to mail /
  calendar / github / arc (`MatterSource::source_id`). Evidence uses the mail or calendar view only
  when the declared source's kind is `mail` / `calendar`. Anything else is a generic item
  (`nod ingest items`): title, subtitle, time, fields table, body, open the original.
- Fixtures (`crates/app/fixtures/sources.json`, `items.json`) are fabricated and neutral.
  A test keeps provider and company names out of them.

### General

- On the UI thread: no IO, no subprocesses, no JSON parsing of source data. Workers send
  already-parsed values.
- `release` profile: `opt-level=3`, `lto="fat"`, `codegen-units=1`, `panic="abort"`,
  `strip="symbols"`. `dev` builds dependencies at `opt-level=2` with no debug info (for
  disk), workspace crates with line tables only, and `daily-store` at `opt-level=2`
  because its timed test needs optimised JSON decoding.

### Milestone-1 acceptance

`scripts/m1-check.sh` builds the release binary and launches it against a throwaway data
directory with fixture sources. It then checks:

- the `daily status --json` contract, with the app stopped and running;
- that the control socket is mode `0600`;
- the agent flow: enable, sync, then `setup --complete`;
- that the median first frame over 5 runs is under `M1_STARTUP_BUDGET_MS` (150).

## Theme: calm (v0.5.2; was calm dark v0.5.1 and CYBERPUNK)

Every design token lives in **one module: `crates/app/src/theme.rs`**. No colour, radius, spacing, font size
or line weight is hard-coded anywhere else. The goal is a premium, restrained tool feel (Linear, Things,
Raycast): neutral greys, one accent, flat surfaces, no gimmicks.

| Token group | Values |
| --- | --- |
| Base (dark only, neutral grey) | `BG #0e0e11`, `BG_RAISED #131316`, `SURFACE #18181c`, `SURFACE_2 #1e1e23`, `SURFACE_HOVER #232328`, `SURFACE_ACTIVE #28282e`, `BORDER #2a2a30`, `BORDER_HOVER #3a3a42` |
| Text | `TEXT #ededf0`, `TEXT_MUTED #a0a0ab`, `TEXT_FAINT #8e8e99`, `TEXT_ON_ACCENT #0e0e11` |
| The one accent | `ACCENT #9d8cff` (violet): primary button, selection, links, focus, "needs you" |
| State tints | `OK #56c596` (ok / active / done), `URGENT #e5884a` (blocked / errors): small text and pill tints only |
| Radius | `SM 4` (badges), `MD 6` (buttons, chips, rows), `LG 8` (cards, panels, sheets), `ROUND` (circles only) |
| Spacing | 4 px scale: `XS 4`, `SM 8`, `MD 12`, `LG 16`, `XL 24`, `XXL 32`, `XXXL 48` (`XXS 2` for hairline gaps) |
| Type sizes | `SMALL 12`, `BODY 14`, `PAGE 24`; hierarchy by weight (titles semibold) and colour |
| Lines (`stroke`) | `HAIRLINE 1` (every border), `CONTROL 1.5` (checkbox outline) |
| Accent restraint (`tone`) | `FILL 0.10` (state badge fill), `EDGE 0.28` (state badge / chip border), `EDGE_LIVE 0.45` (the card that is working) |
| Motion | `HOVER_MS 120` |

Rules:

- No glow, no shadow, no gradient, for any widget in any status. Surfaces are flat with 1 px hairline borders.
- Hover is a small lightness step (`SURFACE_HOVER`) and/or a lighter neutral border (`BORDER_HOVER`), eased over
  `HOVER_MS`; press is a tint. Nothing moves, grows, shrinks or lifts (`ui/press.rs` only eases the border).
- One accent. State colours appear only as small text and pill tints. The only lit accents are the selected nav
  item's bar and the focus ring.
- At most three type sizes per view. No decorative glyphs or icons, only functional marks (disclosure, check).
- Fonts are bundled under the SIL Open Font License (`crates/app/assets/fonts/`). Inter is used for UI text.
  JetBrains Mono (`theme::MONO`) is used for numbers, times, timestamps, counts, versions and shortcuts.
- Contrast: a unit test checks that every text token on every surface reaches at least 4.5:1 (WCAG AA), and
  `TEXT_ON_ACCENT` on `ACCENT`.

Enforcement: `scripts/check-calm.sh` runs in `scripts/gate.sh`. It scans the Rust UI (comments ignored) and fails
on a `Shadow { .. }` literal or `blur_radius`, any gradient, the removed hover knobs (`hover_glow`, `HOVER_LIFT`,
`CARD_LIFT`, `PRESS_SCALE`), any transform / lift / shadow / glow in `ui/press.rs`, and any fn handling a
Hovered / Pressed status that scales, translates or sets a shadow. If CSS ever appears, it fails on `box-shadow` or
`transform: scale/translate` inside `:hover` / `:active` rules. `--self-test` proves each rule catches a bad sample.
The theme tests check that every button style in every status has no shadow, a hairline border and a flat fill,
that the base is neutral and the hover step small, and that the check script and its self-test pass.

## UI shell and page convention (v0.2.0)

`ui/shell.rs` draws the sidebar (logo, Overview / Mail / Calendar / GitHub / AI,
source dots, update pill, version), the top bar (search / palette trigger with
the Cmd+K hint, sync indicator) and the content area. A page is a module under
`crates/app/src/ui/` with two functions, wired in `ui/page.rs::parts`:

- `header(app) -> Option<page::Header>`: title, subtitle, optional actions. With
  a header the shell renders the standard page header and a centred, scrolling
  content column (max `layout::CONTENT_MAX`). `None` = full-bleed page (3-pane
  mail, week grid) that draws its own chrome.
- `view(app) -> Element<Message>`: the body.

Page state lives on `App`, page messages are `Message` variants. Bodies are
built from `ui/widgets.rs` (panel/section with a hairline edge, label, stat,
dot, pill, buttons, rows, skeletons) and theme tokens only; no ad-hoc colours.
To add a page: add a `Page` variant (label, icon, shortcut), a module with
`header`/`view`, and one line in `page::parts`. `scripts/snap.sh` renders every
screen headlessly to `snap/` (see `ui/snap.rs`).

## Self-update (milestone 1)

Owned by the `daily-update` agent: crate `daily-updater` (`lib.rs` versions/sources/verify, `github.rs`,
`local.rs`, `install.rs`, `health.rs`, `worker.rs`) and `scripts/{bundle,release,update-e2e}.sh`.

- **Bundle**: `scripts/bundle.sh [--out DIR] [--no-build] [--version X]` builds the binary and writes
  `Nod.app` from `packaging/Info.plist.in` (name Nod, executable `nod`, bundle id `dev.wachtelhund.nod`;
  version from Cargo or `DAILY_BUILD_VERSION`; Calendar/Apple Events usage descriptions), then signs it ad
  hoc (`codesign -s -`). `Contents/MacOS/daily` is a signed copy of `nod` (routines still call
  `…/Daily.app/Contents/MacOS/daily`; the 0.4.x updater requires a regular file there). Other agents add
  Info.plist keys to the template only.
- **Releases**: `scripts/release.sh <version>` bumps nothing: the version must equal the Cargo workspace
  version (or be passed explicitly as `DAILY_BUILD_VERSION`, which is compiled in). One build, two zips
  (both contain `Nod.app`): `Nod-<ver>-aarch64.zip` (id `dev.wachtelhund.nod`, for v0.5.0+ updaters) and
  `Daily-<ver>-aarch64.zip` (legacy id `dev.wachtelhund.daily`: the only name and id the installed 0.4.x
  updater accepts), each with `.sha256` and, with `DAILY_MINISIGN_KEY`, `.minisig`. It prints the
  `gh release create` command for the operator. The repo stays `wachtelhund/daily-desktop`.
- **Developer ID (v0.7.1)**: with `NOD_SIGN_IDENTITY` each bundle (Nod, Daily) is signed (inner `daily`
  first, hardened runtime, `packaging/Nod.entitlements`), notarized (`notarytool --keychain-profile
  ${NOD_NOTARY_PROFILE:-nod-notary}`), stapled and verified before zipping; the dmg likewise; any failure
  fails the release. `NOD_SIGN_DRYRUN=1` prints the Apple commands (`scripts/test-release-sign.sh`).
  Once the installed app has a Team ID, `stage()` refuses an update not signed by that team
  (`install::check_signature`); ad-hoc installs skip the check. Details: `docs/UPDATING-SIGNED.md`.
- **Daily → Nod (v0.5.0)**: the 0.4.x updater installs the `Daily-<ver>` asset by renaming the staged
  `Nod.app` to `~/Applications/Daily.app`, then its watchdog launches it. Once Nod is healthy it moves
  itself: `Daily.app` → `Nod.app`, `Daily.app.previous` → `Nod.app.previous`, and `Daily.app` becomes a
  symlink to `Nod.app` (`migrate_legacy_install`; never clobbers an existing `Nod.app`). A v0.5.0+ updater
  whose target is still a real `Daily.app` does the same in one swap: the new bundle lands as `Nod.app`, the
  old one becomes `Nod.app.previous`, `Daily.app` becomes the symlink. Both bundle ids and both executable
  names are accepted; rollback swaps `Nod.app` and `Nod.app.previous` (the `Daily.app` link follows).
- **Check**: the `daily-update` thread starts after the first frame and writes the health marker. It does
  **not** use the REST API (its unauthenticated limit of 60 requests/hour/IP was exhausted). Instead it
  requests `https://github.com/<repo>/releases/latest` without following redirects and reads the tag from
  `Location: …/releases/tag/vX.Y.Z` (a redirect to `…/releases` or a 404 = no release yet). Assets come from
  `https://github.com/<repo>/releases/download/<tag>/<name>`. No auth; system `curl`, `--proto =https`,
  timeouts. Semver against `CURRENT_VERSION`. A version that was rolled back is never offered again (newer
  ones are). `DAILY_UPDATE_DIR=<dir>` swaps in a local release directory (`LocalDirSource`, tests and e2e);
  `DAILY_NO_UPDATE_CHECK=1` disables the thread.
- **Pacing** (`update-state.json`, survives restarts): automatic checks at most every 30 min (+ up to 10 %
  jitter); a launch within that window skips its check. 403/429/5xx/network errors are transient: never
  shown as a failure (the indicator keeps its previous state), exponential backoff from 30 min to 12 h with
  jitter, never shorter than `Retry-After`. A manual `nod update check` runs at once unless a backoff is
  active (then it reports `deferred`).
- **Stage**: when the build runs from an installed bundle (or `DAILY_INSTALL_PATH` is set) a newer release is
  downloaded to `<data>/updates/<ver>/`, verified (SHA256; minisign required when the build has
  `DAILY_UPDATE_PUBKEY`), unpacked with `ditto` to `.Nod.app.staged/` next to the install, and checked
  (one `.app`, no symlinks, bundle id, version = release). State `ready`; nothing in the install changed. A
  `cargo run` build only reports `available`.
- **Install** ("Starta om" or `nod update install`): rename `Nod.app` → `Nod.app.previous`, staged →
  `Nod.app` (same directory, so atomic; the first rename is undone if the second fails). The install is
  recorded as pending in `<data>/update-state.json`. The previous binary is started detached as the
  **watchdog** (`nod __update-watchdog`), the app exits, the watchdog launches the new bundle with `open -n`
  and waits `HEALTH_GRACE` (20 s, `DAILY_HEALTH_GRACE_SECS`) for `healthy-version` = new version.
- **Rollback**: no marker in time → the watchdog stops the new process, swaps `Nod.app` and
  `Nod.app.previous` back and launches the restored version. A **startup guard** (first thing on every GUI
  launch, one small file) rolls back a pending version that starts more than 3 times without getting healthy.
  `nod update rollback` does the same swap on demand. Both versions are always kept.
- **Install location**: `DAILY_INSTALL_PATH`, else the bundle the binary runs from, else
  `~/Applications/Nod.app` (a symlinked path such as `Daily.app` resolves to its target). Auto-restart into a staged update after 10 idle minutes only with
  `DAILY_UPDATE_AUTO_RESTART=1`.
- **UI**: `Bus::Update(UpdateState)` (`checking`, `up_to_date`, `available`, `downloading`, `ready`,
  `installing`, `rolled_back`, `failed`). The header pill shows "Ny version vX" / "Uppdatering redo vX" with
  "Starta om".
- **Control**: `nod update check|install|status|rollback` talks to the running app; with no app listening
  it works directly (install/rollback without relaunch). `status` includes installed/previous versions,
  pending install, health marker and skipped version.
- **Tests / e2e**: unit tests use fabricated bundles in temp dirs (version compare, checksum failure, bundle
  checks, swap, rollback, watchdog without marker, crash loop, Daily → Nod swap and self-move).
  `scripts/update-e2e.sh [--fast] [--gui]` builds 0.0.1 and 0.0.2 and runs the whole flow against a local
  release directory in a temp dir; `--gui` also lets a running 0.0.1 update itself to a healthy 0.0.2.
  `--rename [--from-ref REF]` builds the pre-rename app from REF (own checkout and target dir) as Daily.app 0.4.1, checks the ~/.daily and Application Support data move in a temp HOME, and lets its own
  updater install Nod 0.5.0 (with `--gui`: through to the self-move and the `Daily.app` symlink).
- **Acceptance** (operator): on the mini, release v0.0.1, install it, publish v0.0.2, and confirm that v0.0.1
  updates itself to v0.0.2.

## Secrets and the public repo

- The repo is public. Never commit tokens or keys, email addresses, internal names or URLs, hostnames, local
  usernames or absolute home paths (write `~`), or real mail/calendar content. Fixtures are fabricated
  (`example.com`).
- Three layers: (1) a gitleaks pre-commit hook (`core.hooksPath`, never `--no-verify`); (2) `scripts/gate.sh`
  runs `gitleaks detect --redact` over the full history; (3) GitHub secret scanning with push protection.
- Runtime data lives only in `~/Library/Application Support/Nod` (override: `NOD_DATA_DIR`, old
  `DAILY_DATA_DIR`) and `~/.nod/` (`SETUP.md`, `setup.json`, `agent.json`, `memory.sqlite`, `nod.sock`;
  override: `NOD_HOME`, old `DAILY_HOME`); the webhook secret is in the Keychain. The first-run "webhook
  configured" flag is `agent::webhook_configured` (that home + the Keychain). Nothing is stored inside the repo.
- Daily never reads `gh` or `claude` credentials; those CLIs handle their own authentication.

## Gate

`scripts/gate.sh` runs `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`,
`cargo test --workspace` and `gitleaks detect --redact`. Tests use fixtures and mocks only; they never touch
the real mailbox, calendar, GitHub or network.
