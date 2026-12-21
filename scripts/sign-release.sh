#!/usr/bin/env bash
# Signs, notarizes and publishes a release, on the maintainer's Mac: the Developer ID key and the
# notary key never leave it (docs/safety.md, "Release signing").
#
#   scripts/sign-release.sh <tag> [--publish]
#
# 1. Checks the tag: on holycowlabs/rc-git, on master, and v plus the version of its commit.
# 2. Refuses unless every commit since the previous release came through a pull request merged
#    into master: a commit pushed straight to master (a stolen admin token) never ships. With no
#    previous release there is nothing to check from, and it says so.
# 3. Downloads the unsigned bundle that .github/workflows/release.yml built for that tag, and
#    refuses it unless its attestation was signed by exactly that workflow at that tag, for
#    that commit. (The workflow itself refuses a build job that ran off GitHub's runners.)
# 4. Checks the bundle: one RCGit.app, no symlink anywhere in it, the release identifier,
#    channel, version and commit.
# 5. Signs it as the team in crates/rc-git-kit/src/app_build.rs RELEASE_TEAM_ID (hardened
#    runtime, secure timestamp, no entitlements), notarizes, staples, and checks Gatekeeper
#    accepts it as "Notarized Developer ID".
# 6. Before signing, lists the commits since the previous release (with their signature
#    status) and asks you to type the tag: you sign what master holds, so read it first.
# 7. Records the notarization id in your notarization ledger (RCGIT_RELEASE_LEDGER, default
#    ~/Library/Application Support/rc-git-release/notarizations), which notary-audit.sh checks.
# 8. Creates a draft release with the zip, its .sha256 and notes naming the team and the
#    notarization submission. With --publish it then publishes the draft; without, it prints
#    the command that does.
#
# Needs: gh signed in with access to the repository; the Developer ID Application identity of
# that team in your keychain; a notarytool keychain profile (default rc-git-notary, or
# RCGIT_NOTARY_PROFILE) made once with `xcrun notarytool store-credentials`.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO="${RCGIT_RELEASE_REPO:-holycowlabs/rc-git}"
WORKFLOW=".github/workflows/release.yml"
RELEASE_BUNDLE_ID="com.timeturnback.rcgit"
PROFILE="${RCGIT_NOTARY_PROFILE:-rc-git-notary}"
LEDGER="${RCGIT_RELEASE_LEDGER:-$HOME/Library/Application Support/rc-git-release/notarizations}"

usage() { echo "usage: sign-release.sh <tag> [--publish]"; }
tag="${1:-}"
publish=false
case "${2:-}" in
"") ;;
--publish) publish=true ;;
*)
  usage >&2
  exit 2
  ;;
esac
if [ $# -gt 2 ] || ! [[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  usage >&2
  exit 2
fi
fail() {
  echo "error: $*" >&2
  exit 1
}
step() { echo "== $*"; }

step "checking $tag"
git -C "$ROOT" fetch --quiet --tags origin master
commit="$(git -C "$ROOT" rev-parse --verify --quiet "refs/tags/$tag^{commit}")" ||
  fail "no tag $tag after fetching origin"
remote_tag="$(git -C "$ROOT" ls-remote origin "refs/tags/$tag^{}" "refs/tags/$tag" |
  awk '{ print $1 }' | tail -n 1)"
[ "$remote_tag" = "$commit" ] || fail "origin's $tag is '$remote_tag', the local one $commit"
git -C "$ROOT" merge-base --is-ancestor "$commit" origin/master ||
  fail "$tag ($commit) is not on origin/master"
version="$("$ROOT/scripts/release-version.sh" "$commit")"
[ "$tag" = "v$version" ] || fail "$tag names a commit whose version is $version"
team_line="$(git -C "$ROOT" show "$commit:crates/rc-git-kit/src/app_build.rs" |
  grep '^pub const RELEASE_TEAM_ID: &str = "')" || fail "no RELEASE_TEAM_ID at $tag"
team="${team_line#*= \"}"
team="${team%\";}"
[[ $team =~ ^[A-Z0-9]{10}$ ]] ||
  fail "RELEASE_TEAM_ID at $tag is '$team'; set it to your 10-character team id first"

