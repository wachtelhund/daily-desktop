#!/usr/bin/env bash
# End-to-end check of the agent connection (v0.6.0), in a temp HOME:
#
# 1. A 0.5.x data dir (~/.nod/agent.json + plaintext agent-webhook-secret 0600, a queued
#    request in the outbox) with the Keychain LOCKED: the app keeps the file, keeps
#    delivering (both signature headers verify), status says "migration pending".
# 2. Next start with the Keychain available: the secret moves into the Keychain, is read
#    back, the file is deleted, delivery goes on with the same secret.
# 3. `nod agent ping` (kind ping), header mode via `connect --secret-stdin`, `disconnect`.
#
# The Keychain is a stub `security` (debug builds honour NOD_SECURITY_BIN; release builds
# ignore it), the agent a local receiver on 127.0.0.1 that verifies every request. The app
# runs (opens a window) for steps 1 and 2. No network, no real Keychain, no real secrets.
#
# Usage: scripts/connection-e2e.sh        KEEP=1 keeps the temp dir.
set -euo pipefail
cd "$(dirname "$0")/.."

ok() { printf '  \033[32mok\033[0m  %s\n' "$1"; }
fail() { printf '  \033[31mFAIL\033[0m %s\n' "$1" >&2; exit 1; }
expect() { [[ "$2" == "$3" ]] && ok "$1" || fail "$1: got '$2', want '$3'"; }
wait_for() { # seconds, description, command...
  local n=$1 what=$2; shift 2
  for ((i = 0; i < n * 5; i++)); do "$@" && return 0; sleep 0.2; done
  fail "timed out: $what"
}

cargo build -q -p daily-app
BIN="${CARGO_TARGET_DIR:-target}/debug/nod"
[[ -x "$BIN" ]] || fail "no $BIN"

T=$(mktemp -d -t nod-conn-e2e)
H="$T/home"
KC="$T/keychain"
mkdir -p "$H" "$KC"
APP_PID="" RECV_PID=""
cleanup() {
  [[ -n "$APP_PID" ]] && kill "$APP_PID" 2>/dev/null || true
  [[ -n "$RECV_PID" ]] && kill "$RECV_PID" 2>/dev/null || true
  if [[ "${KEEP:-}" == 1 ]]; then echo "kept $T"; else rm -r "$T" 2>/dev/null || true; fi
}
trap cleanup EXIT

# The stub Keychain: one item in a file; "locked" makes every call fail like a locked
# keychain; argv is logged (and later checked for the secret).
cat > "$KC/security" <<'EOF'
#!/bin/sh
d=$(dirname "$0")
echo "$*" >> "$d/argv.log"
[ -f "$d/locked" ] && { echo "security: User interaction is not allowed." >&2; exit 36; }
case "$1" in
  -i) read -r cmd rest
      printf '%s\n' "$rest" | sed -n 's/.* -X \([0-9a-f]*\).*/\1/p' | xxd -r -p > "$d/item" ;;
  find-generic-password)
      [ -f "$d/item" ] || { echo "security: The specified item could not be found in the keychain." >&2; exit 44; }
      cat "$d/item"; echo ;;
  delete-generic-password)
      [ -f "$d/item" ] || { echo "security: The specified item could not be found in the keychain." >&2; exit 44; }
      rm -f "$d/item" ;;
esac
EOF
chmod 755 "$KC/security"

# The agent: verifies X-Daily-Signature + X-Nod-Signature (hmac) or the auth header, logs
# one JSON line per request, answers 200.
cat > "$T/recv.py" <<'EOF'
import hashlib, hmac, http.server, json, os, sys
secret, header_value, log, portfile = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]
def sig_ok(h, body):
    try:
        parts = dict(p.split("=", 1) for p in h.split(","))
        mac = hmac.new(secret.encode(), f"{parts['t']}.".encode() + body, hashlib.sha256).hexdigest()
        return hmac.compare_digest(mac, parts["v1"])
    except Exception:
        return False
