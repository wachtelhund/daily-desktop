#!/usr/bin/env bash
# Build Daily.app: the release `daily` binary + Info.plist + ad-hoc signature.
#
#   scripts/bundle.sh                    build release, write dist/Daily.app
#   scripts/bundle.sh --no-build         bundle an existing target/release/daily
#   scripts/bundle.sh --out DIR          write DIR/Daily.app instead of dist/
#   scripts/bundle.sh --version X.Y.Z    override CFBundleShortVersionString
#
# Why a bundle: macOS (TCC) shows the Calendar prompt only for an app whose
# Info.plist carries NSCalendarsFullAccessUsageDescription, and it records the
# grant against that app. Run unbundled from a terminal, the permission belongs
# to the terminal app instead.
#
# Ad-hoc signing (`codesign -s -`) is enough to run locally. Every new ad-hoc
# build has a new code hash, so macOS may ask for Calendar/Full Disk Access
# again after an update. A stable Developer ID signature would avoid that.
#
# Env: BUNDLE_ID (default app.daily.desktop), CARGO_TARGET_DIR.
# Prints the bundle path on the last line (for scripts/release.sh).
set -euo pipefail
cd "$(dirname "$0")/.."

build=1
out_dir="dist"
version=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --no-build) build=0 ;;
    --out) out_dir="$2"; shift ;;
    --version) version="$2"; shift ;;
    -h|--help) sed -n '2,19p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 64 ;;
  esac
  shift
done

if [[ -z "$version" ]]; then
  version="$(cargo metadata --no-deps --format-version 1 \
    | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="daily-app"))')"
fi
bundle_id="${BUNDLE_ID:-app.daily.desktop}"
target_dir="${CARGO_TARGET_DIR:-target}"

if [[ "$build" == 1 ]]; then
  cargo build --release -p daily-app
fi
bin="$target_dir/release/daily"
[[ -x "$bin" ]] || { echo "missing $bin (build first or drop --no-build)" >&2; exit 1; }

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

codesign --force --sign - --timestamp=none --identifier "$bundle_id" "$app"
codesign --verify --strict "$app"

echo "bundled Daily $version ($bundle_id)" >&2
echo "$app"
