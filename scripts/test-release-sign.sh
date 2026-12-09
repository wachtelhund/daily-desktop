#!/usr/bin/env bash
# Test the Developer ID path of scripts/release.sh without Apple: NOD_SIGN_DRYRUN=1 prints
# every Apple command (bundles are signed ad-hoc for real). Checks, for the Nod and the Daily
# bundle and the dmg, that each step is there and in order: inner `daily` signed before the
# bundle, hardened runtime + timestamp + entitlements, notarize -> staple -> verify before
# zipping, each bundle with its own id and submission, the dmg signed -> notarized -> stapled
# -> validated -> spctl -t install. Also: a non-Developer-ID identity is refused.
#
# Debug build (fast); the identity is a placeholder, nothing is signed with it.
set -euo pipefail
cd "$(dirname "$0")/.."

ok() { printf '  \033[32mok\033[0m  %s\n' "$1"; }
fail() { printf '  \033[31mFAIL\033[0m %s\n' "$1" >&2; exit 1; }

work=$(mktemp -d "${TMPDIR:-/tmp}/nod-sign-test.XXXXXX")
trap 'rm -r "$work" 2>/dev/null || true' EXIT
v=0.0.9
id="Developer ID Application: Example Developer (EXAMPLE000)"
idre=$(sed 's/[][().*^$+?{}|\\]/\\&/g' <<<"$id") # the identity as a literal in a regex

run() {
  env -u DAILY_MINISIGN_KEY DAILY_BUILD_VERSION=$v DAILY_BUNDLE_PROFILE=debug DIST_DIR="$work/dist" "$@" \
    scripts/release.sh $v
}

run NOD_SIGN_DRYRUN=1 NOD_SIGN_IDENTITY="$id" >"$work/out" 2>"$work/err" \
  || { cat "$work/err" >&2; fail "release.sh dry run failed"; }
cmds=$(grep '^+ ' "$work/err")

# line_of PATTERN: first line number of a command matching PATTERN (fails if none).
line_of() {
  local n
  n=$(grep -nE -- "$1" <<<"$cmds" | head -1 | cut -d: -f1)
  [ -n "$n" ] || fail "missing: $1"
  echo "$n"
}
before() { # A B what: A comes before B
  local a b
  a=$(line_of "$1"); b=$(line_of "$2")
  [ "$a" -lt "$b" ] && ok "$3" || fail "$3 (order)"
}

for flavour in nod daily; do
  if [ $flavour = nod ]; then bid=dev.wachtelhund.nod; else bid=dev.wachtelhund.daily; fi
  app="/$flavour/Nod.app"
  sign_inner="codesign --force --sign $idre --options runtime --timestamp --entitlements packaging/Nod.entitlements --identifier $bid.daily .*$app/Contents/MacOS/daily"
  sign_app="codesign --force --sign $idre --options runtime --timestamp --entitlements packaging/Nod.entitlements --identifier $bid .*$app\$"
  before "$sign_inner" "$sign_app" "$flavour: inner daily signed before the bundle ($bid)"
  before "$sign_app" "notarytool submit .*notarize-$flavour.zip --keychain-profile nod-notary --wait" "$flavour: signed, then notarized (own submission)"
  before "notarize-$flavour.zip" "stapler staple .*$app\$" "$flavour: notarized, then stapled"
  before "stapler staple .*$app\$" "codesign --verify --deep --strict --verbose=2 .*$app\$" "$flavour: stapled, then verified"
  line_of "stapler validate .*$app\$" >/dev/null && ok "$flavour: stapler validate"
  line_of "spctl -a -vv -t exec .*$app\$" >/dev/null && ok "$flavour: spctl exec"
done
dmg="Quest-$v.dmg"
before "codesign --force --sign $idre --timestamp .*$dmg" "notarytool submit .*$dmg" "dmg: signed, then notarized"
before "notarytool submit .*$dmg" "stapler staple .*$dmg" "dmg: notarized, then stapled"
before "stapler staple .*$dmg" "stapler validate .*$dmg" "dmg: stapled, then validated"
line_of "spctl -a -vv -t install .*$dmg" >/dev/null && ok "dmg: spctl install"
for z in "Nod-$v-aarch64.zip" "Daily-$v-aarch64.zip" "$dmg"; do
  [ -s "$work/dist/$z" ] && [ -s "$work/dist/$z.sha256" ] || fail "missing asset $z"
done
ok "assets: both zips and the dmg, with checksums"
grep -q "Signature: DRY RUN" "$work/out" && ok "summary says dry run"

# Refusals: not a Developer ID identity.
if run NOD_SIGN_DRYRUN=1 NOD_SIGN_IDENTITY="Apple Development: someone" >/dev/null 2>&1; then
  fail "accepted a non-Developer-ID identity"
fi
ok "non-Developer-ID identity refused"
echo "test-release-sign: OK"
