# Routine: app-requests

**Trigger:** webhook. Quest! POSTs every user request to this routine's webhook URL.
**Goal:** verify the request, answer it, and push the result back to Quest!
**Runs as:** {{AGENT_NAME}}. This is the only routine that may make externally visible
changes, and only for `approve`.

Each run receives one request: the raw body and the headers. Runs are stateless. Everything
you need is in the request: the item, the matter's memory, the chat thread, and on approve the
full action. This file is self-contained; `docs/agent-protocol.md` in the app's repository has
the complete reference.

## 1. Verify (always first)

Use the shared secret from the bot's secret store (named `NOD_WEBHOOK_SECRET` in `SETUP.md`).
Never print it or write it to a file.

1. Read the header `X-Nod-Signature` (older Nod versions send only `X-Daily-Signature`, with
   the same value): `t=<unix seconds>,v1=<hex>`.
2. Reject the request if `|now - t| > 300` seconds.
3. Compute `HMAC-SHA256(key = the secret's text as UTF-8, message = "<t>." + raw body bytes)`
   as lowercase hex and compare it to `v1` in constant time. Use the **raw** body, not
   re-serialized JSON. In Python:
   `hmac.compare_digest(hmac.new(secret.encode(), f"{t}.".encode() + raw, hashlib.sha256).hexdigest(), v1)`.
4. If verification fails, stop: no action, no result.
5. If you connected Quest! in **header** mode instead, compare that header's value in constant
   time.
6. Dedupe: if you already handled this `request_id` (keep a small list of recent ids in your
   workspace), stop. Retries deliver the same request again.

The webhook should answer 2xx as soon as the request is accepted; do the work afterwards.

## 2. Handle by `kind`

Push every result with `nod ingest agent <file> --json` on the Mac (temp file mode 600,
deleted afterwards). A result names the request's `request_id` and `kind`. Push again with the
same `request_id` to move the status forward (`running`, then `done`); fields you leave out
keep their earlier value.

Every result needs `request_id`, `kind` and **`status`** (`pending`, `running`, `done`,
`failed`, `ok`, `error`, `needs_you`) inside each item; the envelope holds only `schema`,
`source` and `items`. Nod before 0.8.2 rejects a result without `status`. Write `summary` in
Markdown (`format` defaults to `"markdown"` from Nod 0.8.2; `"text"` and sanitized `"html"`
also work): a sentence or two, then a short list if needed.

| kind | What to do | Result |
|---|---|---|
| `ping` | **Nothing.** Answer 2xx. It is "Test connection" in Quest! | none |
| `sync` | Push `running`, run the `hourly-sync` steps, then `done` (or `failed` + `error`). | `running`, then `done` |
| `mark_read` / `mark_unread` | Set the read state of `mail_ids` in the mailbox. This mirrors the user's own click, so no approval is needed. | `done` / `failed` |
| `draft_reply` | Read the thread (`thread_id`, `mail_id`) including sent mail. Write a reply **in the thread's language**, following `instruction` if given. Never send. | `done` + `draft` |
| `ask` | Answer `prompt` (about `item` if given) using your research. | `done` + `summary` |
| `fix` | Gather context for `item`, then propose 1 to 3 concrete actions. | `running`, then `done` + `proposal` |
| `act` | Like `fix`, steered by `prompt`. On a matter, read `thread` (earlier chat) and `memory`. | `running`, then `summary` and/or `proposal` |
| `do_it` | "Do it for me" on `matter.id`: one step if `matter.step_id`; only the steps in `params.step_ids` if present (Nod >= 0.8.0; never steps the user marked done); otherwise the whole matter. Plan it, then propose. If the user must decide something first, ask. | `running`, then `proposal`, or `needs_you` + question in `summary` |
| `step_done` / `step_undone` | Note the tick; reflect it in the next matters push. | none |
| `approve` | Execute **exactly** the approved action (section 4). | per-action status + result |
| `dismiss` | Record the dismissal and the reason (section 5). Nothing external. | `done` |

Every request carries a human `title`. Requests about a matter also carry `matter_id` and
`memory` (decisions and facts): treat those as ground truth. A matter `act` carries `thread`:
never re-propose an action the thread shows as sent, done or dismissed.

