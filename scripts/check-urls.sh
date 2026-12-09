#!/usr/bin/env bash
# Fail on webhook-looking URLs in tracked files: a webhook URL is a credential.
#
# Flags http(s) URLs that contain /automations/webhook/, a host starting with or containing
# "hooks.", a path segment of 16+ hex characters, or a UUID in the path. Hosts under
# example.invalid (docs examples) are allowed. Prints file:line and a redacted URL only.
#
#   scripts/check-urls.sh              # scan tracked files
#   scripts/check-urls.sh --self-test  # check the patterns themselves
set -euo pipefail
cd "$(dirname "$0")/.."

URL='https?://[^][:space:]"'"'"'<>()`\\]+'
BAD='/automations/webhook/|^https?://([^/]*\.)?hooks\.|/[0-9a-fA-F]{16,}([/?#.]|$)|/[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}'
ALLOWED='^https?://([^/]*\.)?example\.invalid([:/?#]|$)'

# Read "file:line:url" lines on stdin; print offenders with the URL redacted after its host.
offenders() {
  while IFS= read -r hit; do
    url="${hit#*:*:}"
    [[ "$url" =~ $ALLOWED ]] && continue
    [[ "$url" =~ $BAD ]] || continue
    loc="${hit%"$url"}"
    host="$(printf '%s' "$url" | sed -E 's#^(https?://[^/]*).*#\1#')"
    printf '%s%s/<redacted>\n' "$loc" "$host"
  done
}

if [[ "${1:-}" == "--self-test" ]]; then
  # Built at runtime so the samples never appear as URLs in this file (the real scan reads it).
  H="https""://"
  bad=(
    "${H}bot.example.com/automations/webhook/abc"
    "${H}hooks.example.com/services/T0/B0/x"
    "${H}api.example.com/v1/0123456789abcdef0123"
    "${H}api.example.com/run/123e4567-e89b-12d3-a456-426614174000"
  )
  good=(
    "${H}example.invalid/hook"
    "${H}agent.example.invalid/automations/webhook/0123456789abcdef0123"
    "${H}github.com/owner/repo/pull/12"
    "${H}docs.example.com/hooks/overview"
  )
  for u in "${bad[@]}"; do
    [[ -n "$(printf 'f:1:%s\n' "$u" | offenders)" ]] || { echo "self-test: not flagged: $u" >&2; exit 1; }
  done
  for u in "${good[@]}"; do
    [[ -z "$(printf 'f:1:%s\n' "$u" | offenders)" ]] || { echo "self-test: wrongly flagged: $u" >&2; exit 1; }
  done
  echo "check-urls: self-test OK"
  exit 0
fi

found="$(git ls-files -z | xargs -0 grep -IHnoE "$URL" 2>/dev/null | offenders || true)"
if [[ -n "$found" ]]; then
  echo "check-urls: webhook-looking URLs (use https://example.invalid/... in docs):" >&2
  printf '%s\n' "$found" >&2
  exit 1
fi
echo "check-urls: OK"
