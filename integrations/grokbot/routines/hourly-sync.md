# Routine: hourly-sync

**Trigger:** every hour (and whenever an `app-requests` run receives `kind:"sync"`).
**Goal:** every Quest! feed is fresh, and the matter set reflects everything you know, with
proactive proposals.
**Runs as:** {{AGENT_NAME}}, read-only against all sources.

Quest! marks a source stale after 6 hours without a push, so never skip more than a few runs.

Apply the user's saved `preferences` (the latest copy from any request, see `app-requests.md`):
`instructions`, `surface` (always show those people, domains and projects in matters) and
`mute` (leave them out of matters and proposals).

## 0. Declare sources (Nod >= 0.6.0)

Quest! shows only the sources you declare. Push the list with `nod ingest sources <file> --json`
and `mode:"replace"`, one entry per connector you read. Push it again at the end of the run
with the final counts and statuses. A source you stop listing disappears from Quest!

| Field | Notes |
|---|---|
| `id` | Required, stable, `[a-z0-9._-]{1,40}`. Items and matter refs use it. |
| `label` | Required, up to 40 chars. |
| `kind` | Free text up to 40 chars. `mail` and `calendar` get Quest!'s richer views; anything else the generic one. |
| `icon` | `mail`, `calendar`, `code`, `ticket`, `folder`, `doc`, `chat`, `people`, `bolt` or `dot`. |
| `status` | `ok`, `error` or `stale`. |
| `item_count`, `synced_at` | How many items you delivered, and when you last read the source (RFC 3339). |
| `error` | With `status:"error"`: a short reason, up to 300 chars. Never a token or a credential URL. |
| `url` | Optional `https://` link to the source. |

<!-- check: sources -->
```json
{"schema":"v1","source":"agent","mode":"replace","sources":[
  {"id":"mail","label":"Mail","kind":"mail","icon":"mail","status":"ok","item_count":54,
   "synced_at":"2026-12-09T08:00:00Z"},
  {"id":"calendar","label":"Calendar","kind":"calendar","icon":"calendar","status":"ok","item_count":37,
   "synced_at":"2026-12-09T08:00:00Z"},
  {"id":"tickets","label":"Example Tracker","kind":"tickets","icon":"ticket","status":"ok","item_count":12,
   "synced_at":"2026-12-09T08:01:00Z","url":"https://tracker.example.invalid/org"},
  {"id":"chat","label":"Team chat","kind":"chat","icon":"chat","status":"error","item_count":0,
   "synced_at":"2026-12-09T06:00:00Z","error":"Connector signed out; reconnect it in the bot workspace"}]}
```

## 1. Mail

- Fetch the inbox of the last 7 days (about 50 threads): ids, thread ids, sender, recipients,
  subject, date, labels, snippet.
- Read plain-text bodies only for messages you have not pushed before.
- Compute `needs_reply` as in `realtime-mail.md`, and send it only with `body_text`. Known
  messages are pushed with flags only (`unread`, `starred`, `labels`); Quest! keeps fields you
  leave out.
- Messages that were in Quest! but left the inbox (archived, deleted) go in `deleted`.
- Push: `nod ingest mail <file> --json` with `mode:"merge"`.

## 2. Calendar

- List the user's calendars. Skip noisy ones (holidays, birthdays), and do not add other
  people's shared calendars unless the user asked for them.
- Fetch events from yesterday to 14 days ahead. Recurring events arrive as single occurrences.
- Map: `id` = `<calendar>:<event id>`, `calendar` = calendar name, `title`, `start`/`end`
  (all-day: `YYYY-MM-DD` with `all_day:true`, end exclusive), `location`, `attendees_count`,
  `meeting_url` (https only), `response` (the user's own answer: `accepted`, `tentative`,
  `declined`, `needs_action`, or `organizer`).
- Skip cancelled events.
- Push the whole window: `mode:"replace"` with `window:{"from","to"}`. This also removes
  events deleted inside the window.

## 3. Other sources (optional)

