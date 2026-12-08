#!/usr/bin/env bash
# English-only check (COMMON.md "v0.2.0 REDESIGN", Language): fails when tracked source or docs
# contain Swedish user-facing text.
#
#   scripts/check-english.sh           check (exit 1 on findings)
#   scripts/check-english.sh --list    print every finding, including pending files
#
# Exceptions (per line, the marker must be on the same line as the text):
# - `english-check: allow-swedish-fixture`: minimal Swedish *test input* that proves the AI or
#   the mail parser handles Swedish mail (keep it short; the output asserted must be English);
# - `english-check: allow`: other deliberate non-English text (e.g. a check for these letters);
# - files listed in scripts/english-pending.txt: owned by another branch and not translated yet.
#   Remove a file from that list when it is translated; the list must only shrink.
set -euo pipefail
cd "$(dirname "$0")/.."

PATTERN='[åäöÅÄÖ]|Sätt upp|behöver|Kalender|Mejl|mejl|Tillåt|Låt AI|Översikt|Granska|Sammanfatta|Utkast|Hej!|God morgon'
PENDING=scripts/english-pending.txt
# Lines carrying one of the exception markers above.
ALLOW='english-check: allow(-swedish-fixture)?([^a-z-]|$)'
list=0
[ "${1:-}" = "--list" ] && list=1

pending() {
  [ -f "$PENDING" ] && grep -vE '^\s*(#|$)' "$PENDING" | grep -qxF "$1"
}

fail=0
pending_hits=0
while IFS= read -r f; do
  hits=$(grep -nE "$PATTERN" "$f" | grep -vE "$ALLOW" || true)
  [ -z "$hits" ] && continue
  n=$(printf '%s\n' "$hits" | wc -l | tr -d ' ')
  if pending "$f"; then
    pending_hits=$((pending_hits + n))
    [ $list -eq 1 ] && printf '%s\n' "$hits" | sed "s|^|$f:|" | sed 's/^/(pending) /'
    continue
  fi
  printf '%s\n' "$hits" | sed "s|^|$f:|"
  fail=1
done < <(git ls-files -- '*.rs' '*.md' '*.sh' '*.toml' '*.json' '*.txt' | grep -vxF "$PENDING" | grep -vxF scripts/check-english.sh)

# A pending entry that is already clean should be removed from the list.
if [ -f "$PENDING" ]; then
  while IFS= read -r f; do
    if [ -f "$f" ] && ! grep -E "$PATTERN" "$f" | grep -qvE "$ALLOW"; then
      echo "check-english: $f is clean now; remove it from $PENDING" >&2
      fail=1
    fi
  done < <(grep -vE '^\s*(#|$)' "$PENDING")
fi

if [ $fail -ne 0 ]; then
  echo "check-english: Swedish text found (see above). All text must be English (COMMON.md, Language)." >&2
  exit 1
fi
echo "check-english: OK ($pending_hits lines still pending in $( (grep -vE '^\s*(#|$)' "$PENDING" 2>/dev/null || true) | grep -c . ) files owned by other branches)"
