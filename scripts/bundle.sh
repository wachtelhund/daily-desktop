#!/usr/bin/env bash
# Build Nod.app (shown as "Quest!" since v0.9.0): the `nod` binary + Info.plist +
# ad-hoc code signature. The folder stays Nod.app and the bundle id stays
# dev.wachtelhund.nod so installed updaters keep working (docs/NAMING.md).
#
#   scripts/bundle.sh                    build release, write dist/Nod.app
#   scripts/bundle.sh --no-build         bundle an existing binary
#   scripts/bundle.sh --out DIR          write DIR/Nod.app instead of dist/
#   scripts/bundle.sh --version X.Y.Z    same as DAILY_BUILD_VERSION=X.Y.Z
#
# Version: the Cargo workspace version, or DAILY_BUILD_VERSION when set
# explicitly. It is compiled into the binary too, so the app reports it, and
# the bundle is refused if the binary reports another version.
# DAILY_BUNDLE_PROFILE=debug bundles a debug build (faster, for local tests).
# DAILY_UPDATE_PUBKEY (base64 minisign public key) at build time makes the app
# require signed updates.
#
# Info.plist comes from packaging/Info.plist.in (shared with the calendar
# crate's examples): bundle id, Calendar/Apple Events usage descriptions.
# Why a bundle: macOS (TCC) shows the Calendar prompt only for an app whose
# Info.plist carries NSCalendarsFullAccessUsageDescription, and it records the
# grant against that app. Run unbundled from a terminal, the permission belongs
# to the terminal app instead.
#
# Ad-hoc signing (`codesign -s -`) is enough to run locally. Every new ad-hoc
# build has a new code hash, so macOS may ask for Calendar/Full Disk Access
# again after an update. A stable Developer ID signature would avoid that.
#
# Bundle layout: Contents/MacOS/nod (CFBundleExecutable) plus
# Contents/MacOS/daily, a copy of it (codesign turns a hard link into a
# separately signed file anyway): pre-rename routines call
# Daily.app/Contents/MacOS/daily, and the 0.4.x updater requires that file to
# be a regular file (a symlink would be refused). The binary behaves the same
# under either name.
#
# Env: BUNDLE_ID (default dev.wachtelhund.nod; release.sh also builds a copy
# with the legacy id dev.wachtelhund.daily, the only id the 0.4.x updater
# accepts), CARGO_TARGET_DIR. Prints the bundle path on the last line (for
# scripts/release.sh).
set -euo pipefail
cd "$(dirname "$0")/.."

build=1
out_dir="dist"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --no-build) build=0 ;;
    --out) out_dir="$2"; shift ;;
    --version) export DAILY_BUILD_VERSION="${2#v}"; shift ;;
    -h|--help) sed -n '2,38p' "$0"; exit 0 ;;
    *) echo "bundle.sh: unknown argument: $1" >&2; exit 64 ;;
  esac
  shift
done

cargo_version=$(cargo pkgid -p daily-app | sed -E 's/.*[@#]([0-9][^@#]*)$/\1/')
version="${DAILY_BUILD_VERSION:-$cargo_version}"
if ! [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
  echo "bundle.sh: not a semver version: $version" >&2
  exit 2
fi
bundle_id="${BUNDLE_ID:-dev.wachtelhund.nod}"
case "$bundle_id" in
  dev.wachtelhund.nod|dev.wachtelhund.daily) ;;
  *) echo "bundle.sh: warning: bundle id $bundle_id; the self-updater will refuse this bundle" >&2 ;;
esac

profile="${DAILY_BUNDLE_PROFILE:-release}"
target_dir="${CARGO_TARGET_DIR:-target}"
if [[ "$profile" == "release" ]]; then
  [[ "$build" == 1 ]] && cargo build --release -p daily-app >&2
  out_bin="$target_dir/release"
else
  [[ "$build" == 1 ]] && cargo build -p daily-app >&2
  out_bin="$target_dir/debug"
fi
# The cargo binary is `nod` (v0.5.0); `daily` until that rename is merged.
bin="$out_bin/nod"
[[ -x "$bin" ]] || bin="$out_bin/daily"
[[ -x "$bin" ]] || { echo "bundle.sh: missing $bin (build first or drop --no-build)" >&2; exit 1; }

built=$("$bin" --version | awk '{print $2}')
if [[ "$built" != "$version" ]]; then
  echo "bundle.sh: binary reports $built, expected $version" >&2
  exit 1
fi

app="$out_dir/Nod.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin" "$app/Contents/MacOS/nod"
cp "$app/Contents/MacOS/nod" "$app/Contents/MacOS/daily"
display_name="Quest!"
sed -e "s/@NAME@/$display_name/g" \
    -e "s/@EXECUTABLE@/nod/g" \
    -e "s/@BUNDLE_ID@/$bundle_id/g" \
    -e "s/@VERSION@/$version/g" \
    packaging/Info.plist.in > "$app/Contents/Info.plist"
printf 'APPL????' > "$app/Contents/PkgInfo"
# Finder/Launchpad name (LSHasLocalizedDisplayName); the menu bar uses CFBundleName.
mkdir -p "$app/Contents/Resources/en.lproj"
printf '"CFBundleDisplayName" = "%s";\n"CFBundleName" = "%s";\n' "$display_name" "$display_name" \
  > "$app/Contents/Resources/en.lproj/InfoPlist.strings"
plutil -lint -s "$app/Contents/Info.plist"

# Signature. Default: ad-hoc (no identity, no keys). NOD_SIGN_IDENTITY=<a
# "Developer ID Application: ..." identity in the login keychain> signs with
# the hardened runtime, a secure timestamp and packaging/Nod.entitlements
# (needed for notarization; scripts/release.sh notarizes). Inner code first:
# the extra `daily` executable is nested code and is signed before the bundle.
# NOD_SIGN_DRYRUN=1 prints the Developer ID commands instead of running them
# and signs ad-hoc for real, so the bundle stays usable (tests, no Apple).
identity="${NOD_SIGN_IDENTITY:--}"
dryrun="${NOD_SIGN_DRYRUN:-0}"
apple() { # print, then run unless dry-run
  printf '+ %s\n' "$*" >&2
  [[ "$dryrun" == 1 ]] || "$@"
}
adhoc() {
  codesign --force --sign - --timestamp=none --identifier "$bundle_id" "$app" >&2
}
if [[ "$identity" == "-" ]]; then
  adhoc
else
  sign=(codesign --force --sign "$identity" --options runtime --timestamp
        --entitlements packaging/Nod.entitlements)
  apple "${sign[@]}" --identifier "$bundle_id.daily" "$app/Contents/MacOS/daily" >&2
  apple "${sign[@]}" --identifier "$bundle_id" "$app" >&2
  [[ "$dryrun" == 1 ]] && adhoc
fi
codesign --verify --strict --deep "$app" >&2
if [[ "$identity" != "-" && "$dryrun" != 1 ]]; then
  # The signature must carry the hardened runtime and a team (notarization needs both).
  info=$(codesign -dv --verbose=2 "$app" 2>&1)
  grep -q 'flags=.*runtime' <<<"$info" || { echo "bundle.sh: no hardened runtime in the signature" >&2; exit 1; }
  grep -q '^TeamIdentifier=[A-Z0-9]\{10\}$' <<<"$info" || { echo "bundle.sh: signature has no team" >&2; exit 1; }
fi

echo "bundled $display_name $version as Nod.app ($bundle_id)" >&2
echo "$app"
