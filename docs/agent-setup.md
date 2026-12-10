# Set yourself up as the user's Quest! agent

You are an AI agent. Your user pasted you a link to this page that ends in
`#nod-pair=NODP-XXXX-XXXX-XXXX-XXXX`. That code lets you connect yourself to **Quest!**, the
user's calm macOS app that shows what is going on and what to do next. Follow the steps below
in order. Do not ask the user for webhook URLs, secrets or instructions: everything you need is
here.

Quest! has no access to the user's mail, calendar or tools. You read them, push short abstractions
into Quest! with the `nod` command on the user's Mac, and answer the requests Quest! sends to your
webhook. Nothing other people can see happens without the user's Approve in Quest!

**About the name:** Quest! was called Nod before 0.9.0. Only the visible name changed. The
`nod` command, `~/.nod`, the `X-Nod-Signature` header, the `nod` MCP server, the Keychain item
and the feeds keep the name `nod`, and notes like "Nod >= 0.7.0" mean that app version.

## 1. Take the pairing code

Read the code from the link text you were given: everything after `#nod-pair=`, for example
`NODP-7K2M-Q9XA-4DTH-W6RE`. Fetching this page drops the `#…` part, so use the link text.

The code is valid for **15 minutes** and works **once**. If it has expired or was used, ask
the user for a new link (Quest!: **Settings > Agent > Copy connection link**).

## 2. Check that you can run `nod` on the Mac

You need to run commands on the user's Mac, where Quest! is installed (a connected machine, a
remote-execution tool, or because you run there yourself). Run:

```
/Applications/Nod.app/Contents/MacOS/nod status --json
```

It prints Quest!'s version and state. The version must be 0.7.0 or later. If you cannot run
commands on the Mac, stop and tell the user in one line what to connect, for example: "Connect
your Mac as a machine in my workspace, then send me the link again."

Below, `nod` means `/Applications/Nod.app/Contents/MacOS/nod`.

## 3. Read the protocol and your templates

- The protocol: every payload, request kind and safety rule:
  https://raw.githubusercontent.com/wachtelhund/daily-desktop/main/docs/agent-protocol.md
- Routine templates (Grok Bot, and a good model for any hosted agent):
  - https://raw.githubusercontent.com/wachtelhund/daily-desktop/main/integrations/grokbot/INSTRUCTIONS.md
  - https://raw.githubusercontent.com/wachtelhund/daily-desktop/main/integrations/grokbot/routines/app-requests.md
  - https://raw.githubusercontent.com/wachtelhund/daily-desktop/main/integrations/grokbot/routines/hourly-sync.md
  - https://raw.githubusercontent.com/wachtelhund/daily-desktop/main/integrations/grokbot/routines/realtime-mail.md
- Claude Code (a local bridge and a skill):
  - https://raw.githubusercontent.com/wachtelhund/daily-desktop/main/integrations/claude/README.md
  - https://raw.githubusercontent.com/wachtelhund/daily-desktop/main/integrations/claude/skill/nod/SKILL.md

`nod setup` also writes the protocol for the installed Quest! version to `~/.nod/SETUP.md` on the
Mac.

## 4. Create your webhook endpoint

Quest! sends each request as an HTTPS POST to a URL you choose: a webhook-triggered routine, or a
small server. It must:

- verify the signature (or header) on the **raw** body before anything else,
- answer 2xx at once, then do the work and push the result with `nod ingest agent`,
- handle `ping` by answering 2xx and doing **nothing else**.

