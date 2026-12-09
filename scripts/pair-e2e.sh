#!/usr/bin/env bash
# End-to-end check of "Copy connection link" pairing (v0.7.0), CLI only, in a temp HOME with
# a stub Keychain (debug builds honour NOD_SECURITY_BIN) and a local receiver that records
# every request (verified here afterwards with the secret Nod printed).
#
#  - happy path: link -> `nod agent pair` (hmac): secret generated, printed once, in the
#    Keychain, signed ping verifies with it; status flips to connected; reuse refused
#  - 5 wrong codes burn the link (the right code is refused too)
#  - expiry; a new link invalidates the old one
#  - header mode: code (line 1) and header value (line 2) on stdin
#  - `--code-stdin` everywhere; the deprecated positional code still works and warns
#  - the code and the secret never appear in nod's or security's argv (new form),
#    agent.json, pairing.json
#
# Usage: scripts/pair-e2e.sh        KEEP=1 keeps the temp dir.
set -euo pipefail
cd "$(dirname "$0")/.."

ok() { printf '  \033[32mok\033[0m  %s\n' "$1"; }
fail() { printf '  \033[31mFAIL\033[0m %s\n' "$1" >&2; exit 1; }
expect() { [[ "$2" == "$3" ]] && ok "$1" || fail "$1: got '$2', want '$3'"; }

cargo build -q -p daily-app
BIN="${CARGO_TARGET_DIR:-target}/debug/nod"
[[ -x "$BIN" ]] || fail "no $BIN"

T=$(mktemp -d -t nod-pair-e2e)
H="$T/home" KC="$T/keychain"
mkdir -p "$H" "$KC"
RECV_PID=""
cleanup() {
  [[ -n "$RECV_PID" ]] && { kill "$RECV_PID" 2>/dev/null; wait "$RECV_PID" 2>/dev/null; } || true
  if [[ "${KEEP:-}" == 1 ]]; then echo "kept $T"; else rm -r "$T" 2>/dev/null || true; fi
}
trap cleanup EXIT

cat > "$KC/security" <<'EOF'
#!/bin/sh
d=$(dirname "$0")
echo "$*" >> "$d/argv.log"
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

