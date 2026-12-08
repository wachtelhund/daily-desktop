#!/usr/bin/env bash
# Prepare a release: build, bundle, zip, checksum (+ optional signature).
#
#   scripts/release.sh <version>          e.g. scripts/release.sh 0.0.2
#
# Bumps nothing: <version> must equal the Cargo workspace version
# ([workspace.package] version in Cargo.toml), or be set explicitly with
# DAILY_BUILD_VERSION=<version> (used by scripts/update-e2e.sh).
#
# Output in dist/ (override with DIST_DIR):
#   Daily-<version>-aarch64.zip
#   Daily-<version>-aarch64.zip.sha256
#   Daily-<version>-aarch64.zip.minisig   only with DAILY_MINISIGN_KEY
#
# Signing (optional): DAILY_MINISIGN_KEY=<path to a minisign secret key kept
# outside the repo> signs the zip. Build with DAILY_UPDATE_PUBKEY=<base64
# public key> so the app requires the signature.
#
# Publishing is the operator's step: this prints the `gh release create`
# command and runs nothing against GitHub.
set -euo pipefail
cd "$(dirname "$0")/.."

repo="wachtelhund/daily-desktop"
version="${1:-}"
version="${version#v}"
if ! [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
  echo "usage: scripts/release.sh <version>   (semver, e.g. 0.0.2)" >&2
  exit 2
fi
if [ "$(uname -m)" != "arm64" ]; then
  echo "release.sh: assets are named aarch64; build on Apple silicon" >&2
  exit 1
fi

cargo_version=$(cargo pkgid -p daily-app | sed -E 's/.*[@#]([0-9][^@#]*)$/\1/')
if [ "$version" != "$cargo_version" ]; then
  if [ "${DAILY_BUILD_VERSION:-}" != "$version" ]; then
    echo "release.sh: version $version does not match Cargo.toml ($cargo_version)." >&2
    echo "  Set [workspace.package] version = \"$version\" in Cargo.toml and commit," >&2
    echo "  or pass DAILY_BUILD_VERSION=$version explicitly." >&2
    exit 1
  fi
  echo "release.sh: building $version via DAILY_BUILD_VERSION (Cargo.toml says $cargo_version)" >&2
fi
export DAILY_BUILD_VERSION="$version"

if [ -n "$(git status --porcelain 2>/dev/null)" ]; then
  echo "release.sh: warning: working tree has uncommitted changes" >&2
fi

dist="${DIST_DIR:-dist}"
mkdir -p "$dist"
stage="$dist/.build-$version"
rm -rf "$stage"
app=$(scripts/bundle.sh --out "$stage")

zip_name="Daily-$version-aarch64.zip"
rm -f "$dist/$zip_name" "$dist/$zip_name.sha256" "$dist/$zip_name.minisig"
# ditto keeps the bundle's metadata and code signature intact.
ditto -c -k --keepParent "$app" "$dist/$zip_name"
rm -rf "$stage"
(cd "$dist" && shasum -a 256 "$zip_name" > "$zip_name.sha256")

assets=("$dist/$zip_name" "$dist/$zip_name.sha256")
if [ -n "${DAILY_MINISIGN_KEY:-}" ]; then
  if ! command -v minisign >/dev/null 2>&1; then
    echo "release.sh: DAILY_MINISIGN_KEY is set but minisign is not installed" >&2
    exit 1
  fi
  minisign -S -s "$DAILY_MINISIGN_KEY" -m "$dist/$zip_name" -t "Daily $version" \
    -x "$dist/$zip_name.minisig"
  assets+=("$dist/$zip_name.minisig")
  if [ -z "${DAILY_UPDATE_PUBKEY:-}" ]; then
    echo "release.sh: note: built without DAILY_UPDATE_PUBKEY; this build will not require signatures" >&2
  fi
fi

echo
echo "Release $version prepared:"
for a in "${assets[@]}"; do
  printf '  %s  (%s bytes)\n' "$a" "$(stat -f %z "$a")"
done
echo "SHA256: $(cut -d' ' -f1 "$dist/$zip_name.sha256")"
echo
echo "Publish (operator):"
printf '  gh release create v%s --repo %s --title "Daily v%s" --notes "Daily v%s"' \
  "$version" "$repo" "$version" "$version"
for a in "${assets[@]}"; do printf ' %q' "$a"; done
echo
