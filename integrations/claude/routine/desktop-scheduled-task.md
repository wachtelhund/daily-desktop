# Periodic sync as a Claude Desktop scheduled task (alternative to launchd)

The default (`install.sh`) syncs with a LaunchAgent running `claude -p` every N minutes. It
works without any app open and allows intervals below one hour.

If you prefer the official scheduler in the Claude Desktop app, set up a scheduled task as
described in <https://code.claude.com/docs/en/desktop-scheduled-tasks>. Limits: the Desktop
app must be open and the Mac awake, and custom schedules cannot run more often than hourly.
Then run `install.sh --no-sync` so the LaunchAgent does not sync as well.

1. Claude Desktop > **Scheduled** > **New task**. Turn on **Only on this computer**: the task
   needs the local `nod` command, which cloud runs cannot reach.
2. Schedule: **Hourly** (or a custom cron in local time, at most hourly).
3. Permissions: allow the nod ingest and status tools (`mcp__nod__ingest_*`, `mcp__nod__status`)
   and your own read tools. Do not allow sending tools: a sync only reads and pushes to Nod.
4. Prompt:

```text
/nod
Run the Nod sync as the nod skill describes: declare the sources you can read, fetch
recent mail, calendar and every other declared source with my own tools, push them with
Nod's ingest tools, update matters, and mark sources you could not read as error. Do not
send, reply, accept or change anything outside Nod. Report counts only.
```

Requests from Nod (ask, fix, approve, ...) still go through the bridge, which runs
`claude -p` on demand. The scheduled task only replaces the periodic sync.
