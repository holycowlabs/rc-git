#!/usr/bin/env bash
# Cuts a release in one command, from your own Mac account, asking you twice along the way:
#
#   scripts/release.sh
#
# 1. Lists the commits on origin/master since the previous release, with their signature status,
#    and asks you to type the tag (v<version>, scripts/release-version.sh). Nothing is tagged or
#    pushed until you do: a pushed release tag cannot be moved or deleted.
# 2. Tags origin/master with it and pushes the tag, or reuses the tag when origin already has it
#    on that commit (a run that stopped halfway).
# 3. Waits for .github/workflows/release.yml to build and attest that tag, and stops when it
#    fails.
# 4. Runs scripts/sign-release.sh on the tag, telling it which commit you confirmed so it does
#    not ask again: it checks every commit came through a merged pull request, signs with your
#    Developer ID, notarizes the app and its disk image, leaves a draft release, and asks
#    whether to publish it.
#
# The tag is signed when git has a signing key configured, annotated otherwise.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO="${RCGIT_RELEASE_REPO:-holycowlabs/rc-git}"
# How long to wait for the build run to appear, and how often to look, in seconds.
WAIT="${RCGIT_RELEASE_WAIT:-300}"
POLL="${RCGIT_RELEASE_POLL:-10}"

if [ $# -ne 0 ]; then
  echo "usage: release.sh" >&2
  exit 2
fi
fail() {
  echo "error: $*" >&2
  exit 1
}
step() { echo "== $*"; }

git -C "$ROOT" fetch --quiet --tags origin master
commit="$(git -C "$ROOT" rev-parse --verify "origin/master^{commit}")"
version="$("$ROOT/scripts/release-version.sh" "$commit")"
tag="v$version"

remote_tag="$(git -C "$ROOT" ls-remote origin "refs/tags/$tag^{}" "refs/tags/$tag" |
  awk '{ print $1 }' | tail -n 1)"
if [ -n "$remote_tag" ] && [ "$remote_tag" != "$commit" ]; then
  fail "origin already has $tag on $remote_tag, not origin/master ($commit)"
fi
local_tag="$(git -C "$ROOT" rev-parse --verify --quiet "refs/tags/$tag^{commit}")" || local_tag=""
if [ -z "$remote_tag" ] && [ -n "$local_tag" ] && [ "$local_tag" != "$commit" ]; then
  fail "your local $tag points at $local_tag, not origin/master ($commit); delete it first"
fi

previous="$(git -C "$ROOT" describe --tags --abbrev=0 --match 'v*' "$commit^" 2>/dev/null)" ||
  previous=-
step "commits in $tag since ${previous/#-/the start}"
"$ROOT/scripts/release-commits.sh" "$previous" "$commit"
echo "(second column is the commit signature: G good, N none; git help log, %G?, lists the rest)"
printf 'Type %s to tag, build, sign and notarize these commits: ' "$tag"
read -r answer || answer=""
[ "$answer" = "$tag" ] || fail "you typed '$answer', not $tag; nothing was tagged or pushed"

if [ -n "$remote_tag" ]; then
  step "$tag is already on origin at origin/master; carrying on with it"
else
  if [ -z "$local_tag" ]; then
    step "tagging origin/master ($commit) as $tag"
    if [ -n "$(git -C "$ROOT" config user.signingkey || true)" ]; then
      git -C "$ROOT" tag -s "$tag" "$commit" -m "rc-git $version"
    else
      git -C "$ROOT" tag -a "$tag" "$commit" -m "rc-git $version"
    fi
  fi
  step "pushing $tag"
  git -C "$ROOT" push --quiet origin "refs/tags/$tag"
fi

step "waiting for the release build of $tag"
run_id=""
waited=0
while :; do
  run_id="$(gh run list -R "$REPO" --workflow release.yml --branch "$tag" --event push \
    --json databaseId,headSha \
    --jq "[.[] | select(.headSha == \"$commit\") | .databaseId][0] // empty")"
  [ -z "$run_id" ] || break
  [ "$waited" -lt "$WAIT" ] ||
    fail "no release build started for $tag within ${WAIT}s; check the Actions tab"
  sleep "$POLL"
  waited=$((waited + POLL))
done
gh run watch "$run_id" -R "$REPO" --exit-status ||
  fail "the release build of $tag (run $run_id) failed; nothing was signed"

step "signing $tag"
RCGIT_RELEASE_CONFIRMED="$commit" exec "$ROOT/scripts/sign-release.sh" "$tag"
