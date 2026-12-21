#!/usr/bin/env bash
# Cuts a release in one command, from your own Mac account:
#
#   scripts/release.sh [--publish]
#
# 1. Tags origin/master v<version> (scripts/release-version.sh) and pushes the tag, or reuses
#    the tag when origin already has it on that commit (a run that stopped halfway).
# 2. Waits for .github/workflows/release.yml to build and attest that tag, and stops when it
#    fails.
# 3. Runs scripts/sign-release.sh on the tag: it checks every commit came through a merged pull
#    request, shows them, asks you to type the tag, signs with your Developer ID, notarizes and
#    leaves a draft release. --publish is passed on and publishes the draft.
#
# The tag is signed when git has a signing key configured, annotated otherwise.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO="${RCGIT_RELEASE_REPO:-holycowlabs/rc-git}"
# How long to wait for the build run to appear, and how often to look, in seconds.
WAIT="${RCGIT_RELEASE_WAIT:-300}"
POLL="${RCGIT_RELEASE_POLL:-10}"

usage() { echo "usage: release.sh [--publish]"; }
publish=()
case "${1:-}" in
"") ;;
--publish) publish=(--publish) ;;
*)
  usage >&2
  exit 2
  ;;
esac
if [ $# -gt 1 ]; then
  usage >&2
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
if [ -n "$remote_tag" ]; then
  [ "$remote_tag" = "$commit" ] ||
    fail "origin already has $tag on $remote_tag, not origin/master ($commit)"
  step "$tag is already on origin at origin/master; carrying on with it"
else
  local_tag="$(git -C "$ROOT" rev-parse --verify --quiet "refs/tags/$tag^{commit}")" || local_tag=""
  if [ -z "$local_tag" ]; then
    step "tagging origin/master ($commit) as $tag"
    if [ -n "$(git -C "$ROOT" config user.signingkey || true)" ]; then
      git -C "$ROOT" tag -s "$tag" "$commit" -m "rc-git $version"
    else
      git -C "$ROOT" tag -a "$tag" "$commit" -m "rc-git $version"
    fi
  elif [ "$local_tag" != "$commit" ]; then
    fail "your local $tag points at $local_tag, not origin/master ($commit); delete it first"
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
exec "$ROOT/scripts/sign-release.sh" "$tag" ${publish[@]+"${publish[@]}"}
