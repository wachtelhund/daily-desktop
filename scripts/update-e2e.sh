#!/usr/bin/env bash
# Local self-update e2e from a fake release directory. Everything lives in a
# temp dir; nothing touches ~/Applications, the real data dir or the network.
#
#   scripts/update-e2e.sh            Nod 0.0.1 -> 0.0.2, headless: check, bad
#                                     checksum, install, watchdog rollback, skip,
#                                     manual rollback
#   scripts/update-e2e.sh --gui      also: start 0.0.1 as an app, let it stage
#                                     0.0.2, `update install`, and wait until
#                                     0.0.2 is running and healthy
#   scripts/update-e2e.sh --rename [--from-ref REF]
#                                     the Daily -> Nod rename instead: build the
#                                     pre-rename app from REF (default: main) as
#                                     Daily.app 0.4.1, then let ITS updater install
#                                     Nod 0.5.0 from this tree (Daily-0.5.0 asset),
#                                     check Daily.app/.../daily, rollback, and
#                                     with --gui the self-move to Nod.app +
#                                     Daily.app symlink
#   scripts/update-e2e.sh --fast     bundle debug builds (quicker)
#   KEEP=1 scripts/update-e2e.sh     keep the temp dir for inspection
#
# --gui needs a logged-in session (windows open). The real GitHub e2e is the
# operator's step.
set -euo pipefail
cd "$(dirname "$0")/.."

gui=0 rename=0 from_ref=main
while [ $# -gt 0 ]; do
  case "$1" in
    --gui) gui=1 ;;
    --rename) rename=1 ;;
    --from-ref) from_ref="$2"; shift ;;
    --fast) export DAILY_BUNDLE_PROFILE=debug ;;
    *) echo "update-e2e.sh: unknown argument: $1" >&2; exit 2 ;;
  esac
  shift
done

T=$(mktemp -d "${TMPDIR:-/tmp}/nod-e2e.XXXXXX")
cleanup() {
  if [ -f "$T/data/daily.pid" ]; then kill "$(cat "$T/data/daily.pid")" 2>/dev/null || true; fi
  if [ -d "$T/old" ]; then git worktree remove --force "$T/old" >/dev/null 2>&1 || true; fi
  if [ "${KEEP:-0}" = 1 ]; then echo "kept: $T"; else rm -rf "$T"; fi
}
trap cleanup EXIT

pass() { printf '  \033[32mok\033[0m  %s\n' "$*"; }
fail() { printf '  \033[31mFAIL\033[0m %s\n' "$*" >&2; exit 1; }
expect() { # expect <description> <actual> <wanted>
  if [ "$2" = "$3" ]; then pass "$1 ($2)"; else fail "$1: got '$2', want '$3'"; fi
}
installed() { plutil -extract CFBundleShortVersionString raw -o - "$1/Contents/Info.plist"; }
ver() { "$1" --version 2>/dev/null | awk '{print $2}'; }
wait_for() { # wait_for <seconds> <jq filter> <command...>
  local secs=$1 filter=$2; shift 2
  for _ in $(seq $((secs * 2))); do
    if "$@" 2>/dev/null | jq -e "$filter" >/dev/null 2>&1; then return 0; fi
    sleep 0.5
  done
  return 1
}
open_app() { # open_app <bundle>: start it with the temp-dir environment
  open -n --env "DAILY_DATA_DIR=$DAILY_DATA_DIR" --env "DAILY_HOME=$DAILY_HOME" \
    --env "DAILY_INSTALL_PATH=$DAILY_INSTALL_PATH" --env "DAILY_UPDATE_DIR=$DAILY_UPDATE_DIR" \
    "$1"
}

mkdir -p "$T/Applications"
export DAILY_DATA_DIR="$T/data"
export DAILY_HOME="$T/home"
export DAILY_UPDATE_DIR="$T/releases"

