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
#   Quest-<version>.dmg (+ .sha256)      drag-to-Applications image for new
#                                        installs on other Macs (docs/INSTALL.md)
#
# Code signing (see docs/INSTALL.md, "For maintainers", and docs/UPDATING-SIGNED.md):
#   Unset NOD_SIGN_IDENTITY: ad-hoc (local use; other Macs need the first-open steps).
#   NOD_SIGN_IDENTITY="Developer ID Application: ..." (an identity in the login
#   keychain): for EACH bundle (Nod, and Daily with the legacy id, signed separately):
#     sign (inner `daily` first, hardened runtime, timestamp, entitlements),
#     notarize the app (`xcrun notarytool submit --wait --keychain-profile
#     "${NOD_NOTARY_PROFILE:-nod-notary}"`), staple, verify (codesign --verify
#     --deep --strict, stapler validate, spctl -t exec), then zip; and for the
#     dmg: sign, notarize, staple, verify (stapler validate, spctl -t install).
#   Any failed step fails the release. The notary profile is created once with
#   `xcrun notarytool store-credentials`; nothing is read from the repo.
#   NOD_SIGN_DRYRUN=1: print every Apple command instead of running it (bundles
#   are signed ad-hoc for real) to test this script without Apple.
#   NOD_SKIP_NOTARIZE=1: sign but do not notarize (local tests only; never publish).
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

# Signing: a Developer ID only when NOD_SIGN_IDENTITY names one.
identity="${NOD_SIGN_IDENTITY:--}"
dryrun="${NOD_SIGN_DRYRUN:-0}"
notary="${NOD_NOTARY_PROFILE:-nod-notary}"
notarize_on=1
if [ "$identity" = "-" ]; then
  echo "release.sh: signing ad-hoc (NOD_SIGN_IDENTITY not set): other Macs need the" >&2
  echo "  first-open steps in docs/INSTALL.md" >&2
  notarize_on=0
else
  case "$identity" in
    "Developer ID Application: "*) ;;
    *) echo "release.sh: NOD_SIGN_IDENTITY must be a \"Developer ID Application: ...\" identity" >&2; exit 1 ;;
  esac
  echo "release.sh: signing with a Developer ID identity; notary profile: $notary" >&2
  if [ "${NOD_SKIP_NOTARIZE:-0}" = 1 ]; then
    echo "release.sh: WARNING: NOD_SKIP_NOTARIZE=1: not notarized, do not publish this build" >&2
    notarize_on=0
  fi
  [ "$dryrun" = 1 ] && echo "release.sh: dry run: Apple commands are printed, not run" >&2
fi
export NOD_SIGN_IDENTITY="$identity" NOD_SIGN_DRYRUN="$dryrun"

# Print an Apple command, then run it (unless dry-run). set -e fails the release on error.
apple() {
  printf '+ %s\n' "$*" >&2
  [ "$dryrun" = 1 ] || "$@"
}
# Notarize a zip or dmg and wait; anything but "Accepted" fails the release.
notarize() {
  printf '+ xcrun notarytool submit %s --keychain-profile %s --wait\n' "$1" "$notary" >&2
  [ "$dryrun" = 1 ] && return 0
  local out status
  out=$(xcrun notarytool submit "$1" --keychain-profile "$notary" --wait --output-format json)
  status=$(plutil -extract status raw -o - - <<<"$out" 2>/dev/null || echo unknown)
  echo "release.sh: notarization of $(basename "$1"): $status" >&2
  if [ "$status" != "Accepted" ]; then
    echo "release.sh: notarization failed; see: xcrun notarytool log <id> --keychain-profile $notary" >&2
    echo "$out" >&2
    exit 1
  fi
}
# Verify a signed (and, when notarized, stapled) app.
verify_app() {
  apple codesign --verify --deep --strict --verbose=2 "$1"
  if [ "$notarize_on" = 1 ]; then
    apple xcrun stapler validate "$1"
    apple spctl -a -vv -t exec "$1"
  fi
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
  if [ "$notarize_on" = 1 ]; then
    # Notarize this bundle (its own id, so its own submission), then staple
    # the ticket so the zip (and the dmg) carry it.
    ditto -c -k --keepParent "$app" "$stage/notarize-$flavour.zip"
    notarize "$stage/notarize-$flavour.zip"
    apple xcrun stapler staple "$app"
  fi
  [ "$identity" != "-" ] && verify_app "$app"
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
    minisign -S -s "$DAILY_MINISIGN_KEY" -m "$dist/$zip_name" -t "Quest! $version" \
      -x "$dist/$zip_name.minisig"
    assets+=("$dist/$zip_name.minisig")
  fi
  if [ "$flavour" = nod ]; then
    # Drag-to-Applications image for new installs (the updater keeps using the zips).
    dmg_name="Quest-$version.dmg"
    rm -f "$dist/$dmg_name" "$dist/$dmg_name.sha256"
    scripts/make-dmg.sh "$app" "$dist/$dmg_name" "Quest! $version" >/dev/null
    if [ "$identity" != "-" ]; then
      apple codesign --force --sign "$identity" --timestamp "$dist/$dmg_name"
      apple codesign --verify --strict --verbose=2 "$dist/$dmg_name"
    fi
    if [ "$notarize_on" = 1 ]; then
      notarize "$dist/$dmg_name"
      apple xcrun stapler staple "$dist/$dmg_name"
      apple xcrun stapler validate "$dist/$dmg_name"
      apple spctl -a -vv -t install "$dist/$dmg_name"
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
if [ "$identity" = "-" ]; then
  echo "Signature: ad-hoc (not notarized)"
elif [ "$dryrun" = 1 ]; then
  echo "Signature: DRY RUN (Developer ID commands printed, bundles signed ad-hoc)"
elif [ "$notarize_on" = 1 ]; then
  echo "Signature: Developer ID, notarized and stapled (Nod, Daily, dmg); all verifications passed"
else
  echo "Signature: Developer ID, NOT notarized (NOD_SKIP_NOTARIZE=1): do not publish"
fi
echo "Release $version prepared:"
for a in "${assets[@]}"; do
  printf '  %s  (%s bytes)\n' "$a" "$(stat -f %z "$a")"
done
for z in "${zips[@]}" "Quest-$version.dmg"; do echo "SHA256 $z: $(cut -d' ' -f1 "$dist/$z.sha256")"; done
echo
notes_file="docs/release-notes/$version.md"
echo "Publish (operator):"
if [ -f "$notes_file" ]; then
  printf '  gh release create v%s --repo %s --title "Quest! v%s" --notes-file %q' \
    "$version" "$repo" "$version" "$notes_file"
else
  echo "release.sh: no $notes_file: the release body will be just the version" >&2
  printf '  gh release create v%s --repo %s --title "Quest! v%s" --notes "Quest! v%s"' \
    "$version" "$repo" "$version" "$version"
fi
for a in "${assets[@]}"; do printf ' %q' "$a"; done
echo
