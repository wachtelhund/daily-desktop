#!/usr/bin/env bash
# Render every screen headlessly with demo data to PNGs in snap/ (gitignored).
#   scripts/snap.sh                    all screens
#   SNAP_ONLY=overview,mail scripts/snap.sh
# Uses iced_test's simulator with the tiny-skia renderer: no window, no GPU,
# works while the screen is locked. Output: snap/<screen>.png (2880x1800) + snap/INDEX.md.
set -euo pipefail
cd "$(dirname "$0")/.."
export SNAP_DIR="${SNAP_DIR:-$PWD/snap}"
export ICED_TEST_BACKEND="${ICED_TEST_BACKEND:-tiny-skia}"
mkdir -p "$SNAP_DIR"
cargo test -q -p daily-app --bin daily -- --ignored --exact ui::snap::snap_all --nocapture 2>&1 \
  | grep -E "^snap:|panicked|error|warning: unused" || true
echo "index: $SNAP_DIR/INDEX.md"
