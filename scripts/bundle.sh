#!/usr/bin/env bash
# Build Daily.app: the `daily` binary + Info.plist + ad-hoc code signature.
#
#   scripts/bundle.sh                    build release, write dist/Daily.app
#   scripts/bundle.sh --no-build         bundle an existing binary
#   scripts/bundle.sh --out DIR          write DIR/Daily.app instead of dist/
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
# Env: BUNDLE_ID (default dev.wachtelhund.daily; the updater only accepts
# that id), CARGO_TARGET_DIR. Prints the bundle path on the last line (for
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
    -h|--help) sed -n '2,29p' "$0"; exit 0 ;;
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
bundle_id="${BUNDLE_ID:-dev.wachtelhund.daily}"
if [[ "$bundle_id" != "dev.wachtelhund.daily" ]]; then
  echo "bundle.sh: warning: bundle id $bundle_id; the self-updater will refuse this bundle" >&2
fi

profile="${DAILY_BUNDLE_PROFILE:-release}"
target_dir="${CARGO_TARGET_DIR:-target}"
if [[ "$profile" == "release" ]]; then
  [[ "$build" == 1 ]] && cargo build --release -p daily-app >&2
  bin="$target_dir/release/daily"
else
  [[ "$build" == 1 ]] && cargo build -p daily-app >&2
  bin="$target_dir/debug/daily"
fi
[[ -x "$bin" ]] || { echo "bundle.sh: missing $bin (build first or drop --no-build)" >&2; exit 1; }

built=$("$bin" --version | awk '{print $2}')
if [[ "$built" != "$version" ]]; then
  echo "bundle.sh: binary reports $built, expected $version" >&2
  exit 1
fi

app="$out_dir/Daily.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin" "$app/Contents/MacOS/daily"
sed -e "s/@NAME@/Daily/g" \
    -e "s/@EXECUTABLE@/daily/g" \
    -e "s/@BUNDLE_ID@/$bundle_id/g" \
    -e "s/@VERSION@/$version/g" \
    packaging/Info.plist.in > "$app/Contents/Info.plist"
printf 'APPL????' > "$app/Contents/PkgInfo"
plutil -lint -s "$app/Contents/Info.plist"

# Ad-hoc signature: no identity, no keys.
codesign --force --sign - --timestamp=none --identifier "$bundle_id" "$app" >&2
codesign --verify --strict "$app" >&2

echo "bundled Daily $version ($bundle_id)" >&2
echo "$app"