# Records each request (headers + body) as one JSON line; answers 200.
cat > "$T/recv.py" <<'EOF'
import base64, http.server, json, sys
log, portfile = sys.argv[1], sys.argv[2]
class H(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        with open(log, "a") as f:
            f.write(json.dumps({"headers": dict(self.headers.items()),
                                "body": base64.b64encode(body).decode()}) + "\n")
        self.send_response(200); self.send_header("Content-Length", "0"); self.end_headers()
    def log_message(self, *a): pass
s = http.server.HTTPServer(("127.0.0.1", 0), H)
open(portfile, "w").write(str(s.server_port))
s.serve_forever()
EOF
# verify.py <log line> <secret>: both signature headers verify, kind is ping, no action fields.
cat > "$T/verify.py" <<'EOF'
import base64, hashlib, hmac, json, sys
rec, secret = json.loads(sys.argv[1]), sys.argv[2]
body = base64.b64decode(rec["body"])
def ok(h):
    parts = dict(p.split("=", 1) for p in h.split(","))
    mac = hmac.new(secret.encode(), f"{parts['t']}.".encode() + body, hashlib.sha256).hexdigest()
    return hmac.compare_digest(mac, parts["v1"])
v = json.loads(body)
assert v["kind"] == "ping" and v["schema"] == "v1" and v["title"] == "Connection test", v
assert ok(rec["headers"]["X-Daily-Signature"]) and ok(rec["headers"]["X-Nod-Signature"])
EOF

: > "$T/recv.log"
python3 -I "$T/recv.py" "$T/recv.log" "$T/port" &
RECV_PID=$!
for _ in $(seq 50); do [[ -s "$T/port" ]] && break; sleep 0.1; done
URL="http://127.0.0.1:$(cat "$T/port")/hook"

nod() { printf '%s\n' "$*" >> "$T/nod-argv.log"
  env -u DAILY_DATA_DIR -u DAILY_HOME -u NOD_DATA_DIR -u NOD_HOME HOME="$H" \
  DAILY_NO_UPDATE_CHECK=1 NOD_SECURITY_BIN="$KC/security" NOD_SETUP_URL="https://setup.example.invalid/agent-setup.md" \
  "$BIN" "$@"; }
pairing() { nod --json agent status | jq -r .pairing.state; }
code_of() { sed -n 's/.*#nod-pair=//p' <<<"$1"; }
# pair CODE ARGS...: the code goes on stdin (exit 1 on refusal; the JSON says why)
pair() { local c=$1; shift; printf '%s\n' "$c" | nod --json agent pair --code-stdin "$@" || true; }

echo "== link"
link=$(nod agent link)
[[ "$link" =~ ^https://setup\.example\.invalid/agent-setup\.md#nod-pair=NODP(-[0-9A-HJKMNP-TV-Z]{4}){4}$ ]] \
  && ok "link format ($(sed 's/=.*/=NODP-…/' <<<"$link"))" || fail "link format: $link"
code=$(code_of "$link")
expect "pairing waiting" "$(pairing)" "waiting"
grep -qF "$code" "$H/.nod/pairing.json" && fail "code stored in plaintext" || ok "only a hash is stored"
expect "pairing.json mode" "$(stat -f %Lp "$H/.nod/pairing.json")" "600"

echo "== 5 wrong codes burn it"
for i in 1 2 3 4 5; do
  r=$(pair "NODP-0000-0000-0000-000$i" --url "$URL" --name "E2E Agent")
  expect "wrong code $i refused" "$(jq -r .paired <<<"$r")" "false"
done
grep -q "dead" <<<"$r" && ok "5th: link is dead"
r=$(pair "$code" --url "$URL")
expect "right code refused after burn" "$(jq -r .paired <<<"$r")" "false"
expect "pairing state" "$(pairing)" "expired"

echo "== expiry; a new link invalidates the old one"
code=$(code_of "$(nod agent link)")
tmp=$(jq '.expires_at = 1' "$H/.nod/pairing.json") && printf '%s\n' "$tmp" > "$H/.nod/pairing.json"
r=$(pair "$code" --url "$URL")
grep -q "expired" <<<"$r" && ok "expired code refused"
old=$(code_of "$(nod agent link)")
link=$(nod agent link)
code=$(code_of "$link")
r=$(pair "$old" --url "$URL")
expect "old link refused" "$(jq -r .paired <<<"$r")" "false"

echo "== pair (hmac, generated secret)"
r=$(printf '%s\n' "$link" | nod --json agent pair --code-stdin --url "$URL" --name "E2E Agent")
expect "paired" "$(jq -r .paired <<<"$r")" "true"
expect "ping ok" "$(jq -r .ping.ok <<<"$r")" "true"
secret=$(jq -r .secret <<<"$r")
[[ "$secret" =~ ^[0-9a-f]{64}$ ]] && ok "secret printed once (64 hex)"
expect "Keychain holds it" "$(cat "$KC/item")" "$secret"
python3 -I "$T/verify.py" "$(tail -1 "$T/recv.log")" "$secret" && ok "ping signed with it (both headers)"
expect "pairing state" "$(pairing)" "connected"
expect "connected name" "$(nod --json agent status | jq -r .pairing.agent_name)" "E2E Agent"
expect "status secret" "$(nod --json agent status | jq -r .secret)" "secret in Keychain"
r=$(pair "$code" --url "$URL")
grep -q "already used" <<<"$r" && ok "reuse refused"
[[ "$(nod --json agent status | jq -r 'tostring')" != *"$secret"* ]] && ok "status never shows the secret"

echo "== header mode (value on stdin), re-pair while connected"
code2=$(code_of "$(nod agent link)")
token="Bearer e2e-$(openssl rand -hex 16)"
r=$(printf '%s\n%s\n' "$code2" "$token" | nod --json agent pair --code-stdin --url "$URL" --name "E2E Agent" \
  --auth header --header-name Authorization --secret-stdin)
expect "paired (header)" "$(jq -r .paired <<<"$r")" "true"
expect "no secret echoed" "$(jq -r 'has("secret")' <<<"$r")" "false"
expect "Keychain holds the header value" "$(cat "$KC/item")" "$token"
expect "ping carries the header" "$(tail -1 "$T/recv.log" | jq -r .headers.Authorization)" "$token"
expect "no signature in header mode" "$(tail -1 "$T/recv.log" | jq -r '.headers | has("X-Nod-Signature")')" "false"

echo "== deprecated positional code (0.7.0 form)"
code3=$(code_of "$(nod agent link)")
r=$(env -u DAILY_DATA_DIR -u DAILY_HOME -u NOD_DATA_DIR -u NOD_HOME HOME="$H" DAILY_NO_UPDATE_CHECK=1 \
  NOD_SECURITY_BIN="$KC/security" "$BIN" --json agent pair "$code3" --url "$URL" --name "E2E Agent" 2>"$T/warn.log")
expect "positional code still pairs" "$(jq -r .paired <<<"$r")" "true"
grep -q "deprecated.*--code-stdin" "$T/warn.log" && ok "it warns (deprecated, use --code-stdin)"

echo "== hygiene"
for f in "$T/nod-argv.log" "$KC/argv.log" "$H/.nod/agent.json" "$H/.nod/pairing.json"; do
  for s in "$secret" "$token" "$code" "$code2"; do
    grep -qF -- "$s" "$f" && fail "$(basename "$f") contains a code or secret"
  done
done
ok "no code or secret in nod/security argv (stdin form), agent.json, pairing.json"
expect "agent.json mode" "$(stat -f %Lp "$H/.nod/agent.json")" "600"
echo "pair-e2e: OK"
