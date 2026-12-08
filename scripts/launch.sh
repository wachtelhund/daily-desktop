#!/usr/bin/env bash
# Build the release binary and start Daily.
#   scripts/launch.sh                         normal start
#   DAILY_FIXTURES=1 scripts/launch.sh        sources serve fictional demo data
#   DAILY_TRACE_STARTUP=1 scripts/launch.sh   print time to first view
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release -p daily-app
exec ./target/release/daily "$@"