identity="$(security find-identity -v -p codesigning |
  awk -v team="($team)" '/"Developer ID Application: / && index($0, team) { print $2; exit }')"
[ -n "$identity" ] || fail "no valid Developer ID Application identity for team $team in your keychain"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

previous="$(git -C "$ROOT" describe --tags --abbrev=0 --match 'v*' "$commit^" 2>/dev/null)" || previous=-
step "checking each commit since ${previous/#-/the start} came through a merged pull request"
if [ "$previous" = - ]; then
  echo "no previous release: nothing to check from; read the commit list below with care"
else
  # Read into a variable first: a failing rev-list inside a process substitution would read
  # as "no commits", which checks nothing.
  commits="$(git -C "$ROOT" rev-list --reverse "$previous..$commit")" ||
    fail "cannot list the commits from $previous to $tag"
  unmerged=()
  while IFS= read -r sha; do
    [ -n "$sha" ] || continue
    numbers="$(gh api "repos/$REPO/commits/$sha/pulls" --jq \
      '[.[] | select(.merged_at != null and .base.ref == "master") | .number] | join(" ")')" ||
      fail "cannot ask GitHub which pull request $sha came from"
    if [ -z "$numbers" ]; then
      unmerged+=("$sha")
    else
      echo "$(git -C "$ROOT" log -1 --format='%h' "$sha") from #${numbers// /, #}"
    fi
  done <<<"$commits"
  if [ "${#unmerged[@]}" -gt 0 ]; then
    for sha in "${unmerged[@]}"; do
      git -C "$ROOT" log -1 --format='  %h %an  %s' "$sha" >&2
    done
    fail "${#unmerged[@]} commit(s) since $previous came through no merged pull request; nothing was signed"
  fi
fi