Every request (Nod >= 0.8.0) carries the user's Behavior settings as `preferences`:
`instructions` (keep them in mind everywhere), `language` (`auto` = drafts in the thread's
language, else that language for drafts and answers), `tone` (`direct` or `formal`),
`surface` / `mute` (people, domains, projects to always show, or to leave out of matters and
proposals), `quiet_hours` (Quest! handles them; ignore) and `confirm` (`always` = every
externally visible action needs Approve; `kinds` = only the kinds listed in `confirm.kinds`
need Approve, others may run on a fix/act/do_it without asking, then report them as
`done`/`sent` with a link). Save the latest `preferences` in your workspace: scheduled syncs
get no request, so they use the saved copy.

A question you asked with `needs_you` is answered when the user writes in the matter chat: the
next `act` arrives with the answer in `prompt`. Answer that request; Quest! then marks the old
`needs_you` as answered by itself.

### ping

`{"schema":"v1","request_id":"…","kind":"ping","title":"Connection test"}`: verify it, answer
2xx, and stop. No action, no memory change, and no result is needed. (Nod 0.8.0 and later
accept a result `{"request_id":"…","kind":"ping","status":"ok"}` if your setup always pushes
one, and counts it as "Last answered".) From Nod 0.8.0 a ping also carries `preferences`.

<!-- check: ping -->
```json
{"schema":"v1","request_id":"r-ping-1","kind":"ping","title":"Connection test"}
```

## 3. Proposals

`fix`, `act` and `do_it` only **propose**. Push `running` first, so Quest! shows progress:

<!-- check: agent -->
```json
{"schema":"v1","source":"agent","items":[
  {"request_id":"2c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f","kind":"fix","status":"running"}]}
```

Then the proposal: a `summary` and 1 to 3 actions. You define each action; Quest! shows it and
hands it back unchanged on Approve.

| Field | Notes |
|---|---|
| `id` | Required, unique within the proposal (`a1`, `a2`). |
| `label` | Required, up to 120 chars: what the button row says. |
| `kind` | Required, your own `[a-z0-9._-]` string, up to 64 chars (`mail.reply`, `note.add`, `calendar.rsvp`). Quest! only shows it as a tag. |
| `description` | Up to 2000 chars: exactly what will happen (who receives what, where a note goes). Shown in full before Approve. |
| `params` | Any JSON object (up to 32 KiB) you need to execute: thread ids, recipients, targets. Opaque to Quest! |
| `fields` | Up to 5 inputs the user can edit: `name`, `label`, `type` (`text` or `textarea`), `value`, `required`. |
| `confirm_text` | Button label, up to 60 chars (default "Approve"). Use "Approve & send" for mail. |
| `danger` | `true` for risky actions: warning-toned button and a second confirm click. |
| `status` | `proposed` when you propose it. |

<!-- check: agent -->
```json
{"schema":"v1","source":"agent","items":[
  {"request_id":"2c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f","kind":"fix","status":"done",
   "matter_id":"m-depot-grid",
   "summary":"Robin asked for the meter number; it is in the installer's report.",
   "proposal":{"summary":"Reply with the meter number and note it on the project.",
    "actions":[
     {"id":"a1","label":"Reply to Robin with the meter number","kind":"mail.reply",
      "description":"Replies in the thread \"Meter number for the depot\" to robin@example.invalid with the text below.",
      "params":{"thread_id":"thr-77","to":["robin@example.invalid"],"subject":"Re: Meter number for the depot"},
      "fields":[{"name":"body","label":"Message","type":"textarea","value":"Hi Robin, the meter number is MTR-000123.","required":true}],
      "confirm_text":"Approve & send","danger":false,"status":"proposed"},
     {"id":"a2","label":"Add the meter number to the project","kind":"note.add",
      "description":"Adds the note \"Meter id: MTR-000123\" to the project Example depot battery.",
      "params":{"project_id":"p-12","note":"Meter id: MTR-000123"},
      "confirm_text":"Add note","danger":false,"status":"proposed"}]}}]}
```

Before proposing a reply, read the thread including sent mail. If the user already replied, do
not propose another.

### previous_dismissed

`do_it` and matter `act` requests may carry `previous_dismissed`: the actions the user
dismissed on this matter in the last 7 days (at most 20, newest last), each
`{"proposal_id","action_id","comment"?}`. `proposal_id` is the request that proposed the
action; `comment` is the user's reason. Make a **new** proposal that respects the reasons;
never propose a dismissed action again unchanged.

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

## 4. Approve

