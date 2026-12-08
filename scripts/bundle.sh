#!/usr/bin/env bash
# Build Daily.app: release binary + Info.plist + ad-hoc code signature.
#
#   scripts/bundle.sh                    -> dist/Daily.app
#   scripts/bundle.sh --out <dir>        -> <dir>/Daily.app
#
# Version: the Cargo workspace version, or DAILY_BUILD_VERSION when set
# explicitly (it is also compiled into the binary, so the app reports it).
# DAILY_BUNDLE_PROFILE=debug bundles a debug build (faster, for local tests).
# DAILY_UPDATE_PUBKEY (base64 minisign public key) at build time makes the app
# require signed updates.
set -euo pipefail
cd "$(dirname "$0")/.."

out="dist"
while [ $# -gt 0 ]; do
  case "$1" in
    --out) out="$2"; shift 2 ;;
    -h|--help) sed -n '2,12p' "$0"; exit 0 ;;
    *) echo "bundle.sh: unknown argument: $1" >&2; exit 2 ;;
  esac
done

cargo_version=$(cargo pkgid -p daily-app | sed -E 's/.*[@#]([0-9][^@#]*)$/\1/')
version="${DAILY_BUILD_VERSION:-$cargo_version}"
if ! [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
  echo "bundle.sh: not a semver version: $version" >&2
  exit 2
fi

profile="${DAILY_BUNDLE_PROFILE:-release}"
target_dir="${CARGO_TARGET_DIR:-target}"
if [ "$profile" = "release" ]; then
  cargo build --release -p daily-app >&2
  bin="$target_dir/release/daily"
else
  cargo build -p daily-app >&2
  bin="$target_dir/debug/daily"
fi

built=$("$bin" --version | awk '{print $2}')
if [ "$built" != "$version" ]; then
  echo "bundle.sh: binary reports $built, expected $version" >&2
  exit 1
fi

mkdir -p "$out"
app="$out/Daily.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin" "$app/Contents/MacOS/daily"
build_no=$(git rev-list --count HEAD 2>/dev/null || echo 0)
sed -e "s/@VERSION@/$version/g" -e "s/@BUILD@/$build_no/g" scripts/Info.plist.in \
  > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist" >/dev/null
printf 'APPL????' > "$app/Contents/PkgInfo"

# Ad-hoc signature: no identity, no keys.
codesign --force --sign - --timestamp=none "$app" >&2
codesign --verify --strict "$app" >&2

echo "$app"
