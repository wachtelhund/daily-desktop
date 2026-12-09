#!/usr/bin/env bash
# Install the Nod <-> Claude Code integration for the current user:
#   - the `nod` skill            -> ~/.claude/skills/nod/
#   - Nod's MCP server in Claude -> `claude mcp add --scope user nod -- nod mcp`
#   - the bridge                 -> ~/.nod/claude-bridge/bin/ + LaunchAgent (127.0.0.1 only)
#   - periodic sync              -> LaunchAgent running `claude -p` every N minutes
#
#   integrations/claude/install.sh [--interval MIN] [--port N] [--no-sync]
#       [--read-tools "mcp__mail__search ..."] [--write-tools "mcp__mail__send ..."]
#   integrations/claude/install.sh --uninstall
#
# --read-tools: your own mail/calendar tools Claude may use on every run (read only).
# --write-tools: tools that change something outside Nod; used ONLY for approve and
#   mark_read/mark_unread requests. Find tool names with `claude mcp list` and `/mcp`.
# No secret is written anywhere: the bridge reads the webhook secret from the Keychain.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"

interval_min=30
port=47110
sync=1
read_tools="${NOD_BRIDGE_READ_TOOLS:-}"
write_tools="${NOD_BRIDGE_WRITE_TOOLS:-}"
uninstall=0
render_only=""
while [ $# -gt 0 ]; do
  case "$1" in
    --interval) interval_min="$2"; shift 2 ;;
    --port) port="$2"; shift 2 ;;
    --no-sync) sync=0; shift ;;
    --read-tools) read_tools="$2"; shift 2 ;;
    --write-tools) write_tools="$2"; shift 2 ;;
    --uninstall) uninstall=1; shift ;;
    --render-only) render_only="$2"; shift 2 ;;  # write the plists to a dir; change nothing
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done

agents="$HOME/Library/LaunchAgents"
labels="dev.wachtelhund.nod.claude-bridge dev.wachtelhund.nod.claude-sync"
domain="gui/$(id -u)"

if [ $uninstall -eq 1 ]; then
  for l in $labels; do launchctl bootout "$domain/$l" 2>/dev/null || true; done
  for l in $labels; do rm -f "$agents/$l.plist"; done
  echo "Removed the LaunchAgents. Left in place: ~/.claude/skills/nod, ~/.nod/claude-bridge"
  echo "(queue and logs) and the 'nod' MCP server (claude mcp remove --scope user nod)."
  exit 0
fi

claude_bin="${CLAUDE_BIN:-$(command -v claude || true)}"
nod_bin="${NOD_BIN:-$(command -v nod || true)}"
[ -z "$nod_bin" ] && [ -x /Applications/Nod.app/Contents/MacOS/nod ] \
  && nod_bin=/Applications/Nod.app/Contents/MacOS/nod
python_bin="$(command -v python3 || true)"
[ -n "$claude_bin" ] || { echo "claude not found: install Claude Code first" >&2; exit 1; }
[ -n "$nod_bin" ] || { echo "nod not found: install Nod first (or set NOD_BIN)" >&2; exit 1; }
[ -n "$python_bin" ] || { echo "python3 not found (xcode-select --install)" >&2; exit 1; }
case "$interval_min" in ''|*[!0-9]*) echo "--interval takes minutes" >&2; exit 2 ;; esac
[ "$interval_min" -ge 5 ] || { echo "--interval must be at least 5 minutes" >&2; exit 2; }

render() { # template, output
  "$python_bin" -I - "$1" "$2" <<'PY'
import os, re, sys
from xml.sax.saxutils import escape
src, dst = sys.argv[1], sys.argv[2]
text = open(src).read()
for k, v in os.environ.items():
    if k.startswith("NODI_"):
        text = text.replace("@%s@" % k[5:], escape(v))
left = re.findall(r"@[A-Z_]+@", text.split("-->", 1)[1])
assert not left, "unfilled placeholders: %s" % left
fd = os.open(dst, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o644)
os.write(fd, text.encode())
os.close(fd)
PY
}

export NODI_PYTHON="$python_bin"
export NODI_BRIDGE="$HOME/.nod/claude-bridge/bin/nod_claude_bridge.py"
export NODI_PATH="$(dirname "$claude_bin"):$(dirname "$nod_bin"):/usr/bin:/bin:/usr/sbin:/sbin"
export NODI_CLAUDE_BIN="$claude_bin" NODI_NOD_BIN="$nod_bin" NODI_PORT="$port"
export NODI_READ_TOOLS="$read_tools" NODI_WRITE_TOOLS="$write_tools"
export NODI_LOG_DIR="$HOME/Library/Logs" NODI_INTERVAL="$((interval_min * 60))"

if [ -n "$render_only" ]; then
  for l in $labels; do render "$here/launchd/$l.plist" "$render_only/$l.plist"; done
  exit 0
fi

for l in $labels; do launchctl bootout "$domain/$l" 2>/dev/null || true; done

# Skill and bridge: stable copies outside this checkout.
mkdir -p "$HOME/.claude/skills/nod"
cp "$here/skill/nod/SKILL.md" "$HOME/.claude/skills/nod/SKILL.md"
install -d -m 700 "$HOME/.nod" "$HOME/.nod/claude-bridge" "$HOME/.nod/claude-bridge/bin"
install -m 700 "$here/bridge/nod_claude_bridge.py" "$HOME/.nod/claude-bridge/bin/"
mkdir -p "$HOME/Library/Logs" "$agents"

# Nod's MCP server for Claude (typed ingest tools; no Bash needed).
if ! "$claude_bin" mcp get nod >/dev/null 2>&1; then
  "$claude_bin" mcp add --scope user nod -- "$nod_bin" mcp
fi

render "$here/launchd/dev.wachtelhund.nod.claude-bridge.plist" \
  "$agents/dev.wachtelhund.nod.claude-bridge.plist"
launchctl bootstrap "$domain" "$agents/dev.wachtelhund.nod.claude-bridge.plist"
if [ $sync -eq 1 ]; then
  render "$here/launchd/dev.wachtelhund.nod.claude-sync.plist" \
    "$agents/dev.wachtelhund.nod.claude-sync.plist"
  launchctl bootstrap "$domain" "$agents/dev.wachtelhund.nod.claude-sync.plist"
fi

echo "Installed. Bridge: http://127.0.0.1:$port/nod  Logs: ~/Library/Logs/nod-claude-*.log"
echo "Next: in Nod, Settings > Agent (or onboarding): name 'Claude', URL above, auth HMAC,"
echo "'Generate HMAC secret', then Test connection."
