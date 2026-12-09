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
#   Nod-<version>-aarch64.zip            Nod.app, id dev.wachtelhund.nod (v0.5.0+ updaters)
#   Daily-<version>-aarch64.zip          Nod.app, id dev.wachtelhund.daily: the name and id
#                                        the installed 0.4.x updater requires
#   <zip>.sha256 for each, <zip>.minisig only with DAILY_MINISIGN_KEY
#   Nod-<version>.dmg (+ .sha256)        drag-to-Applications image for new
#                                        installs on other Macs (docs/INSTALL.md)
#
# Code signing (see docs/INSTALL.md, "For maintainers"):
#   NOD_SIGN_IDENTITY="Developer ID Application: ..."   sign with that identity;
#   otherwise the first Developer ID Application identity in the keychain is
#   used if there is one, else ad-hoc. NOD_ADHOC=1 forces ad-hoc.
#   NOD_NOTARY_PROFILE=<notarytool keychain profile> (created once with
#   `xcrun notarytool store-credentials`) notarizes and staples the app and
#   the dmg. Credentials stay in the keychain: nothing is read from the repo.
#
# Signing (optional): DAILY_MINISIGN_KEY=<path to a minisign secret key kept
# outside the repo> signs the zip. Build with DAILY_UPDATE_PUBKEY=<base64
# public key> so the app requires the signature.
#
# Release notes: docs/release-notes/<version>.md, if present, becomes the
# GitHub release body (--notes-file); otherwise the body is "Nod <version>".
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

# Signing identity: explicit, else a Developer ID from the keychain, else ad-hoc.
identity="${NOD_SIGN_IDENTITY:-}"
if [ -z "$identity" ] && [ "${NOD_ADHOC:-0}" != 1 ]; then
  identity=$(security find-identity -v -p codesigning 2>/dev/null \
    | sed -nE 's/.*"(Developer ID Application: [^"]+)".*/\1/p' | head -n 1 || true)
fi
identity="${identity:--}"
notary="${NOD_NOTARY_PROFILE:-}"
if [ "$identity" = "-" ]; then
  echo "release.sh: signing ad-hoc (no Developer ID identity): other Macs need the" >&2
  echo "  first-open steps in docs/INSTALL.md" >&2
  notary=""
else
  echo "release.sh: signing with a Developer ID identity from the keychain" >&2
  [ -n "$notary" ] || echo "release.sh: NOD_NOTARY_PROFILE not set: signed but not notarized" >&2
fi
export NOD_SIGN_IDENTITY="$identity"

# Notarize a file (zip or dmg) with the stored keychain profile and wait.
notarize() {
  xcrun notarytool submit "$1" --keychain-profile "$notary" --wait
}

dist="${DIST_DIR:-dist}"
mkdir -p "$dist"
stage="$dist/.build-$version"
rm -rf "$stage"

# One build, two bundles (both Nod.app, same binary):
#   Nod-<v>   bundle id dev.wachtelhund.nod   for v0.5.0+ updaters;
#   Daily-<v> bundle id dev.wachtelhund.daily for installed 0.4.x updaters,
#             which only look for this name and only accept the old id.
assets=()
zips=()
for flavour in nod daily; do
  if [ "$flavour" = nod ]; then
    zip_name="Nod-$version-aarch64.zip" id=dev.wachtelhund.nod build_flag=""
  else
    zip_name="Daily-$version-aarch64.zip" id=dev.wachtelhund.daily build_flag="--no-build"
  fi
  app=$(BUNDLE_ID="$id" scripts/bundle.sh $build_flag --out "$stage/$flavour")
  rm -f "$dist/$zip_name" "$dist/$zip_name.sha256" "$dist/$zip_name.minisig"
  if [ -n "$notary" ]; then
    # Notarize the app (submitted as a temporary zip), then staple the ticket
    # so the zip and dmg below carry it.
    ditto -c -k --keepParent "$app" "$stage/notarize-$flavour.zip"
    notarize "$stage/notarize-$flavour.zip"
    xcrun stapler staple "$app"
  fi
  # ditto keeps the bundle's metadata and code signature intact.
  ditto -c -k --keepParent "$app" "$dist/$zip_name"
  (cd "$dist" && shasum -a 256 "$zip_name" > "$zip_name.sha256")
  assets+=("$dist/$zip_name" "$dist/$zip_name.sha256")
  zips+=("$zip_name")
  if [ -n "${DAILY_MINISIGN_KEY:-}" ]; then
    if ! command -v minisign >/dev/null 2>&1; then
      echo "release.sh: DAILY_MINISIGN_KEY is set but minisign is not installed" >&2
      exit 1
    fi
    minisign -S -s "$DAILY_MINISIGN_KEY" -m "$dist/$zip_name" -t "Nod $version" \
      -x "$dist/$zip_name.minisig"
    assets+=("$dist/$zip_name.minisig")
  fi
  if [ "$flavour" = nod ]; then
    # Drag-to-Applications image for new installs (the updater keeps using the zips).
    dmg_name="Nod-$version.dmg"
    rm -f "$dist/$dmg_name" "$dist/$dmg_name.sha256"
    scripts/make-dmg.sh "$app" "$dist/$dmg_name" "Nod $version" >/dev/null
    if [ "$identity" != "-" ]; then
      codesign --force --sign "$identity" --timestamp "$dist/$dmg_name"
    fi
    if [ -n "$notary" ]; then
      notarize "$dist/$dmg_name"
      xcrun stapler staple "$dist/$dmg_name"
    fi
    (cd "$dist" && shasum -a 256 "$dmg_name" > "$dmg_name.sha256")
    assets+=("$dist/$dmg_name" "$dist/$dmg_name.sha256")
  fi
done
rm -rf "$stage"
if [ -n "${DAILY_MINISIGN_KEY:-}" ] && [ -z "${DAILY_UPDATE_PUBKEY:-}" ]; then
  echo "release.sh: note: built without DAILY_UPDATE_PUBKEY; this build will not require signatures" >&2
fi

echo
echo "Release $version prepared:"
for a in "${assets[@]}"; do
  printf '  %s  (%s bytes)\n' "$a" "$(stat -f %z "$a")"
done
for z in "${zips[@]}" "Nod-$version.dmg"; do echo "SHA256 $z: $(cut -d' ' -f1 "$dist/$z.sha256")"; done
echo
notes_file="docs/release-notes/$version.md"
echo "Publish (operator):"
if [ -f "$notes_file" ]; then
  printf '  gh release create v%s --repo %s --title "Nod v%s" --notes-file %q' \
    "$version" "$repo" "$version" "$notes_file"
else
  echo "release.sh: no $notes_file: the release body will be just the version" >&2
  printf '  gh release create v%s --repo %s --title "Nod v%s" --notes "Nod v%s"' \
    "$version" "$repo" "$version" "$version"
fi
for a in "${assets[@]}"; do printf ' %q' "$a"; done
echo
