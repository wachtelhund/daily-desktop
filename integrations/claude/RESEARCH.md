# Research: Claude Code features this integration relies on

Researched 2026-12-09 against the official documentation, with Claude Code 2.1.340 installed
for flag checks (`claude --help`, plus invalid-argument probes that fail before any API
call). Items marked *unverified* were not stated on a fetched page.

## Skills

- A skill is `<name>/SKILL.md` with YAML frontmatter: `name` (default: the directory name)
  and `description` (Claude uses it to decide when the skill applies). Optional fields
  include `allowed-tools`, `disable-model-invocation`, `user-invocable`, `model` and
  `context`; unknown keys are ignored.
- Locations: `~/.claude/skills/<name>/` (personal), `.claude/skills/<name>/` (project), and
  inside plugins. Personal wins over project.
- Invocation: automatic when the description matches, or `/<name>` at the start of a
  message, which also works in `claude -p`.
- claude.ai accepts uploaded skills (Customize > Skills), but only the keys `name`,
  `description`, `license`, `compatibility`, `metadata` and `allowed-tools`. Our SKILL.md
  uses `name` and `description` only, so it uploads as is.
- Sources: <https://code.claude.com/docs/en/skills>,
  <https://support.claude.com/en/articles/12512180-using-skills-in-claude>

## Hooks

- Hooks are configured in `~/.claude/settings.json`, `.claude/settings.json` or
  `.claude/settings.local.json`, plus plugins and skill frontmatter. `PreToolUse` can block
  a tool call.
- `claude -p` (without `--bare`) runs project hooks and connects project `.mcp.json`
  servers without a trust prompt. The bridge therefore runs Claude from its own state
  directory, not from a project checkout.
- We use no hooks: the tool allowlist (below) is the enforcement point.
- Sources: <https://code.claude.com/docs/en/hooks>, <https://code.claude.com/docs/en/headless>

## MCP

- `claude mcp add [--scope local|project|user] <name> -- <command> [args...]`, for example
  `claude mcp add --scope user nod -- nod mcp`. The user scope is stored in `~/.claude.json`
  and applies to all projects; the project scope uses `.mcp.json` with
  `{"mcpServers": {"nod": {"type": "stdio", "command": "nod", "args": ["mcp"]}}}`.
- Tools appear as `mcp__<server>__<tool>`, for example `mcp__nod__ingest_mail`.
- Claude Desktop (chat) reads local servers from
  `~/Library/Application Support/Claude/claude_desktop_config.json` (same `mcpServers`
  shape). Anthropic's Desktop article recommends Desktop Extensions and does not state the
  path; the path is from the MCP project's guide.
- Sources: <https://code.claude.com/docs/en/mcp>,
  <https://modelcontextprotocol.io/docs/develop/connect-local-servers>,
  <https://support.claude.com/en/articles/10949351-getting-started-with-local-mcp-servers-on-claude-desktop>

## Headless `claude -p`

- `claude -p` runs one prompt and exits. Prompt text can be piped on stdin (up to 10 MB),
  which keeps request content out of `ps` output.
- `--output-format text|json|stream-json`. `json` returns one object whose `result` field
  holds the final text; it also has `session_id` and cost fields. The bridge also honours
  an `is_error` flag (*unverified* on the page, present in practice).
- `--allowedTools` takes a comma- or space-separated list, e.g.
  `"mcp__nod__ingest_mail,Bash(nod ingest mail *)"`. `Bash(x:*)` equals `Bash(x *)`.
- `--permission-mode default|acceptEdits|plan|auto|dontAsk|bypassPermissions|manual`.
  `dontAsk` denies every call that would need approval, so a run can use exactly the
  allowlisted tools and nothing else. This is the mode the bridge uses.
- Other flags used: `--append-system-prompt-file <file>` (the skill text),
  `--max-turns <n>` and `--model`. Both `--append-system-prompt-file` and `--max-turns`
  are missing from `--help` in 2.1.340 but accepted (verified with invalid values).
- Auth precedence: cloud-provider variables, then `ANTHROPIC_AUTH_TOKEN`, then
  `ANTHROPIC_API_KEY`, then `apiKeyHelper`, then `CLAUDE_CODE_OAUTH_TOKEN`, then the
  `/login` subscription. `claude setup-token` prints a one-year token for
  `CLAUDE_CODE_OAUTH_TOKEN` (paid plans). claude.ai connectors are not available with
  `CLAUDE_CODE_OAUTH_TOKEN`; `--bare` reads no OAuth or keychain credentials and skips
  `.mcp.json`. The bridge therefore runs without `--bare` and with the user's normal login,
  so their connectors and user-scope MCP servers work.
- Sources: <https://code.claude.com/docs/en/headless>,
  <https://code.claude.com/docs/en/cli-reference>,
  <https://code.claude.com/docs/en/permissions>,
  <https://code.claude.com/docs/en/authentication>

## Scheduled and recurring tasks

| Mechanism | Runs where | Reaches local `nod`? | Limits |
|---|---|---|---|
| Cloud scheduled tasks (`/schedule`, formerly "routines") | Anthropic cloud, fresh clone | No | at least 1 h interval, research preview |
| Claude Desktop scheduled tasks ("Only on this computer") | the Mac | Yes | Desktop open and Mac awake; custom cron at most hourly |
| `/loop`, `CronCreate` | inside an open Claude Code session | Yes | session-scoped, expires after 30 days |
| GitHub Actions (`anthropics/claude-code-action@v1`, `on: schedule`) | GitHub runners | No | needs repository secrets |
| launchd + `claude -p` (our default) | the Mac | Yes | not an Anthropic feature; works without any app open |

- Desktop task definitions live in `~/.claude/scheduled-tasks/<name>/SKILL.md`, and
  allow rules in `~/.claude/settings.json` apply to them.
- Conclusion: Nod's data is on the Mac, so only local mechanisms work. launchd is the
  default (any interval, no app open). The Desktop scheduled task is documented as an
  alternative in `routine/desktop-scheduled-task.md`.
- Sources: <https://code.claude.com/docs/en/routines>,
  <https://code.claude.com/docs/en/scheduled-tasks>,
  <https://code.claude.com/docs/en/desktop-scheduled-tasks>,
  <https://code.claude.com/docs/en/github-actions>

## What the Claude apps support

- claude.ai, desktop and mobile apps: uploaded skills and remote connectors. Local MCP
  servers work only in the Claude Desktop app. None of them receives webhooks, so Nod's
  requests need a local receiver (the bridge).
- Claude Code: skills, user-scope MCP servers, claude.ai connectors (with a `/login`
  session) and headless runs. This is everything the integration needs.
