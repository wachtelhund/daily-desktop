# Quest!

A calm macOS app that shows what is going on in your day and what to do next. Quest! itself has
no access to your mail, calendar or tools: your own AI agent reads them, pushes short summaries
("matters") into the app, and answers when you ask it to fix, draft or do something. Nothing
other people can see happens without your Approve.

Quest! runs on Apple silicon Macs with macOS 14 or later. It is one local app: no server, no
account. Two looks are built in, **Classic** (the default) and **Quest**, under
**Settings > Appearance**.

## Get started

- **Install:** [`docs/INSTALL.md`](docs/INSTALL.md).
- **Connect your agent:** in the app, press **Copy connection link** and paste the link to your
  agent. The agent follows [`docs/agent-setup.md`](docs/agent-setup.md).
- **Ready-made agents:** [Claude Code](integrations/claude/README.md) on your own Mac, or a
  [Grok Bot](integrations/grokbot/SETUP.md).
- **Write your own agent:** [`docs/agent-protocol.md`](docs/agent-protocol.md).

## About the name

Quest! was called Nod (and before that, Daily) until 0.8.x. Only the visible name changed: the
`nod` command, `~/.nod`, the agent protocol and the updater's file names stay as they were, so
installed copies and connected agents keep working. See [`docs/NAMING.md`](docs/NAMING.md).

## Building

A Rust workspace (iced UI). `cargo build` builds the app; `scripts/gate.sh` runs every check
(format, lints, tests, English and calm-style checks, URL and secret scans).
See [`ARCHITECTURE.md`](ARCHITECTURE.md).

Third-party fonts and their licenses: [`docs/THIRD-PARTY.md`](docs/THIRD-PARTY.md).
