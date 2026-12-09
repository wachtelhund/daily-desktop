#!/usr/bin/env bash
# End-to-end from a clean install (v0.8.0), headless and isolated:
#
#   temp HOME + temp data dir + stub Keychain + a fresh debug `nod` running headless
#   (`nod dev headless`: the app's background threads and control socket, no window)
#   -> pair.start (the link) -> the stub agent pairs with `nod agent pair --code-stdin`
#   -> its signed ping is verified -> it pushes `nod ingest sources`, `items`, `matters`
#   (a {source_id, id} chip and one agent-defined action) -> status, counts and the chip are
#   checked -> a `do_it` request reaches the stub, signed, with `preferences` and `memory`
#   -> the stub answers it (`nod ingest agent`) -> a result for the ping is accepted too.
#
# Never touches the real ~/.nod, the real Keychain or a running Nod: it refuses to run when
# HOME would be the real home, and everything lives in one temp dir.
#
# CLEAN_E2E_PENDING="key ..." turns the checks with those keys (memory, preferences,
# ping_result) into warnings, for work that is not on main yet. The gate sets none.
#
# Usage: scripts/clean-e2e.sh        KEEP=1 keeps the temp dir.
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_INCREMENTAL=0

ok() { printf '  \033[32mok\033[0m  %s\n' "$1"; }
fail() { printf '  \033[31mFAIL\033[0m %s\n' "$1" >&2; exit 1; }
pending() { [[ " ${CLEAN_E2E_PENDING:-} " == *" $1 "* ]]; }
check() { # name pending-key condition-command...: fail, or warn while pending
  local what=$1 key=$2; shift 2
  if "$@"; then ok "$what"
  elif pending "$key"; then printf '  \033[33mpending\033[0m %s (%s)\n' "$what" "$key"
  else fail "$what"; fi
}
expect() { [[ "$2" == "$3" ]] && ok "$1" || fail "$1: got '$2', want '$3'"; }
wait_for() { # seconds what command...
  local n=$1 what=$2; shift 2
  for ((i = 0; i < n * 10; i++)); do "$@" && return 0; sleep 0.1; done
  fail "timed out: $what"
}

start=$(date +%s)
cargo build -q -p daily-app
BIN="$(pwd)/${CARGO_TARGET_DIR:-target}/debug/nod"
[[ -x "$BIN" ]] || fail "no $BIN"

T=$(mktemp -d -t nod-clean-e2e)
H="$T/home" KC="$T/keychain" DATA="$T/data"
mkdir -p "$H" "$KC" "$DATA"
real_home=$(dscl . -read "/Users/$(id -un)" NFSHomeDirectory 2>/dev/null | awk '{print $2}')
for h in "$H" "$T"; do
  [[ "$h" != "$real_home" && "$h" != "${HOME:-}" && "$h" == "$T"* ]] || fail "refusing: $h is not a temp home"
done
APP_PID="" RECV_PID=""
cleanup() {
  for p in "$APP_PID" "$RECV_PID"; do [[ -n "$p" ]] && kill "$p" 2>/dev/null; done
  wait 2>/dev/null || true
  if [[ "${KEEP:-}" == 1 ]]; then echo "kept $T"; else rm -r "$T" 2>/dev/null || true; fi
}
trap cleanup EXIT

# Stub Keychain (one item in a file).
cat > "$KC/security" <<'EOF'
#!/bin/sh
d=$(dirname "$0")
case "$1" in
  -i) read -r cmd rest
      printf '%s\n' "$rest" | sed -n 's/.* -X \([0-9a-f]*\).*/\1/p' | xxd -r -p > "$d/item" ;;
  find-generic-password)
      [ -f "$d/item" ] || { echo "security: The specified item could not be found in the keychain." >&2; exit 44; }
      cat "$d/item"; echo ;;
  delete-generic-password) rm -f "$d/item" ;;
esac
EOF
chmod 755 "$KC/security"

