#!/usr/bin/env bash
# Test make-dmg.sh on a tiny dummy bundle (no cargo build, no signing identity):
# the image mounts read-only and holds <App>.app with its executable plus an
# Applications symlink.
set -euo pipefail
cd "$(dirname "$0")/.."

work=$(mktemp -d "${TMPDIR:-/tmp}/nod-dmg-test.XXXXXX")
mnt="$work/mnt"
cleanup() {
  hdiutil detach -quiet "$mnt" 2>/dev/null || true
  rm -rf "$work"
}
trap cleanup EXIT

app="$work/Dummy.app"
mkdir -p "$app/Contents/MacOS" "$mnt"
printf '#!/bin/sh\necho dummy\n' > "$app/Contents/MacOS/dummy"
chmod +x "$app/Contents/MacOS/dummy"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>dummy</string>
  <key>CFBundleIdentifier</key><string>invalid.example.dummy</string>
</dict></plist>
PLIST

out=$(scripts/make-dmg.sh "$app" "$work/Dummy-0.0.0.dmg" "Dummy 0.0.0")
[ -s "$out" ] || { echo "FAIL: no dmg" >&2; exit 1; }

hdiutil attach -quiet -nobrowse -readonly -mountpoint "$mnt" "$out"
[ -x "$mnt/Dummy.app/Contents/MacOS/dummy" ] || { echo "FAIL: app missing in dmg" >&2; exit 1; }
[ "$(readlink "$mnt/Applications")" = /Applications ] || { echo "FAIL: no Applications link" >&2; exit 1; }
[ "$("$mnt/Dummy.app/Contents/MacOS/dummy")" = dummy ] || { echo "FAIL: app does not run" >&2; exit 1; }

# Bad input is refused.
if scripts/make-dmg.sh "$work" "$work/x.dmg" 2>/dev/null; then
  echo "FAIL: accepted a non-.app folder" >&2; exit 1
fi
echo "make-dmg: OK ($(stat -f %z "$out") bytes)"
