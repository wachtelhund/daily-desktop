#!/usr/bin/env bash
# Build a drag-to-Applications disk image for an app bundle.
#
#   scripts/make-dmg.sh <path/to/Nod.app> <out.dmg> [volume name]
#
# The image holds the app and an "Applications" symlink, compressed (UDZO),
# read-only. No signing here: sign the app before, and the dmg after if you
# notarize (see scripts/release.sh). Used by release.sh; tested on a dummy
# bundle by scripts/test-make-dmg.sh.
set -euo pipefail

app="${1:-}"
out="${2:-}"
vol="${3:-Nod}"
if [ -z "$app" ] || [ -z "$out" ] || [ ! -d "$app" ]; then
  echo "usage: scripts/make-dmg.sh <path/to/App.app> <out.dmg> [volume name]" >&2
  exit 2
fi
case "$app" in *.app|*.app/) ;; *) echo "make-dmg.sh: $app is not an .app bundle" >&2; exit 2 ;; esac

src=$(mktemp -d "${TMPDIR:-/tmp}/nod-dmg.XXXXXX")
trap 'rm -rf "$src"' EXIT
# ditto keeps the bundle's code signature and extended attributes.
ditto "$app" "$src/$(basename "${app%/}")"
ln -s /Applications "$src/Applications"

rm -f "$out"
hdiutil create -quiet -volname "$vol" -srcfolder "$src" -fs HFS+ \
  -format UDZO -imagekey zlib-level=9 -ov "$out"
hdiutil verify -quiet "$out"
echo "$out"