# Stub agent: records each request (headers + body) and answers 204 at once. Signatures are
# verified afterwards, once the secret it got from `nod agent pair` is known.
cat > "$T/agent.py" <<'EOF'
import base64, http.server, json, sys
log, portfile = sys.argv[1], sys.argv[2]
class H(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        with open(log, "a") as f:
            f.write(json.dumps({"headers": dict(self.headers.items()),
                                "body": base64.b64encode(body).decode()}) + "\n")
        self.send_response(204); self.end_headers()
    def log_message(self, *a): pass
s = http.server.HTTPServer(("127.0.0.1", 0), H)
open(portfile, "w").write(str(s.server_port))
s.serve_forever()
EOF
# verify.py LOG SECRET KIND: prints the newest body of KIND whose two signatures verify.
cat > "$T/verify.py" <<'EOF'
import base64, hashlib, hmac, json, sys
log, secret, kind = sys.argv[1], sys.argv[2], sys.argv[3]
def ok(h, body):
    try:
        p = dict(x.split("=", 1) for x in h.split(","))
        mac = hmac.new(secret.encode(), f"{p['t']}.".encode() + body, hashlib.sha256).hexdigest()
        return hmac.compare_digest(mac, p["v1"])
    except Exception:
        return False
for line in reversed(open(log).read().splitlines()):
    r = json.loads(line); body = base64.b64decode(r["body"]); v = json.loads(body)
    if v.get("kind") == kind and ok(r["headers"].get("X-Daily-Signature", ""), body) \
            and ok(r["headers"].get("X-Nod-Signature", ""), body):
        print(json.dumps(v)); break
EOF

: > "$T/agent.log"
python3 -I "$T/agent.py" "$T/agent.log" "$T/port" &
RECV_PID=$!
wait_for 5 "stub agent up" test -s "$T/port"
URL="http://127.0.0.1:$(cat "$T/port")/hook"

nod() { env -u DAILY_HOME -u NOD_HOME -u DAILY_DATA_DIR -u DAILY_INSTALL_PATH -u DAILY_UPDATE_DIR \
  HOME="$H" NOD_DATA_DIR="$DATA" DAILY_NO_UPDATE_CHECK=1 NOD_SECURITY_BIN="$KC/security" \
  NOD_SETUP_URL="https://setup.example.invalid/agent-setup.md" "$BIN" "$@"; }

echo "== clean install, headless app"
[[ ! -e "$H/.nod/agent.json" ]] && ok "no agent configured"
nod dev headless >"$T/app.log" 2>&1 &
APP_PID=$!
app_up() { [[ "$(nod --json agent status 2>/dev/null | jq -r .app_running)" == true ]]; }
wait_for 15 "app answers on its socket" app_up
ok "app running (headless)"

echo "== pair"
link=$(nod --json agent link | jq -r .link)
[[ "$link" == *"#nod-pair=NODP-"* ]] && ok "pair.start gave a link"
expect "pair.status" "$(nod --json agent status | jq -r .pairing.state)" "waiting"
r=$(printf '%s\n' "$link" | nod --json agent pair --code-stdin --url "$URL" --name "Stub Agent")
expect "paired" "$(jq -r .paired <<<"$r")" "true"
expect "ping answered" "$(jq -r .ping.ok <<<"$r")" "true"
secret=$(jq -r .secret <<<"$r")
ping=$(python3 -I "$T/verify.py" "$T/agent.log" "$secret" ping)
[[ -n "$ping" ]] && ok "ping signed with the paired secret (both headers)" || fail "ping signature"
expect "pair.status" "$(nod --json agent status | jq -r .pairing.state)" "connected"

echo "== the agent pushes sources, items, matters"
nod --json ingest sources - >/dev/null <<'EOF'
{"schema":"v1","source":"agent","mode":"replace","sources":[
 {"id":"mail","label":"Mail","kind":"mail","icon":"mail","status":"ok","item_count":0,"synced_at":"2026-12-09T08:00:00Z"},
 {"id":"tickets","label":"Example Tracker","kind":"tickets","icon":"ticket","status":"ok","item_count":0,"synced_at":"2026-12-09T08:00:00Z"}],
 "deleted":[]}
EOF
ok "sources declared"
for feed in mail calendar; do # a first (empty) sync, as docs/agent-setup.md step 6 says
  echo '{"schema":"v1","source":"agent","mode":"replace","items":[]}' | nod --json ingest $feed - >/dev/null
done
ok "mail and calendar synced"
nod --json ingest items - >/dev/null <<'EOF'
{"schema":"v1","source_id":"tickets","mode":"merge","items":[
 {"id":"T-1","title":"Fix meter rounding","subtitle":"Example Tracker · Active","timestamp":"2026-12-09T07:40:00Z",
  "fields":{"State":"Active"}},
 {"id":"T-2","title":"Export daily totals","timestamp":"2026-12-09T07:41:00Z"}],
 "deleted":[]}
EOF
ok "items pushed"
nod --json ingest matters - >/dev/null <<'EOF'
{"schema":"v1","source":"agent","mode":"replace","items":[
 {"id":"m-e2e","title":"Example depot: meter export","status":"Rounding fix waiting for review",
  "state":"active","priority":1,"updated_at":"2026-12-09T08:00:00Z",
  "next_steps":[{"id":"s1","text":"Ask for a review of the rounding fix","done":false,"do_it":true}],
  "sources":[{"source_id":"tickets","id":"T-1"}],
  "actions":[{"id":"a1","label":"Ask for a review","kind":"tickets.comment",
   "description":"Posts a short review request on ticket T-1.","params":{"ticket":"T-1"},
   "fields":[{"name":"body","label":"Comment","type":"textarea","value":"Could you review this?"}]}]}]}
EOF
ok "matters pushed"
st=$(nod --json status)
expect "status ready" "$(jq -r .ready <<<"$st")" "true"
nod --json setup --complete >/dev/null
expect "setup complete" "$(nod --json status | jq -r .setup_complete)" "true"
srcs=$(nod --json sources)
expect "tickets count" "$(jq -r '[.. | objects | select(.id? == "tickets")][0].item_count' <<<"$srcs")" "2"
chip=$(sqlite3 "$DATA/daily.sqlite" "SELECT json FROM items WHERE id = 'm-e2e'")
[[ "$chip" == *'"label":"Fix meter rounding"'* ]] && ok "chip {tickets, T-1} resolves to its item" || fail "chip label: $chip"

echo "== do_it reaches the agent with preferences and memory"
rid=$(nod --json dev request do_it --matter m-e2e --step s1 | jq -r .request_id)
[[ -n "$rid" && "$rid" != null ]] && ok "do_it queued ($rid)"
got() { python3 -I "$T/verify.py" "$T/agent.log" "$secret" do_it | grep -q "$rid"; }
wait_for 20 "do_it delivered" got
body=$(python3 -I "$T/verify.py" "$T/agent.log" "$secret" do_it)
ok "do_it delivered, signed"
expect "do_it matter" "$(jq -r '.matter.id + "/" + .matter.step_id' <<<"$body")" "m-e2e/s1"
expect "do_it params.step_ids" "$(jq -c '.params.step_ids' <<<"$body")" '["s1"]'
has() { jq -e "$2" <<<"$1" >/dev/null; } # json filter
check "do_it carries memory" memory has "$body" 'has("memory")'
check "do_it carries preferences" preferences has "$body" '.preferences.version == 1'
check "ping carries preferences" preferences has "$ping" '.preferences.version == 1' 

echo "== the agent answers"
r=$(nod --json ingest agent - <<EOF
{"schema":"v1","source":"agent","items":[{"request_id":"$rid","kind":"do_it","status":"done",
 "summary":"Asked for a review of the rounding fix."}]}
EOF
)
expect "do_it result accepted" "$(jq -r '.new + .updated' <<<"$r")" "1"
pid_req=$(jq -r .request_id <<<"$ping")
r=$(nod --json ingest agent - 2>&1 <<EOF || true
{"schema":"v1","source":"agent","items":[{"request_id":"$pid_req","kind":"ping","status":"done",
 "summary":"Connection ok."}]}
EOF
)
# A ping answer is counted under "pings" (no tray row, no notification; "last answered").
ping_ok() { [[ "$(jq -r '"\(.pings) \(.warnings | length)"' <<<"$r" 2>/dev/null)" == "1 0" ]]; }
check "ping result accepted" ping_result ping_ok

echo "== isolation"
grep -qF -- "$secret" "$H/.nod/agent.json" && fail "secret in agent.json" || ok "secret only in the (stub) Keychain"
echo "clean-e2e: OK ($(( $(date +%s) - start )) s)"