step "fetching the unsigned build"
run_id="$(gh run list -R "$REPO" --workflow release.yml --branch "$tag" --event push \
  --json databaseId,headSha,conclusion \
  --jq "[.[] | select(.headSha == \"$commit\" and .conclusion == \"success\") | .databaseId][0] // empty")"
[ -n "$run_id" ] || fail "no successful $WORKFLOW run for $tag at $commit; wait for it, or push the tag"
gh run download "$run_id" -R "$REPO" -n unsigned -D "$work/artifact"
archive="$work/artifact/RCGit-$version-unsigned.tar"
[ -f "$archive" ] && [ ! -L "$archive" ] || fail "run $run_id has no RCGit-$version-unsigned.tar"
gh attestation verify "$archive" -R "$REPO" \
  --cert-identity "https://github.com/$REPO/$WORKFLOW@refs/tags/$tag" \
  --source-ref "refs/tags/$tag" --source-digest "$commit" --deny-self-hosted-runners \
  >/dev/null ||
  fail "the unsigned build's attestation does not match $WORKFLOW at $tag ($commit)"

step "checking the bundle"
mkdir "$work/bundle"
tar -xf "$archive" -C "$work/bundle" RCGit.app
app="$work/bundle/RCGit.app"
[ -d "$app" ] && [ ! -L "$app" ] || fail "the archive holds no RCGit.app folder"
links="$(find "$app" -type l)"
[ -z "$links" ] || fail "the bundle holds symlinks, which a release never does: $links"
plist="$app/Contents/Info.plist"
expect() {
  local key="$1" wanted="$2" actual
  actual="$(plutil -extract "$key" raw "$plist")" || fail "the bundle's Info.plist has no $key"
  [ "$actual" = "$wanted" ] || fail "the bundle's $key is '$actual', expected '$wanted'"
}
expect CFBundleIdentifier "$RELEASE_BUNDLE_ID"
expect RCGitChannel release
expect CFBundleShortVersionString "$version"
expect RCGitSourceCommit "$commit"
expect RCGitSourceRoot ""

step "commits in $tag (G: good signature, N: none, other: see git help log, %G?)"
if [ "$previous" = - ]; then
  git -C "$ROOT" log --format='%h %G? %an  %s' -n 30 "$commit"
else
  git -C "$ROOT" log --format='%h %G? %an  %s' "$previous..$commit"
  git -C "$ROOT" diff --shortstat "$previous" "$commit"
fi
printf 'Type %s to sign this build as team %s: ' "$tag" "$team"
read -r answer || answer=""
[ "$answer" = "$tag" ] || fail "not confirmed; nothing was signed"

step "signing as team $team"
codesign --force --options runtime --timestamp --sign "$identity" "$app"
codesign --verify --strict --deep "$app"
details="$(codesign --display --verbose=2 "$app" 2>&1)"
signed_team="$(sed -n 's/^TeamIdentifier=//p' <<<"$details")"
[ "$signed_team" = "$team" ] || fail "the signature names team '$signed_team', not $team"
grep '^CodeDirectory .*flags=.*(runtime)' <<<"$details" >/dev/null ||
  fail "the signature lacks the hardened runtime"
entitlements="$(codesign --display --entitlements - --xml "$app" 2>/dev/null)" || entitlements=""
[ -z "$entitlements" ] || fail "the signature carries entitlements; a release carries none"

step "notarizing (this waits for Apple)"
submit="$work/RCGit-$version.zip"
ditto -c -k --sequesterRsrc --keepParent "$app" "$submit"
xcrun notarytool submit "$submit" --keychain-profile "$PROFILE" --wait --timeout 1h \
  --output-format json >"$work/notary.json" || true
status="$(plutil -extract status raw "$work/notary.json" 2>/dev/null)" || status=""
submission="$(plutil -extract id raw "$work/notary.json" 2>/dev/null)" || submission=""
if [ -n "$submission" ]; then
  # Every submission this script makes goes in the ledger, accepted or not, before anything
  # else can fail: notary-audit.sh flags any accepted submission the ledger lacks.
  mkdir -p "$(dirname "$LEDGER")"
  printf '%s %s %s %s\n' "$submission" "${status:-unknown}" "$tag" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" >>"$LEDGER"
fi
if [ "$status" != Accepted ]; then
  cat "$work/notary.json" >&2
  if [ -n "$submission" ]; then
    xcrun notarytool log "$submission" --keychain-profile "$PROFILE" >&2 || true
  fi
  fail "notarization ended '${status:-without a status}' (submission ${submission:-none})"
fi
xcrun stapler staple "$app"
xcrun stapler validate "$app"
assessment="$(spctl --assess --type execute --verbose=2 "$app" 2>&1)" ||
  fail "Gatekeeper rejects the stapled bundle: $assessment"
grep '^source=Notarized Developer ID$' <<<"$assessment" >/dev/null ||
  fail "Gatekeeper accepts the bundle but not as notarized: $assessment"

step "packing"
out="$ROOT/build/release/$tag"
mkdir -p "$out"
zip="$out/RCGit-$version.zip"
rm -f "$zip" "$zip.sha256"
ditto -c -k --sequesterRsrc --keepParent "$app" "$zip"
(cd "$out" && shasum -a 256 "RCGit-$version.zip" >"RCGit-$version.zip.sha256")
digest="$(cut -d' ' -f1 "$zip.sha256")"

notes="$out/notes.md"
{
  "$ROOT/scripts/release-notes.sh" "$previous" "$commit"
  echo
  echo "## Verify the download"
  echo
  echo "Signed with Developer ID team \`$team\` and notarized by Apple"
  echo "(notarization \`$submission\`)."
  echo
  echo '```sh'
  echo "shasum -a 256 RCGit-$version.zip   # $digest"
  echo "codesign --display --verbose=2 RCGit.app 2>&1 | grep TeamIdentifier   # $team"
  echo "spctl --assess --type execute --verbose=2 RCGit.app   # Notarized Developer ID"
  echo '```'
} >"$notes"

step "creating the draft release"
gh release create "$tag" "$zip" "$zip.sha256" -R "$REPO" --draft --verify-tag \
  --title "rc-git $version" --notes-file "$notes"
if [ "$publish" = true ]; then
  gh release edit "$tag" -R "$REPO" --draft=false --latest
  echo "published $tag"
else
  echo "draft $tag is ready; review it on GitHub, then publish it:"
  echo "  gh release edit $tag -R $REPO --draft=false --latest"
fi