For every other connected tool (ticket system, code host, project tool, documents, chat), push
the items that matter for the user's matters as generic evidence with `nod ingest items <file>
--json`, one push per source. Use every tool **read-only**.

| Field | Notes |
|---|---|
| `source_id` | Top level: a source id you declared. |
| `id` | Required, up to 200 chars, unique within the source. |
| `title` | Required, up to 300 chars. |
| `subtitle` | Optional, up to 300 chars ("repo example-app · Open"). |
| `url` | Optional, `https://` only. |
| `timestamp` | When the item last changed (RFC 3339). |
| `fields` | A few string-to-string pairs (state, owner, due): up to 20, values up to 500 chars. |
| `body` | Optional short plain text, up to 20000 chars. Summarize; never secrets. |

`mode:"replace"` sends the full current set of that source; `mode:"merge"` upserts, with
`deleted:[ids]`.

<!-- check: items -->
```json
{"schema":"v1","source_id":"tickets","mode":"replace","items":[
  {"id":"T-42","title":"Meter export rounds to the wrong unit","subtitle":"Example app · In review",
   "url":"https://tracker.example.invalid/T-42","timestamp":"2026-12-09T07:40:00Z",
   "fields":{"State":"In review","Owner":"Example Person","Due":"2026-12-12"},
   "body":"Readings are exported in Wh instead of kWh. Fix is open for review."},
  {"id":"T-57","title":"Order the transformer for the depot","subtitle":"Example depot battery · Open",
   "url":"https://tracker.example.invalid/T-57","timestamp":"2026-12-08T15:10:00Z",
   "fields":{"State":"Open","Owner":"Alex Example"}}]}
```

(Nod < 0.6.0 has no `items` feed; there, a project tool can use the older `arc` feed with the
base URL the user configured in Quest!.)

## 4. Matters (the important part)

Rebuild the user's picture of what is going on from all evidence (mail threads, calendar,
issues and pull requests, project tools, chat):

- One matter per real-world thing. Merge evidence; never one matter per mail.
- Keep ids stable across runs (`m-<slug>`), so Quest! keeps the user's ticked steps and chat.
- For each matter: `status` (one line, now), `state` (`active`, `waiting`, `blocked`, `done`),
  `priority` (your order), `phase` and `progress` if meaningful, `blocking` / `waiting_on`,
  `next_steps` for the user (mark the ones you can do with `do_it:true`), `due`, `sources`
  (references only), `updated_at`, and
  `rarity` (Nod >= 0.8.2), judged against the user's `preferences`: `legendary` only for the
  highest stakes for this user (deadline today, money, customer or legal blocked, `surface`
  people or projects), at most 1 or 2 at a time; `epic` important and soon; `rare` worth
  attention this week; `common` (default) routine or FYI. Anything in `mute` stays `common`.
- **Proactive proposals:** where you can move a matter forward, add a `do_it` offer with a
  concrete `preview` ("Send the supplier a follow-up asking for the delivery date"). Nothing is
  sent until the user presses Do it for me and then approves your proposal.
- **Ready proposals (Nod >= 0.10.8):** when you already know exactly what to do, push the
  proposal itself after the matters, so the card shows `Review` and the user approves in one
  click: `nod ingest agent <file> --json` with one item per matter, `kind:"do_it"`,
  `status:"needs_you"`, the `matter_id`, a new `request_id` starting with `proactive-`, a short
  `summary` and 1 to 3 `actions` (same shape as proposal actions; `proposal:{summary,actions}`
  works too). Re-pushing the same `request_id` is safe. Once the user dismissed it, that
  `request_id` is ignored: offer something new under a new id. Proposals for unknown, done or
  snoozed matters are ignored. Approve requests then name your `proactive-…` id.
- Use each matter's memory (decisions and facts, sent with every request, and shown with
  `nod memory show <matter_id> --json`) as ground truth.
- `sources` are references to evidence you pushed: `{"source_id","id","label"?}`. Quest! shows
  them as small chips that open the item. Never copy mail bodies or ticket text into a matter.
