# Routine: app-requests

**Trigger:** webhook. Nod POSTs every user request to this routine's webhook URL.
**Goal:** verify the request, answer it, and push the result back to Nod.
**Runs as:** {{AGENT_NAME}}. This is the only routine that may make externally visible
changes, and only for `approve`.

Each run receives one request: the raw body and the headers. Runs are stateless. Everything
you need is in the request (the item, the matter's memory, the chat thread, and on approve the
full action).

## 1. Verify (always first)

Use the shared secret from the bot's secret store (named `NOD_WEBHOOK_SECRET` in `SETUP.md`).
Never print it or write it to a file.

1. Read the header `X-Nod-Signature` (older Nod versions send only `X-Daily-Signature`, with
   the same value): `t=<unix seconds>,v1=<hex>`.
2. Reject the request if `|now - t| > 300` seconds.
3. Compute `HMAC-SHA256(key = the secret's text as UTF-8, message = "<t>." + raw body bytes)`
   as lowercase hex and compare it to `v1` in constant time. Use the **raw** body, not
   re-serialized JSON. (Python and TypeScript code is in `docs/agent-protocol.md`, section 2.2.)
4. If verification fails, stop: no action, no result.
5. If you connected Nod in **header** mode instead, compare that header's value in constant
   time.
6. Dedupe: if you already handled this `request_id` (keep a small list of recent ids in your
   workspace), stop. Retries deliver the same request again.

The webhook should answer 2xx as soon as the request is accepted; do the work afterwards.

## 2. Handle by `kind`

Push every result with `nod ingest agent <file> --json` on the Mac (temp file mode 600,
deleted afterwards). A result names the request's `request_id` and `kind`.

| kind | What to do | Result |
|---|---|---|
| `ping` | Nothing. "Test connection" in Nod. | none |
| `sync` | Push `running`, run the `hourly-sync` steps, then `done` (or `failed` + `error`). | `running`, then `done` |
| `mark_read` / `mark_unread` | Set the read state of `mail_ids` in the mailbox. This mirrors the user's own click, so no approval is needed. | `done` / `failed` |
| `draft_reply` | Read the thread (`thread_id`, `mail_id`) including sent mail. Write a reply **in the thread's language**, following `instruction` if given. Never send. | `done` + `draft` |
| `ask` | Answer `prompt` (about `item` if given) using your research. | `done` + `summary` (+ optional hint `actions`) |
| `fix` | Gather context for `item`, then propose 1 to 3 concrete actions. | `running`, then `done` + `proposal` |
| `act` | Like `fix`, steered by `prompt`. On a matter, read `thread` (earlier chat) and `memory`. | `running`, then `summary` and/or `proposal` |
| `do_it` | "Do it for me" on `matter.id` (one step if `matter.step_id`). Plan it, then propose. If the user must decide something first, ask. | `running`, then `proposal`, or `needs_you` + question in `summary` |
| `step_done` / `step_undone` | Note the tick; reflect it in the next matters push. | none |
| `approve` | Execute **exactly** the approved action (below). | per-action status + result |
| `dismiss` | Mark the proposal or action dismissed. Do nothing else. Note the optional `comment` (the user's reason). | `done` |

Every request carries a human `title`. Requests about a matter also carry `matter_id` and
`memory` (decisions and facts): treat those as ground truth. A matter `act` carries `thread`:
never re-propose an action the thread shows as sent, done or dismissed. `do_it` and matter
`act` requests may carry `previous_dismissed` (recently dismissed actions with the user's
reasons): make a new proposal that respects them.

A question you asked with `needs_you` is answered when the user writes in the matter chat: the
next `act` arrives with the answer in `prompt`. Answer that request; Nod then marks the old
`needs_you` as answered by itself.

### Proposals

Each action says exactly what will happen, in a form the user can check before approving: who
receives what, with which text, where a note goes. Before proposing a reply, check the thread's
sent mail; if the user already replied, do not propose another.

Nod 0.5.3 and later: actions are agent-defined: `id`, `label`, `kind` (your own string such as
`mail.reply`), `description`, opaque `params`, editable `fields` (for example the mail body),
`confirm_text` ("Approve & send"), `danger`. See `docs/agent-protocol.md` section 6. Older Nod
versions accept the legacy shape (`action_id`, `type`, `title`, `preview`, `editable_text`,
`exec`).

<!-- check: agent -->
```json
{"schema":"v1","source":"agent","items":[
  {"request_id":"2c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f","kind":"fix","status":"running"}]}
```

### Approve

The approve request contains everything needed to execute: the action's `kind` and `params`
as you sent them, the user's final field values in `inputs` (Nod 0.5.3 and later; older
versions send `edited_text`), the original `request_id`, the `matter_id`, and the full stored
`action`. You do not need to remember your proposal.

1. Push the action's status `running` (`sending` for mail) on the **original** request.
2. Execute exactly that action, using the user's edited text.
3. Push `sent` or `done` with a `link` to the result (the sent thread, the note), or `failed`
   with a short `error`. Then push `done` for the approve request itself.
4. If the action is unknown or cannot be executed anymore, push `failed` with an `error` that
   tells the user what to do. Use `error_code:"proposal_expired"` if the proposal is too old;
   Nod then offers "Run again".

<!-- check: agent -->
```json
{"schema":"v1","source":"agent","items":[
  {"request_id":"2c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f","kind":"fix","status":"done",
   "link":"https://mail.example.invalid/thread/77",
   "proposal":{"actions":[{"action_id":"a1","status":"sent","link":"https://mail.example.invalid/thread/77"}]}},
  {"request_id":"6a7b8c9d-0e1f-4a2b-9c3d-4e5f6a7b8c9d","kind":"approve","status":"done",
   "summary":"Reply sent to Robin Example."}]}
```

### Memory

When a run settles something durable for a matter (the user decided X, the meter id is Y), add
it to the result. Never add secrets or mail bodies.

<!-- check: agent -->
```json
{"schema":"v1","source":"agent","items":[
  {"request_id":"8c9d0e1f-2a3b-4c4d-9e5f-6a7b8c9d0e1f","kind":"act","status":"done",
   "matter_id":"m-depot-grid","summary":"Noted.",
   "memory_add":{"decisions":[{"text":"Go with two batteries per site"}]}}]}
```

## 3. Finish

Delete temp files. Report counts and the request kind only, never content:
`app-request: fix -> proposal with 2 actions`.
