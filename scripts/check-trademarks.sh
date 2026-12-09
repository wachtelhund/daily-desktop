#!/usr/bin/env bash
# Trademark check (v0.9.0 "Quest!", legal hard rule): the app, docs, scripts
# and this branch's commit messages never name a certain game, its maker or
# its font. The look is drawn by us; nothing here may borrow their names.
#
# Scans tracked + new (not ignored) text files, case-insensitive, whole
# words, and the messages of commits on this branch that are not on main.
# Snaps are drawn from the same strings, so they are covered too.
#
# Usage: scripts/check-trademarks.sh [root]
#        scripts/check-trademarks.sh --self-test
#        scripts/check-trademarks.sh --msg FILE   (a commit message)
set -euo pipefail

# Spelled split so this file does not match itself.
words=("world of war""craft" "war""craft" "w""ow" "blizz""ard" "friz quad""rata")
pattern="$(IFS='|'; echo "${words[*]}")"

scan_text() { grep -nIiwE "$pattern" "$@" || true; }

self_test() {
  local t
  t="$(mktemp -d)"
  trap 'rm -rf "$t"' RETURN
  (cd "$t" && git init -q)
  printf 'A calm quest log, drawn by us.\nWowing nobody.\n' >"$t/ok.md"
  (cd "$t" && git add -A)
  "$0" "$t" >/dev/null || { echo "self-test: clean tree failed" >&2; return 1; }
  local bad
  for bad in "Like W""OW style." "A ${words[1]} look." "Made by ${words[3]}." "Font: ${words[4]}."; do
    printf '%s\n' "$bad" >"$t/bad.md"
    (cd "$t" && git add -A)
    if "$0" "$t" >/dev/null 2>&1; then echo "self-test: '$bad' passed" >&2; return 1; fi
  done
  printf 'Quest look: %s colours\n' "${words[2]}" >"$t/msg"
  if "$0" --msg "$t/msg" >/dev/null 2>&1; then echo "self-test: message passed" >&2; return 1; fi
  echo "check-trademarks self-test: OK"
}

case "${1:-}" in
  --self-test) self_test; exit ;;
  --msg)
    hits="$(scan_text "$2")"
    if [[ -n "$hits" ]]; then echo "check-trademarks: commit message: $hits" >&2; exit 1; fi
    exit 0
    ;;
esac

root="${1:-$(cd "$(dirname "$0")/.." && pwd)}"
cd "$root"
fail=0
files="$(git ls-files --cached --others --exclude-standard 2>/dev/null \
  | grep -vE '\.(ttf|otf|png|jpg|icns|lock)$' | grep -v '^scripts/check-trademarks\.sh$' || true)"
if [[ -n "$files" ]]; then
  # shellcheck disable=SC2086
  hits="$(printf '%s\n' "$files" | tr '\n' '\0' | xargs -0 grep -nIiwE "$pattern" 2>/dev/null || true)"
  if [[ -n "$hits" ]]; then
    echo "check-trademarks: names we never use:" >&2
    echo "$hits" >&2
    fail=1
  fi
fi
if git rev-parse --verify -q main >/dev/null && git rev-parse --verify -q HEAD >/dev/null; then
  msgs="$(git log --format='%h %s%n%b' main..HEAD | grep -iwE "$pattern" || true)"
  if [[ -n "$msgs" ]]; then
    echo "check-trademarks: commit messages on this branch: $msgs" >&2
    fail=1
  fi
fi
if [[ $fail -ne 0 ]]; then
  echo "check-trademarks: FAILED" >&2
  exit 1
fi
echo "check-trademarks: OK"
