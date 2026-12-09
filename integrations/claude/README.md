# Quest! with Claude Code as your agent

Quest! shows your day; your agent fetches the data and does the work. This folder makes
**Claude Code** that agent, on your own Mac, with your own Claude login and your own mail,
calendar and other tools. Nothing here holds a key.

Quest! has no built-in source list. Claude declares the sources it can read (for example
Mail, Calendar, and your issue tracker), and Quest!'s Settings and matter chips show exactly
those. Each source shows its status, item count and last sync. Mail and calendar get their
own views; everything else (pull requests, tickets, builds, documents) appears as generic
evidence items.

```
Nod ──signed webhook──▶ bridge (127.0.0.1) ──▶ claude -p + nod skill ──▶ your mail/calendar tools
 ▲                                                    │
 └──────────── nod ingest / nod MCP tools ◀───────────┘
launchd, every 30 min: claude -p "sync" ──▶ nod ingest sources / mail / calendar / items / matters
```

**The easy way (Nod >= 0.7.0):** in Quest!, press **Copy connection link** (onboarding or
Settings > Agent) and paste it to Claude Code. Claude reads `docs/agent-setup.md`, runs the
installer below, and pairs with `nod agent pair` using the bridge URL. The link is valid for
15 minutes and works once.

## Install (about 10 minutes)

1. Install **Nod 0.6.0 or later** and open it once.
2. Install **Claude Code** and sign in: `claude`, then `/login`.
3. Give Claude Code your sources: the MCP servers you use for mail, calendar and anything
   else you want in Quest!, such as an issue tracker or CI (`claude mcp add ...`), or enable
   claude.ai connectors. Check with `claude mcp list`. Claude declares to Quest! only the
   sources it can actually read.
4. Note the tool names Claude may use: **read** tools (search mail, read a thread, list
   events) and **write** tools (send or reply to mail, mark as read, answer an invitation).
   In `claude`, `/mcp` lists them as `mcp__<server>__<tool>`.
5. Run the installer from this folder:
   ```sh
   integrations/claude/install.sh \
     --read-tools  "mcp__mail__search_emails mcp__mail__get_thread mcp__calendar__list_events" \
     --write-tools "mcp__mail__send_email mcp__mail__modify_labels"
   ```
   This copies the `nod` skill to `~/.claude/skills/nod/`, registers Quest!'s MCP server
   (`claude mcp add --scope user nod -- nod mcp`), and starts two LaunchAgents: the bridge
   on `http://127.0.0.1:47110/nod`, and the periodic sync (default every 30 min,
   `--interval MIN`).
6. In Quest!, open onboarding or **Settings > Agent**. Agent name: `Claude`. URL:
   `http://127.0.0.1:47110/nod`. Auth: **HMAC**, then **Generate HMAC secret**. Quest! keeps
   the secret in the macOS Keychain, where the bridge reads it. Press **Done**.
7. Press **Test connection**: it should show ok in a few milliseconds. The first time,
   macOS asks whether `security` may read the Quest! item: choose **Always Allow**.
8. Wait for the first sync, or press **Sync now** in Quest! **Settings > Sources** then lists
   the sources Claude declared. Until the first sync it says your agent hasn't declared any
   sources yet. Watch
   `~/Library/Logs/nod-claude-sync.log`; it holds counts and timings, never content.
9. Try it out: open a mail in Quest!, choose **Fix**, and approve a proposal.

Uninstall: `integrations/claude/install.sh --uninstall`.

## Files

| Path | What |
|---|---|
| `skill/nod/SKILL.md` | The skill: how to sync, the payload formats, how to answer each request kind, safety rules. Also works when uploaded to claude.ai or used in interactive `claude`. |
| `bridge/nod_claude_bridge.py` | The bridge (Python 3.9+ stdlib): `serve` (webhook) and `sync` (one sync run). |
| `bridge/test_bridge.py` | Automated test with fake `claude` and `nod` executables (no API calls). |
| `launchd/*.plist` | LaunchAgent templates; `install.sh` fills them in. |
| `routine/desktop-scheduled-task.md` | Alternative: periodic sync as a Claude Desktop scheduled task. |
| `RESEARCH.md` | The Claude Code features used, with doc links. |

## How the bridge works

- It listens on 127.0.0.1 only. It verifies `X-Nod-Signature` (`X-Daily-Signature` is
  accepted too): `t=<unix>,v1=<hex HMAC-SHA256(secret, "<t>.<raw body>")>`, constant-time,
  with at most 5 minutes of clock skew. With `NOD_BRIDGE_AUTH=header` it compares a
  header value instead.
