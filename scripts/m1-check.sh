#!/usr/bin/env bash
# Milestone-1 acceptance check.
#
# Builds the release binary, launches Daily against a throwaway data dir with
# fixture sources (never the real mailbox, calendar or GitHub), drives the
# agent flow through the CLI, and asserts the `daily status --json` contract
# and the cold-start budget.
#
#   scripts/m1-check.sh                  full check
#   M1_SKIP_BUILD=1 scripts/m1-check.sh  reuse target/release/daily
#   M1_STARTUP_BUDGET_MS=150             first-frame budget (median of 5)
set -euo pipefail
cd "$(dirname "$0")/.."

BUDGET_MS="${M1_STARTUP_BUDGET_MS:-150}"
BIN=./target/release/daily
pass() { printf '  ok   %s\n' "$*"; }
fail() { printf '  FAIL %s\n' "$*" >&2; exit 1; }

if [[ -z "${M1_SKIP_BUILD:-}" ]]; then
  echo "== build (release)"
  cargo build --release -p daily-app
fi
[[ -x "$BIN" ]] || fail "missing $BIN"

TMP="$(mktemp -d -t daily-m1)"
APP_PID=""
cleanup() {
  if [[ -n "$APP_PID" ]]; then kill "$APP_PID" 2>/dev/null || true; wait "$APP_PID" 2>/dev/null || true; fi
  rm -rf "$TMP"
}
trap cleanup EXIT
# No release checks: they would spend the shared unauthenticated GitHub API quota.
export DAILY_DATA_DIR="$TMP/data" DAILY_HOME="$TMP/home" DAILY_FIXTURES=1 DAILY_NO_UPDATE_CHECK=1

EXPECTED_VERSION="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version *= *"\(.*\)"/\1/p' Cargo.toml)"

# Assert on `daily status --json` with a small Python check (stdin = JSON).
check_status() {
  "$BIN" status --json | python3 -I -c "
import json, sys
d = json.load(sys.stdin)
expect = json.loads(sys.argv[1])
errors = []
for key in ['version', 'app_running', 'setup_complete', 'fixtures', 'data_dir', 'socket', 'sources', 'update']:
    if key not in d: errors.append(f'missing key {key}')
if d.get('version') != expect['version']: errors.append(f\"version {d.get('version')} != {expect['version']}\")
for k, v in expect.get('equal', {}).items():
    if d.get(k) != v: errors.append(f'{k} = {d.get(k)!r}, expected {v!r}')
kinds = [s.get('kind') for s in d.get('sources', [])]
if sorted(kinds) != ['ai', 'calendar', 'github', 'mail']: errors.append(f'sources {kinds}')
for s in d.get('sources', []):
    for f in ['enabled', 'state', 'item_count', 'last_sync']:
        if f not in s: errors.append(f\"source {s.get('kind')} lacks {f}\")
if not isinstance(d.get('update'), dict) or 'state' not in d['update']: errors.append('update.state missing')
want = expect.get('source')
if want:
    s = next((x for x in d['sources'] if x['kind'] == want['kind']), {})
    if s.get('enabled') is not True or s.get('state', {}).get('state') != 'ok' or s.get('item_count', 0) < 1:
        errors.append(f'source {want[\"kind\"]} not synced: {s}')
if errors:
    print('; '.join(errors)); sys.exit(1)
" "$1"
}

wait_for() { # wait_for <seconds> <expect-json>
  local deadline=$((SECONDS + $1)) out
  until out="$(check_status "$2" 2>&1)"; do
    (( SECONDS < deadline )) || { echo "$out"; return 1; }
    sleep 0.2
  done
}

echo "== status without a running app"
out="$(check_status "{\"version\":\"$EXPECTED_VERSION\",\"equal\":{\"app_running\":false,\"setup_complete\":false,\"data_dir\":\"$DAILY_DATA_DIR\"}}")" \
  || fail "offline status: $out"
pass "version $EXPECTED_VERSION, 4 sources, update state, throwaway data dir"

echo "== launch app"
"$BIN" >"$TMP/app.log" 2>&1 &
APP_PID=$!
out="$(wait_for 10 "{\"version\":\"$EXPECTED_VERSION\",\"equal\":{\"app_running\":true}}")" \
  || fail "app did not answer on its socket within 10 s: $out"
pass "app running, answers status over the socket"
sock="$(python3 -I -c 'import json,sys; print(json.load(sys.stdin)["socket"])' < <("$BIN" status --json))"
[[ -S "$sock" ]] || fail "socket missing: $sock"
mode="$(stat -f '%Lp' "$sock")"
[[ "$mode" == "600" ]] || fail "socket mode $mode, expected 600"
pass "control socket is owner-only (0600)"

echo "== agent flow (fixture sources)"
"$BIN" sources enable github --json >/dev/null || fail "sources enable github"
"$BIN" sync github --json >/dev/null || fail "sync github"
out="$(wait_for 10 "{\"version\":\"$EXPECTED_VERSION\",\"source\":{\"kind\":\"github\"}}")" \
  || fail "github did not sync: $out"
pass "enable + sync: github ok with items"
"$BIN" setup --complete --json >/dev/null || fail "setup --complete"
out="$(wait_for 5 "{\"version\":\"$EXPECTED_VERSION\",\"equal\":{\"setup_complete\":true,\"app_running\":true}}")" \
  || fail "setup not complete: $out"
pass "setup --complete reaches the running app"

kill "$APP_PID"; wait "$APP_PID" 2>/dev/null || true; APP_PID=""

echo "== cold start (existing cache, median of 5, budget ${BUDGET_MS} ms)"
times=()
for _ in 1 2 3 4 5; do
  line="$("$BIN" --bench-startup)" || fail "--bench-startup failed"
  times+=("$(sed 's/first_frame_ms=\([0-9.]*\).*/\1/' <<<"$line")")
done
median="$(printf '%s\n' "${times[@]}" | sort -n | sed -n 3p)"
echo "  first frame: ${times[*]} ms (median $median)"
python3 -I -c "import sys; sys.exit(0 if float(sys.argv[1]) < float(sys.argv[2]) else 1)" "$median" "$BUDGET_MS" \
  || fail "first frame median ${median} ms >= ${BUDGET_MS} ms"
pass "first frame median ${median} ms < ${BUDGET_MS} ms"

echo "m1-check: PASS"
