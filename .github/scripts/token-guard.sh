#!/usr/bin/env bash
# token-guard <owner/repo>...: stop the release unless GH_TOKEN is a GitHub App installation token whose
# installation reaches exactly the given repositories (TOOL-253). Run it with a metadata-only token minted
# without a `repositories:` limit, so the API lists everything the installation can reach.
# No third-party actions: curl and jq from the runner image.
set -euo pipefail
case "${GH_TOKEN:-}" in
  ghs_*) ;;
  *) echo "::error::token-guard: GH_TOKEN is not a GitHub App installation token (ghs_); refusing to release"; exit 1 ;;
esac
got=$(curl -fsS -H "Authorization: Bearer ${GH_TOKEN}" -H "Accept: application/vnd.github+json" \
  "https://api.github.com/installation/repositories?per_page=100" | jq -r '.repositories[].full_name' | sort | paste -sd' ' -)
want=$(printf '%s\n' "$@" | sort | paste -sd' ' -)
if [ "$got" != "$want" ]; then
  echo "::error::token-guard: the App installation reaches [${got}], expected exactly [${want}]"
  exit 1
fi
echo "token-guard: App installation token, installation limited to [${got}]"
