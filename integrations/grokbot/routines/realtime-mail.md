# Routine: realtime-mail

**Trigger:** a new mail arrives in the user's inbox (the mail connector's "new mail" trigger).
**Goal:** Quest! shows the new mail within a minute, and any matter it changes is up to date.
**Runs as:** {{AGENT_NAME}}, read-only against mail.

## Steps

1. **Fetch** the new message and its thread with the mail connector: ids, sender, recipients,
   subject, date, labels, snippet, and the plain-text body (cut to about 4000 characters).
   Also fetch the sent messages of that thread, to know whether the user has already replied.
2. **Map** each message to a Quest! mail item:
   - `id` = message id, `thread_id` = thread id
   - `from` = `{"name","email"}` parsed from "Name <address>", `to` = recipient list
   - `subject` (empty: `"(no subject)"`), `snippet`, `date` (RFC 3339 UTC)
   - `unread` / `starred` from the provider's flags; `labels` = the remaining labels
   - `body_text` = the plain-text body, with HTML entities decoded
   - `needs_reply`: `false` for newsletters, notifications, no-reply senders, promotions and
     mail from {{USER_EMAIL}}. For a real person: `true` if the body or subject asks a question
     or makes a request, otherwise `false`. Send `needs_reply` only together with `body_text`.
3. **Push** with `mode:"merge"`: write the JSON to a private temp file on the Mac (mode 600),
   run `nod ingest mail <file> --json`, check the receipt, then delete the file.
4. **Matters:** decide whether this mail changes a matter.
   - It belongs to an existing matter (same thread, same counterpart, same project): update
     that matter's `status`, `next_steps`, `waiting_on`, `blocking`, `updated_at` and add the
     thread to `sources` if it is new.
   - It starts something the user must act on: add a new matter (stable `m-<slug>` id) with a
     concrete next step, and a `do_it` offer if you can handle it (for example "Draft a reply
     confirming the date").
   - Otherwise (FYI, newsletter, notification): no matter change.
   Push the **whole** current matter set with `nod ingest matters` and `mode:"replace"`. Keep
   your last pushed set in your workspace so you can edit it instead of rebuilding it.
5. **Memory:** if the mail settles something durable for a matter (a confirmed date, an id, a
   contact's role), add it with `nod ingest memory` (facts with a `key` replace older ones).
6. **Clean up:** delete raw connector outputs and temp files. Report counts only:
   `mail: 1 new (thread 3 messages), matters: 1 updated`.

## Never

- Send, label, archive, delete or mark mail in this routine. It is read-only.
- Copy the mail body into a matter, memory or your report.
