# Nod agent protocol (schema v1)

**About the name:** Quest! was called Nod before 0.9.0. Only the visible name changed. The
`nod` command, `~/.nod`, the `X-Nod-Signature` header, the `nod` MCP server, the Keychain item
and the feeds keep the name `nod`, and notes like "Nod >= 0.7.0" mean that app version.

This document is everything an agent needs to work with Nod. Any agent will do: a hosted
assistant, a local script, Claude, Grok Bot or your own code.

Nod is a calm macOS desktop app. It does not read your mail servers, project tools or chat
itself. Your agent does the research and pushes **abstractions** into Nod: what is going on,
what is blocked, and what the user should do next. When the user wants something done, Nod
sends the agent a **request** over a signed webhook. The agent answers by pushing a
**result**. Nothing that other people can see ever happens without the user's explicit
**Approve**.

Every JSON example below is validated against Nod's real parsers by an automated test
(`crates/agentlink/tests/docs_examples.rs`). If an example and the code disagree, the test fails.

Contents:

1. [Concepts](#1-concepts)
2. [Transport: the webhook](#2-transport-the-webhook)
3. [Pushing data: ingest](#3-pushing-data-ingest)
4. [Requests](#4-requests)
5. [Results](#5-results)
6. [Actions and Approve](#6-actions-and-approve)
7. [Matter memory and the Act thread](#7-matter-memory-and-the-act-thread)
8. [CLI reference](#8-cli-reference)
9. [MCP server and control socket](#9-mcp-server-and-control-socket)
10. [Safety rules](#10-safety-rules)

---

## 1. Concepts

| Concept | What it is | Direction |
|---|---|---|
| **Source** | A place the agent reads (mail, calendar, a ticket system, a chat). The agent **declares** its sources; Nod has no built-in list (Nod >= 0.6.0). | agent → Nod (`nod ingest sources`) |
| **Evidence item** | One thing from a source (a mail, an event, a pull request, a ticket), shown only in Nod's secondary "Sources" views and behind matter chips. | agent → Nod (`nod ingest items`, or `mail\|calendar\|arc`) |
| **Matter** | The agent's abstraction of something ongoing ("Depot grid connection: waiting on the grid operator"), with status, next steps and an optional "Do it for me". Matters are Nod's home screen. | agent → Nod (`nod ingest matters`) |
| **Request** | Something the user asked for in Nod: a draft, a fix, an instruction on a matter, an approval. Every request has a `request_id`, a `kind` and a human `title`. | Nod → agent (signed webhook POST) |
| **Result** | The agent's answer to a request: status, summary, draft, or a proposal with actions. A result can be pushed several times to move its status forward. | agent → Nod (`nod ingest agent`) |
| **Action** | One concrete thing the agent proposes to do ("Reply to the supplier with the meter number"). The agent defines it, Nod shows it, and only Approve triggers it. | inside results and matters |
| **Memory** | Per-matter decisions and facts the user confirmed or did not remove. Nod sends them with every request about a matter. | both ways |
| **Thread** | The Act chat on a matter: earlier turns, sent with each new `act` so a stateless agent run has the context. | Nod → agent |

Nod stores everything locally in `~/.nod/` (directory mode 700, files 600). It never acts on
mail, calendars, repositories or project tools itself. Everything goes through the agent.

Any code host or ticket system (GitHub, Azure DevOps, Jira, ...) is just a declared source
with generic evidence items (section 3.4). Nod can also read GitHub locally with the `gh` CLI:
that is an optional "local source" (id `github`), off by default on new installs. Its pull
requests and issues are referred to as `{"type":"pr","id":"owner/repo#12"}` or
`{"type":"issue","id":"owner/repo#34"}`.

---

## 2. Transport: the webhook

### 2.1 Connection

The user gives Nod a webhook URL. It must be `https://`. Plain `http://` is allowed only to
`localhost`, `127.0.0.1` or `[::1]`, for a local bridge. The user also gives an agent name
("Tell <agent name> what to do…") and an auth mode:

- **`hmac`** (default): a shared secret signs every request (below).
- **`header`** (Nod >= 0.6.0): Nod sends one fixed header, for example
  `Authorization: Bearer <token>`, and no signature. Compare it in constant time on your side.

Nod >= 0.6.0 keeps the secret or header value in the macOS Keychain, never in a plain file.
Older versions keep the URL in `~/.nod/agent.json` and the secret in
`~/.nod/agent-webhook-secret`.

### 2.1.1 Pairing with a connection link (Nod >= 0.7.0)

The easy way: the user presses **Copy connection link** in Nod (onboarding or Settings >
Agent) and pastes the link to their agent. The link points at
[`docs/agent-setup.md`](agent-setup.md), the step-by-step page written for agents, and ends in
`#nod-pair=<CODE>`. `CODE` is `NODP-` plus four groups of four Crockford base32 characters, for
example `NODP-7K2M-Q9XA-4DTH-W6RE`. The link holds no webhook URL, secret, host or user name.

The agent exchanges the code on the user's Mac:

```
nod agent pair --code-stdin --url <webhook url> [--auth hmac|header] [--header-name N] [--name "<agent name>"] [--secret-stdin] [--json]
```

- stdin line 1 is the code (or the whole link). With `--secret-stdin` too, line 2 is the
  secret. Nothing secret is ever in argv. Bad arguments are checked first and cost no try.
- Deprecated (0.7.0): the code as a positional argument. It still works but prints a warning,
  because argv is visible to other processes.
- `hmac` (default): Nod generates the secret, stores it in the Keychain and prints it **once**
  (field `secret`) for the agent to keep in its own secret store. With `--secret-stdin` the
  agent chooses the secret instead (recommended: the endpoint then has it before the ping).
- `header`: the agent gives the header's value on stdin (`--secret-stdin`), never in argv.
- The code is consumed when the connection is saved; then Nod sends one signed `ping` and
  prints `{"paired":true,"agent_name","auth","secret_storage","ping":{"ok","http","latency_ms"},
  "secret"?}`. A failed ping does not undo the pairing: fix the endpoint and run
  `nod agent ping`. A refused code gives `{"paired":false,"error":"…"}`.

Security model:

- The code is a short-lived bearer **pairing** code, not a credential: it cannot sign requests,
  expires after 15 minutes, works once, and dies after 5 wrong tries. One code is active at a
  time; a new link invalidates the old one. Nod stores only a salted SHA-256 hash of it.
- The long-lived HMAC secret is never in the link and never in the repository. Nod creates it
  and shows it once, to the agent, over the local `nod` command.
- Pairing sends nothing over the network except Nod's own `ping` to the URL the agent gave.
- Residual risks: anyone with the code **and** a shell on the Mac within the 15 minutes could
  pair (with a shell they could already run `nod`); chat transcripts keep the link (harmless
  after expiry or use); the agent must keep the secret in a proper secret store. Rotate by
  copying a new link and pairing again.

### 2.2 Request format

Every request is an HTTP `POST` with these headers:

```
Content-Type: application/json
X-Daily-Signature: t=<unix seconds>,v1=<hex HMAC-SHA256(secret, "<t>.<raw body>")>
X-Nod-Signature:   (Nod >= 0.6.0: the same value as X-Daily-Signature)
```

The HMAC key is the secret **exactly as text** (its UTF-8 bytes), not hex-decoded. The signed
message is the decimal timestamp, a dot, then the raw body bytes, exactly as received.

To verify a request:

1. Read the **raw** body bytes. Do not re-serialize the JSON before checking.
2. Parse `t` and `v1` from the header (comma-separated `key=value` pairs; ignore unknown keys).
3. Reject the request if `|now - t| > 300` seconds (replay window).
4. Compute `HMAC-SHA256(secret, "<t>." + raw_body)` as lowercase hex and compare it to `v1`
   in constant time.
5. Dedupe on `request_id` (see 2.4).

Test vector: secret `example-secret-not-real`, `t=1765180800`, body
`{"schema":"v1","request_id":"r-ping-1","kind":"ping","title":"Connection test"}` gives
`v1=44ef336d2a03e5e9f982a4b4378fd5a8abdc3ffe2dd3bc5593026bd596948f20`.

**Python** (standard library):

```python
import hashlib, hmac, time

def verify(secret: str, header: str, raw_body: bytes, tolerance: int = 300) -> bool:
    parts = dict(p.split("=", 1) for p in header.split(",") if "=" in p)
    try:
        t = int(parts["t"])
        sig = parts["v1"]
    except (KeyError, ValueError):
        return False
    if abs(time.time() - t) > tolerance:
        return False
    want = hmac.new(secret.encode(), f"{t}.".encode() + raw_body, hashlib.sha256).hexdigest()
    return hmac.compare_digest(want, sig)
```

**TypeScript** (Node.js):

```ts
import { createHmac, timingSafeEqual } from "node:crypto";

export function verify(secret: string, header: string, rawBody: Buffer, toleranceSec = 300): boolean {
  const parts = new Map(
    header.split(",").map((p) => p.split("=", 2) as [string, string]).filter((kv) => kv.length === 2),
  );
  const t = Number(parts.get("t"));
  const sig = parts.get("v1") ?? "";
  if (!Number.isInteger(t) || Math.abs(Date.now() / 1000 - t) > toleranceSec) return false;
  const want = createHmac("sha256", secret).update(`${t}.`).update(rawBody).digest("hex");
  return want.length === sig.length && timingSafeEqual(Buffer.from(want), Buffer.from(sig));
}
```

### 2.3 Answering

- Answer **2xx quickly** (Nod waits at most 20 s, connect timeout 8 s), then do the work
  asynchronously. The HTTP response body is ignored. The answer to a request is a **result**
  pushed later with `nod ingest agent` (section 5).
- Any non-2xx answer or network error means "not delivered". Nod retries.
- `ping` (Nod >= 0.6.0, sent only when the user clicks "Test connection"): answer 2xx and do
  **nothing else**. No result is needed. From Nod 0.8.0 a ping also carries `preferences`, and
  a result for it is accepted (`kind:"ping"`, `status` `ok` or `done`): it creates no
  Activity row and no notification, and counts as "Last answered" on Nod's connection card.

<!-- check: ping -->
```json
{"schema":"v1","request_id":"r-ping-1","kind":"ping","title":"Connection test"}
```

An optional ping result (Nod >= 0.8.0):

<!-- check: agent -->
```json
{"schema":"v1","source":"agent","items":[{"request_id":"r-ping-1","kind":"ping","status":"ok"}]}
```

### 2.4 Outbox, retries, idempotency

Nod puts every request into a persistent outbox before sending. It survives app restarts, and
the user closing a dialog never cancels a request.

- Undelivered requests are retried with exponential backoff: 5 s, then doubling, capped at
  5 minutes. While no agent is connected, requests wait and are sent once one is.
- A retry carries the **same `request_id`** and a fresh `t`. The agent may therefore receive
  a request more than once: **dedupe on `request_id`**. Never send a mail twice because a
  request arrived twice.
- The user can "Run again" a request. That creates a **new** `request_id`.
- `mark_read`, `mark_unread`, `step_done` and `step_undone` are batched, at most one request
  every 5 s per kind.

---

## 3. Pushing data: ingest

All feeds share these rules:

- **Strict:** unknown fields are rejected, so typos surface at once. A batch with any error
  writes **nothing** and the error names the field (`items[3].date: …`).
- `schema` is required: `"v1"`. `source` is a short lowercase name (`[a-z0-9._-]{1,32}`, for
  example `gmail`, `gcal` or `agent`).
- `mode`: `"merge"` (default) upserts by `id` and is idempotent. `"replace"` makes the batch
  the complete set. `deleted: [id…]` removes ids (an id may not be in both `items` and
  `deleted`).
- Limits per batch: 16 MiB payload, 5000 items, 20000 deleted ids. Ids are non-empty,
  at most 512 bytes, without control characters, and unique within a batch.
- Times are RFC 3339 (`2026-12-08T09:30:00Z`). Where noted, a bare `YYYY-MM-DD` means local
  midnight (all-day).
- URLs must be `https://`.
- HTML entities (`&amp;`) are decoded defensively, but send plain text.
- The open app shows new data within about a second. `nod ingest` prints a JSON receipt
  (`received`, `new`, `updated`, `deleted`, `total`, `warnings`).
- Nod marks a source stale after 6 hours without a push, so push at least every 1 to 2 hours
  (mail ideally every 10 to 15 minutes).

### 3.0 Declare sources: `nod ingest sources` (Nod >= 0.6.0)

Nod shows only the sources the agent declares: in Settings > Sources, and as matter chips.
Declare every source you deliver, including mail and calendar, so the status and counts in Nod
are yours.

| Field | Type | Notes |
|---|---|---|
| `id` | string | Required, stable, `[a-z0-9._-]{1,40}`. Items and matter refs use it. |
| `label` | string | Required, up to 40 chars ("Azure DevOps"). |
| `kind` | string | Free text up to 40 chars. Nod special-cases only `mail` and `calendar` (their richer views); everything else gets the generic evidence view. |
| `icon` | string? | One of `mail`, `calendar`, `code`, `ticket`, `folder`, `doc`, `chat`, `people`, `bolt`, `dot` (unknown shows `dot`). |
| `status` | string | `ok`, `error` or `stale`. |
| `item_count` | int | |
| `synced_at` | RFC 3339 | When you last read the source. |
| `error` | string? | Up to 300 chars, with `status:"error"`. Never put tokens or URLs with credentials here. |
| `url` | string? | `https://` link to the source itself. |

`mode:"replace"` sends the full list: sources not listed disappear from Settings. `mode:"merge"`
upserts by `id`, with `deleted:[ids]`. Pushing items (3.4) also updates the source's
`item_count` and `synced_at`; you can still push a status yourself (for example an error).

<!-- check: sources -->
```json
{"schema":"v1","source":"agent","mode":"replace","sources":[
  {"id":"mail","label":"Mail","kind":"mail","icon":"mail","status":"ok","item_count":72,
   "synced_at":"2026-12-09T08:00:00Z"},
  {"id":"calendar","label":"Calendar","kind":"calendar","icon":"calendar","status":"ok","item_count":37,
   "synced_at":"2026-12-09T08:00:00Z"},
  {"id":"tickets","label":"Example Tracker","kind":"tickets","icon":"ticket","status":"error",
   "item_count":0,"synced_at":"2026-12-09T07:00:00Z","error":"Access token expired",
   "url":"https://tracker.example.invalid/org"}],
 "deleted":[]}
```

The older feeds keep working as adapters: `nod ingest mail`, `calendar` and `arc` write into
sources `mail`, `calendar` and `arc` (kinds `mail`, `calendar`, `projects`) and declare that
source if it is not declared yet. An existing install keeps showing its current sources until
the agent declares its own list; from then on the agent's declaration wins.

### 3.1 Mail: `nod ingest mail`

| Field | Type | Notes |
|---|---|---|
| `id` | string | Required. Stable message id from the provider. |
| `thread_id` | string? | Groups messages into threads. |
| `from` | person | Required. `{"name"?, "email"}` or a bare email string. |
| `to` | person[] | Optional. |
| `subject` | string | Up to 1000 chars (longer is cut). |
| `snippet` | string? | Up to 300 chars (longer is cut). |
| `body_text` | string? | Plain text, up to 256 KiB. Absent on `merge` keeps the stored body. |
| `date` | time | Required. |
| `unread`, `starred` | bool | Default `false`. |
| `labels` | string[] | Up to 50. |
| `needs_reply` | bool? | Absent on `merge` keeps the stored value. A new item defaults to a heuristic. |

<!-- check: mail -->
```json
{"schema":"v1","source":"gmail","mode":"merge",
 "items":[{"id":"msg-1001","thread_id":"thr-77",
   "from":{"name":"Robin Example","email":"robin@example.invalid"},
   "to":["me@example.invalid"],
   "subject":"Meter number for the depot",
   "snippet":"Could you send the meter number before Friday?",
   "body_text":"Hi,\nCould you send the meter number before Friday?\nThanks, Robin",
   "date":"2026-12-08T09:30:00Z","unread":true,"starred":false,
   "labels":["INBOX"],"needs_reply":true}],
 "deleted":["msg-0999"]}
```

Tips: send `body_text` and `needs_reply` together for new messages only. Known messages can be
pushed with flags only (`unread`, `starred`, `labels`), because absent fields are kept.

### 3.2 Calendar: `nod ingest calendar`

| Field | Type | Notes |
|---|---|---|
| `id` | string | Required. Make it unique across calendars, e.g. `<calendar>:<event id>`. |
| `calendar` | string | Calendar name. |
| `title` | string | Up to 1000 chars. |
| `start`, `end` | time | Required. All-day: `YYYY-MM-DD`, `end` exclusive, `all_day: true`. |
| `all_day` | bool | |
| `location` | string? | |
| `attendees_count` | int? | 0 means no guests. |
| `meeting_url` | string? | `https://` only. |
| `color` | string? | `#rrggbb`. |
| `response` | string? | `accepted` (default), `tentative`, `declined`, `needs_action`, `organizer`. |

Calendar is the only feed that takes a `window` (with `mode:"replace"`): the batch replaces only
the events inside `[from, to)`, which also handles deletions in that range.

<!-- check: calendar -->
```json
{"schema":"v1","source":"gcal","mode":"replace",
 "window":{"from":"2026-12-07T00:00:00Z","to":"2026-12-22T00:00:00Z"},
 "items":[
  {"id":"work:evt-1","calendar":"Work","title":"Site walk-through",
   "start":"2026-12-09T13:00:00Z","end":"2026-12-09T14:00:00Z","all_day":false,
   "location":"Example depot","attendees_count":3,
   "meeting_url":"https://meet.example.invalid/abc-defg","color":"#00f0ff","response":"accepted"},
  {"id":"work:evt-2","calendar":"Work","title":"Planning day",
   "start":"2026-12-11","end":"2026-12-12","all_day":true}]}
```

### 3.3 Projects: `nod ingest arc`

A generic feed for a project tool: **projects** and **sites** with a phase and the next step.
The feed is called `arc` after the first tool it was built for, but any project tool fits.
Every `url` must start with the base URL the user configured once on their Mac
(`nod sources configure arc --base-url https://projects.example.invalid/`). Items with other
URLs are dropped with a warning.

| Field | Type | Notes |
|---|---|---|
| `id` | string | Required, e.g. `project:<id>` / `site:<id>`. |
| `kind` | string | `project` or `site`. |
| `name` | string | Required, up to 1000 chars. |
| `status`, `phase` | string? | Up to 200 chars. |
| `next_step` | string? | Up to 1000 chars. |
| `due` | time? | RFC 3339 or `YYYY-MM-DD`. |
| `owner`, `site` | string? | |
| `updated_at` | RFC 3339? | |
| `url` | string | Required, under the configured base URL. |

<!-- check: projects -->
```json
{"schema":"v1","source":"projects","mode":"replace",
 "items":[
  {"id":"project:p-12","kind":"project","name":"Example depot battery",
   "status":"active","phase":"Projecting","next_step":"Order the transformer",
   "due":"2026-12-20","owner":"Alex Example","updated_at":"2026-12-08T10:00:00Z",
   "url":"https://projects.example.invalid/projects/p-12"},
  {"id":"site:s-7","kind":"site","name":"Example depot","site":"Example depot",
   "url":"https://projects.example.invalid/sites/s-7"}]}
```

### 3.4 Evidence items: `nod ingest items` (Nod >= 0.6.0)

Generic evidence for any declared source: tickets, pull requests, documents, chat threads.
Nod shows the title, subtitle, a fields table, the optional body and an "Open" link.

| Field | Type | Notes |
|---|---|---|
| `source_id` | string | Top level. Required, a declared source id. |
| `id` | string | Required, up to 200 chars, unique within the source. |
| `title` | string | Required, up to 300 chars. |
| `subtitle` | string? | Up to 300 chars. |
| `url` | string? | `https://` only. |
| `timestamp` | RFC 3339? | When the item last changed. |
| `fields` | object? | Flat string-to-string map: up to 20 entries, values up to 500 chars. |
| `body` | string? | Plain text, up to 20000 chars. Keep it short; never secrets. |

`mode:"merge"` upserts by `id`, with `deleted:[ids]`. `mode:"replace"` replaces all items of
that source.

<!-- check: items -->
```json
{"schema":"v1","source_id":"tickets","mode":"merge","items":[
  {"id":"PR-123","title":"Fix meter rounding","subtitle":"repo example-app · Active",
   "url":"https://tracker.example.invalid/pr/123","timestamp":"2026-12-09T07:40:00Z",
   "fields":{"State":"Active","Author":"Example Person"},
   "body":"Rounds meter readings to whole kWh before export."}],
 "deleted":[]}
```

### 3.5 Matters: `nod ingest matters`

Matters are Nod's home ("Ongoing"), and every one of them comes from you: the user cannot
create, edit or delete matters in Nod. Include only things where the user has something to decide
or do, or where the agent offers "Do it for me". Put pure FYI nowhere. **Summarize: never copy
mail bodies or issue text into a matter.** While matters exist, Nod's own local AI makes no
home brief or matter-level priorities.

| Field | Type | Notes |
|---|---|---|
| `id` | string | Required. Stable across pushes (`m-<slug>`). Ids starting with `user-` are reserved: such items are ignored with a warning in the receipt. |
| `title` | string | Required, one line, up to 200 chars (longer is an error, not cut). |
| `status` | string | Required, one line, up to 300 chars. |
| `state` | string | `active`, `waiting`, `blocked` or `done` (done fades after 24 h). |
| `priority` | int | 1 = most important. The agent's order is the home order; ties go to the newest `updated_at`. |
| `phase` | string? | Up to 80 chars. |
| `progress` | number? | 0.0 to 1.0. |
| `blocking` | string? | Up to 300 chars. |
| `waiting_on` | string? | Up to 200 chars. |
| `waiting_since` | RFC 3339? | Optional (Nod >= 0.10.10): since when the matter waits on `waiting_on`. When absent, Nod keeps its own clock: it starts when `waiting_on` is first set or names a different party (case and spacing ignored, so rewording the same party keeps it), and clears when `waiting_on` is cleared or the matter is done. A value you send wins. Nod shows the age ("Waiting on X · 3d") and, past the user's threshold (default 3 days), offers a Nudge: an ordinary `act` request on the matter whose prompt starts with `Nudge:` and asks you to draft a follow-up and propose it for approval. A value that is not RFC 3339 is ignored with a warning. |
| `next_steps` | step[] | Up to 20: `{"id","text","done"?,"do_it"?}`. `do_it: true` gives the step its own "Do it" button. The user's ticks are local and survive pushes. |
| `do_it` | object? | `{"label" (up to 60), "preview" (up to 1000)}`. Absent means no "Do it for me" button. |
| `due` | time? | RFC 3339 or `YYYY-MM-DD`. |
| `updated_at` | RFC 3339 | Required. |
| `sources` | ref[] | Up to 30 evidence references, shown as small chips. Nod >= 0.6.0: `{"source_id","id","label"?}`, pointing at an evidence item; the chip opens it. Legacy: `{"type","ref","label","url"?}` with `type` one of `mail`, `thread`, `pr`, `issue`, `arc`, `event`, `discord`, `doc`, `other`. |
| `tags` | string[] | Up to 20, each up to 40 chars. |
| `rarity` | string? | Nod >= 0.8.2: `common` (default; also for missing or unknown values), `rare`, `epic` or `legendary`. A soft glow in the rarity's colour around the card. See "Choosing rarity" below. |
| `reopen` | bool? | Nod >= 0.8.0: `true` reopens a matter the user closed (see "Closed stays closed" below). Send it only with new evidence. |
| `actions` | action[] | Up to 10 agent-defined actions on the card (section 6.2). Absent keeps the stored ones. |
| `suggested_actions` | object[]? | Nod >= 0.10.2: up to 4 one-tap buttons for the matter's Act panel, `{"label" (up to 40), "prompt"? (up to 1000)}`. See "One-tap actions in Act" below. Absent or empty: Nod's defaults. |

At most 200 matters. `mode:"replace"` replaces the whole set. `merge` with `deleted` also works.
`generated_at` (RFC 3339) is optional.

**One-tap actions in Act** (Nod >= 0.10.2). When the user opens Act on a matter, Nod shows 3-4
buttons above the message box. Pressing one sends an ordinary `act` request on the matter (the
same as typing a message; the matter and its `thread` are attached as usual) whose `prompt` is
`"<label> for this matter: <title>. <instruction>"`. Without `suggested_actions` Nod picks
defaults from the matter's first telling source: mail, thread or Discord gets "Draft a reply",
"Gather missing context", "Propose 2–3 options"; a PR or issue gets "Summarize & review",
"Draft a comment", "Propose next steps"; anything else gets "Dig up context", "Propose 2–3
options", "Draft a follow-up"; all end with "Prepare a ready action". Give your own when you know
better ones for this matter:

<!-- check: matters -->
```json
{"schema":"v1","source":"agent","mode":"merge",
 "items":[{"id":"m-example-grid","title":"Example depot: grid connection",
   "status":"Waiting for the grid operator's offer","state":"waiting","priority":2,
   "updated_at":"2026-12-10T08:00:00Z",
   "suggested_actions":[
     {"label":"Chase the grid operator","prompt":"Draft a short follow-up on the application."},
     {"label":"Book the transformer survey","prompt":"Find a slot next week and propose it."}]}]}
```

`suggested_actions` is lenient: labels are trimmed to one line and cut at 40 characters,
prompts at 1000, an entry with a blank label is skipped, and only the first 4 are kept; each
of these adds a warning to the receipt, never an error. A blank `prompt` sends the label. An
older Nod rejects the unknown field, so send it only to Nod >= 0.10.2 (`nod status` shows the
version). Answer the request like any `act`: a `proposal` the user approves, or `needs_you`.

**Closed stays closed.** Once the user closed a matter, keep pushing it with `state:"done"`
and the same `id`, or leave it out. Never push it as active again, and never recreate it under
a new id from the same evidence (the old mail thread, an open todo in a project tool, a merged
pull request). Reopen it only on **new** evidence dated after the close, and then say so: a
`status` starting with `Reopened: <reason>`, or `"reopen": true` on the matter.

A matter counts as closed by the user when they closed or resolved it in Nod, marked all its
steps done (you get a `step_done` for each), or approved an action that completed it. Nod
enforces this (Nod >= 0.8.0): a closed matter pushed again as active, in `replace` or `merge`
mode, stays closed. Its content may still update in the background. Only `"reopen": true` or
a `status` starting with `Reopened:` reopens it.

**Undo (Nod >= 0.10.4).** After the user resolves (Quest: completes) or snoozes a matter, Nod
offers Undo for 5 seconds. Neither action sends you anything: a resolve is recorded in Nod's
own store and a snooze stays local. An undone resolve simply removes that close record and
puts the matter's earlier `state` back, so a matter that read as closed for a few seconds may
read as open again. Treat what the store says now as the truth; nothing changes in the
protocol.

<!-- check: matters -->
```json
{"schema":"v1","source":"agent","mode":"merge",
 "items":[
  {"id":"m-quote-acme","title":"Quote for Acme Example","status":"Closed by you on 9 Dec",
   "state":"done","priority":9,"updated_at":"2026-12-09T12:00:00Z"},
  {"id":"m-depot-grid","title":"Example depot: grid connection",
   "status":"Reopened: new mail from the grid operator on 10 Dec asks for a revised diagram",
   "state":"active","priority":1,"updated_at":"2026-12-10T08:15:00Z",
   "next_steps":[{"id":"s4","text":"Send the revised single-line diagram","done":false,"do_it":true}]}]}
```

**Choosing rarity** (Nod >= 0.8.2). Rarity says how much a matter matters **to this user**,
judged against their `preferences` (section 4.1): `surface`, `mute` and `instructions`.

| Rarity | When |
|---|---|
| `legendary` | Rare: the highest stakes for this user. A deadline today, money, a customer or legal blocked, or people and projects in `surface` waiting on them. **At most 1 or 2 at a time.** |
| `epic` | Important and needs the user soon. |
| `rare` | Worth the user's attention this week. |
| `common` | Routine or FYI. The default. |

People, domains and projects in `mute` are never above `common`. Rarity is not `priority`:
`priority` orders the list, rarity marks the few that stand out. Most matters stay `common`;
if everything glows, nothing does.

<!-- check: matters -->
```json
{"schema":"v1","source":"agent","mode":"merge",
 "items":[
  {"id":"m-quote-acme","title":"Quote for Acme Example","status":"Customer needs the signed quote today",
   "state":"active","priority":1,"rarity":"legendary","updated_at":"2026-12-10T08:00:00Z"},
  {"id":"m-team-lunch","title":"Team lunch Friday","status":"Pick a place by Thursday",
   "state":"active","priority":7,"rarity":"common","updated_at":"2026-12-10T08:00:00Z"}]}
```

The same reopen with the explicit field:

<!-- check: matters -->
```json
{"schema":"v1","source":"agent","mode":"merge",
 "items":[
  {"id":"m-depot-grid","title":"Example depot: grid connection",
   "status":"The grid operator asks for a revised diagram (mail of 10 Dec)",
   "state":"active","priority":1,"updated_at":"2026-12-10T08:15:00Z","reopen":true}]}
```

Legacy refs are mapped to source ids: `mail` and `thread` to `mail`, `event` to `calendar`, `pr`
and `issue` to `github`, `arc` to `arc`; other types become a link-only chip. New agents should
use `{"source_id","id"}` refs to items they pushed:

<!-- check: matters -->
```json
{"schema":"v1","source":"agent","mode":"merge",
 "items":[
  {"id":"m-meter-export","title":"Meter export rounding bug","status":"Fix is in review",
   "state":"waiting","priority":3,"waiting_on":"Example Person (review)",
   "updated_at":"2026-12-09T08:00:00Z",
   "sources":[{"source_id":"tickets","id":"PR-123","label":"PR 123"},
              {"source_id":"mail","id":"msg-1001"}]}]}
```

<!-- check: matters -->
```json
{"schema":"v1","source":"agent","mode":"replace","generated_at":"2026-12-08T15:30:00Z",
 "items":[
  {"id":"m-depot-grid",
   "title":"Example depot: grid connection",
   "status":"Grid operator has the application; waiting for their connection offer",
   "state":"waiting","priority":1,
   "phase":"Projecting","progress":0.4,
   "blocking":"Connection offer not received (asked 2 Dec)",
   "waiting_on":"Example Grid Co",
   "next_steps":[
     {"id":"s1","text":"Approve the follow-up mail to the grid operator","done":false,"do_it":true},
     {"id":"s2","text":"Confirm the foundation date with the contractor","done":false}],
   "do_it":{"label":"Do it for me","preview":"Send the grid operator a follow-up asking for the offer date"},
   "due":"2026-12-15",
   "updated_at":"2026-12-08T15:20:00Z",
   "sources":[
     {"type":"thread","ref":"thr-77","label":"Mail: grid application follow-up"},
     {"type":"arc","ref":"site:s-7","label":"Site: Example depot","url":"https://projects.example.invalid/sites/s-7"},
     {"type":"issue","ref":"example-org/example-repo#42","label":"Issue: meter export"},
     {"type":"discord","ref":"#ops 2026-12-05","label":"Chat: contractor timing"}],
   "tags":["grid"]},
  {"id":"m-quote-acme","title":"Quote for Acme Example","status":"Draft ready; needs your price check",
   "state":"active","priority":2,"updated_at":"2026-12-08T14:00:00Z"}]}
```

### 3.6 Agent results: `nod ingest agent`

See [section 5](#5-results).

### 3.7 Memory: `nod ingest memory`

Bulk seeding of per-matter decisions and facts. See [section 7](#7-matter-memory-and-the-act-thread)
for the rules. This feed uses `"schema": 1` (a number; `"1"` and `"v1"` are also accepted) and
only `mode:"merge"`. The envelope is strict. Entries are lenient: a bad entry becomes a warning
and the rest still lands.

<!-- check: memory -->
```json
{"schema":1,"source":"agent","mode":"merge","matters":[
  {"matter_id":"m-depot-grid",
   "decisions":[{"text":"Go with two batteries per site"}],
   "facts":[{"key":"Meter id","text":"MTR-000123 (from the installer's report)"}],
   "remove":[]}]}
```

---

## 4. Requests

Every request body has `schema:"v1"`, a `request_id` (a UUID) and a `kind`. All kinds carry a
human `title` (up to 200 chars) as Nod's activity tray shows it, for example "Drafting reply to
Example Grid Co" or "Do it for me: Example depot grid connection". Bodies are strict: each kind
carries only its own fields.

Item references (`item`): `{"type":"mail|event|pr|issue|arc|matter","id":"…"}` with the id the
agent pushed (mail message id, calendar event id, `owner/repo#n`, project item id, matter id).

| Kind | Fields | What the agent does |
|---|---|---|
| `ping` | `title` | Nothing. Answer 2xx. (Nod >= 0.6.0) |
| `sync` | `scope:"all"` | Push `running` at once, refresh every feed and matters, then push `done` (or `failed`). Nod allows one sync in flight and one per 2 minutes. |
| `mark_read` / `mark_unread` | `mail_ids` (1 to 500) | Mirror the read state at the mail provider. Result `done` or `failed`. |
| `draft_reply` | `mail_id`, `thread_id`?, `instruction`?, `item`? | Read the thread and write a reply **in the thread's language**. Result `draft`. Never send. |
| `ask` | `prompt`, `item`? | Answer the question. Result `summary` (plus optional hint `actions`). |
| `fix` | `item`, `prompt`? | Gather context and propose 1 to 3 actions (result `proposal`). Push `running` first. |
| `act` | `item`, `prompt` | Like `fix`, steered by what the user typed. Answer with `summary` and/or `proposal`. On a matter also `thread` and `previous_dismissed`?. |
| `do_it` | `matter:{"id","step_id"?}`, `params:{"step_ids"}`?, `prompt`?, `previous_dismissed`? | "Do it for me" on a matter, one step, or the selected steps (`params.step_ids`). Push `running`, then a `proposal` or `done` with `link`. Use `needs_you` with a question in `summary` when the user must decide. |
| `step_done` / `step_undone` | `matter:{"id","step_id"}` | Bookkeeping: reflect it in the next matters push. No result needed. |
| `approve` | `approve:{…}` | Execute exactly the approved action (section 6). |
| `dismiss` | `dismiss:{…}` (optional `comment`) | Mark the proposal or action dismissed. Do nothing else. Read the `comment` for why. |

Requests about a matter (`act`, `ask` or `fix` on an item of type `matter`, and every `do_it`)
also carry `matter_id` and `memory`. A matter `act` also carries `thread` (section 7).

**`params.step_ids`** (Nod >= 0.8.0, on `do_it`): the matter's `next_steps` ids the agent
should do. In the matter view the user ticks steps on the left and presses "Do selected (N)",
or presses "Do all for me" with none ticked, which sends every step that is not done. Steps
the user marked done (the right-hand "Mark done" control, which sends `step_done`) are never
included. Do only those steps; leave the others alone. The field is backward compatible: an
agent that ignores it does the whole matter, as before. A single step's own "Do it" button
still sends `matter.step_id`. `step_ids` holds 1 to 100 ids; `params` is left out when there
are no steps to name.

<!-- check: request -->
```json
{"schema":"v1","request_id":"6b7c8d9e-0f1a-4b2c-8d3e-4f5a6b7c8d9e","kind":"do_it","title":"Do it for me: 2 steps of Example depot grid connection",
 "matter":{"id":"m-depot-grid"},
 "params":{"step_ids":["s1","s3"]},
 "matter_id":"m-depot-grid",
 "memory":{"decisions":[],"facts":[]}}
```

**`previous_dismissed`** (Nod >= 0.5.3, on `do_it` and matter `act`): the actions the user
dismissed on this matter in the last 7 days, at most 20, newest last. The field is omitted when
there are none. Each entry is `{"proposal_id","action_id","comment"?}`: `proposal_id` is the
request that proposed the action, and `comment` is the user's optional reason. Make a **new** proposal that takes the reasons into account. Never re-propose a
dismissed action unchanged.

<!-- check: request -->
```json
{"schema":"v1","request_id":"1f2a3b4c-5d6e-4f7a-8b9c-0d1e2f3a4b5c","kind":"do_it","title":"Do it for me: Example depot grid connection",
 "matter":{"id":"m-depot-grid"},
 "matter_id":"m-depot-grid",
 "memory":{"decisions":[],"facts":[]},
 "previous_dismissed":[
   {"proposal_id":"2c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f","action_id":"a2"},
   {"proposal_id":"3d4e5f6a-7b8c-4d9e-8f0a-1b2c3d4e5f6a","action_id":"a1","comment":"Already called them"}]}
```

**Ask for changes** (Nod >= 0.10.10, no new kind or field). Next to Accept and Dismiss, the
proposal review offers "Ask for changes": the user wants the proposal mostly as it is, but
changed ("make it shorter", "ask for the price too", "send it to the site owner instead"). Nod
sends one ordinary `act` on the proposal's item (the matter, with `thread` and `memory` as
usual). Its `prompt` starts with `Revise your proposal. The user asks for changes: <instruction>`,
says to execute nothing, and then quotes the proposal it replaces: `Proposal (request_id <id>):`
(or `Action of matter <id>` for a matter action), its summary and each waiting action
(`Action <id> "<label>" [<kind>]`, its description and field values; the one the user pressed
it on is marked). Answer it like any `act`: `running`, then a revised `proposal` for the user to
approve. Execute nothing until that approve arrives. In Nod the replaced actions become
`superseded` and show greyed as "Changes asked: <instruction>"; this is not a dismissal, so
they never appear in `previous_dismissed`. The matter's chat gets the user turn
`Changes asked: <instruction>`. Agents that predate this need no change: it is a normal act.

<!-- check: request -->
```json
{"schema":"v1","request_id":"5e6f7a8b-9c0d-4e1f-8a2b-3c4d5e6f7a8b","kind":"act","title":"Changes asked: Make it shorter · Example depot grid connection",
 "item":{"type":"matter","id":"m-depot-grid"},
 "prompt":"Revise your proposal. The user asks for changes: Make it shorter\n\nDo not execute anything. Answer with a revised proposal for the user to approve (the same kind of actions, changed as asked). The proposal below is replaced and will not be approved.\n\nProposal (request_id 3d4e5f6a-7b8c-4d9e-8f0a-1b2c3d4e5f6a):\nSummary: Reply to the installer\n- Action a1 \"Reply to the installer\" [mail.reply] (the user asked about this one)\n  Message: Hello, Thursday works for us.\n",
 "matter_id":"m-depot-grid",
 "thread":[],
 "memory":{"decisions":[],"facts":[]}}
```

<!-- check: request -->
```json
{"schema":"v1","request_id":"7f6c2a10-3b4d-4e5f-8a9b-0c1d2e3f4a5b","kind":"sync","title":"Syncing everything","scope":"all"}
```

<!-- check: request -->
```json
{"schema":"v1","request_id":"0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d","kind":"mark_read","title":"Marking 2 mails read","mail_ids":["msg-1001","msg-1002"]}
```

<!-- check: request -->
```json
{"schema":"v1","request_id":"1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e","kind":"draft_reply","title":"Drafting reply to Robin Example",
 "mail_id":"msg-1001","thread_id":"thr-77","instruction":"Say yes, and ask for the delivery date"}
```

<!-- check: request -->
```json
{"schema":"v1","request_id":"2c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f","kind":"fix","title":"Fixing: a mail",
 "item":{"type":"mail","id":"msg-1001"}}
```

<!-- check: request -->
```json
{"schema":"v1","request_id":"3d4e5f6a-7b8c-4d9e-8f0a-1b2c3d4e5f6a","kind":"do_it","title":"Do it for me: Example depot grid connection",
 "matter":{"id":"m-depot-grid","step_id":"s1"},
 "matter_id":"m-depot-grid",
 "memory":{"decisions":[],"facts":[]}}
```

<!-- check: request -->
```json
{"schema":"v1","request_id":"4e5f6a7b-8c9d-4e0f-9a1b-2c3d4e5f6a7b","kind":"step_done","title":"Step done: Confirm the foundation date",
 "matter":{"id":"m-depot-grid","step_id":"s2"}}
```

### 4.1 Preferences (Nod >= 0.8.0)

Every request, of every kind (including `ping`), carries the user's **Behavior** settings from
Nod (Settings > Behavior) as a top-level `preferences` object. Runs are stateless, so read it on
every request; it is always the current version.

| Field | Meaning | What the agent does |
|---|---|---|
| `version` | `1`. | Ignore unknown future fields. |
| `instructions` | Free text, up to 4000 chars: what the agent should keep in mind. | Apply it to **everything**: syncs, matters, proposals, drafts, answers. It cannot override the safety rules (section 10). |
| `language` | `"auto"`, or a BCP 47 tag such as `"sv"` or `"en"`. | Drafts and mail texts: `auto` = the thread's language; a tag = always that language. Summaries, matters and chat answers: the tag when set; with `auto`, English. |
| `tone` | `"direct"` (short and direct) or `"formal"`. | The style of drafts, mail texts and chat answers. |
| `surface` | `{"people","domains","projects"}`: addresses, domains, project names. | Always make these visible: a matter when they need a decision or a step, a higher `priority`, never filtered as noise. |
| `mute` | Same shape. | Do not create matters, Do it offers or proposals from them, and do not raise them in summaries. You may still read them for context, and act when the user asks about them explicitly. `surface` wins if both match. |
| `quiet_hours` | `{"enabled","start","end"}`, `HH:MM` in the Mac's local time; the window may cross midnight. | Nothing: Nod itself holds back notifications in the window. Never delay work the user requested because of it. |
| `confirm` | `{"policy","kinds"}`. | See below. |
| `updated_at` | RFC 3339. | When the user last changed the settings. |

Lists hold at most 100 entries of at most 200 chars each. Defaults: empty instructions,
`language:"auto"`, `tone:"direct"`, empty lists, quiet hours off, `confirm.policy:"always"`.

**`confirm`, the approval policy:**

- `"policy":"always"` (the default): every externally visible action is a proposal that runs
  only on Approve. This is the rule of section 10.
- `"policy":"kinds"`: action kinds **listed** in `kinds` still always need Approve. For
  kinds **not** listed, the user allows the agent to act on a `fix`, `act` or `do_it` request
  without asking: execute, then push the action with `status:"done"` or `"sent"` and a `link`,
  so the user sees what happened. When in doubt, propose. Sync runs never act on their own.
- Nod itself never approves anything automatically.

<!-- check: request -->
```json
{"schema":"v1","request_id":"4f5a6b7c-8d9e-4a0b-9c1d-2e3f4a5b6c7d","kind":"do_it","title":"Do it for me: Example depot grid connection",
 "matter":{"id":"m-depot-grid"},
 "matter_id":"m-depot-grid",
 "memory":{"decisions":[],"facts":[]},
 "preferences":{"version":1,
   "instructions":"Keep mails to customers short. I handle all pricing myself.",
   "language":"auto","tone":"direct",
   "surface":{"people":["anna@example.invalid"],"domains":["example.invalid"],"projects":["Depot grid"]},
   "mute":{"people":[],"domains":["newsletter.example.invalid"],"projects":[]},
   "quiet_hours":{"enabled":true,"start":"22:00","end":"07:00"},
   "confirm":{"policy":"kinds","kinds":["mail.send","mail.reply"]},
   "updated_at":"2026-12-09T10:30:00Z"}}
```

In this example the agent may, for instance, add a note to a project without asking, but every
mail it sends still needs the user's Approve.

---

## 5. Results

Push results with `nod ingest agent --json <file|->`:

<!-- check: agent -->
```json
{"schema":"v1","source":"agent","items":[
  {"request_id":"7f6c2a10-3b4d-4e5f-8a9b-0c1d2e3f4a5b","kind":"sync","status":"running"},
  {"request_id":"1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e","kind":"draft_reply","status":"done",
   "draft":"Hi Robin,\nYes, that works. When can you deliver?\nBest regards"},
  {"request_id":"9a8b7c6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d","kind":"ask","status":"done",
   "summary":"The offer is overdue by 4 days; the grid operator usually answers within 2 weeks.",
   "actions":[{"title":"Send a follow-up","detail":"Ask for the offer date","tag":"mail"}]},
  {"request_id":"3d4e5f6a-7b8c-4d9e-8f0a-1b2c3d4e5f6a","kind":"do_it","status":"needs_you",
   "matter_id":"m-depot-grid","summary":"Should the follow-up also go to the site owner?"}]}
```

| Field | Notes |
|---|---|
| `request_id`, `kind`, `status` | **Required on every result.** `kind` is the request's kind. |
| `status` | One of `pending`, `running`, `done`, `failed`, `ok`, `error`, `needs_you` (the user must answer a question or approve). |
| `summary` | The agent's message, in the result's `format`. |
| `format` | Nod >= 0.8.2: `"markdown"` (the default when absent), `"text"` or `"html"`. Applies to `summary`, `draft` and the proposal's texts. |
| `draft` | Reply text (`draft_reply`), up to 64 KiB. |
| `error`, `error_code` | Human error, and a short `snake_case` code (e.g. `proposal_expired`). |
| `link` | `https://` link to the outcome (the sent thread, the created note). |
| `actions` | Up to 10 hints for `ask`: `{"title","detail"?,"tag"?}`. Not executable. |
| `proposal` | `{"summary"?, "actions":[…]}`, up to 3 actions, only for `fix`, `act` and `do_it` (section 6). |
| `matter_id`, `step_id` | The matter (and step) the result belongs to. Nod ticks the step once an action is done or sent. |
| `memory_add`, `memory_remove` | Section 7. |

Results upsert by `request_id`: push again to move the status forward (`running` → `done`).
Fields you leave out keep their earlier value. Unknown `request_id`s are ignored with a warning.

**Always send `status`.** Nod 0.8.2 tolerates a result without one: it derives `needs_you`
when the result has a `proposal`, `draft` or `actions`, and `done` when it has only a
`summary`, and records an ingest warning. A result with no status and none of those is still
rejected. Older Nod versions reject the whole result ("missing field `status`"). In the
same way, the envelope holds only `schema`, `source` and `items` (plus `mode` for matters):
`kind` and `request_id` belong **inside** each item. Nod 0.8.2 ignores extra top-level fields
with a warning; older versions reject the payload.

**Formatting (`format`, Nod >= 0.8.2).** Nod renders the agent's text in chat, in the Act
panel's "Latest from your agent" and in Activity details:

- `markdown` (default): lists (also nested), headings, bold and italic, links, inline code and
  code blocks, tables, blockquotes. Prefer it.
- `text`: shown as plain text. For older agents Nod still turns `•` separators and runs of
  `- ` items into a list.
- `html`: accepted but strictly sanitized. Only `p`, `br`, `ul`, `ol`, `li`, `strong`, `em`,
  `b`, `i`, `code`, `pre`, `h1`-`h4`, `a` (`http`, `https` or `mailto` links only), `table`,
  `thead`, `tbody`, `tr`, `th`, `td` and `blockquote` remain. Scripts, styles, frames, images,
  event handlers and anything that loads external resources are removed. Links open in the
  system browser.

Keep messages short: a sentence or two, then a short list if there are several points.

<!-- check: agent -->
```json
{"schema":"v1","source":"agent","items":[
  {"request_id":"5e6f7a8b-9c0d-4e1f-8a2b-3c4d5e6f7a8b","kind":"ask","status":"done","format":"markdown",
   "matter_id":"m-depot-grid",
   "summary":"The grid offer is **4 days overdue**.\n\n- Last mail: 2 Dec, from the grid operator\n- Usual answer time: 2 weeks\n\nSee [the request](https://mail.example.invalid/t/2001)."}]}
```

**`needs_you` is resolved by later answers.** A `needs_you` result stops counting (Nod shows it
as "Answered later") when either of these arrives:

- a later result for the **same `request_id`** with another final status, or
- a later `act`, `ask`, `do_it` or `fix` result on the **same matter** (`matter_id`) with
  `done`, `ok` or `needs_you`.

So when the user answers your question in the matter chat, you do not need to go back and close
the old request. Nod applies this on ingest and on startup.

**Nod's Activity tray** lists every request. Dismissing a finished, failed or stale row there,
or "Clear finished", is **local bookkeeping**: it hides the row and updates the badge, and sends
the agent nothing. The one exception is a row that still has proposed actions: dismissing it
also sends the normal `dismiss` request for those actions (section 6.3).

---

## 6. Actions and Approve

Agent-defined actions arrived in Nod 0.5.3. Older versions accept only the legacy shape (6.4),
which newer versions still accept.

### 6.1 Agent-defined actions (Nod >= 0.5.3)

Nod does not know action types. The agent defines every action; Nod renders it generically and
hands it back unchanged on Approve. `kind` is a free string chosen by the agent (for example
`mail.reply`, `note.add`, `calendar.rsvp`); Nod only shows it as a small muted tag and never
branches on it.

Actions appear in `proposal.actions[]` of a result (up to 3) and in `actions[]` of a matter (up
to 10, section 6.2). Actions are parsed leniently: a bad action is skipped with a warning in the
receipt, the rest of the result still lands, and unknown keys in an action are ignored with a
warning. Check the receipt's `warnings`.

| Field | Notes |
|---|---|
| `id` | Required, unique within its proposal or matter. |
| `label` | Required, up to 120 chars. The button-row title. |
| `kind` | Required, up to 64 chars, `[a-z0-9._-]`. |
| `description` | Up to 2000 chars of plain text, shown in full before Approve: exactly what will happen. |
| `params` | Any JSON object up to 32 KiB, nested at most 8 levels. Opaque to Nod and returned unchanged. |
| `fields` | Up to 5 editable inputs: `{"name","label"?,"type":"text\|textarea","value"?,"required"?}`. `name` is required, unique, up to 64 chars; `type` defaults to `text`; `value` up to 64 KiB. |
| `confirm_text` | The button label, up to 60 chars (default "Approve"). |
| `danger` | Default `false`. `true` gives a warning-toned button and a second "Confirm" click. |
| `status` | `proposed`, `approved`, `running`, `sending`, `sent`, `done`, `failed`, `dismissed`. |
| `link`, `error`, `error_code` | As in results. |

<!-- check: agent -->
```json
{"schema":"v1","source":"agent","items":[
  {"request_id":"2c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f","kind":"fix","status":"done",
   "proposal":{"summary":"Robin asked for the meter number; it is in the installer's report.",
    "actions":[{"id":"a1","label":"Reply to Robin with the meter number","kind":"mail.reply",
      "description":"Replies in the thread \"Meter number for the depot\" to robin@example.invalid with the text below.",
      "params":{"thread_id":"thr-77","to":["robin@example.invalid"],"subject":"Re: Meter number for the depot"},
      "fields":[{"name":"body","label":"Message","type":"textarea","value":"Hi Robin, the meter number is MTR-000123.","required":true}],
      "confirm_text":"Approve & send","danger":false,"status":"proposed"}]}}]}
```

Status updates: push the result again with the same `request_id` and action `id`. Only `id`,
`status`, `link`, `error` and `error_code` need to be sent; other fields keep their values.

### 6.2 Matter actions

A matter can carry its own actions, shown on the matter card without a request first (for
example "Send the follow-up" on a waiting matter). They are upserted by `id` over the stored
ones; leaving `actions` out keeps them. Update a matter action's status by pushing the matter
again with that action `id` and the new `status`.

<!-- check: matters -->
```json
{"schema":"v1","source":"agent","mode":"merge",
 "items":[
  {"id":"m-depot-grid","title":"Example depot: grid connection",
   "status":"Offer overdue by 4 days","state":"waiting","priority":1,
   "updated_at":"2026-12-09T08:00:00Z",
   "actions":[{"id":"follow-up","label":"Send the grid operator a follow-up","kind":"mail.send",
     "description":"Sends a short follow-up to the grid operator's application contact, asking for the offer date.",
     "params":{"thread_id":"thr-77"},
     "fields":[{"name":"body","label":"Message","type":"textarea","value":"Hello, could you tell us when we can expect the connection offer?"}],
     "confirm_text":"Approve & send"}]}]}
```

### 6.3 Approve and dismiss

<!-- check: request -->
```json
{"schema":"v1","request_id":"5f6a7b8c-9d0e-4f1a-8b2c-3d4e5f6a7b8c","kind":"approve","title":"Reply to Robin with the meter number",
 "approve":{
   "action_id":"a1","kind":"mail.reply",
   "params":{"thread_id":"thr-77","to":["robin@example.invalid"],"subject":"Re: Meter number for the depot"},
   "inputs":{"body":"Hi Robin, the meter number is MTR-000123. Best regards"},
   "matter_id":"m-depot-grid",
   "request_id":"2c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f",
   "action":{"id":"a1","label":"Reply to Robin with the meter number","kind":"mail.reply"}}}
```

- `params` are exactly what the agent sent (`null` if none). `inputs` holds the final field
  values by `name`, all strings (`{}` when there are no fields). `request_id` is the
  fix/act/do_it request that proposed the action, or `null` for a matter action. `matter_id` is
  `null` when no matter is involved. At least one of the two is set. `action` is the full stored
  action object (up to 128 KiB), or `null` if Nod does not have it.
- Execute from `kind` + `params` + `inputs`. The agent needs no memory of its own proposal.
- **Edited drafts (Nod >= 0.10.4).** The user can edit a field's text in place before pressing
  Approve. Then the approve also carries `edited_fields`: only the fields whose final value
  differs from the action's `value`, by `name`, with the user's text (the same values are in
  `inputs`), and `note`, the same in plain words for agents that read the request as text.
  **If edited fields are present, use them verbatim**, never the original draft. An approve
  with nothing edited has neither key and is unchanged from earlier versions. If you push a
  new revision of the action (a changed field `value`), Nod drops the user's old edit and
  shows your new draft.
- Answer with a result for the approve `request_id`, and per-action status on the original
  request: `approved` → `running` → `sent`/`done`/`failed` with `link`.

The same approve after the user edited the message:

<!-- check: request -->
```json
{"schema":"v1","request_id":"8c9d0e1f-2a3b-4c4d-9e5f-6a7b8c9d0e1f","kind":"approve","title":"Reply to Robin with the meter number",
 "approve":{
   "action_id":"a1","kind":"mail.reply",
   "params":{"thread_id":"thr-77","to":["robin@example.invalid"],"subject":"Re: Meter number for the depot"},
   "inputs":{"body":"Hi Robin, it is MTR-000123. Best regards"},
   "matter_id":"m-depot-grid",
   "request_id":"2c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f",
   "action":{"id":"a1","label":"Reply to Robin with the meter number","kind":"mail.reply"},
   "edited_fields":{"body":"Hi Robin, it is MTR-000123. Best regards"},
   "note":"The user edited Message (body) before approving. Use the text in approve.edited_fields verbatim (the same as in approve.inputs), not your original draft."}}
```

A matter action's approve has `"request_id": null`:

<!-- check: request -->
```json
{"schema":"v1","request_id":"9d0e1f2a-3b4c-4d5e-8f6a-7b8c9d0e1f2a","kind":"approve","title":"Send the grid operator a follow-up",
 "approve":{"action_id":"follow-up","kind":"mail.send","params":{"thread_id":"thr-77"},
   "inputs":{"body":"Hello, could you tell us when we can expect the connection offer?"},
   "matter_id":"m-depot-grid","request_id":null,
   "action":{"id":"follow-up","label":"Send the grid operator a follow-up","kind":"mail.send","params":{"thread_id":"thr-77"}}}}
```

Dismiss carries `dismiss:{"request_id"}` for a whole proposal, `{"request_id","action_id"}` for
one of its actions, or `{"matter_id","action_id"}` for a matter action. Mark it dismissed and do
nothing else.

The user may add a short reason (Nod >= 0.5.3): `comment`, up to 500 characters, omitted when
empty. On a matter, Nod also adds a user turn to the matter's thread:
`Dismissed "<action label>": <comment>` (or `Dismissed "<action label>"` without a comment).
Dismissed actions come back in `previous_dismissed` on the next `do_it` or matter `act`
(section 4). A dismiss never blocks the matter: the user can press Do it for me or write in the
chat right after it.

<!-- check: request -->
```json
{"schema":"v1","request_id":"2a3b4c5d-6e7f-4a8b-9c0d-1e2f3a4b5c6d","kind":"dismiss","title":"Dismissed: Reply to Robin with the meter number",
 "dismiss":{"request_id":"2c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f","action_id":"a1","matter_id":"m-depot-grid",
   "comment":"Already called him"}}
```

<!-- check: request -->
```json
{"schema":"v1","request_id":"0e1f2a3b-4c5d-4e6f-9a7b-8c9d0e1f2a3b","kind":"dismiss","title":"Dismissed: Send the grid operator a follow-up",
 "dismiss":{"action_id":"follow-up","request_id":null,"matter_id":"m-depot-grid"}}
```

### 6.4 Rules

- Approve is the **only** trigger for anything externally visible: sending or forwarding mail,
  writing to a project tool, calendar replies, starting other agents, posting anywhere.
- Execute exactly what the description promised, with the user's edited field values.
- Before proposing a reply, read the thread including sent messages. Do not propose a reply
  the user already sent.

### 6.5 Legacy actions (Nod <= 0.5.2, still accepted)

Older agents send actions with `action_id`, `type` (`send_mail`, `reply_mail`,
`forward_mail`, `start_agents`, `arc_note`, `calendar_reply`, `other`), `title`, `preview`,
`editable_text`, `subject`, `to`, `cc`, `target` and an opaque `exec` (up to 32 KiB, nesting
depth 8). Nod >= 0.5.3 normalizes them (id = action_id, kind = type, label = title,
description = preview plus the to/cc/subject/target lines, params = exec, fields = subject and
body = editable_text; "Approve & send" for the mail types). Their approve request carries both
the new fields and the legacy `edited_text` and `action`. An action that mixes legacy and new
keys is rejected. New agents should emit only the new shape. Nod's own "Already replied" guard
only covers the legacy mail types: for new actions, deduping already-sent replies is the
agent's job (6.4).

<!-- check: agent -->
```json
{"schema":"v1","source":"agent","items":[
  {"request_id":"2c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f","kind":"fix","status":"done",
   "proposal":{"summary":"Robin asked for the meter number.",
    "actions":[{"action_id":"a1","type":"reply_mail","title":"Reply to Robin",
      "preview":"Replies in the thread with the meter number",
      "to":[{"name":"Robin Example","email":"robin@example.invalid"}],
      "subject":"Re: Meter number for the depot",
      "editable_text":"Hi Robin, the meter number is MTR-000123.",
      "exec":{"thread_id":"thr-77"},"status":"proposed"}]}}]}
```

The approve request for a legacy action:

<!-- check: request -->
```json
{"schema":"v1","request_id":"6a7b8c9d-0e1f-4a2b-9c3d-4e5f6a7b8c9d","kind":"approve","title":"Reply to Robin",
 "approve":{"action_id":"a1","kind":"reply_mail","params":{"thread_id":"thr-77"},
   "inputs":{"body":"Hi Robin, the meter number is MTR-000123. Best regards"},
   "matter_id":null,"request_id":"2c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f",
   "edited_text":"Hi Robin, the meter number is MTR-000123. Best regards",
   "action":{"action_id":"a1","type":"reply_mail","title":"Reply to Robin","exec":{"thread_id":"thr-77"}}}}
```

<!-- check: request -->
```json
{"schema":"v1","request_id":"7b8c9d0e-1f2a-4b3c-8d4e-5f6a7b8c9d0e","kind":"dismiss","title":"Dismissed: Reply to Robin",
 "dismiss":{"request_id":"2c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f","action_id":"a1"}}
```

---

## 7. Matter memory and the Act thread

### 7.1 Memory

Each matter has **decisions** and **facts**, stored in `~/.nod/memory.sqlite`. The user sees
them as "Decisions & facts" and can add, edit or delete them.

- Decision: `{"id":"d-…","text","ts","source":"user|agent","request_id"|null}`
- Fact: `{"id":"f-…","key"|null,"text","ts","source","request_id"|null}`
- `text` is up to 1000 chars and `key` up to 80. Facts with the same `key` in a matter replace
  each other. Decisions with identical text are deduped.

Every `act`, `ask`, `do_it` and `fix` request about a matter carries `matter_id` and
`memory:{"decisions":[…],"facts":[…]}`: the newest 50 of each, newest last, or empty arrays.
Requests that do not concern a matter carry neither field. Treat memory as ground truth the
user confirmed; prefer it over guesses.

A result may change memory:

<!-- check: agent -->
```json
{"schema":"v1","source":"agent","items":[
  {"request_id":"8c9d0e1f-2a3b-4c4d-9e5f-6a7b8c9d0e1f","kind":"act","status":"done",
   "matter_id":"m-depot-grid",
   "summary":"Noted: two batteries per site.",
   "memory_add":{"decisions":[{"text":"Go with two batteries per site"}],
                 "facts":[{"key":"Meter id","text":"MTR-000123"}]},
   "memory_remove":["f-0b7e1c2a"]}]}
```

- Absent means keep everything. With `id` the entry is upserted; without, Nod creates the id.
  Nod fills `ts`, `source:"agent"` and `request_id` when absent. The matter is the result's
  `matter_id`, else the request's matter.
- Add only durable things: what the user decided, and derived facts (ids, numbers, roles).
  **Never secrets, tokens or mail bodies.**
- Memory entries are parsed leniently: a bad entry becomes a warning and never drops the rest
  of the result.

### 7.2 Act thread

The Act panel on a matter is a chat. Each `act` on a matter carries the conversation so far, so
a stateless agent run can continue it:

<!-- check: request -->
```json
{"schema":"v1","request_id":"8c9d0e1f-2a3b-4c4d-9e5f-6a7b8c9d0e1f","kind":"act","title":"We go with two batteries · a matter",
 "item":{"type":"matter","id":"m-depot-grid"},
 "matter_id":"m-depot-grid",
 "prompt":"We go with two batteries per site, note that",
 "thread":[
   {"role":"user","text":"Ask Robin for the meter number","ts":"2026-12-09T06:51:02Z","request_id":"r-1"},
   {"role":"agent","text":"Drafted a mail to Robin.\n[a1 mail.reply: sent] Ask for the meter number","ts":"2026-12-09T06:52:40Z","request_id":"r-1"}],
 "memory":{"decisions":[],
   "facts":[{"id":"f-0b7e1c2a","key":"Contractor","text":"Example Build AB, foreman Sam","ts":"2026-12-08T10:00:00Z","source":"user","request_id":null}]}}
```

- `thread`: the last 20 turns or fewer **before** this message, oldest first. It is `[]` on the
  first message. The new message is only in `prompt`.
- Turn: `role` `user` or `agent`, `text` up to 4000 chars (longer is cut with "…"), `ts`, and
  `request_id` (a user turn and the agent's answer share it). From Nod 0.8.2 an agent turn may
  carry `format` (`markdown`, the default, `text` or `html`): the format its result used. User
  turns are plain text.
- An agent turn's text is the result's `summary` (or `error`), plus one line per proposal action:
  `[<action id> <kind>: <status>] <label>`. `do_it` runs on the matter appear as turns too.
- A dismiss on the matter appears as a user turn `Dismissed "<action label>": <comment>`
  (section 6.3). Treat it as the user's answer: do not propose that action again.
- Answer like any `act`: `running` first, then `summary` and/or `proposal`. Never re-propose an
  action the thread shows as sent or done.

---

## 8. CLI reference

The `nod` binary lives in the app bundle (`/Applications/Nod.app/Contents/MacOS/nod`). Add
`--json` to any command for machine-readable output. Commands talk to the running app over its
socket, or work on the local store directly when the app is closed.

| Command | Purpose |
|---|---|
| `nod ingest mail\|calendar\|arc\|agent\|matters\|memory <file\|->` | Push a payload (stdin by default). Prints a receipt with counts, never content. |
| `nod ingest sources\|items <file\|->` | Nod >= 0.6.0: declare sources, push generic evidence items. |
| `nod status --json` | Version, setup state, each source's state and last ingest, permissions, `ready`, `next_steps`, agent connection. |
| `nod sources [list]` | Sources with enabled flag, provider, state and counts. |
| `nod sources enable\|disable <source>` | Turn a source on or off. Mail and calendar default to the `agent-bridge` provider (the agent pushes). |
| `nod sources configure arc --base-url https://<host>/` | The URL prefix project links must use. |
| `nod sources configure mail --me <email>` | The user's own addresses, local only (guards against proposing a reply that was already sent). |
| `nod sources test <source>` | Check that a source can work now. |
| `nod sync [source]` | Sync now. |
| `nod setup [--complete]` | Write `~/.nod/SETUP.md` (this protocol, tailored to the installed version) and print the setup prompt. |
| `nod memory show <matter_id>` | A matter's decisions, facts and chat turns (counts; the texts with `--json`). |
| `nod agent status` | Connection configured, secret present, outbox depth, last delivery. Never prints the URL or secret. |
| `nod agent outbox` | Outbox counts (pending, retrying, delivered, marks waiting). |
| `nod agent test` | Send one signed test request now (exit code 1 if not delivered). |
| `nod agent connect --url <u> --auth hmac\|header [--header-name N] --secret-stdin` | Nod >= 0.6.0: connect an agent. The secret goes to the Keychain. |
| `nod agent disconnect` / `nod agent ping` | Nod >= 0.6.0: forget the connection / send a `ping` on demand. |
| `nod agent pair --code-stdin --url <u> [--auth hmac\|header] [--header-name N] [--name N] [--secret-stdin]` | Nod >= 0.7.1: connect with the code from a connection link, on stdin line 1 (secret on line 2), section 2.1.1. Prints a generated HMAC secret once. (0.7.0: code as an argument, deprecated.) |
| `nod agent link` | Nod >= 0.7.0: print a new connection link (invalidates the previous one). For tests and operators; the app's button does the same. |
| `nod notifications on\|off\|status` | Desktop notifications and dock badge for finished requests. |
| `nod mcp` | Serve the control tools over MCP (stdio). |

Write payload files with mode 600 in a private directory, and delete them after ingest: they
contain personal data.

---

## 9. MCP server and control socket

`nod mcp` is a minimal MCP server over stdio (newline-delimited JSON-RPC 2.0, protocol versions
2024-11-05, 2025-03-26 and 2025-06-18). It has no network access. Example client config:

```
{"mcpServers": {"nod": {"command": "/Applications/Nod.app/Contents/MacOS/nod", "args": ["mcp"]}}}
```

Tools (each takes the same arguments as the matching CLI command; ingest tools take the payload
as `batch`):

| Tool | Does |
|---|---|
| `status` | Version, setup state, sources, permissions, next steps; `ready` when all green. |
| `sources_list` | Sources with state, last sync and counts. |
| `sources_configure` | Enable (default) or disable one source. |
| `sources_test` | Check one source can work now. |
| `permissions_check` | macOS privacy permissions needed (only for the macos-local provider). |
| `permissions_request` | Show the macOS prompt or the right Settings pane. The user must click. |
| `sync_now` | Sync all sources, or one. |
| `setup_complete` | Finish setup (leave the first-run screen). |
| `ingest_mail`, `ingest_calendar`, `ingest_arc`, `ingest_agent`, `ingest_matters` | Push a batch, same schema as the CLI. |
| `agent_status` | Agent connection and outbox counts. |
| `update_status`, `update_check`, `update_install`, `update_rollback` | Self-update control. |

The same methods are on the control socket `~/.nod/nod.sock` (mode 600, local user only), one
JSON object per line, as JSON-RPC 2.0 with dotted names:
`{"jsonrpc":"2.0","id":1,"method":"ingest.matters","params":{"batch":{…}}}`.

The MCP server is for an agent running **on the same Mac** as Nod. An agent elsewhere reaches
Nod only through a process on the Mac that runs `nod ingest` (for example a small bridge or a
remote-execution tool).

---

## 10. Safety rules

1. **Approve is the only trigger** for anything externally visible: sending, forwarding,
   replying, RSVPs, writing to project tools, starting other agents. `fix`, `act` and `do_it`
   only **propose**. The one exception is the user's own `preferences.confirm` policy
   (section 4.1): with `"policy":"kinds"`, kinds not listed may run without asking.
2. **Execute exactly what was approved**: the described action with the user's edited inputs,
   nothing more.
3. **Dedupe**: on `request_id` (retries deliver twice), and on already-sent replies (read sent
   mail before proposing a reply). **Closed stays closed**: never push a matter the user
   closed as active again, or under a new id, without new evidence (section 3.5).
4. **Verify every request** (signature or header, 300 s window) before acting. Reject
   unsigned or stale ones without side effects.
5. **`ping` takes no action.**
6. **No secrets in results, matters or memory**: no tokens, passwords, keys, presigned URLs or
   webhook URLs. No mail bodies in matters or memory; summarize.
7. **Minimal data**: push what Nod shows (headers, snippets, short bodies for recent mail).
   Delete temporary payload files after ingest. Log counts, not content.
8. **Read-only by default** against the user's tools during sync. Writes happen only from an
   approved action.
9. **Language and tone**: follow `preferences` (section 4.1). Without them, drafts and mail
   texts follow the thread's language, and matters and summaries are in English.
