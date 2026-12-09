#!/usr/bin/env bash
# The Nod -> "Quest!" rename (v0.9.0) seen from an installed 0.8.3: build Nod 0.8.3
# from its tag and Quest! 0.9.0 from this tree, install 0.8.3 into a temp HOME,
# pair an agent with it, then let the 0.8.3 updater find and install 0.9.0 from a
# local feed. Checks: same Nod.app folder, bundle id and `nod` binary; the name
# shown is "Quest!"; the agent (agent.json + Keychain secret) still works, signed
# with the old secret.
#
#   scripts/quest-update-e2e.sh [--from-ref REF]   REF of the old app (default v0.8.3)
#   scripts/quest-update-e2e.sh --release          release builds (default: debug,
#                                                  which is quicker and the only
#                                                  kind that takes a stub Keychain)
#   KEEP=1 scripts/quest-update-e2e.sh             keep the temp dir
#
# Nothing touches the real HOME, Keychain, ~/Applications or the network: the
# Keychain is a stub, the agent a local stub server, the feed a directory.
set -euo pipefail
cd "$(dirname "$0")/.."

from_ref=v0.8.3 OLD=0.8.3 NEW=0.9.0
export DAILY_BUNDLE_PROFILE=debug
while [ $# -gt 0 ]; do
  case "$1" in
    --from-ref) from_ref="$2"; shift ;;
    --release) unset DAILY_BUNDLE_PROFILE ;;
    -h|--help) sed -n '2,16p' "$0"; exit 0 ;;
    *) echo "quest-update-e2e.sh: unknown argument: $1" >&2; exit 2 ;;
  esac
  shift
done

T=$(mktemp -d "${TMPDIR:-/tmp}/nod-quest-e2e.XXXXXX")
RECV_PID="" APP_PID=""
cleanup() {
  for p in "$APP_PID" "$RECV_PID"; do [ -n "$p" ] && kill "$p" 2>/dev/null; done
  wait 2>/dev/null || true
  if [ -d "$T/old" ]; then git worktree remove --force "$T/old" >/dev/null 2>&1 || true; fi
  if [ "${KEEP:-0}" = 1 ]; then echo "kept: $T"; else rm -rf "$T"; fi
}
trap cleanup EXIT

pass() { printf '  \033[32mok\033[0m  %s\n' "$*"; }
fail() { printf '  \033[31mFAIL\033[0m %s\n' "$*" >&2; exit 1; }
expect() { # expect <description> <actual> <wanted>
  if [ "$2" = "$3" ]; then pass "$1 ($2)"; else fail "$1: got '$2', want '$3'"; fi
}
plist() { plutil -extract "$2" raw -o - "$1/Contents/Info.plist"; }
wait_until() { # wait_until <seconds> <command...>
  local secs=$1; shift
  for _ in $(seq $((secs * 2))); do "$@" && return 0; sleep 0.5; done
  return 1
}

echo "== build Nod $OLD from $from_ref and Quest! $NEW from this tree (temp dir: $T)"
# Own checkout and own target dir for the old ref (see update-e2e.sh --rename).
git worktree add --detach "$T/old" "$from_ref" >/dev/null 2>&1
(cd "$T/old" && unset CARGO_TARGET_DIR && DAILY_BUILD_VERSION=$OLD \
  DIST_DIR="$T/dist-old" scripts/release.sh "$OLD" >/dev/null)