- It answers at once: `ping` with 200 and no action; every other request with 202 after
  writing it to `~/.nod/claude-bridge/queue/` (directory 700, files 600). A `request_id`
  it has seen in the last 7 days is acknowledged and not run again.
- One worker runs one `claude -p` at a time: the sync job shares the lock. Before Claude
  starts, Quest! gets `status: running`. The run gets the skill
  (`--append-system-prompt-file`), the request JSON on stdin, `--permission-mode dontAsk`
  and an explicit `--allowedTools` list. Claude answers with result JSON, which the bridge
  pushes with `nod ingest agent -`. If anything fails, Quest! gets `status: failed` with a
  short reason.
- Request kinds that need no Claude run: `ping`, `dismiss` (marked done), and
  `step_done`/`step_undone` (remembered and handed to the next sync).
- Logs hold request ids, kinds, durations and exit codes only. The secret is never logged
  and is removed from the environment before Claude starts.

### Safety: what each run may use

| Run | Tools |
|---|---|
| every run | Quest!: `mcp__nod__status`, `mcp__nod__sources_list`, `mcp__nod__ingest_{sources,items,mail,calendar,arc,matters}` (and the matching `nod ingest`/`nod status` shell commands), plus your **read** tools |
| `approve`, `mark_read`, `mark_unread` only | additionally your **write** tools |

Approve is the only thing that leads to externally visible actions. This holds because
the other runs do not have the tools for it, not only because the skill says so. Claude
cannot push results for other requests: the bridge pushes only items for the request it
is handling (and, for `approve`, the proposal being approved).

## Bridge or MCP server?

Quest! already ships an MCP server (`nod mcp`). We evaluated both paths:

- **MCP only** (Claude Desktop or interactive `claude` with `nod mcp`): you can say
  "sync my Quest!" and Claude pushes with typed tools. But MCP is pull-only. Quest! cannot call
  Claude, so Fix, Act, Do it, drafts and Approve stay unanswered until you open a chat
  yourself. Fine for trying Quest! out, not for daily use.
- **Bridge + `claude -p`** (recommended): Quest!'s requests are answered within seconds,
  even when no Claude window is open, and every run gets a minimal tool list.

**Recommendation: use both together, as `install.sh` sets up.** The bridge is the
transport (webhook in, `nod ingest agent` out), and Quest!'s MCP server is the tool channel
inside each run. The typed `mcp__nod__ingest_*` tools need no shell access, so the
allowlist stays narrow.

## Configuration (environment of the LaunchAgents)

| Variable | Default | |
|---|---|---|
| `NOD_BRIDGE_PORT` | `47110` | |
| `NOD_BRIDGE_PATH` | `/nod` | |
| `NOD_BRIDGE_AUTH` | `hmac` | or `header` |
| `NOD_BRIDGE_HEADER_NAME` | `Authorization` | header mode |
| `NOD_BRIDGE_KEYCHAIN_SERVICE` / `_ACCOUNT` | `dev.wachtelhund.nod` / `agent-webhook` | where Quest! keeps the secret |
| `NOD_BRIDGE_SECRET` | | the secret itself, instead of the Keychain (e.g. for tests) |
| `NOD_BRIDGE_READ_TOOLS` / `NOD_BRIDGE_WRITE_TOOLS` | | your tools, see above |
| `NOD_BRIDGE_MODEL` | Claude Code's default | `--model` |
| `NOD_BRIDGE_TIMEOUT` / `NOD_BRIDGE_MAX_TURNS` | `900` s / `40` | per run |
| `NOD_BRIDGE_HOME` | `~/.nod/claude-bridge` | queue, lock, step notes |
| `CLAUDE_BIN`, `NOD_BIN` | found on `PATH` at install | |

To change a value, edit `~/Library/LaunchAgents/dev.wachtelhund.nod.claude-*.plist` and
run `install.sh` again, or set the variables before running it.

## Troubleshooting

- **Test connection fails with 503**: the bridge cannot read the secret yet. Connect in
  Quest! first, then allow Keychain access when macOS asks.
- **401**: the secret in Quest! and the Keychain item differ, or the Mac clock is off by
  more than 5 minutes.
- **Requests end as failed with "claude run failed"**: run
  `claude -p "say ok" --output-format json` in Terminal. It may need `/login` again.
- **A source shows an error**: Claude could not read it (an expired login or a missing
  permission). The error text says which. Fix the tool in Claude Code (`/mcp`), then use
  **Sync now**.
- **Nothing syncs**: run `launchctl list | grep nod.claude` and check the two logs in
  `~/Library/Logs/`.
- Tests: `python3 integrations/claude/bridge/test_bridge.py` (part of `scripts/gate.sh`).