- **Matter actions** (`actions`, up to 10): concrete one-click actions on the card, in the same
  shape as proposal actions (`id`, `label`, `kind`, `description`, `params`, `fields`,
  `confirm_text`, `danger`). They run only when the user approves; the approve request then
  carries `"request_id": null` and the `matter_id` (see `app-requests.md`). Leaving `actions`
  out keeps the ones Quest! has.
- Matters that are finished get `state:"done"` once; drop them from the set on a later run.
- **Closed stays closed.** Once the user closed a matter, keep pushing it with `state:"done"`
  and the same `id`, or leave it out. Never push it as active again, and never recreate it under
  a new id from the same evidence (the old mail thread, an open todo in a project tool, a merged
  pull request). Reopen it only on **new** evidence dated after the close, and then say so: a
  `status` starting with `Reopened: <reason>`, or `"reopen": true` on the matter.
  A matter is closed when the user closed it in Quest!, marked all its steps done, or approved an
  action that completed it.
- Push the whole set: `nod ingest matters <file> --json` with `mode:"replace"`.

<!-- check: matters -->
```json
{"schema":"v1","source":"agent","mode":"replace","generated_at":"2026-12-09T08:05:00Z",
 "items":[
  {"id":"m-depot-grid","title":"Example depot: grid connection",
   "status":"Grid operator's connection offer is 4 days overdue","state":"waiting","priority":1,
   "phase":"Projecting","progress":0.4,
   "waiting_on":"Example Grid Co",
   "next_steps":[{"id":"s1","text":"Approve the follow-up to the grid operator","done":false,"do_it":true}],
   "do_it":{"label":"Do it for me","preview":"Send the grid operator a follow-up asking for the offer date"},
   "due":"2026-12-15","updated_at":"2026-12-09T08:00:00Z",
   "sources":[{"source_id":"mail","id":"msg-1001","label":"Mail: grid application"},
              {"source_id":"tickets","id":"T-57","label":"Transformer order"}],
   "actions":[{"id":"follow-up","label":"Send the grid operator a follow-up","kind":"mail.send",
     "description":"Sends a short follow-up in the grid application thread, asking for the offer date.",
     "params":{"thread_id":"thr-77"},
     "fields":[{"name":"body","label":"Message","type":"textarea","value":"Hello, could you tell us when we can expect the connection offer?","required":true}],
     "confirm_text":"Approve & send","danger":false,"status":"proposed"}],
   "tags":["grid"]},
  {"id":"m-meter-export","title":"Meter export rounding bug","status":"Fix is in review",
   "state":"waiting","priority":2,"waiting_on":"Example Person (review)",
   "updated_at":"2026-12-09T07:40:00Z",
   "sources":[{"source_id":"tickets","id":"T-42","label":"T-42"}]}]}
```

After you executed an approved matter action, push its status on the matter (with `merge`, the
matter's full fields, and only the action's `id` plus the new status):

<!-- check: matters -->
```json
{"schema":"v1","source":"agent","mode":"merge",
 "items":[
  {"id":"m-depot-grid","title":"Example depot: grid connection",
   "status":"Follow-up sent; waiting for the offer","state":"waiting","priority":1,
   "updated_at":"2026-12-09T09:10:00Z",
   "actions":[{"id":"follow-up","status":"sent","link":"https://mail.example.invalid/thread/77"}]}]}
```

## 5. Memory

Add durable facts you derived this run (ids, numbers, contacts' roles, confirmed dates) with
`nod ingest memory <file> --json`. Use a `key` per fact so newer values replace older ones.
Never store secrets or mail bodies.

## 6. Finish

- If this run answers a `sync` request: push `status:"done"` for that `request_id` (or
  `failed` with an `error`).
- Delete all temp files and raw connector outputs.
- Push the sources list again with the final counts and statuses.
- Report counts only: `mail 54 (3 new), calendar 2 calendars / 37 events, tickets 12,
  matters 7 (1 new, 2 updated, 1 done), memory +2 facts`.
