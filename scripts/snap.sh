#!/usr/bin/env bash
# Render every screen headlessly with demo data to PNGs in snap/ (gitignored).
#   scripts/snap.sh                    all screens -> snap/<screen>.png + INDEX.md
#   SNAP_ONLY=overview,mail scripts/snap.sh
#   scripts/snap.sh --quest            every screen in the Quest look -> snap/<screen>-quest.png,
#                                      plus the buttons sheet in both looks
#   scripts/snap.sh --long             long-text / HTML-entity stress fixtures -> snap/<screen>-long.png
#   scripts/snap.sh --sizes [LIST]     every screen, demo + long fixtures, at each window size
#                                      (default 900x600,1100x700,1440x900,1920x1080)
#                                      -> snap/<screen>[-long]@WxH.png
#   scripts/snap.sh --frames           animations as frame sequences at fixed
#                                      timestamps -> snap/anim-<name>-NN.png,
#                                      contact sheets anim-<name>-sheet.png, ANIM.md
#                                      (SNAP_FRAMES_MS=0,40,80 overrides timestamps)
#   scripts/snap.sh --video            --frames plus an mp4 per animation (needs ffmpeg; skipped otherwise)
#   scripts/snap.sh --hover            a real cursor: hover-card, hover-button, hover-row,
#                                      press-button -> snap/<name>.png
#   scripts/snap.sh --bench-anim       real window: frame time p50/p99 while animating
# Uses iced_test's simulator with the tiny-skia renderer: no window, no GPU,
# works while the screen is locked. Frames are 2880x1800 (1440x900 @2x).
set -euo pipefail
cd "$(dirname "$0")/.."
export SNAP_DIR="${SNAP_DIR:-$PWD/snap}"
export ICED_TEST_BACKEND="${ICED_TEST_BACKEND:-tiny-skia}"
mkdir -p "$SNAP_DIR"
run() {
  cargo test -q -p daily-app --bin nod -- --ignored --exact "$1" --nocapture 2>&1 \
    | grep -E "^snap:|panicked|error|warning: unused" || true
}
case "${1:-}" in
  "")
    run ui::snap::snap_all
    run ui::snap_theme::snap_theme
    # GitHub / AI panel / update pill with long text at 900x600 .. 1920x1080.
    run ui::snap_ui3::snap_ui3_sizes
    run ui::snap_ui3::snap_hover
    echo "index: $SNAP_DIR/INDEX.md"
    ;;
  --hover)
    run ui::snap_ui3::snap_hover
    ;;
  --quest)
    SNAP_SETS=quest run ui::snap::snap_all
    run ui::snap_theme::snap_theme
    echo "index: $SNAP_DIR/INDEX.md"
    ;;
  --long)
    SNAP_SETS=long run ui::snap::snap_all
    echo "index: $SNAP_DIR/INDEX.md"
    ;;
  --sizes)
    SNAP_SIZES="${2:-900x600,1100x700,1440x900,1920x1080}" SNAP_SETS=demo,long run ui::snap::snap_all
    echo "index: $SNAP_DIR/INDEX.md"
    ;;
  --frames|--video)
    run ui::snap::snap_frames
    echo "index: $SNAP_DIR/ANIM.md"
    if [ "$1" = --video ]; then
      if command -v ffmpeg >/dev/null; then
        for first in "$SNAP_DIR"/anim-*-00.png; do
          name=$(basename "$first" -00.png)
          ffmpeg -loglevel error -y -framerate 4 -i "$SNAP_DIR/$name-%02d.png" \
            -vf "scale=1440:-2,format=yuv420p" "$SNAP_DIR/$name.mp4"
          echo "video: $SNAP_DIR/$name.mp4"
        done
      else
        echo "video: skipped (ffmpeg not installed)"
      fi
    fi
    ;;
  --bench-anim)
    # Fixtures in a throwaway home: never touches the real store or socket.
    home=$(mktemp -d)
    DAILY_FIXTURES=1 DAILY_HOME="$home" \
      cargo run -q --release -p daily-app --bin nod -- --bench-anim
    rm -rf "$home"
    ;;
  *)
    echo "usage: scripts/snap.sh [--long|--sizes [LIST]|--frames|--video|--hover|--bench-anim]" >&2
    exit 2
    ;;
esac
