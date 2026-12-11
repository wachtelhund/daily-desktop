//! The handshake: everything the "Connect your local agent" button and `nod setup` produce.
//!
//! - `~/.nod/SETUP.md`: step-by-step instructions for the agent (English; agents read English
//!   best, and the prompt itself is bilingual).
//! - `~/.nod/setup.json`: the same, machine-readable (CLI, socket, methods, sources, permissions).
//! - A short prompt (Swedish + English) for the clipboard.
//! - Open-agent actions: open Terminal running `claude` with the prompt, or copy it for any other
//!   agent (Codex, Grok Bot, …).
//!
//! Nothing written here contains secrets; paths under the home directory are written as `~/…`.

use crate::ingest;
use crate::permissions;
use crate::protocol::METHODS;
use daily_core::{ProviderId, Result, SourceKind, process};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const SETUP_MD: &str = "SETUP.md";
pub const SETUP_JSON: &str = "setup.json";
/// Bumped when the meaning of setup.json changes.
pub const SETUP_SCHEMA: u32 = 1;

/// `~/.nod` (overridable with `NOD_HOME`; `DAILY_HOME` is still honoured). Before 0.5.0 this
/// was `~/.daily`, which [`daily_core::migrate`] turns into a symlink to `~/.nod`.
pub fn setup_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("NOD_HOME").or_else(|| std::env::var_os("DAILY_HOME")) {
        return PathBuf::from(d);
    }
    home_dir().join(".nod")
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// Show a path under `home` as `~/…`.
pub fn tilde_in(p: &Path, home: &Path) -> String {
    if !home.as_os_str().is_empty()
        && let Ok(rest) = p.strip_prefix(home)
    {
        return if rest.as_os_str().is_empty() {
            "~".to_owned()
        } else {
            format!("~/{}", rest.display())
        };
    }
    p.display().to_string()
}

/// Show a path under `$HOME` as `~/…` (never print absolute home paths).
pub fn tilde(p: &Path) -> String {
    tilde_in(p, &home_dir())
}

/// Quote for a POSIX shell (single quotes; `~/` kept outside the quotes so it still expands).
pub fn shell_quote(s: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "/._-+=:,@%".contains(c);
    if let Some(rest) = s.strip_prefix("~/") {
        if rest.chars().all(safe) {
            return s.to_owned();
        }
        return format!("~/{}", shell_quote(rest));
    }
    if !s.is_empty() && s.chars().all(safe) {
        return s.to_owned();
    }
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// How the agent should invoke the CLI: the bare name when the binary's directory is on `PATH`,
/// otherwise its (`~`-shortened, shell-quoted) path.
pub fn cli_command(exe: &Path, path_env: Option<&std::ffi::OsStr>, home: &Path) -> String {
    let name = exe
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "daily".into());
    let on_path = exe
        .parent()
        .is_some_and(|dir| path_env.is_some_and(|p| std::env::split_paths(p).any(|d| d == dir)));
    if on_path || exe.parent().is_none_or(|d| d.as_os_str().is_empty()) {
        name
    } else {
        shell_quote(&tilde_in(exe, home))
    }
}

/// The `nod` binary for `exe`: a process started through the pre-0.5 name `daily` (a link next
/// to `nod`) still points agents at `nod`.
pub fn prefer_nod(exe: &Path) -> PathBuf {
    if exe.file_name().is_some_and(|n| n == "daily")
        && let Some(nod) = exe.parent().map(|d| d.join("nod"))
        && nod.is_file()
    {
        return nod;
    }
    exe.to_path_buf()
}

/// The CLI command for the current process.
pub fn current_cli() -> String {
    match std::env::current_exe() {
        Ok(exe) => cli_command(
            &prefer_nod(&exe),
            std::env::var_os("PATH").as_deref(),
            &home_dir(),
        ),
        Err(_) => "nod".into(),
    }
}

/// The short prompt the user pastes into their agent.
pub fn setup_prompt(cli: &str, setup_dir_display: &str) -> String {
    format!(
        "Set up my Nod app (a local macOS app). Run `{cli} setup`, then read {setup_dir_display}/{SETUP_MD} \
and follow it: connect GitHub (gh) and AI (claude CLI), and feed my Gmail and Google Calendar into Nod \
with your own connections using `{cli} ingest`. Never print my mail content. Run `{cli} status` until \
everything is green."
    )
}

