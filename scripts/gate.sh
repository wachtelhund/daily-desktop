#!/usr/bin/env bash
# Gate: must be green before any task is done.
set -euo pipefail
cd "$(dirname "$0")/.."

echo "== cargo fmt --check"
cargo fmt --all --check
echo "== cargo clippy (-D warnings)"
cargo clippy --workspace --all-targets -- -D warnings
echo "== cargo test"
cargo test --workspace
echo "== Classic look is pixel-identical (v0.9.0; alone: other tests flip process-wide flags)"
cargo test -q -p daily-app --bin nod -- --ignored --exact ui::classic_baseline::classic_is_pixel_identical
echo "== Claude bridge tests (fake claude/nod, no API calls)"
PYTHONDONTWRITEBYTECODE=1 python3 integrations/claude/bridge/test_bridge.py 2>/dev/null \
  || PYTHONDONTWRITEBYTECODE=1 python3 integrations/claude/bridge/test_bridge.py
echo "== English-only check"
scripts/check-english.sh
echo "== Calm check (no hover shadow / transform, no gradients)"
scripts/check-calm.sh
scripts/check-calm.sh --self-test
echo "== Trademarks (v0.9.0: names we never use)"
scripts/check-trademarks.sh --self-test
scripts/check-trademarks.sh
echo "== Webhook-looking URLs"
scripts/check-urls.sh --self-test
scripts/check-urls.sh
echo "== Clean-install e2e (headless, temp HOME, stub Keychain, local stub agent)"
scripts/clean-e2e.sh
echo "== gitleaks (full history, redacted)"
if ! command -v gitleaks >/dev/null 2>&1; then
  echo "gitleaks not installed" >&2
  exit 1
fi
if git rev-parse --verify HEAD >/dev/null 2>&1; then
  gitleaks detect --source . --redact --no-banner
else
  echo "(no commits yet; nothing to scan in history)"
fi
echo "gate: OK"