class H(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        v = json.loads(body)
        rec = {"kind": v.get("kind"), "request_id": v.get("request_id"),
               "daily_sig": sig_ok(self.headers.get("X-Daily-Signature", ""), body),
               "nod_sig": sig_ok(self.headers.get("X-Nod-Signature", ""), body),
               "has_sig": "X-Nod-Signature" in self.headers,
               "auth_ok": self.headers.get("Authorization") == header_value}
        with open(log, "a") as f:
            f.write(json.dumps(rec) + "\n")
        self.send_response(200); self.send_header("Content-Length", "0"); self.end_headers()
    def log_message(self, *a): pass
s = http.server.HTTPServer(("127.0.0.1", 0), H)
open(portfile, "w").write(str(s.server_port))
s.serve_forever()
EOF

secret=$(openssl rand -hex 32)
token="Bearer e2e-$(openssl rand -hex 16)"
python3 -I "$T/recv.py" "$secret" "$token" "$T/recv.log" "$T/port" &
RECV_PID=$!
wait_for 10 "receiver up" test -s "$T/port"
URL="http://127.0.0.1:$(cat "$T/port")/hook"
touch "$T/recv.log"

inhome() { env -u DAILY_DATA_DIR -u DAILY_HOME -u DAILY_INSTALL_PATH -u DAILY_UPDATE_DIR \
  -u NOD_DATA_DIR -u NOD_HOME HOME="$H" DAILY_NO_UPDATE_CHECK=1 NOD_SECURITY_BIN="$KC/security" "$@"; }
status() { inhome "$BIN" --json agent status; }
db="$H/Library/Application Support/Nod/daily.sqlite"
queue() { # request_id
  sqlite3 "$db" "INSERT INTO outbox (request_id, kind, body, created_at, next_attempt_at)
    VALUES ('$1', 'ask', '{\"schema\":\"v1\",\"request_id\":\"$1\",\"kind\":\"ask\",\"prompt\":\"e2e\"}', 1, 0);"
}
delivered() { # request_id: delivered with both signatures valid
  jq -e --arg id "$1" 'select(.request_id == $id and .daily_sig and .nod_sig)' "$T/recv.log" >/dev/null
}
start_app() { inhome "$BIN" >"$T/app.log" 2>&1 & APP_PID=$!; }
stop_app() { kill "$APP_PID"; wait "$APP_PID" 2>/dev/null || true; APP_PID=""; }

echo "== 0.5.x data dir"
inhome "$BIN" --json dev seed-fixtures >/dev/null
mkdir -p "$H/.nod" && chmod 700 "$H/.nod"
printf '{"webhook_url": "%s", "agent_name": "E2E Agent"}\n' "$URL" > "$H/.nod/agent.json"
(umask 077 && printf '%s\n' "$secret" > "$H/.nod/agent-webhook-secret")
queue e2e-1
expect "status before" "$(status | jq -r .secret)" "secret file (migration pending)"

echo "== Keychain locked: file kept, delivery goes on"
touch "$KC/locked"
start_app
wait_for 60 "e2e-1 delivered from the file" delivered e2e-1
ok "e2e-1 delivered, both signatures verify"
[[ -f "$H/.nod/agent-webhook-secret" ]] && ok "secret file kept"
expect "file mode" "$(stat -f %Lp "$H/.nod/agent-webhook-secret")" "600"
expect "status (app running)" "$(status | jq -r .secret)" "secret file (migration pending)"
stop_app

echo "== Next start, Keychain available: migrated"
rm "$KC/locked"
start_app
wait_for 30 "secret file deleted" test ! -e "$H/.nod/agent-webhook-secret"
expect "Keychain item is the old secret" "$(cat "$KC/item")" "$secret"
expect "status" "$(status | jq -r .secret)" "secret in Keychain"
expect "auth" "$(status | jq -r .auth)" "hmac"
queue e2e-2
wait_for 60 "e2e-2 delivered from the Keychain" delivered e2e-2
ok "e2e-2 delivered with the migrated secret"
stop_app

echo "== ping, header mode, disconnect"
p=$(inhome "$BIN" --json agent ping)
expect "ping ok" "$(jq -r .ok <<<"$p")" "true"
jq -e 'select(.kind == "ping" and .daily_sig and .nod_sig)' "$T/recv.log" >/dev/null && ok "ping signed"
printf '%s\n' "$token" | inhome "$BIN" --json agent connect --url "$URL" --name "E2E Agent" \
  --auth header --header-name Authorization --secret-stdin >/dev/null
expect "header status" "$(status | jq -r '.auth + " " + .header_name')" "header Authorization"
expect "Keychain item is the token" "$(cat "$KC/item")" "$token"
before=$(wc -l < "$T/recv.log")
expect "header ping ok" "$(inhome "$BIN" --json agent ping | jq -r .ok)" "true"
tail -n +"$((before + 1))" "$T/recv.log" | jq -e 'select(.kind == "ping" and .auth_ok and (.has_sig | not))' >/dev/null \
  && ok "header ping carries the header, no signature"
inhome "$BIN" --json agent disconnect >/dev/null
expect "disconnected" "$(status | jq -r .connected)" "false"
[[ ! -e "$KC/item" && ! -e "$H/.nod/agent.json" ]] && ok "Keychain item and agent.json removed"

echo "== hygiene"
! grep -qF "$secret" "$KC/argv.log" && ! grep -qF "${token#Bearer }" "$KC/argv.log" && ok "no secret in argv"
! grep -rqsF -D skip "$secret" "$H/.nod" "$T/app.log" && ok "no secret left on disk or in the log"
echo "connection-e2e: OK"