if [ "$rename" = 1 ]; then
  # ---------------------------------------------------------------- rename
  OLD=0.4.1 NEW=0.5.0
  echo "== build Daily $OLD from $from_ref and Nod $NEW from this tree (temp dir: $T)"
  # The old ref builds in its own checkout AND its own target dir: cargo leaves
  # a path crate's location out of its artifact hash, so a shared target dir
  # would mix the two trees' workspace crates.
  git worktree add --detach "$T/old" "$from_ref" >/dev/null 2>&1
  (cd "$T/old" && unset CARGO_TARGET_DIR && DAILY_BUILD_VERSION=$OLD \
    DIST_DIR="$T/dist-old" scripts/release.sh "$OLD" >/dev/null)
  DAILY_BUILD_VERSION=$NEW DIST_DIR="$T/dist" scripts/release.sh "$NEW" >/dev/null
  mkdir -p "$T/releases/v$NEW"
  mv "$T"/dist/*-$NEW-aarch64.zip* "$T/releases/v$NEW/"
  ditto -x -k "$T/dist-old/Daily-$OLD-aarch64.zip" "$T/Applications"
  # A spare copy of the old app for the data-migration check below.
  mkdir -p "$T/old-app" && ditto -x -k "$T/dist-old/Daily-$OLD-aarch64.zip" "$T/old-app"

  export DAILY_INSTALL_PATH="$T/Applications/Daily.app"
  DAPP="$DAILY_INSTALL_PATH" NAPP="$T/Applications/Nod.app"
  legacy() { "$DAPP/Contents/MacOS/daily" --json "$@"; }

  echo "== headless: the $OLD updater installs Nod $NEW"
  expect "installed Daily" "$(ver "$DAPP/Contents/MacOS/daily")" "$OLD"
  out=$(legacy update check)
  expect "old updater finds" "$(jq -r '.update.state + " " + .update.version' <<<"$out")" "available $NEW"
  out=$(legacy update install)
  expect "old updater installs" "$(jq -r .installed <<<"$out")" "$NEW"
  expect "Daily.app/.../daily runs Nod" "$(ver "$DAPP/Contents/MacOS/daily")" "$NEW"
  expect "Daily.app/.../nod" "$(ver "$DAPP/Contents/MacOS/nod")" "$NEW"
  expect "bundle name" "$(plutil -extract CFBundleName raw -o - "$DAPP/Contents/Info.plist")" "Quest!"
  codesign --verify --strict --deep "$DAPP" && pass "installed bundle signature valid"
  # Data migration ~/.daily -> ~/.nod and Application Support/Daily -> Nod, in
  # a temp HOME without the DAILY_* overrides: the old app leaves its data,
  # the new binary (called by its old name) moves it on first start.
  H="$T/home-mig"
  mkdir -p "$H"
  inhome() { env -u DAILY_DATA_DIR -u DAILY_HOME -u DAILY_INSTALL_PATH -u DAILY_UPDATE_DIR \
    -u NOD_DATA_DIR -u NOD_HOME HOME="$H" DAILY_NO_UPDATE_CHECK=1 "$@"; }
  inhome "$T/old-app/Daily.app/Contents/MacOS/daily" --json dev seed-fixtures >/dev/null
  mkdir -p "$H/.daily" && chmod 700 "$H/.daily"
  printf '{"webhook_url": "https://example.com/nod-e2e-hook"}\n' > "$H/.daily/agent.json"
  secret=$(openssl rand -hex 32)
  (umask 077 && printf '%s' "$secret" > "$H/.daily/agent-webhook-secret")
  db="$H/Library/Application Support/Daily/daily.sqlite"
  sqlite3 "$db" "INSERT INTO outbox (request_id, kind, body, created_at, next_attempt_at)
    VALUES ('e2e-1', 'test', '{}', 1, 4102444800);"
  out=$(inhome "$T/old-app/Daily.app/Contents/MacOS/daily" --json agent outbox)
  expect "old app sees its outbox" "$(jq -r .pending <<<"$out")" "1"
  out=$(inhome "$DAPP/Contents/MacOS/daily" --json agent outbox)
  expect "Nod reads the moved outbox" "$(jq -r .pending <<<"$out")" "1"
  [ -L "$H/.daily" ] && pass "~/.daily is a symlink -> $(readlink "$H/.daily")" || fail "~/.daily not migrated"
  [ -L "$H/Library/Application Support/Daily" ] && [ -d "$H/Library/Application Support/Nod" ] \
    && pass "Application Support/Daily -> Nod" || fail "Application Support not migrated"
  expect "~/.nod mode" "$(stat -f %Lp "$H/.nod")" "700"
  expect "secret mode" "$(stat -f %Lp "$H/.nod/agent-webhook-secret")" "600"
  [ "$(cat "$H/.nod/agent-webhook-secret")" = "$secret" ] && pass "secret unchanged" || fail "secret changed"
  expect "agent.json kept" "$(jq -r .webhook_url "$H/.nod/agent.json")" "https://example.com/nod-e2e-hook"
  expect "outbox row in Nod db" \
    "$(sqlite3 "$H/Library/Application Support/Nod/daily.sqlite" "SELECT count(*) FROM outbox")" "1"
  out=$(inhome "$DAPP/Contents/MacOS/nod" --json agent outbox)
  expect "second start is a no-op" "$(jq -r .pending <<<"$out")" "1"
  # The old app still finds everything through the symlinks.
  out=$(inhome "$T/old-app/Daily.app/Contents/MacOS/daily" --json agent outbox)
  expect "old path through the links" "$(jq -r .pending <<<"$out")" "1"

  # Rollback with the NEW updater (still inside Daily.app), then forget it.
  out=$("$DAPP/Contents/MacOS/nod" --json update rollback)
  expect "rollback to Daily" "$(jq -r .rolled_back.to <<<"$out")" "$OLD"
  expect "Daily restored" "$(ver "$DAPP/Contents/MacOS/daily")" "$OLD"
  rm -rf "$T/data" "$DAPP.previous"

  if [ "$gui" = 1 ]; then
    echo "== gui: running Daily $OLD updates itself to Nod $NEW, Nod moves to Nod.app"
    open_app "$DAPP"
    wait_for 60 '.update.state == "ready"' legacy update status \
      || fail "Daily $OLD did not stage $NEW: $(legacy update status)"
    pass "Daily $OLD running, Nod $NEW staged"
    legacy update install >/dev/null || true
    # The running Nod answers on the same socket through the Daily.app symlink.
    wait_for 90 ".app_running and .version == \"$NEW\"" legacy status \
      || fail "Nod $NEW is not running: $(legacy status)"
    pass "Nod $NEW running"
    wait_for 30 ".details.healthy_version == \"$NEW\" and .details.pending == null" legacy update status \
      || fail "Nod $NEW not healthy: $(legacy update status)"
    pass "Nod $NEW healthy"
    for _ in $(seq 20); do [ -L "$DAPP" ] && break; sleep 0.5; done
    [ -L "$DAPP" ] && pass "Daily.app is a symlink -> $(readlink "$DAPP")" || fail "Daily.app was not migrated"
    expect "Nod.app" "$(installed "$NAPP")" "$NEW"
    expect "Nod.app.previous" "$(installed "$NAPP.previous")" "$OLD"
    expect "Daily.app/.../daily after the move" "$(ver "$DAPP/Contents/MacOS/daily")" "$NEW"
    out=$("$NAPP/Contents/MacOS/nod" --json update status)
    expect "install path" "$(jq -r .details.install_path <<<"$out" | sed 's#.*/##')" "Nod.app"
    # Rollback after the move: the running Nod swaps Nod.app <-> Nod.app.previous
    # and restarts; Daily 0.4.1 comes back behind both paths.
    "$NAPP/Contents/MacOS/nod" --json update rollback >/dev/null || true
    wait_for 90 ".app_running and .version == \"$OLD\"" legacy status \
      || fail "Daily $OLD is not running after rollback: $(legacy status)"
    pass "rolled back: Daily $OLD running"
    expect "Nod.app after rollback" "$(installed "$NAPP")" "$OLD"
    expect "Daily.app/.../daily after rollback" "$(ver "$DAPP/Contents/MacOS/daily")" "$OLD"
  fi
  echo "update-e2e (rename): OK"
  exit 0