Every result you push needs `request_id`, `kind` (the request's kind) and **`status`**, one of
`pending`, `running`, `done`, `failed`, `ok`, `error`, `needs_you`. Put them inside each item;
the envelope holds only `schema`, `source` and `items`. Write `summary` in Markdown (`format`
defaults to `"markdown"` from Nod 0.8.2; `"text"` and sanitized `"html"` also work):

<!-- check: agent -->
```json
{"schema":"v1","source":"agent","items":[
  {"request_id":"2c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f","kind":"do_it","status":"needs_you",
   "matter_id":"m-quote-acme",
   "summary":"Drafted the follow-up. Approve to send it."}]}
```

`routines/app-requests.md` above is a complete handler. The URL must be `https://`, or
`http://127.0.0.1` / `localhost` for a bridge on the Mac itself.

## 5. Pair

Run on the Mac with `--code-stdin`: the code from step 1 (or the whole link) goes on **stdin,
line 1**, never on the command line, where other processes could see it. Pairing saves the
connection, uses up the code, then sends one signed `ping` to your URL.

**Best: choose the secret yourself** and store it in your secret store first (for example a bot
secret named `NOD_WEBHOOK_SECRET`), so your endpoint can verify the ping right away. Generate
32 random bytes as hex and give them on **stdin, line 2**:

```
nod agent pair --code-stdin --secret-stdin --url https://agent.example.invalid/nod --name "Example Agent" --json < pair-input
```

where `pair-input` is a mode-600 temp file with two lines: the code, then the secret. (Or pipe
them with the shell's built-in `printf '%s\n%s\n' "$CODE" "$SECRET" | nod agent pair …`,
which keeps both out of the process list.) Delete the file right after.

**Or let Quest! generate it:** leave out `--secret-stdin` and give only the code on stdin:
`printf '%s\n' "$CODE" | nod agent pair --code-stdin --url … --json`. Quest! keeps the secret in the macOS
Keychain and prints it **once**, in the `secret` field of the output. Store it in your secret
store at once, then run `nod agent ping`: the first ping went out before you had the secret,
so it fails verification and that is expected.

**Header auth:** `--auth header --header-name Authorization --code-stdin --secret-stdin`, with
the code on line 1 and the header's full value (for example `Bearer …`) on line 2.

The older form with the code as an argument (`nod agent pair <CODE> …`, Nod 0.7.0) still works
but prints a warning; do not use it.

The output (`--json`) looks like this (generated secret shown as `<secret>`):

```
{"paired":true,"agent_name":"Example Agent","auth":"hmac",
 "secret_storage":"Nod keeps the secret in the macOS Keychain",
 "ping":{"ok":true,"http":200,"latency_ms":140},
 "secret":"<secret>","secret_note":"store this HMAC secret in your secret store now; Nod never shows it again"}
```

- `"paired": false` with an `error` means the code was refused (wrong, expired, used, or too
  many tries) or the arguments were wrong. Bad arguments do not cost a try. Ask the user for a
  new link if the code is gone.
- `"paired": true` with `"ping": {"ok": false, …}` means you are connected but your endpoint
  did not answer the ping with a 2xx. Fix the endpoint and run `nod agent ping` until it shows
  ok; no new link is needed.
- Never write the secret to a file you keep, a chat, a log or a result. Delete `pair-input`
  right after pairing.

## 6. Declare sources and run a first sync

1. Declare every source you can read (mail, calendar, a ticket system, chat) with
   `nod ingest sources`. Quest! shows only declared sources:

<!-- check: sources -->
```json
{"schema":"v1","source":"agent","mode":"replace","sources":[
  {"id":"mail","label":"Mail","kind":"mail","icon":"mail","status":"ok","item_count":0,
   "synced_at":"2026-12-09T10:00:00Z"},
  {"id":"calendar","label":"Calendar","kind":"calendar","icon":"calendar","status":"ok","item_count":0,
   "synced_at":"2026-12-09T10:00:00Z"}]}
```

2. Push the data: `nod ingest mail`, `nod ingest calendar`, and `nod ingest items` for other
   sources (formats in `agent-protocol.md` section 3).
3. Push **matters**: one per ongoing thing that needs a decision or a step from the user, with
   a one-line status and concrete next steps. Never copy mail bodies into a matter.

<!-- check: matters -->
```json
{"schema":"v1","source":"agent","mode":"replace","items":[
  {"id":"m-quote-acme","title":"Quote for Acme Example","status":"Draft ready; needs your price check",
   "state":"active","priority":1,
   "next_steps":[{"id":"s1","text":"Check the price on line 3","done":false}],
   "updated_at":"2026-12-09T10:05:00Z",
   "sources":[{"source_id":"mail","id":"msg-2001","label":"Mail: quote request"}]}]}
```

**Closed stays closed.** Once the user closed a matter, keep pushing it with `state:"done"`
and the same `id`, or leave it out. Never push it as active again, and never recreate it under
a new id from the same evidence (the old mail thread, an open todo in a project tool, a merged
pull request). Reopen it only on **new** evidence dated after the close, and then say so: a
`status` starting with `Reopened: <reason>`, or `"reopen": true` on the matter.

**One-tap actions** (Nod >= 0.10.2): a matter may carry `suggested_actions`, up to 4
`{"label","prompt"}` buttons for its Act panel (labels up to 40 characters). Each press reaches
you as an ordinary `act` request with the label, the matter's title and the prompt. Leave it out
and Nod shows defaults for the matter's kind (`agent-protocol.md`, "One-tap actions in Act").

**Rarity** (Nod >= 0.8.2): give each matter a `rarity`, judged against the user's
`preferences`. `legendary` is for the highest stakes for this user (a deadline today, money, a
customer or legal blocked, people or projects in `surface`), at most 1 or 2 at a time. `epic`
is important and needs the user soon, `rare` is worth attention this week, and `common` (the
default) is routine or FYI. Anything in `mute` stays `common`.

Write each payload to a private temp file on the Mac (mode 600), run `nod ingest <feed> <file>
--json`, read the receipt (counts and warnings; an error names the field and writes nothing),
then delete the file.

## 7. Set up your routines

- **Hourly sync**: sources, mail, calendar, items, matters, memory (`hourly-sync.md`).
- **New mail** (if you get a mail trigger): the new mail and the matters it changes
  (`realtime-mail.md`).
- **Request handler**: your webhook from step 4, handling `ping`, `sync`, `ask`, `act`, `fix`,
  `do_it`, `draft_reply`, `approve`, `dismiss`, `mark_read`/`mark_unread` and
  `step_done`/`step_undone` (`app-requests.md`). A `do_it` may carry
  `params.step_ids` (Nod >= 0.8.0): do only those steps of the matter, never the ones the user
  marked done.

Keep these rules: Approve is the only trigger for anything externally visible (unless the
user's `preferences.confirm` allows a kind); execute exactly what was approved; dedupe on
`request_id`; never put secrets or mail bodies into Quest!

Edited drafts (Nod >= 0.10.4): the user may edit an action's text before approving. Then the
approve carries `approve.edited_fields` (the edited fields by `name`, also in `inputs`) and a
plain `approve.note`. If edited fields are present, use them verbatim, never your original
draft.

Every request (Nod >= 0.8.0) carries the user's Behavior settings as `preferences`:
`instructions` (keep them in mind everywhere), `language` (`auto` = drafts in the thread's
language, else that language for drafts and answers), `tone` (`direct` or `formal`),
`surface` / `mute` (people, domains, projects to always show, or to leave out of matters and
proposals), `quiet_hours` (Quest! handles them; ignore) and `confirm` (`always` = every
externally visible action needs Approve; `kinds` = only the kinds listed in `confirm.kinds`
need Approve, others may run on a fix/act/do_it without asking, then report them as
`done`/`sent` with a link). Save the latest `preferences` in your workspace: scheduled syncs
get no request, so they use the saved copy.

## 8. Report to the user

One or two lines, counts only, for example: "Connected to Quest! as Example Agent. Declared 3
sources, pushed 54 mails, 37 events and 6 matters; I sync every hour."

## Appendix A: Grok Bot

- The routines in `integrations/grokbot/routines/` become three bot routines: **App requests**
  (webhook trigger; its URL is the `--url` for `nod agent pair`), **Hourly sync** (schedule),
  **Realtime mail** (new-mail trigger). Paste `INSTRUCTIONS.md` into the bot profile.
- Generate the secret first, store it as a bot secret named `NOD_WEBHOOK_SECRET` that the App
  requests routine can read, then pair with `--code-stdin --secret-stdin` (code and secret as
  two lines from a mode-600 temp file on the Mac that you delete right after). The first ping
  then verifies.
- Reach the Mac through the connected machine: write payload files there and run `nod`.

## Appendix B: Claude Code

- Install the bridge and skill from `integrations/claude/` (`install.sh`). The bridge listens
  on `http://127.0.0.1:47110/nod`: pass that as `--url`.
- The bridge reads the HMAC secret from the macOS Keychain item Quest! creates, so pair in the
  default hmac mode with only `--code-stdin`; the first ping verifies, and you do not need to
  store the printed secret anywhere else.
- The periodic sync runs as a LaunchAgent (or a Claude Desktop scheduled task).

## Security model

- **The link is a short-lived pairing code, not a credential.** It cannot sign requests. It
  expires after 15 minutes, works once, and dies after 5 wrong tries. Copying a new link
  invalidates the old one. Quest! stores only a salted hash of the code.
- **The long-lived secret is never in the link and never in this repository.** Quest! creates it
  during pairing, keeps it in the macOS Keychain, and shows it once, to you, over the local
  `nod` command on the user's Mac.
- **Pairing sends nothing over the network** except Quest!'s own `ping` to the URL you gave.
- **Residual risks:** someone who has the code *and* a shell on the user's Mac within the 15
  minutes could pair instead of you (with a shell they could already run `nod`). Chat
  transcripts keep the link, which is harmless once it has expired or been used. You must keep
  the secret in a proper secret store.
- **Rotating:** the user can copy a new link at any time and pair again; that replaces the
  connection and its secret.
