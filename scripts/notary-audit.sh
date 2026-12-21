#!/usr/bin/env bash
# Lists the team's notarization submissions and fails on any accepted one the maintainer's
# notarization ledger lacks. scripts/sign-release.sh records every submission it makes in that
# ledger, a file on the maintainer's Mac (RCGIT_RELEASE_LEDGER, default ~/Library/Application
# Support/rc-git-release/notarizations), which nobody with GitHub access can edit; an accepted
# submission missing from it was made with the team's notary access by someone or something
# else, the first sign of a leaked key (docs/safety.md, "Release signing", incident runbook). A
# submission's name is chosen by whoever submits, so it proves nothing and is only shown.
# notarytool lists the submissions its credential's team can see; run it after each release
# and now and then.
#
#   scripts/notary-audit.sh
#
# Runs on the maintainer's Mac, with the notarytool keychain profile sign-release.sh uses
# (default rc-git-notary, or RCGIT_NOTARY_PROFILE).
set -euo pipefail

LEDGER="${RCGIT_RELEASE_LEDGER:-$HOME/Library/Application Support/rc-git-release/notarizations}"
PROFILE="${RCGIT_NOTARY_PROFILE:-rc-git-notary}"
if [ $# -ne 0 ]; then
  echo "usage: notary-audit.sh" >&2
  exit 2
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
xcrun notarytool history --keychain-profile "$PROFILE" --output-format json >"$work/history.json"
if [ -f "$LEDGER" ]; then
  awk '{ print $1 }' "$LEDGER" >"$work/known"
else
  : >"$work/known"
fi

count="$(plutil -extract history raw "$work/history.json")" || {
  echo "error: notarytool history returned no history list" >&2
  cat "$work/history.json" >&2
  exit 1
}
strangers=0
for ((i = 0; i < count; i++)); do
  id="$(plutil -extract "history.$i.id" raw "$work/history.json" 2>/dev/null)" || id=""
  status="$(plutil -extract "history.$i.status" raw "$work/history.json" 2>/dev/null)" || status="?"
  name="$(plutil -extract "history.$i.name" raw "$work/history.json" 2>/dev/null)" || name="?"
  created="$(plutil -extract "history.$i.createdDate" raw "$work/history.json" 2>/dev/null)" ||
    created="?"
  line="$created $status $name (${id:-no id})"
  if [ "$status" != Accepted ]; then
    echo "rejected  $line"
  elif [ -n "$id" ] && grep -Fx -- "$id" "$work/known" >/dev/null; then
    echo "ok        $line"
  else
    echo "STRANGER  $line"
    strangers=$((strangers + 1))
  fi
done

echo "$count submission(s); $strangers accepted one(s) the ledger lacks ($LEDGER)"
if [ "$strangers" -gt 0 ]; then
  echo "error: unexplained notarization; follow the incident runbook in docs/safety.md," \
    "\"Release signing\"" >&2
  exit 1
fi
