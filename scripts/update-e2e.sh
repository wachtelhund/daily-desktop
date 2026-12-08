#!/usr/bin/env bash
# Local self-update e2e: v0.0.1 -> v0.0.2 from a fake release directory.
# Everything lives in a temp dir; nothing touches ~/Applications, the real
# data dir or the network.
#
#   scripts/update-e2e.sh            headless: check, bad checksum, install,
#                                     watchdog rollback, skip, manual rollback
#   scripts/update-e2e.sh --gui      also: start v0.0.1 as an app, let it stage
#                                     0.0.2, `daily update install`, and wait
#                                     until 0.0.2 is running and healthy
#                                     (needs an unlocked screen)
#   scripts/update-e2e.sh --fast     bundle debug builds (quicker)
#   KEEP=1 scripts/update-e2e.sh     keep the temp dir for inspection
#
# The real GitHub e2e (publish v0.0.1 and v0.0.2 on the public repo) is the
# operator's step.
set -euo pipefail
cd "$(dirname "$0")/.."

gui=0
for a in "$@"; do
  case "$a" in
    --gui) gui=1 ;;
    --fast) export DAILY_BUNDLE_PROFILE=debug ;;
    *) echo "update-e2e.sh: unknown argument: $a" >&2; exit 2 ;;
  esac
done

T=$(mktemp -d "${TMPDIR:-/tmp}/daily-e2e.XXXXXX")
cleanup() {
  if [ -f "$T/data/daily.pid" ]; then kill "$(cat "$T/data/daily.pid")" 2>/dev/null || true; fi
  if [ "${KEEP:-0}" = 1 ]; then echo "kept: $T"; else rm -rf "$T"; fi
}
trap cleanup EXIT

pass() { printf '  \033[32mok\033[0m  %s\n' "$*"; }
fail() { printf '  \033[31mFAIL\033[0m %s\n' "$*" >&2; exit 1; }
expect() { # expect <description> <actual> <wanted>
  if [ "$2" = "$3" ]; then pass "$1 ($2)"; else fail "$1: got '$2', want '$3'"; fi
}

echo "== build v0.0.1 and v0.0.2 (temp dir: $T)"
for v in 0.0.1 0.0.2; do
  DAILY_BUILD_VERSION=$v DIST_DIR="$T/dist" scripts/release.sh "$v" >/dev/null
done
mkdir -p "$T/releases/v0.0.2" "$T/Applications"
mv "$T"/dist/Daily-0.0.2-aarch64.zip* "$T/releases/v0.0.2/"
ditto -x -k "$T/dist/Daily-0.0.1-aarch64.zip" "$T/Applications"

export DAILY_DATA_DIR="$T/data"
export DAILY_HOME="$T/home"
export DAILY_INSTALL_PATH="$T/Applications/Daily.app"
export DAILY_UPDATE_DIR="$T/releases"
APP="$DAILY_INSTALL_PATH"
PREV="$T/Applications/Daily.app.previous"
daily() { "$APP/Contents/MacOS/daily" --json "$@"; }
installed() { plutil -extract CFBundleShortVersionString raw -o - "$1/Contents/Info.plist"; }

echo "== headless"
expect "installed binary" "$("$APP/Contents/MacOS/daily" --version)" "daily 0.0.1"
out=$(daily update check)
expect "check finds" "$(jq -r '.update.state + " " + .update.version' <<<"$out")" "available 0.0.2"

# Tampered archive: verification must fail and change nothing.
cp -R "$T/releases" "$T/releases-bad"
printf 'x' >> "$T/releases-bad/v0.0.2/Daily-0.0.2-aarch64.zip"
if out=$(DAILY_UPDATE_DIR="$T/releases-bad" daily update install); then
  fail "tampered install succeeded: $out"
fi
expect "tampered install rejected" "$(jq -r .error <<<"$out")" "parse error: SHA256 mismatch"
expect "install untouched" "$(installed "$APP")" "0.0.1"

out=$(daily update install)
expect "install" "$(jq -r .installed <<<"$out")" "0.0.2"
expect "new binary" "$("$APP/Contents/MacOS/daily" --version)" "daily 0.0.2"
expect "previous kept" "$(installed "$PREV")" "0.0.1"
expect "pending until healthy" "$(jq -r .details.pending.version <<<"$out")" "0.0.2"
codesign --verify --strict "$APP" && pass "swapped bundle signature valid"

# The new version never writes its health marker -> watchdog rolls back.
out=$(DAILY_LAUNCH=none DAILY_HEALTH_GRACE_SECS=2 \
  "$PREV/Contents/MacOS/daily" --json __update-watchdog --version 0.0.2)
expect "watchdog" "$(jq -r '.outcome + " " + .to' <<<"$out")" "rolled_back 0.0.1"
expect "rolled back" "$(installed "$APP")" "0.0.1"
out=$(daily update check)
expect "rolled-back version skipped" "$(jq -r .update.state <<<"$out")" "up_to_date"

# Manual rollback.
rm -f "$T/data/update-state.json"
daily update install >/dev/null
expect "reinstall" "$(installed "$APP")" "0.0.2"
out=$(daily update rollback)
expect "manual rollback" "$(jq -r .rolled_back.to <<<"$out")" "0.0.1"
expect "installed after rollback" "$(installed "$APP")" "0.0.1"

if [ "$gui" = 1 ]; then
  echo "== gui: running v0.0.1 updates itself to v0.0.2"
  rm -rf "$PREV" "$T/data"
  wait_for() { # wait_for <seconds> <jq filter> <command...>
    local secs=$1 filter=$2; shift 2
    for _ in $(seq $((secs * 2))); do
      if "$@" 2>/dev/null | jq -e "$filter" >/dev/null 2>&1; then return 0; fi
      sleep 0.5
    done
    return 1
  }
  open -n --env "DAILY_DATA_DIR=$DAILY_DATA_DIR" --env "DAILY_HOME=$DAILY_HOME" \
    --env "DAILY_INSTALL_PATH=$DAILY_INSTALL_PATH" --env "DAILY_UPDATE_DIR=$DAILY_UPDATE_DIR" \
    "$APP"
  wait_for 60 '.update.state == "ready"' daily update status \
    || fail "v0.0.1 did not stage 0.0.2: $(daily update status)"
  pass "v0.0.1 running, 0.0.2 staged"
  daily update install >/dev/null
  wait_for 90 '.app_running and .version == "0.0.2"' daily status \
    || fail "0.0.2 is not running: $(daily status)"
  pass "0.0.2 running"
  wait_for 30 '.details.healthy_version == "0.0.2" and .details.pending == null' daily update status \
    || fail "0.0.2 not healthy: $(daily update status)"
  pass "0.0.2 healthy"
  expect "previous kept" "$(installed "$PREV")" "0.0.1"
  expect "installed" "$(installed "$APP")" "0.0.2"
fi

echo "update-e2e: OK"