fi

# -------------------------------------------------------------------- default
echo "== build 0.0.1 and 0.0.2 (temp dir: $T)"
for v in 0.0.1 0.0.2; do
  DAILY_BUILD_VERSION=$v DIST_DIR="$T/dist" scripts/release.sh "$v" >/dev/null
done
mkdir -p "$T/releases/v0.0.2"
mv "$T"/dist/*-0.0.2-aarch64.zip* "$T/releases/v0.0.2/"
ditto -x -k "$T/dist/Nod-0.0.1-aarch64.zip" "$T/Applications"

export DAILY_INSTALL_PATH="$T/Applications/Nod.app"
APP="$DAILY_INSTALL_PATH"
PREV="$T/Applications/Nod.app.previous"
nod() { "$APP/Contents/MacOS/nod" --json "$@"; }

echo "== headless"
expect "installed binary" "$(ver "$APP/Contents/MacOS/nod")" "0.0.1"
expect "compat executable" "$(ver "$APP/Contents/MacOS/daily")" "0.0.1"
out=$(nod update check)
expect "check finds" "$(jq -r '.update.state + " " + .update.version' <<<"$out")" "available 0.0.2"

# Tampered archive: verification must fail and change nothing.
cp -R "$T/releases" "$T/releases-bad"
printf 'x' >> "$T/releases-bad/v0.0.2/Nod-0.0.2-aarch64.zip"
if out=$(DAILY_UPDATE_DIR="$T/releases-bad" nod update install); then
  fail "tampered install succeeded: $out"
fi
expect "tampered install rejected" "$(jq -r .error <<<"$out")" "parse error: SHA256 mismatch"
expect "install untouched" "$(installed "$APP")" "0.0.1"

out=$(nod update install)
expect "install" "$(jq -r .installed <<<"$out")" "0.0.2"
expect "new binary" "$(ver "$APP/Contents/MacOS/nod")" "0.0.2"
expect "new bundle id" "$(plutil -extract CFBundleIdentifier raw -o - "$APP/Contents/Info.plist")" "dev.wachtelhund.nod"
expect "previous kept" "$(installed "$PREV")" "0.0.1"
expect "pending until healthy" "$(jq -r .details.pending.version <<<"$out")" "0.0.2"
codesign --verify --strict --deep "$APP" && pass "swapped bundle signature valid"

# The new version never writes its health marker -> watchdog rolls back.
out=$(DAILY_LAUNCH=none DAILY_HEALTH_GRACE_SECS=2 \
  "$PREV/Contents/MacOS/nod" --json __update-watchdog --version 0.0.2)
expect "watchdog" "$(jq -r '.outcome + " " + .to' <<<"$out")" "rolled_back 0.0.1"
expect "rolled back" "$(installed "$APP")" "0.0.1"
out=$(nod update check)
expect "rolled-back version skipped" "$(jq -r .update.state <<<"$out")" "up_to_date"

# Manual rollback.
rm -f "$T/data/update-state.json"
nod update install >/dev/null
expect "reinstall" "$(installed "$APP")" "0.0.2"
out=$(nod update rollback)
expect "manual rollback" "$(jq -r .rolled_back.to <<<"$out")" "0.0.1"
expect "installed after rollback" "$(installed "$APP")" "0.0.1"

if [ "$gui" = 1 ]; then
  echo "== gui: running 0.0.1 updates itself to 0.0.2"
  rm -rf "$PREV" "$T/data"
  open_app "$APP"
  wait_for 60 '.update.state == "ready"' nod update status \
    || fail "0.0.1 did not stage 0.0.2: $(nod update status)"
  pass "0.0.1 running, 0.0.2 staged"
  out=$(nod update install)
  # The running app answers with what it does (before v0.8.1: the stale earlier state).
  expect "install reply names the version" "$(jq -r .installing <<<"$out")" "0.0.2"
  wait_for 90 '.app_running and .version == "0.0.2"' nod status \
    || fail "0.0.2 is not running: $(nod status)"
  pass "0.0.2 running"
  wait_for 30 '.details.healthy_version == "0.0.2" and .details.pending == null' nod update status \
    || fail "0.0.2 not healthy: $(nod update status)"
  pass "0.0.2 healthy"
  expect "previous kept" "$(installed "$PREV")" "0.0.1"
  expect "installed" "$(installed "$APP")" "0.0.2"
fi

echo "update-e2e: OK"
