# Connect a Grok Bot agent to Quest!

**The easy way (Nod >= 0.7.0):** in Quest!, press **Copy connection link** (onboarding or
Settings > Agent) and paste the link to your bot. The bot reads `docs/agent-setup.md`, pairs
itself with `nod agent pair`, stores the secret and sets up the routines below. The link is
valid for 15 minutes and works once. The steps below are the manual way.

This sets up a Grok Bot as your Quest! agent. You need Quest! on your Mac (see `docs/INSTALL.md`)
and a Grok Bot workspace where you can add connectors, a machine and routines. Wherever you
see `{{AGENT_NAME}}` (your bot's name) or `{{USER_EMAIL}}` (your mail address), fill in your
own values.

## 1. Connectors (read access)

Connect in the bot workspace:

- **Mail** (for example Gmail): read messages and threads, including sent mail. Sending and
  changing read state are only used by approved actions and `mark_read` requests.
- **Calendar** (for example Google Calendar): list calendars and events.
- Optional: your **project tool**, **code hosting** and **chat**, read-only. The bot only
  writes to them from an action you approved.

## 2. The Mac as a machine

The bot reaches Quest! by running `nod` on your Mac.

1. Connect the Mac where Quest! runs as a **machine** in the bot workspace, so the bot can run
   commands there and copy files into your home folder.
2. Check from the bot: `/Applications/Nod.app/Contents/MacOS/nod status --json` should print
   Quest!'s version and sources.
3. On the Mac, make mail and calendar come from the agent:
   `nod sources enable mail --provider agent-bridge` and
   `nod sources enable calendar --provider agent-bridge`.
4. Nothing to configure per source: the bot declares its sources itself (Nod >= 0.6.0), and
   Settings > Sources shows them with status and counts. Until it has, Quest! says "Your agent
   hasn't declared any sources yet".
5. Tell Quest! your own address so it never offers a reply you already sent:
   `nod sources configure mail --me {{USER_EMAIL}}`.
6. Run `nod setup` once: it writes `~/.nod/SETUP.md`, the protocol for your installed Quest!
   version, which the bot can read.

## 3. The bot profile

1. Paste `INSTRUCTIONS.md` into the bot's profile, with your placeholders filled in.
2. Attach `docs/agent-protocol.md` as a knowledge file.

## 4. Routines

Create three routines and paste each file as the routine's instructions:

| Routine | Trigger | File |
|---|---|---|
| Realtime mail | New mail in the inbox | `routines/realtime-mail.md` |
| Hourly sync | Every hour | `routines/hourly-sync.md` |
| App requests | Webhook | `routines/app-requests.md` |

The **App requests** routine gives you a webhook URL. Treat it like a password: anyone who has
it can send requests to the routine (the signature check stops them, but keep it private).

## 5. Connect Quest! to the routine

1. In Quest!, open the onboarding (first start) or **Settings > Agent**.
2. Name: `{{AGENT_NAME}}`. URL: the App requests routine's webhook URL.
3. Auth: **HMAC**. Click **Generate HMAC secret** and copy it. Quest! keeps it in your Keychain
   and shows it only this once.
4. In the bot workspace, store the secret as a secret named `NOD_WEBHOOK_SECRET` that the App
   requests routine can read. Never paste it into the routine's text, a chat or a file.
5. Click **Test connection** in Quest! The routine receives a `ping`, answers 2xx and does
   nothing else. Quest! shows "ok", the HTTP status and the latency.

From the command line (Nod >= 0.6.0) instead:
`nod agent connect --url <webhook url> --auth hmac --secret-stdin`, then `nod agent ping`.

## 6. First run

1. Run **Hourly sync** once by hand.
2. On the Mac: `nod status` should show mail and calendar as ok, with counts and a recent
   last ingest. Quest!'s home ("Ongoing") shows the bot's matters.
3. In Quest!, open a matter and press **Do it for me**, or type an instruction in its chat. The
   activity tray shows the request; the bot answers with a proposal you approve or dismiss.

## Troubleshooting

- `nod agent status`: connection configured, secret present, outbox depth, last delivery.
- `nod agent outbox`: requests waiting or retrying. Quest! retries with backoff up to 5 minutes
  and keeps requests across restarts.
- An ingest error names the field (`items[3].date: …`) and writes nothing; fix the payload
  and push again.
- Sources turn stale after 6 hours without a push: check that the hourly routine runs.