DAILY_BUILD_VERSION=$NEW DIST_DIR="$T/dist" scripts/release.sh "$NEW" >/dev/null
mkdir -p "$T/releases/v$NEW"
mv "$T"/dist/*-$NEW-aarch64.zip* "$T/releases/v$NEW/"
[ -f "$T/dist/Quest-$NEW.dmg" ] && pass "dmg named Quest-$NEW.dmg" || fail "no Quest-$NEW.dmg"
for a in "Nod-$NEW-aarch64.zip" "Nod-$NEW-aarch64.zip.sha256" "Daily-$NEW-aarch64.zip"; do
  [ -f "$T/releases/v$NEW/$a" ] || fail "release lacks $a (0.8.x updaters look for it)"
done
pass "updater asset names unchanged"

# A temp HOME with Nod 0.8.3 where a user would have it.
H="$T/home" KC="$T/kc"
mkdir -p "$H/Applications" "$KC"
ditto -x -k "$T/dist-old/Nod-$OLD-aarch64.zip" "$H/Applications"
APP="$H/Applications/Nod.app"
BIN="$APP/Contents/MacOS/nod"
expect "installed" "$(plist "$APP" CFBundleShortVersionString)" "$OLD"
expect "old name" "$(plist "$APP" CFBundleName)" "Nod"
old_id=$(plist "$APP" CFBundleIdentifier)

# Stub Keychain (one item in a file) and stub agent, as in clean-e2e.sh.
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
# signed.py LOG SECRET KIND REQUEST_ID: exit 0 when that request arrived with both signatures valid.
cat > "$T/signed.py" <<'EOF'
import base64, hashlib, hmac, json, sys
log, secret, kind, rid = sys.argv[1:5]
def ok(h, body):
    try:
        p = dict(x.split("=", 1) for x in h.split(","))
        mac = hmac.new(secret.encode(), f"{p['t']}.".encode() + body, hashlib.sha256).hexdigest()
        return hmac.compare_digest(mac, p["v1"])
    except Exception:
        return False
for line in open(log).read().splitlines():
    r = json.loads(line); body = base64.b64decode(r["body"]); v = json.loads(body)
    if v.get("kind") == kind and v.get("request_id") == rid \
            and ok(r["headers"].get("X-Daily-Signature", ""), body) \
            and ok(r["headers"].get("X-Nod-Signature", ""), body):
        sys.exit(0)
sys.exit(1)
EOF
: > "$T/agent.log"
python3 -I "$T/agent.py" "$T/agent.log" "$T/port" &
RECV_PID=$!
wait_until 5 test -s "$T/port" || fail "stub agent did not start"
URL="http://127.0.0.1:$(cat "$T/port")/hook"

nod_env() { exec env -u DAILY_HOME -u NOD_HOME -u DAILY_DATA_DIR -u NOD_DATA_DIR -u DAILY_INSTALL_PATH \
  HOME="$H" DAILY_UPDATE_DIR="$T/releases" DAILY_NO_UPDATE_CHECK=1 NOD_SECURITY_BIN="$KC/security" \
  "$BIN" --json "$@"; }
nod() { (nod_env "$@"); }
app_up() { [ "$(nod agent status 2>/dev/null | jq -r .app_running)" = true ]; }
start_app() {
  nod_env dev headless >>"$T/app.log" 2>&1 &
  APP_PID=$!
  wait_until 20 app_up || fail "app does not answer: $(tail -5 "$T/app.log")"
}
stop_app() {
  kill "$APP_PID" 2>/dev/null || true; wait "$APP_PID" 2>/dev/null || true; APP_PID=""
  app_down() { ! app_up; }
  wait_until 10 app_down || fail "app did not stop"
}
delivered() { # delivered <kind> <request id>
  python3 -I "$T/signed.py" "$T/agent.log" "$secret" "$1" "$2"
}

echo "== Nod $OLD: pair an agent"
start_app
link=$(nod agent link | jq -r .link)
r=$(printf '%s\n' "$link" | nod agent pair --code-stdin --url "$URL" --name "Stub Agent")
expect "paired" "$(jq -r .paired <<<"$r")" "true"
secret=$(jq -r .secret <<<"$r")
rid=$(nod dev request do_it --matter m-e2e --step s1 | jq -r .request_id)
wait_until 20 delivered do_it "$rid" && pass "$OLD delivers signed requests" || fail "$OLD did not deliver"
stop_app
cp "$H/.nod/agent.json" "$T/agent.json.before"

echo "== the $OLD updater installs Quest! $NEW"
out=$(nod update check)
expect "$OLD sees the release" "$(jq -r '.update.state + " " + .update.version' <<<"$out")" "available $NEW"
out=$(nod update install)
[ "$(jq -r .installed <<<"$out")" = "$NEW" ] && pass "$OLD installs it ($NEW)" || fail "install: $out"
expect "version" "$(plist "$APP" CFBundleShortVersionString)" "$NEW"
expect "same folder" "$(cd "$H/Applications" && ls -d ./*.app | sed 's#^\./##' | grep -v previous)" "Nod.app"
expect "bundle id kept" "$(plist "$APP" CFBundleIdentifier)" "$old_id"
expect "executable kept" "$(plist "$APP" CFBundleExecutable)" "nod"
expect "menu bar name" "$(plist "$APP" CFBundleName)" "Quest!"
expect "display name" "$(plist "$APP" CFBundleDisplayName)" "Quest!"
grep -q '"CFBundleDisplayName" = "Quest!"' "$APP/Contents/Resources/en.lproj/InfoPlist.strings" \
  && pass "Finder name Quest!" || fail "no localized display name"
expect "binary" "$("$BIN" --version | awk '{print $2}')" "$NEW"
codesign --verify --strict --deep "$APP" && pass "bundle signature valid"
expect "previous kept for rollback" "$(plist "$H/Applications/Nod.app.previous" CFBundleShortVersionString)" "$OLD"

echo "== Quest! $NEW keeps the agent"
cmp -s "$T/agent.json.before" "$H/.nod/agent.json" && pass "agent.json unchanged" || fail "agent.json changed"
start_app
expect "agent configured" "$(nod agent status | jq -r '.agent.configured // .configured')" "true"
rid=$(nod dev request do_it --matter m-e2e --step s2 | jq -r .request_id)
wait_until 20 delivered do_it "$rid" && pass "$NEW delivers, signed with the secret paired under $OLD" \
  || fail "$NEW did not deliver with the old secret"
stop_app

out=$(nod update rollback)
expect "rollback" "$(jq -r .rolled_back.to <<<"$out")" "$OLD"
expect "Nod $OLD back" "$(plist "$APP" CFBundleName) $(plist "$APP" CFBundleShortVersionString)" "Nod $OLD"
echo "quest-update-e2e: OK"
