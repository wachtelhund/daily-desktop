# Routine: hourly-sync

**Trigger:** every hour (and whenever an `app-requests` run receives `kind:"sync"`).
**Goal:** every Nod feed is fresh, and the matter set reflects everything you know, with
proactive proposals.
**Runs as:** {{AGENT_NAME}}, read-only against all sources.

Nod marks a source stale after 6 hours without a push, so never skip more than a few runs.

## 0. Declare sources (Nod >= 0.6.0)

Push the list of sources you deliver with `nod ingest sources <file> --json`,
`mode:"replace"`: one entry per connector (`id`, `label`, `kind`, `icon`, `status`,
`item_count`, `synced_at`, and `error` when a connector fails). Do this at the end of the run
too, with the final counts and statuses. A source you stop delivering disappears from Nod.

## 1. Mail

- Fetch the inbox of the last 7 days (about 50 threads): ids, thread ids, sender, recipients,
  subject, date, labels, snippet.
- Read plain-text bodies only for messages you have not pushed before.
- Compute `needs_reply` as in `realtime-mail.md`, and send it only with `body_text`. Known
  messages are pushed with flags only (`unread`, `starred`, `labels`); Nod keeps fields you
  leave out.
- Messages that were in Nod but left the inbox (archived, deleted) go in `deleted`.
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
the items that matter for the user's matters as generic evidence: `nod ingest items <file>
--json` with the declared `source_id`, each item with `id`, `title`, optional `subtitle`,
`url` (https), `timestamp`, a few `fields` (state, owner, due) and a short plain-text `body`.
Use `mode:"replace"` for the full current set of that source. Use every tool **read-only**.

(Nod < 0.6.0 has no `items` feed; there, a project tool can use the older `arc` feed with the
base URL the user configured in Nod.)

## 4. Matters (the important part)

Rebuild the user's picture of what is going on from all evidence (mail threads, calendar,
issues and pull requests, project tools, chat):

- One matter per real-world thing. Merge evidence; never one matter per mail.
- Keep ids stable across runs (`m-<slug>`), so Nod keeps the user's ticked steps and chat.
- For each matter: `status` (one line, now), `state` (`active`, `waiting`, `blocked`, `done`),
  `priority` (your order), `phase` and `progress` if meaningful, `blocking` / `waiting_on`,
  `next_steps` for the user (mark the ones you can do with `do_it:true`), `due`, `sources`
  (references only), `updated_at`.
- **Proactive proposals:** where you can move a matter forward, add a `do_it` offer with a
  concrete `preview` ("Send the supplier a follow-up asking for the delivery date"). Nothing is
  sent until the user presses Do it for me and then approves your proposal.
- Use each matter's memory (decisions and facts, sent with every request, and shown with
  `nod memory show <matter_id> --json`) as ground truth.
- Matters that are finished get `state:"done"` once; drop them from the set on a later run.
- Push the whole set: `nod ingest matters <file> --json` with `mode:"replace"`.

## 5. Memory

Add durable facts you derived this run (ids, numbers, contacts' roles, confirmed dates) with
`nod ingest memory <file> --json`. Use a `key` per fact so newer values replace older ones.
Never store secrets or mail bodies.

## 6. Finish

- If this run answers a `sync` request: push `status:"done"` for that `request_id` (or
  `failed` with an `error`).
- Delete all temp files and raw connector outputs.
- Report counts only: `mail 54 (3 new), calendar 2 calendars / 37 events, projects 12,
  matters 7 (1 new, 2 updated, 1 done), memory +2 facts`.