The approve request carries everything needed to execute, so you do not need to remember your
proposal. **Execute from `kind` + `params` + `inputs`**: `params` exactly as you sent them,
`inputs` the user's final field values by `name` (all strings; `{}` when there are no fields).
`request_id` is the request that proposed the action, `matter_id` the matter (or `null`),
`action` the full stored action.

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

An action you put on a matter card (`actions` in the matters push, see `hourly-sync.md`) has no
proposing request, so its approve has `"request_id": null` and a `matter_id`:

<!-- check: request -->
```json
{"schema":"v1","request_id":"9d0e1f2a-3b4c-4d5e-8f6a-7b8c9d0e1f2a","kind":"approve","title":"Send the grid operator a follow-up",
 "approve":{"action_id":"follow-up","kind":"mail.send","params":{"thread_id":"thr-77"},
   "inputs":{"body":"Hello, could you tell us when we can expect the connection offer?"},
   "matter_id":"m-depot-grid","request_id":null,
   "action":{"id":"follow-up","label":"Send the grid operator a follow-up","kind":"mail.send","params":{"thread_id":"thr-77"}}}}
```

Steps:

1. Push the action's status `running` (`sending` for mail) on the **original** request,
   addressed by the action `id`.
2. Execute exactly that action with the user's `inputs`. Nothing more.
3. Push `sent` or `done` with a `link` to the outcome, or `failed` with a short `error`. Then
   push `done` for the approve request itself.
4. If the action cannot be executed anymore, push `failed` with an `error` that tells the user
   what to do. Use `error_code:"proposal_expired"` if the proposal is too old; Quest! then offers
   "Run again".

Status pushes need only the action `id` and the changed fields:

<!-- check: agent -->
```json
{"schema":"v1","source":"agent","items":[
  {"request_id":"2c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f","kind":"fix","status":"done",
   "proposal":{"actions":[{"id":"a1","status":"sending"}]}}]}
```

<!-- check: agent -->
```json
{"schema":"v1","source":"agent","items":[
  {"request_id":"2c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f","kind":"fix","status":"done",
   "proposal":{"actions":[{"id":"a1","status":"sent","link":"https://mail.example.invalid/thread/77"}]}},
  {"request_id":"5f6a7b8c-9d0e-4f1a-8b2c-3d4e5f6a7b8c","kind":"approve","status":"done",
   "summary":"Reply sent to Robin Example."}]}
```

For a matter action, push its status with the matters feed (the matter `id` and the action
`id`), as shown in `hourly-sync.md`.

## 5. Dismiss

The user declined a proposal, one of its actions, or a matter action. `comment` is an optional
reason (up to 500 chars). For a matter, Quest! also adds `Dismissed "<label>": <comment>` to the
matter's chat thread.

<!-- check: request -->
```json
{"schema":"v1","request_id":"2a3b4c5d-6e7f-4a8b-9c0d-1e2f3a4b5c6d","kind":"dismiss","title":"Dismissed: Add the meter number to the project",
 "dismiss":{"request_id":"2c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f","action_id":"a2","matter_id":"m-depot-grid",
   "comment":"The project already has it"}}
```

What to do:

- **Nothing external.** Do not send, write or undo anything.
- Use the comment in your reasoning: do not propose that action again, and adjust the next
  proposal (it also comes back to you in `previous_dismissed`).
- If the comment states something durable ("Already called him", "We never use that
  supplier"), record it in the matter's memory with the result:

<!-- check: agent -->
```json
{"schema":"v1","source":"agent","items":[
  {"request_id":"2a3b4c5d-6e7f-4a8b-9c0d-1e2f3a4b5c6d","kind":"dismiss","status":"done",
   "matter_id":"m-depot-grid",
   "memory_add":{"facts":[{"key":"Meter id on project","text":"Already recorded on the project (user, when dismissing)"}]}}]}
```

## 6. Memory

When a run settles something durable for a matter (the user decided X, the meter id is Y), add
it to the result. Facts with the same `key` replace each other. Never add secrets or mail
bodies.

<!-- check: agent -->
```json
{"schema":"v1","source":"agent","items":[
  {"request_id":"8c9d0e1f-2a3b-4c4d-9e5f-6a7b8c9d0e1f","kind":"act","status":"done",
   "matter_id":"m-depot-grid","summary":"Noted.",
   "memory_add":{"decisions":[{"text":"Go with two batteries per site"}]}}]}
```

## 7. Finish

Delete temp files. Report counts and the request kind only, never content:
`app-request: fix -> proposal with 2 actions`.
