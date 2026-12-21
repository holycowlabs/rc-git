#!/usr/bin/env bash
# Lists the team's notarization submissions and fails on any that no release tag accounts for.
# A submission rc-git's own pipeline makes is named RCGit-<version>.zip (scripts/sign-release.sh)
# and has a v<version> tag; anything else was submitted with the team's notary access by
# someone or something else, which is the first sign of a leaked key (docs/safety.md, "Release
# signing", incident runbook).
#
#   scripts/notary-audit.sh [owner/repo]
#
# Needs NOTARY_KEY_PATH, NOTARY_KEY_ID and NOTARY_ISSUER_ID, like sign-release.sh, and gh
# signed in or GH_TOKEN set to read the repository's tags.
set -euo pipefail

repo="${1:-holycowlabs/rc-git}"
for name in NOTARY_KEY_PATH NOTARY_KEY_ID NOTARY_ISSUER_ID; do
  if [ -z "${!name:-}" ]; then
    echo "error: $name is unset" >&2
    exit 2
  fi
done

work="$(mktemp -d)"
trap 'rm -r "$work"' EXIT
xcrun notarytool history --key "$NOTARY_KEY_PATH" --key-id "$NOTARY_KEY_ID" \
  --issuer "$NOTARY_ISSUER_ID" --output-format json >"$work/history.json"
gh api "repos/$repo/tags" --paginate --jq '.[].name' >"$work/tags"

count="$(plutil -extract history raw "$work/history.json")" || {
  echo "error: notarytool history returned no history list" >&2
  cat "$work/history.json" >&2
  exit 1
}
strangers=0
for ((i = 0; i < count; i++)); do
  field() { plutil -extract "history.$i.$1" raw "$work/history.json" 2>/dev/null || echo "?"; }
  name="$(field name)"
  line="$(field createdDate) $(field status) $name ($(field id))"
  version=""
  if [[ $name =~ ^RCGit-([0-9]+\.[0-9]+\.[0-9]+)\.zip$ ]]; then
    version="${BASH_REMATCH[1]}"
  fi
  if [ -n "$version" ] && grep -Fx "v$version" "$work/tags" >/dev/null; then
    echo "ok        $line"
  else
    echo "STRANGER  $line"
    strangers=$((strangers + 1))
  fi
done

echo "$count submission(s), $strangers no release tag accounts for"
if [ "$strangers" -gt 0 ]; then
  echo "error: unexplained notarization submissions; follow the incident runbook in" \
    "docs/safety.md, \"Release signing\"" >&2
  exit 1
fi
