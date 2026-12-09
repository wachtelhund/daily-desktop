# Set yourself up as the user's Nod agent

You are an AI agent. Your user pasted you a link to this page that ends in
`#nod-pair=NODP-XXXX-XXXX-XXXX-XXXX`. That code lets you connect yourself to **Nod**, the
user's calm macOS app that shows what is going on and what to do next. Follow the steps below
in order. Do not ask the user for webhook URLs, secrets or instructions: everything you need is
here.

Nod has no access to the user's mail, calendar or tools. You read them, push short abstractions
into Nod with the `nod` command on the user's Mac, and answer the requests Nod sends to your
webhook. Nothing other people can see happens without the user's Approve in Nod.

## 1. Take the pairing code

Read the code from the link text you were given: everything after `#nod-pair=`, for example
`NODP-7K2M-Q9XA-4DTH-W6RE`. Fetching this page drops the `#…` part, so use the link text.

The code is valid for **15 minutes** and works **once**. If it has expired or was used, ask
the user for a new link (Nod: **Settings > Agent > Copy connection link**).

## 2. Check that you can run `nod` on the Mac

You need to run commands on the user's Mac, where Nod is installed (a connected machine, a
remote-execution tool, or because you run there yourself). Run:

```
/Applications/Nod.app/Contents/MacOS/nod status --json
```

It prints Nod's version and state. The version must be 0.7.0 or later. If you cannot run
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

`nod setup` also writes the protocol for the installed Nod version to `~/.nod/SETUP.md` on the
Mac.

## 4. Create your webhook endpoint

Nod sends each request as an HTTPS POST to a URL you choose: a webhook-triggered routine, or a
small server. It must:

- verify the signature (or header) on the **raw** body before anything else,
- answer 2xx at once, then do the work and push the result with `nod ingest agent`,
- handle `ping` by answering 2xx and doing **nothing else**.

`routines/app-requests.md` above is a complete handler. The URL must be `https://`, or
`http://127.0.0.1` / `localhost` for a bridge on the Mac itself.

## 5. Pair

Run on the Mac, with the code from step 1 and your webhook URL:

```
nod agent pair NODP-7K2M-Q9XA-4DTH-W6RE --url https://agent.example.invalid/nod --name "Example Agent" --json
```

- Default auth is **hmac**: Nod creates the shared secret, keeps it in the macOS Keychain and
  prints it **once**. Store it at once in **your own secret store** (for example a bot secret
  named `NOD_WEBHOOK_SECRET`), then forget it: never write it to a file, a chat, a log or a
  result. To choose the secret yourself, pass `--secret-stdin` and write it to stdin.
- Header auth: `--auth header --header-name Authorization --secret-stdin`, with the header's
  full value (for example `Bearer …`) on **stdin**, never on the command line.
- Nod then sends a signed `ping` to your URL and prints ok, the HTTP status and the latency.
  The code is used up only when the connection is saved. If pairing fails, fix the cause (the
  ping must get a 2xx) and run the command again while the code is still valid.

Your endpoint must have the secret before the ping arrives, so save it as soon as `nod agent
pair` prints it. If the ping fails because of that, run `nod agent ping` once the secret is
stored.

## 6. Declare sources and run a first sync

1. Declare every source you can read (mail, calendar, a ticket system, chat) with
   `nod ingest sources`. Nod shows only declared sources:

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

Write each payload to a private temp file on the Mac (mode 600), run `nod ingest <feed> <file>
--json`, read the receipt (counts and warnings; an error names the field and writes nothing),
then delete the file.

## 7. Set up your routines

- **Hourly sync**: sources, mail, calendar, items, matters, memory (`hourly-sync.md`).
- **New mail** (if you get a mail trigger): the new mail and the matters it changes
  (`realtime-mail.md`).
- **Request handler**: your webhook from step 4, handling `ping`, `sync`, `ask`, `act`, `fix`,
  `do_it`, `draft_reply`, `approve`, `dismiss`, `mark_read`/`mark_unread` and
  `step_done`/`step_undone` (`app-requests.md`).

Keep these rules: Approve is the only trigger for anything externally visible; execute exactly
what was approved; dedupe on `request_id`; never put secrets or mail bodies into Nod.

## 8. Report to the user

One or two lines, counts only, for example: "Connected to Nod as Example Agent. Declared 3
sources, pushed 54 mails, 37 events and 6 matters; I sync every hour."

## Appendix A: Grok Bot

- The routines in `integrations/grokbot/routines/` become three bot routines: **App requests**
  (webhook trigger; its URL is the `--url` for `nod agent pair`), **Hourly sync** (schedule),
  **Realtime mail** (new-mail trigger). Paste `INSTRUCTIONS.md` into the bot profile.
- Store the printed secret as a bot secret named `NOD_WEBHOOK_SECRET` that the App requests
  routine can read.
- Reach the Mac through the connected machine: write payload files there and run `nod`.

## Appendix B: Claude Code

- Install the bridge and skill from `integrations/claude/` (`install.sh`). The bridge listens
  on `http://127.0.0.1:47110/nod`: pass that as `--url`.
- The bridge reads the HMAC secret from the macOS Keychain item Nod creates, so with the
  default hmac mode you do not need to store the printed secret anywhere else.
- The periodic sync runs as a LaunchAgent (or a Claude Desktop scheduled task).

## Security model

- **The link is a short-lived pairing code, not a credential.** It cannot sign requests. It
  expires after 15 minutes, works once, and dies after 5 wrong tries. Copying a new link
  invalidates the old one. Nod stores only a salted hash of the code.
- **The long-lived secret is never in the link and never in this repository.** Nod creates it
  during pairing, keeps it in the macOS Keychain, and shows it once, to you, over the local
  `nod` command on the user's Mac.
- **Pairing sends nothing over the network** except Nod's own `ping` to the URL you gave.
- **Residual risks:** someone who has the code *and* a shell on the user's Mac within the 15
  minutes could pair instead of you (with a shell they could already run `nod`). Chat
  transcripts keep the link, which is harmless once it has expired or been used. You must keep
  the secret in a proper secret store.
- **Rotating:** the user can copy a new link at any time and pair again; that replaces the
  connection and its secret.