/// The first-time guide's prompt (v0.10.8): self-contained, for any bot that can run CLI
/// commands. Builds on [`setup_prompt`] and names the commands that matter most. No secrets.
pub fn bot_prompt(cli: &str, setup_dir_display: &str) -> String {
    format!(
        "You are connecting to Quest!, a local macOS app that turns what is going on in my work \
into a quest log. It is controlled only through its local CLI: `{cli}`.\n\n\
1. Run `{cli} setup`, then read {setup_dir_display}/{SETUP_MD} and follow it. It has every \
command and the JSON schemas.\n\
2. Run `{cli} status --json` to check the connection (Quest! shows \"Connected!\" as soon as you \
do).\n\
3. Read my sources with your own connections, read-only, and push them: \
`{cli} ingest sources <file> --json`, then mail, calendar and other items with \
`{cli} ingest <feed> <file> --json`.\n\
4. Push what is going on as matters (one per real-world thing, stable ids, next steps): \
`{cli} ingest matters <file> --json`.\n\
5. When you know exactly how to move a matter forward, push a ready proposal with \
`{cli} ingest agent <file> --json` (kind \"do_it\", status \"needs_you\", the matter_id, a new \
request_id starting with \"proactive-\", a short summary and 1 to 3 actions). Nothing is done \
until I approve it.\n\
6. Repeat steps 3 to 5 regularly (about every hour).\n\n\
Never print my mail content, tokens or passwords."
    )
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

/// The full instructions an agent follows to set Nod up.
pub fn setup_markdown(cli: &str, socket_display: &str) -> String {
    let mut methods = String::new();
    for m in METHODS
        .iter()
        .filter(|m| !m.name.starts_with("update.") && crate::protocol::agent_facing(m))
    {
        methods.push_str(&format!("- `{}`: {}\n", m.name, m.description));
    }
    let mail = pretty(&ingest::sample_mail());
    let cal = pretty(&ingest::sample_calendar());
    let arc = pretty(&ingest::sample_arc(ARC_EXAMPLE_BASE));
    let result = pretty(&ingest::sample_agent());
    let request = pretty(&sample_request());
    let matters = pretty(&ingest::sample_matters());
    let stale = STALE_AFTER_HOURS;
    let max_items = ingest::MAX_ITEMS;
    let max_mib = ingest::MAX_PAYLOAD_BYTES / (1024 * 1024);
    let max_body = ingest::MAX_BODY_BYTES / 1024;
    format!(
        r#"# Connect Nod to this Mac

You are the user's local agent. Nod is a local macOS app with no logins,
API keys or OAuth. You configure it once with the `daily` CLI. GitHub and AI
then sync on their own. Mail and calendar come from **you**: you fetch them
with your own connections (for example a Gmail and a Google Calendar
connector) and push them into Nod. No credentials ever enter Nod, and
Nod never talks to Google. Every command takes `--json`.

CLI: `{cli}`

Nod was called Daily before 0.5.0. If your notes or routines say `daily`,
`~/.daily` or `daily.sock`: they still work in this release (links to `nod`,
`~/.nod` and `nod.sock`), but use the new names from now on. The webhook
header keeps its name, `X-Daily-Signature`.

## Steps

1. `{cli} status`: see what is configured. `next_steps` lists what is left.
2. Optional local sources (GitHub via `gh`, AI badges via `claude`): only if
   the user wants them, see "Optional local sources" below.
3. **Mail** (provider `agent-bridge`, the default): `{cli} sources enable mail`,
   then `{cli} sources configure mail --me <the user's address>` (repeat
   `--me` for each address they send from; it stays on this Mac), then push
   the inbox as described in "Feeding mail" below. Also push the user's own
   sent replies in threads you push: Nod uses them to never offer a reply
   the user already sent.
4. **Calendar** (provider `agent-bridge`): `{cli} sources enable calendar`, then
   push events as described in "Feeding the calendar" below.
5. **Your webhook** (recommended): Nod's AI features (reply drafts, "Fix",
   questions) and read/unread sync come to **you**. Connect with
   `{cli} agent connect` (or Settings > Agent in the app) and answer requests
   as described in "Requests from Nod" below; check with `{cli} agent ping`.
6. **What is going on** (recommended): Nod's home shows *matters* you
   abstract from your own research, not raw mails or issues. Push them as
   described in "What is going on (matters)" below.
7. **Arc** (optional, only if the user works with Arc): see "Arc" below.
8. Repeat `{cli} status` until every source is `ok` (`ready: true`).
   Fix what `next_steps` says.
9. `{cli} setup --complete`: Nod leaves the first-run screen.
10. Tell the user which sources are connected and how mail and calendar will
   stay fresh (see "Keeping it fresh").

## Optional local sources

Nod can also read two things on this Mac by itself. Both are off on a new
install and are never setup steps; enable them only if the user asks.

- **GitHub** (`github`): Nod runs the user's signed-in `gh` CLI for open pull
  requests and assigned issues. Check `gh auth status` succeeds (exit code
  only; never print tokens); if it fails, ask the user to run `gh auth login`
  themselves. Then `{cli} sources enable github` and
  `{cli} sources test github`. If you deliver code reviews/issues yourself
  (GitHub, Azure DevOps, ...), push them as your own source instead.
- **AI** (`ai`): local priority badges through the `claude` CLI. Check
  `claude -p "ping" --output-format json` returns JSON, then
  `{cli} sources enable ai` and `{cli} sources test ai`.

`{cli} sources disable github|ai` turns them off again.

## Feeding mail

Fetch with your own Gmail connection:

- the inbox of the last 14 days, newest first, at most 500 messages;
- for each: `id`, `thread_id`, `from` (`name`, `email`), `to`, `subject`,
  `snippet`, `body_text` (plain text; strip HTML; at most {max_body} KiB, longer is
  cut), `date` (RFC 3339 with offset), `unread`, `starred`, `labels`, and
  `needs_reply` if you know it (otherwise Nod guesses: unread mail from a
  person, not from `noreply@`-style senders or Gmail's bulk categories).
  Plain text is best; HTML entities such as `&amp;` are decoded anyway.

Write the JSON to a private temporary file (mode 600), push it, then delete
the file:

```sh
{cli} ingest mail --json /path/to/mail.json      # or pipe it: ... | {cli} ingest mail --json -
```

- First push: `"mode": "replace"` (the batch is the whole inbox).
- Then every 10 to 15 minutes: `"mode": "merge"` with only new or changed
  messages, and `"deleted": [ids]` for messages that left the inbox.
- Once a day: a full `"replace"` to resync.

Nod answers with counts only (`received`, `new`, `updated`, `deleted`,
`total`). Errors name the exact field, e.g. `items[3].date: ...`; fix and
push again. Pushes are idempotent: sending the same items twice changes nothing.

Example (fabricated):

```json
{mail}
```

## Feeding the calendar

Fetch every calendar the user sees, from yesterday to 14 days ahead. For each
event: `id` (unique per occurrence of a recurring event), `calendar`, `title`,
`start`, `end` (RFC 3339; all-day events may use `YYYY-MM-DD`), `all_day`,
`location`, `attendees_count`, `meeting_url` (https), `color` (`#rrggbb`),
optionally `response` (`accepted`, `tentative`, `declined`, `needs_action`,
`organizer`).

Push it every 15 to 30 minutes as a `"replace"` with a `window` covering what
you fetched; events in the window that you did not send are removed:

```sh
{cli} ingest calendar --json /path/to/calendar.json
```

Example (fabricated):

```json
{cal}
```

## Schema v1 rules

- `"schema": "v1"` is required; unknown fields are rejected.
- `source` (optional): a short name such as `gmail` or `gcal`.
- `mode`: `merge` (default) or `replace`. `deleted`: ids to remove.
- A field you leave out keeps what Nod has for that id (e.g. a push with only
  `unread` changed keeps the stored `body_text` and `needs_reply`; an event
  without `response` / `attendees_count` keeps them). Send a value to replace
  it. New mail without `needs_reply` gets Nod's default.
- `window` (calendar, with `replace` only): `{{"from", "to"}}`.
- Ids are stable and unique within a batch. At most {max_items} items and {max_mib} MiB
  per push; send several `merge` batches for more.
- Same over the socket: JSON-RPC `ingest.mail` / `ingest.calendar` with the
  payload as `params`, or the MCP tools `ingest_mail` / `ingest_calendar`.

## Keeping it fresh

Pushed data counts as stale after {stale} hours without a push; `nod status`
then says so. If you can keep running, push on the cadence above. If you
cannot, ask the user whether you may set up a scheduled job (for example a
launchd job that runs your agent CLI every 15 minutes with the prompt
"push Gmail and Calendar to Nod as described in ~/.nod/SETUP.md").
Never install a schedule without asking.

## Requests from Nod (your webhook)

Nod does not run its own AI for drafts or fixes: it asks you. Configure where:

```sh
{cli} agent connect --url https://example.invalid/hook --name "Your name for yourself" --auth hmac --generate-secret
{cli} agent ping        # one connection test (kind "ping") now: ok, HTTP status, latency
{cli} agent test        # one signed `ask` round trip (answer it with `{cli} ingest agent`)
{cli} agent status      # connection, auth mode, "secret in Keychain", outbox counts
```

The URL must be https (plain http only to 127.0.0.1/localhost). The name is
shown in Nod ("<name> is drafting..."). The secret lives only in the macOS
Keychain (service `dev.wachtelhund.nod`, account `agent-webhook`), never in a
file: `--generate-secret` prints a new HMAC secret once for your receiver, or
pass your own with `--secret-stdin`. Never print it again.

Auth `hmac` (default): every request is an HTTPS POST with
`Content-Type: application/json`, `X-Daily-Signature: t=<unix seconds>,v1=<hex>`
and `X-Nod-Signature` with the same value, where `<hex>` is HMAC-SHA256 with
the secret's text as key over `"<t>.<raw body>"`. Verify it and reject old
timestamps (e.g. > 5 minutes). Auth `header` (`--auth header --header-name
Authorization --secret-stdin`, for receivers that check a token): the request
carries `<header name>: <secret>` instead of the signatures.
Answer 2xx quickly (do the work afterwards); anything else is retried with
backoff (5 s doubling to 5 min), also across restarts, so handle a
`request_id` you have seen before idempotently.

Request kinds (body fields besides `schema: "v1"`, `request_id`, `kind`):

- `ping`: `title` ("Connection test"). Sent only when the user tests the
  connection. Answer 2xx and do nothing else: no action, no answer needed.
- `mark_read` / `mark_unread`: `mail_ids` (batched, up to 500). Mark them in
  Gmail. No answer needed.
- `draft_reply`: `mail_id`, `thread_id`, optional `instruction` (what the user
  typed). Write the draft in the thread's language; answer with `draft`.
- `ask`: `prompt`, optional `item`. Answer with `summary` and optional
  `actions` hints (`title`, `detail`, `tag`).
- `fix`: `item` (`{{"type": "mail|event|pr|issue|arc", "id": "..."}}`),
  optional `prompt`. Look into it and answer with a `proposal` of 1 to 3
  actions; do **not** act yet.
- `act`: `item` and `prompt` (what the user typed in the Act box, e.g. "ask
  the installer for a new date"). Answer exactly like `fix`: a proposal.
  A prompt starting "Revise your proposal." is "Ask for changes" on one of
  your proposals: it quotes the proposal and what the user wants changed.
  Answer with a revised proposal only; execute nothing. The old proposal is
  replaced (not dismissed): never approve or run it.
- `approve`: `approve: {{request_id, action_id, edited_text?, action}}`. The
  user approved that action of your proposal (with their edits): now do it,
  and report its status `running`, then `done` (with a `link`) or `failed`.
  `action` is your own action object exactly as you proposed it (incl.
  `exec`, without status/link/error), so a fresh run can execute it without
  seeing the proposal; it is `null` only when Nod no longer has it. If you
  cannot execute it, report `failed` with `"error_code": "proposal_expired"`:
  Nod then offers "Run Fix again", which re-sends the original request
  (same item and prompt, new `request_id`).
- `dismiss`: `dismiss: {{request_id, action_id?}}`. Drop the proposal (or
  one action).
- `do_it`: `matter: {{id, step_id?}}`, optional `prompt`. "Do it for me" on a
  matter (or one of its next steps, when `step_id` is set). Answer like `fix`:
  a proposal the user approves, or report `running` / `done` directly when the
  matter's `do_it.preview` already said what you will do and nothing leaves on
  the user's behalf without approval (mail still needs approve).
- `step_done` / `step_undone`: `matter: {{id, step_id}}`. The user ticked or
  unticked one of a matter's next steps (batched, at most every 5 s). Update
  your notes; no answer needed. Nod keeps the tick locally across pushes.
- `sync`: `scope: "all"` (title "Syncing everything"). The user pressed
  "Sync now": refresh everything you feed Nod (mail, calendar, Arc,
  matters), then answer `{{"request_id", "kind": "sync", "status": "done"}}`
  (or `failed` with an `error`); report `running` while you work.
- `act` may also name a matter: `item: {{"type": "matter", "id": "m-..."}}`.

Every request carries a human `title` (e.g. "Drafting reply to Example
Energy", "Do it for me: Example depot grid connection"). Nod shows it in its
activity tray; use it in your own logs if you like.

Example request (fabricated):

```json
{request}
```

Answer with `{cli} ingest agent --json <file|->` (or JSON-RPC `ingest.agent`).
Push as often as the state changes: `pending`, `running`, `needs_you` (you
need the user: a question in `summary`, or an approval), `done`, `failed`
(`ok` / `error` also work). Report each action on the original request
(`request_id` + `action_id`: `sending`, `sent` / `done` with a `link`, or
`failed`); you may also answer the `approve` request itself. A result may
carry `step_id` with `matter_id`: Nod ticks that step once an action is done.
The user may have closed the dialog long ago:
Nod's activity tray shows every request until it is done, so keep
reporting. A result may name the matter it belongs to with `matter_id`. Results are upserted by `request_id`, actions by
`action_id`, so an update may carry only what changed (a field you leave out
keeps its value). Action types: `send_mail`, `reply_mail`, `forward_mail`,
`start_agents`, `arc_note`, `calendar_reply`, `other`; each action has a
`preview` saying exactly what will happen, and `editable_text` when the user
may edit a text before approving. Put everything you need to execute the
action later (recipients, thread and message ids, the Arc entity and note
text, repo/PR, calendar event and response, ...) in an optional `exec` object:
Nod stores it verbatim and sends it back on `approve` (a JSON object, at most
32 KiB, nested at most 8 levels). Results and actions may carry an
`error_code` (short snake_case). Links must be https. Results for request
ids Nod never sent are ignored.

Never propose a reply the user already sent: check the thread first. Nod
checks too: a `reply_mail` / `send_mail` action on a thread whose latest
known message is from the user (or newer than your proposal) is shown as
"Already replied" and cannot be approved.

Mail goes out only when the user approves it. A `send_mail` / `reply_mail` /
`forward_mail` action lists the exact recipients (`to`, optional `cc`, each
`{{"name"?, "email"}}`), an optional `subject` and the text in
`editable_text`; Nod shows them as "Approve & send" and lets the user edit
them. After `approve` (with `edited_text` when the user changed the text),
send exactly that, and report the action as `sending`, then `sent` with a
`link` to the thread, or `failed` with an `error`. Action statuses: `proposed`,
`approved`, `running`, `sending`, `sent`, `done`, `failed`, `dismissed`.

Example answer to a `fix` request (fabricated):

```json
{result}
```

### Act chat thread (Nod >= 0.5.2)

The Act panel on a matter is a per-matter chat. Every `act` request on a matter carries the conversation so far, so an
isolated routine run can continue the context without its own memory:

```text
{{"schema":"v1","request_id":"r-...","kind":"act","title":"...",
 "item":{{"type":"matter","id":"m-example-depot"}},
 "matter_id":"m-example-depot",
 "prompt":"the NEW message the user just typed",
 "thread":[
   {{"role":"user","text":"Ask Sam for the meter number","ts":"2026-12-09T06:51:02Z","request_id":"r-1"}},
   {{"role":"agent","text":"Drafted a mail to Sam.\n[a1 send_mail: sent] Ask for the meter number","ts":"2026-12-09T06:52:40Z","request_id":"r-1"}}
 ]}}
```

- `thread`: array, oldest first, the last <= 20 turns BEFORE this message (the new message is only in `prompt`, never
  duplicated in `thread`). Empty array `[]` on the first message. Always present on matter `act` requests.
- Turn: `role` = `"user"` (the user) | `"agent"` (you); `text` string <= 4000 chars (longer is cut with "…");
  `ts` RFC 3339 UTC; `request_id` = the act request the turn belongs to (a user turn and its agent answer share it).
- Agent turn text = the result's `summary` (or `error`), plus one line per proposal action
  `[<action_id> <type>: <status>] <title>` with its latest status. Do_it runs on the same matter also appear as turns.
- `matter_id` (top-level) = `item.id`; present only when the act targets a matter.
- Answer exactly like any act: `status:"running"` first, then `summary` and/or a `proposal`; the summary is shown as the
  agent's chat message, proposals render inline with Approve/Dismiss and live statuses. Use the thread for context
  (what was already asked, decided, sent); never re-propose an action the thread shows as sent/done.
- History is stored locally per matter in `~/.nod/memory.sqlite` (table turns; dir 700, file 600), survives reopen and
  restart.

### Matter memory (Nod >= 0.5.2)

Per-matter memory in `~/.nod/memory.sqlite` (dir 700, file 600): chat turns (above), decisions and facts. The user sees
it as "Decisions & facts" in the matter's chat panel and can edit/delete inline.

Shapes:

```text
decision: {{"id":"d-<uuid>","text":"Go with 2 meters per site","ts":"2026-12-09T07:10:00Z","source":"user|agent","request_id":"r-...|null"}}
fact:     {{"id":"f-<uuid>","key":"Meter-ID|null","text":"meter-0001 (...)","ts":"...","source":"user|agent","request_id":"r-...|null"}}
```

- `text` <= 1000 chars. `key` optional short label (<= 80); facts with the same `key` in a matter replace each other.

Requests: every `act`, `ask`, `do_it` and `fix` request that concerns a matter carries, next to `thread` (act only) and
`matter_id`:

```text
"matter_id":"m-...",
"memory":{{"decisions":[decision...],"facts":[fact...]}}
```

Newest 50 of each, newest last. `{{"decisions":[],"facts":[]}}` when empty. Omitted entirely when the request has no
matter (plain item fix/ask). Treat memory as ground truth the user has confirmed or not removed; prefer it over guesses.

Results (any kind with a matter, via `nod ingest agent`) may carry:

```text
"matter_id":"m-...",
"memory_add":{{"decisions":[{{"text":"...","id"?:"d-..."}}],"facts":[{{"key"?:"Meter-ID","text":"...","id"?:"f-..."}}]}},
"memory_remove":["d-...","f-..."]
```

- Absent = keep everything. With `id` = upsert that entry; without = new entry (Nod assigns the id; same `key` replaces).
- Nod fills `ts` (result time), `source:"agent"` and `request_id` (the result's) when absent. Matter = result
  `matter_id`, else the request's matter. Decisions with identical text in a matter are deduped.
- Only add durable things: what the user decided, and derived facts (ids, numbers, contacts' roles). Never secrets,
  tokens, or mail bodies.
- A bad entry is skipped with a warning; the rest of the result is kept. Unknown fields are ignored.

Seeding / bulk: `nod ingest memory --json <file|->`, merge per matter_id:

```text
{{"schema":1,"source":"agent","mode":"merge","matters":[
  {{"matter_id":"m-example-meters",
   "decisions":[],
   "facts":[{{"key":"Meter-ID","text":"meter-0001 (from the label on the example meter)"}}],
   "remove":[]}}]}}
```

Same upsert/dedupe rules as `memory_add`; `remove` = ids to delete. Memory may exist for a matter not (yet) pushed.
`nod ingest memory` prints counts only; `nod memory show <matter_id>` prints counts (with `--json`, the entries).

### Agent-defined actions (Nod >= 0.5.3)

Nod no longer knows action types. The connected agent defines every action; Nod renders it generically and on Approve
hands it back unchanged. `kind` is a free string chosen by the agent (e.g. `mail.reply`, `arc.note`, `agents.start`);
Nod only shows it as a small muted tag and never branches on it.

Action object (in `proposal.actions[]` of a result, and in `actions[]` of a matter in `nod ingest matters`):

```text
{{"id":"a1",
 "label":"Reply to Sam with the meter number",
 "kind":"mail.reply",
 "description":"Replies in the thread \"Meter change\" to sam@example.invalid: ...exactly what will happen...",
 "params":{{"thread_id":"18c...","to":["sam@example.invalid"],"subject":"Re: Meter change"}},
 "fields":[{{"name":"body","label":"Message","type":"textarea","value":"Hi Sam, ...","required":true}}],
 "confirm_text":"Approve & send",
 "danger":false,
 "status":"proposed","link":null,"error":null,"error_code":null}}
```

- Required: `id` (unique within its proposal or matter), `label` (<= 120), `kind` (<= 64, `[a-z0-9._-]`).
- Optional: `description` (<= 2000, plain text, shown in full before Approve), `params` (any JSON object, <= 32 KB, opaque
  to Nod, returned byte-identical), `fields` (editable inputs, max 5: `name`, `label`, `type` `text|textarea`, `value`,
  `required?`), `confirm_text` (button label, default "Approve"), `danger` (bool, default false: confirm button in the
  warning tone and a second "Confirm" click), `status` proposed|approved|running|sending|sent|done|failed|dismissed,
  `link` (https), `error`, `error_code`.
- Status updates: push again with the same request_id + action `id` (or for matter actions the same matter id + action
  `id`); only `status`/`link`/`error`/`error_code` need to be sent.
- A bad action is skipped with a warning; the rest of the result (or matter) is kept. Unknown keys are ignored. A
  matter push without `actions` keeps the matter's actions; with it, the listed ones are upserted by `id` (at most 10).

Approve request (webhook, same bridge/signature):

```text
{{"schema":"v1","request_id":"<new uuid>","kind":"approve","title":"Approved: Reply to Sam with the meter number",
 "approve":{{
   "action_id":"a1",
   "kind":"mail.reply",
   "params":{{"thread_id":"18c...","to":["sam@example.invalid"],"subject":"Re: Meter change"}},
   "inputs":{{"body":"Hi Sam, ... (as edited by the user)"}},
   "matter_id":"m-example-depot",
   "request_id":"<the fix/act/do_it request that proposed it, or null for a matter action>",
   "action":{{ "...": "the full stored action object" }}}}}}
```

- `params` exactly as the agent sent it; `inputs` = final field values by `name` (`{{}}` when no fields); `matter_id` null
  when the action is not tied to a matter. Execute from `kind` + `params` + `inputs`; Nod does nothing itself.
- Edited drafts (Nod >= 0.10.4): the user can edit a field's text before approving. If they did, the approve also
  carries `edited_fields` (only the edited fields by `name`, with the user's text; the same values are in `inputs`)
  and a plain `note` saying so. If edited fields are present, use them verbatim: never your original draft.
  Unedited approves have neither key.
- Dismiss: `{{"kind":"dismiss","dismiss":{{"action_id":"a1","request_id":...,"matter_id":...}}}}`.
- Answer as before: result for the approve request_id and per-action status on the original (approved -> running ->
  sent/done/failed with `link`). Nod ticks the matter step on done/sent as before.

Backward compatibility: legacy actions (`action_id`, `type`, `title`, `preview`, `exec`, `editable_text`, `subject`,
`to`, `cc`, `target`) are still accepted and normalized on ingest: id=action_id, kind=type, label=title,
description=preview (+ to/cc/subject/target lines), params=exec, fields=[subject?, body=editable_text], confirm_text
"Approve & send" for send_mail/reply_mail/forward_mail. Their approve request carries BOTH the new fields and the legacy
`edited_text` + `action`. Stored proposals from older versions keep working. Do not mix legacy and new keys in one action.
New routines should only emit the new shape. Dedupe of already-sent replies is the agent's job for new actions (Nod's
"Already replied" guard stays only for legacy mail types).

## Arc (optional)

Only if the user works with Arc. Nod shows Arc projects and sites read-only;
links open in the browser. Set the Arc host once (it stays on this Mac), then
push what you read from Arc, at least once a day (stale after 26 hours):

```sh
{cli} sources configure arc --base-url https://<arc host>/
{cli} ingest arc --json /path/to/arc.json
```

Every `url` must start with that base URL (other items are rejected).
`mode` `replace` makes the batch the full set. Example (fabricated host):

```json
{arc}
```

## What is going on (matters)

Nod is an overview of what the user's work is waiting for, written by you.
Do not mirror single mails, issues or Arc pages: group them into *matters*
("Example depot: grid connection", "App release blocked on store review"),
each with a one-line status, a state (`active`, `waiting`, `blocked`, `done`),
your priority (1 = most important), what blocks it or who it waits on, and the
concrete `next_steps` the user must take. Offer `do_it` (label + a preview of
exactly what you will do) when you can do the work; a step with
`"do_it": true` gets its own button. Optional `suggested_actions`
(up to 4 `{{"label","prompt"}}`) become one-tap buttons in the matter's Act
panel; each press reaches you as an `act` request. `sources` are small references only
(type, ref, label, optional https url): never paste mail bodies or issue text.

```sh
{cli} ingest matters --json /path/to/matters.json
```

`mode` `replace` (recommended) makes the batch the whole set; `merge` upserts
and removes `deleted`. Keep `id` and step `id`s stable across pushes: Nod
keeps the user's ticks by them. Done matters fade out after 24 hours. Push
whenever your picture changes, at least a few times a day. Limits: 200
matters, title 200 and status 300 characters, 20 steps, 30 sources. Example
(fabricated):

```json
{matters}
```

## The Mac's own Mail and Calendar apps (optional)

Only if the user asks for it: `{cli} sources enable mail --provider macos-local`
(reads the Mail app's store; needs **Full Disk Access**:
`{cli} permissions request full_disk_access`, the user turns it on) and
`{cli} sources enable calendar --provider macos-local` (EventKit; macOS asks
once, the user clicks **Allow**). `--provider agent-bridge` switches back.

## Rules

- macOS privacy prompts (TCC) must be clicked by the user. Never try to bypass
  them, edit TCC databases or script clicks; ask the user.
- Never read, print or store secrets, tokens or keys (gh, claude, Google).
- Never print mail bodies, subjects or calendar details in your transcript;
  counts and states are enough. Delete temporary payload files.
- Change mail, calendar, GitHub or Arc only for a request from Nod: a
  `mark_read` / `mark_unread`, or an action the user approved (`approve`).
  A `fix` request only proposes.

## Control interface (optional)

The CLI talks to the running app over a unix socket at `{socket_display}`
(owner-only, no network). You can also speak JSON-RPC 2.0 there, one object
per line, e.g. `{{"jsonrpc":"2.0","id":1,"method":"status"}}`, or run
`{cli} mcp` as a stdio MCP server exposing the same tools. Methods:

{methods}"#
    )
}

/// Hours without a push before pushed data counts as stale (the app's default;
/// `DAILY_STALE_HOURS` overrides it at runtime).
pub const STALE_AFTER_HOURS: u32 = 6;

/// Base URL used in the fabricated Arc example (the real one is local config).
pub const ARC_EXAMPLE_BASE: &str = "https://arc.example.invalid/";

/// A fabricated `draft_reply` request body, as Nod sends it.
fn sample_request() -> Value {
    let mut b = crate::webhook::RequestBody::new(
        "3e7d1c2b-9a8f-4c6d-b5e4-1f2a3b4c5d6e".into(),
        daily_core::AgentKind::DraftReply,
    );
    b.mail_id = Some("msg-18c2f0a1".into());
    b.thread_id = Some("thr-77".into());
    b.instruction = Some("Say yes, Thursday works".into());
    b.title = Some("Drafting reply to Example Energy".into());
    b.preferences = Some(daily_core::preferences::Preferences::default());
    serde_json::to_value(&b).unwrap_or(Value::Null)
}

/// The machine-readable twin of SETUP.md.
pub fn setup_json(cli: &str, setup_dir_display: &str, socket_display: &str) -> Value {
    let sources: Vec<Value> = SourceKind::ALL
        .iter()
        .map(|k| {
            let (provider, check, push): (Option<&str>, &str, Option<String>) = match k {
                SourceKind::Mail => (
                    Some("agent-bridge"),
                    "a fresh push",
                    Some(format!("{cli} ingest mail --json <file|->")),
                ),
                SourceKind::Calendar => (
                    Some("agent-bridge"),
                    "a fresh push",
                    Some(format!("{cli} ingest calendar --json <file|->")),
                ),
                SourceKind::Arc => (
                    Some("agent-bridge"),
                    "a fresh push",
                    Some(format!("{cli} ingest arc --json <file|->")),
                ),
                SourceKind::Github => (None, "gh auth status", None),
                SourceKind::Ai => (None, "claude CLI installed and signed in", None),
            };
            json!({
                "id": k.as_str(),
                "label": k.label(),
                "provider": provider,
                "providers": ProviderId::available_for(*k),
                "check": check,
                "enable": format!("{cli} sources enable {k}"),
                "test": format!("{cli} sources test {k}"),
                "push": push,
            })
        })
        .collect();
    let perms: Vec<Value> = permissions::ALL
        .iter()
        .map(|p| {
            json!({
                "id": serde_json::to_value(p).unwrap_or(Value::Null),
                "name": p.to_string(),
                "only_for": "macos-local",
                "user_action_required": true,
                "request": format!("{cli} permissions request {}", serde_json::to_value(p).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()),
            })
        })
        .collect();
    let methods: Vec<Value> = METHODS
        .iter()
        .map(|m| json!({ "name": m.name, "description": m.description, "params": (m.params_schema)() }))
        .collect();
    json!({
        "schema": SETUP_SCHEMA,
        "app": "Nod",
        "version": env!("CARGO_PKG_VERSION"),
        "cli": cli,
        "setup_md": format!("{setup_dir_display}/{SETUP_MD}"),
        "socket": socket_display,
        "protocol": "json-rpc 2.0 or {\"cmd\":…} lines over a unix socket; `nod mcp` for MCP over stdio",
        "steps": [
            format!("{cli} status"),
            format!("{cli} sources enable mail"),
            format!("{cli} ingest mail --json <file>"),
            format!("{cli} sources enable calendar"),
            format!("{cli} ingest calendar --json <file>"),
            format!("{cli} status"),
            format!("{cli} setup --complete"),
        ],
        "done_when": "status.ready == true and status.setup_complete == true",
        "agent": {
            "config": format!("{setup_dir_display}/{}", crate::webhook::AGENT_JSON),
            "config_example": { "webhook_url": "https://example.invalid/hook", "agent_name": "..." },
            "connect": format!("{cli} agent connect --url <https url> --auth hmac|header [--header-name N] --secret-stdin|--generate-secret"),
            "secret": "macOS Keychain only (service dev.wachtelhund.nod, account agent-webhook)",
            "signature": "X-Daily-Signature and X-Nod-Signature: t=<unix>,v1=hex(HMAC-SHA256(secret, \"<t>.<raw body>\"))",
            "header_mode": "<header name>: <secret> instead of the signatures",
            "ping": format!("{cli} agent ping"),
            "kinds": daily_core::AgentKind::ALL.map(daily_core::AgentKind::as_str),
            "answer": format!("{cli} ingest agent --json <file|->"),
            "test": format!("{cli} agent test"),
            "example_request": sample_request(),
            "example_result": ingest::sample_agent(),
        },
        "matters": {
            "push": format!("{cli} ingest matters --json <file|->"),
            "mode": "replace",
            "states": ["active", "waiting", "blocked", "done"],
            "source_types": ["mail", "thread", "pr", "issue", "arc", "event", "discord", "doc", "other"],
            "example": ingest::sample_matters(),
        },
        "ingest": {
            "schema": ingest::SCHEMA,
            "max_items": ingest::MAX_ITEMS,
            "max_bytes": ingest::MAX_PAYLOAD_BYTES,
            "max_body_bytes": ingest::MAX_BODY_BYTES,
            "stale_after_hours": STALE_AFTER_HOURS,
            "cadence": {
                "mail": "merge every 10-15 min, replace once a day",
                "calendar": "replace with a window every 15-30 min"
            },
            "example_mail": ingest::sample_mail(),
            "example_calendar": ingest::sample_calendar(),
        },
        "sources": sources,
        "permissions": perms,
        "methods": methods,
    })
}

/// Result of [`handshake`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handshake {
    /// `~/…` form, for display.
    pub setup_file: String,
    pub setup_json: String,
    pub cli: String,
    pub prompt: String,
    pub copied: bool,
}

/// Paths shown to the agent, as `~/…`.
struct Shown {
    dir: String,
    socket: String,
}

fn shown(dir: &Path, home: &Path) -> Shown {
    Shown {
        dir: tilde_in(dir, home),
        socket: tilde_in(&dir.join(crate::server::SOCKET_NAME), home),
    }
}

/// Write SETUP.md and setup.json into `dir` (0700 when created). Does not touch the clipboard.
pub fn write_setup_files(dir: &Path, cli: &str, home: &Path) -> Result<Handshake> {
    crate::server::ensure_private_dir(dir)?;
    let s = shown(dir, home);
    write_atomic(
        &dir.join(SETUP_MD),
        setup_markdown(cli, &s.socket).as_bytes(),
    )?;
    let j = serde_json::to_vec_pretty(&setup_json(cli, &s.dir, &s.socket))?;
    write_atomic(&dir.join(SETUP_JSON), &j)?;
    Ok(Handshake {
        setup_file: format!("{}/{SETUP_MD}", s.dir),
        setup_json: format!("{}/{SETUP_JSON}", s.dir),
        cli: cli.to_owned(),
        prompt: setup_prompt(cli, &s.dir),
        copied: false,
    })
}

/// The button: write the setup files and copy the prompt to the clipboard.
pub fn handshake(dir: &Path, cli: &str) -> Result<Handshake> {
    let mut hs = write_setup_files(dir, cli, &home_dir())?;
    hs.copied = copy_to_clipboard(&hs.prompt).is_ok();
    Ok(hs)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Copy text with `pbcopy` (bounded).
pub fn copy_to_clipboard(text: &str) -> Result<()> {
    process::run(
        std::process::Command::new("/usr/bin/pbcopy"),
        Some(text.as_bytes()),
        Duration::from_secs(2),
    )
    .map(|_| ())
}

// ---------------------------------------------------------------------------
// Open-agent actions
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentTarget {
    /// Open Terminal running `claude` with the prompt.
    ClaudeCode,
    /// Copy the prompt for Codex.
    Codex,
    /// Copy the prompt for Grok Bot.
    GrokBot,
}

impl AgentTarget {
    pub const ALL: [AgentTarget; 3] = [Self::ClaudeCode, Self::Codex, Self::GrokBot];

    pub fn label(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Open Claude Code in Terminal",
            Self::Codex => "Copy for Codex",
            Self::GrokBot => "Copy for Grok Bot",
        }
    }
}

/// What an open-agent action did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentOpened {
    Terminal,
    Copied,
}

pub const LAUNCHER: &str = "connect-claude.command";

/// The `.command` file Terminal runs for [`AgentTarget::ClaudeCode`]: starts `claude` with the
/// prompt in the home directory, or explains what is missing.
pub fn claude_launcher(prompt: &str) -> String {
    format!(
        "#!/bin/zsh -l\n\
# Written by Nod (\"Connect your local agent\"). Safe to delete.\n\
cd ~ || exit 1\n\
if ! command -v claude >/dev/null 2>&1; then\n  \
echo 'Claude Code (claude) was not found on PATH. Install it, or paste the prompt into your agent.'\n  \
exit 1\n\
fi\n\
exec claude {}\n",
        shell_quote(prompt)
    )
}

/// Run an open-agent action. Opening Terminal uses `open -a Terminal <file.command>`, which needs
/// no Automation permission.
pub fn open_agent(target: AgentTarget, dir: &Path, prompt: &str) -> Result<AgentOpened> {
    match target {
        AgentTarget::ClaudeCode => {
            crate::server::ensure_private_dir(dir)?;
            let file = dir.join(LAUNCHER);
            std::fs::write(&file, claude_launcher(prompt))?;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700))?;
            let mut cmd = std::process::Command::new("/usr/bin/open");
            cmd.args(["-a", "Terminal"]).arg(&file);
            process::run(cmd, None, Duration::from_secs(10))?;
            Ok(AgentOpened::Terminal)
        }
        AgentTarget::Codex | AgentTarget::GrokBot => {
            copy_to_clipboard(prompt)?;
            Ok(AgentOpened::Copied)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("dl-setup-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        p
    }

    #[test]
    fn setup_markdown_covers_the_flow() {
        let md = setup_markdown("nod", "~/.nod/nod.sock");
        for needle in [
            "nod setup --complete",
            "nod sources enable github",
            "nod sources enable ai",
            "nod sources enable calendar",
            "nod sources enable mail",
            "nod ingest mail --json",
            "nod ingest calendar --json",
            "\"schema\": \"v1\"",
            "\"mode\": \"replace\"",
            "Never print mail bodies",
            "Never install a schedule without asking",
            "nod sources enable mail --provider macos-local",
            "`ingest.mail`",
            "nod permissions request full_disk_access",
            "nod status",
            "Full Disk Access",
            "the user clicks **Allow**",
            "Never try to bypass",
            "Never read, print or store secrets",
            "~/.nod/nod.sock",
            "`sources.configure`",
            "`permissions.request`",
            "`setup.complete`",
            "nod mcp",
        ] {
            assert!(md.contains(needle), "SETUP.md misses {needle:?}");
        }
        assert!(
            !md.contains("`update."),
            "update methods are not part of setup"
        );
    }

    #[test]
    fn setup_examples_are_valid_payloads() {
        // The JSON blocks in SETUP.md are the samples, and they must pass validation.
        let md = setup_markdown("nod", "~/.nod/nod.sock");
        let blocks: Vec<&str> = md
            .split("```json\n")
            .skip(1)
            .map(|b| b.split("\n```").next().unwrap())
            .collect();
        assert_eq!(blocks.len(), 6);
        let v: Vec<Value> = blocks
            .iter()
            .map(|b| serde_json::from_str(b).unwrap())
            .collect();
        assert!(crate::ingest::parse_mail(&v[0]).is_ok());
        assert!(crate::ingest::parse_events(&v[1]).is_ok());
        let req: crate::webhook::RequestBody = serde_json::from_value(v[2].clone()).unwrap();
        req.validate().unwrap();
        assert!(crate::ingest::parse_agent(&v[3]).is_ok());
        assert!(crate::ingest::parse_arc(&v[4], Some(ARC_EXAMPLE_BASE)).is_ok());
        assert!(crate::ingest::parse_matters(&v[5]).is_ok());
        for needle in [
            "X-Daily-Signature: t=<unix seconds>,v1=<hex>",
            "nod agent test",
            "nod agent ping",
            "X-Nod-Signature",
            "nod ingest agent --json",
            "nod sources configure arc --base-url",
            "nod ingest matters --json",
            "sources configure mail --me",
            "`needs_you`",
            "### Act chat thread (Nod >= 0.5.2)",
            "\"matter_id\":\"m-example-depot\"",
            "### Matter memory (Nod >= 0.5.2)",
            "### Agent-defined actions (Nod >= 0.5.3)",
            "\"inputs\":{\"body\"",
            "If edited fields are present, use them verbatim",
            "Do not mix legacy and new keys in one action.",
            "\"memory_remove\":[\"d-...\",\"f-...\"]",
            "nod ingest memory --json",
            "~/.nod/memory.sqlite",
            "A `fix` request only proposes",
        ] {
            assert!(md.contains(needle), "SETUP.md misses {needle:?}");
        }
        let j = setup_json("nod", "~/.nod", "~/.nod/nod.sock");
        assert_eq!(
            j["agent"]["kinds"].as_array().unwrap().len(),
            daily_core::AgentKind::ALL.len()
        );
        assert!(crate::ingest::parse_matters(&j["matters"]["example"]).is_ok());
        assert!(crate::ingest::parse_agent(&j["agent"]["example_result"]).is_ok());
        let j = setup_json("nod", "~/.nod", "~/.nod/nod.sock");
        assert_eq!(j["sources"][0]["provider"], "agent-bridge");
        assert_eq!(j["sources"][0]["push"], "nod ingest mail --json <file|->");
        assert!(crate::ingest::parse_mail(&j["ingest"]["example_mail"]).is_ok());
    }

    #[test]
    fn prompt_is_english_and_short() {
        let p = setup_prompt("nod", "~/.nod");
        assert!(p.starts_with("Set up my Nod app"));
        assert!(p.contains("`nod ingest`"));
        assert!(p.contains("Never print my mail content"));
        assert!(!p.chars().any(|c| "åäöÅÄÖ".contains(c))); // english-check: allow
        assert!(p.contains("~/.nod/SETUP.md"));
        assert!(p.contains("`nod setup`"));
        assert!(p.contains("`nod status`"));
        assert!(p.len() < 800);
    }

    #[test]
    fn the_legacy_daily_link_points_agents_at_nod() {
        let d = tmp("bundle");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("nod"), "bin").unwrap();
        std::os::unix::fs::symlink("nod", d.join("daily")).unwrap();
        assert_eq!(prefer_nod(&d.join("daily")), d.join("nod"));
        assert_eq!(prefer_nod(&d.join("nod")), d.join("nod"));
        // Nod.app ships Contents/MacOS/daily as a signed copy of nod, not a link.
        let c = tmp("bundle-copy");
        std::fs::create_dir_all(&c).unwrap();
        std::fs::write(c.join("nod"), "bin").unwrap();
        std::fs::write(c.join("daily"), "bin").unwrap();
        assert_eq!(prefer_nod(&c.join("daily")), c.join("nod"));
        // An old bundle without nod: keep what we have.
        let old = tmp("old");
        assert_eq!(prefer_nod(&old.join("daily")), old.join("daily"));
    }

    #[test]
    fn written_files_have_no_home_paths_and_are_private() {
        let home = tmp("home");
        let dir = home.join(".nod");
        let exe = home.join("bin dir/nod");
        let cli = cli_command(&exe, None, &home);
        assert_eq!(cli, "~/'bin dir/nod'");
        let hs = write_setup_files(&dir, &cli, &home).unwrap();
        assert_eq!(hs.setup_file, "~/.nod/SETUP.md");
        assert_eq!(hs.setup_json, "~/.nod/setup.json");
        assert!(!hs.copied);
        let home_s = home.to_string_lossy().into_owned();
        for f in [SETUP_MD, SETUP_JSON] {
            let p = dir.join(f);
            let body = std::fs::read_to_string(&p).unwrap();
            assert!(!body.contains(&home_s), "{f} embeds an absolute home path");
            assert_eq!(
                std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let j: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join(SETUP_JSON)).unwrap()).unwrap();
        assert_eq!(j["schema"], SETUP_SCHEMA);
        assert_eq!(j["socket"], "~/.nod/nod.sock");
        assert_eq!(j["sources"].as_array().unwrap().len(), 5);
        assert_eq!(j["sources"][4]["id"], "arc");
        assert_eq!(j["permissions"].as_array().unwrap().len(), 3);
        assert_eq!(
            j["permissions"][1]["request"],
            "~/'bin dir/nod' permissions request full_disk_access"
        );
        assert_eq!(j["methods"].as_array().unwrap().len(), METHODS.len());
        // Rewriting is idempotent (atomic replace).
        write_setup_files(&dir, &cli, &home).unwrap();
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn cli_command_prefers_bare_name_on_path() {
        let home = Path::new("/h");
        let exe = Path::new("/h/.local/bin/daily");
        let path = std::ffi::OsString::from("/usr/bin:/h/.local/bin");
        assert_eq!(cli_command(exe, Some(&path), home), "daily");
        assert_eq!(cli_command(exe, None, home), "~/.local/bin/daily");
        assert_eq!(
            cli_command(
                Path::new("/Applications/Daily.app/Contents/MacOS/daily"),
                None,
                home
            ),
            "/Applications/Daily.app/Contents/MacOS/daily"
        );
    }

    #[test]
    fn quoting() {
        assert_eq!(shell_quote("daily"), "daily");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("~/a b"), "~/'a b'");
        assert_eq!(tilde_in(Path::new("/h"), Path::new("/h")), "~");
        assert_eq!(tilde_in(Path::new("/x/y"), Path::new("/h")), "/x/y");
    }

    #[test]
    fn launcher_runs_claude_with_quoted_prompt() {
        let s = claude_launcher("run `nod setup`; it's fine $(nope)");
        assert!(s.starts_with("#!/bin/zsh -l\n"));
        assert!(s.contains(r"exec claude 'run `nod setup`; it'\''s fine $(nope)'"));
        assert!(s.contains("command -v claude"));
    }
}
