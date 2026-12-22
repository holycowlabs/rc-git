#!/usr/bin/env bash
# Builds, signs, notarizes and publishes a release, on the maintainer's Mac: the Developer ID key
# and the notary key never leave it (docs/safety.md, "Release signing").
#
#   scripts/sign-release.sh <tag> [--publish]
#
# 1. Checks the tag: on holycowlabs/rc-git, on master, and v plus the version of its commit.
# 2. Refuses unless every commit since the previous release came through a pull request merged
#    into master: a commit pushed straight to master (a stolen admin token) never ships. With no
#    previous release there is nothing to check from, and it says so.
# 3. Checks the tag's commit out into a fresh worktree (never your working tree) and builds it
#    there with that commit's scripts/build-app.sh --release --unsigned. The worktree sits
#    outside your checkout, so no cargo config of yours but ~/.cargo's reaches the build, and
#    the build gets an empty environment but for HOME, PATH, TMPDIR, CARGO_HOME and
#    RUSTUP_HOME, so no RUSTFLAGS, RUSTC_WRAPPER or CARGO_* of your shell changes it. The
#    cargo target folder is kept between releases, so dependencies are not rebuilt; the
#    workspace's own crates are, since a fresh checkout gives their files new times. Both live
#    in RCGIT_RELEASE_CACHE (default ~/Library/Caches/rc-git-release).
# 4. Checks the bundle: one RCGit.app, no symlink anywhere in it, the release identifier,
#    channel, version and commit.
# 5. Before signing, lists the commits since the previous release (with their signature
#    status) and asks you to type the tag: you sign what master holds, so read it first.
#    scripts/release.sh asks before it pushes the tag and passes the commit you confirmed in
#    RCGIT_RELEASE_CONFIRMED; when that is the tag's commit, the list is shown and not asked.
# 6. Signs it as the team in crates/rc-git-kit/src/app_build.rs RELEASE_TEAM_ID (hardened
#    runtime, secure timestamp, no entitlements), notarizes, staples, and checks Gatekeeper
#    accepts it as "Notarized Developer ID".
# 7. Puts the stapled app in a disk image beside an Applications link, signs the image with the
#    same identity, notarizes and staples it, and checks Gatekeeper opens it as notarized.
# 8. Records each notarization id in your notarization ledger (RCGIT_RELEASE_LEDGER, default
#    ~/Library/Application Support/rc-git-release/notarizations), which notary-audit.sh checks.
# 9. Creates a draft release with the disk image people install from, the zip the updater
#    downloads (GitHub lists each file's SHA-256) and notes naming the team and both
#    notarization submissions. With --publish it then publishes the draft; without, it asks,
#    and when you do not answer y it prints the command that does.
#
# Needs: gh signed in with access to the repository; the Developer ID Application identity of
# that team in your keychain; a notarytool keychain profile (default rc-git-notary, or
# RCGIT_NOTARY_PROFILE) made once with `xcrun notarytool store-credentials`.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO="${RCGIT_RELEASE_REPO:-holycowlabs/rc-git}"
RELEASE_BUNDLE_ID="com.timeturnback.rcgit"
PROFILE="${RCGIT_NOTARY_PROFILE:-rc-git-notary}"
LEDGER="${RCGIT_RELEASE_LEDGER:-$HOME/Library/Application Support/rc-git-release/notarizations}"
CACHE="${RCGIT_RELEASE_CACHE:-$HOME/Library/Caches/rc-git-release}"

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

# Submits $1 to Apple and waits, recording the submission in the ledger whatever its outcome;
# sets submission, or prints Apple's log and fails unless it was Accepted.
notarize() {
  local file="$1" json="$work/notary.json" status
  xcrun notarytool submit "$file" --keychain-profile "$PROFILE" --wait --timeout 1h \
    --output-format json >"$json" || true
  status="$(plutil -extract status raw "$json" 2>/dev/null)" || status=""
  submission="$(plutil -extract id raw "$json" 2>/dev/null)" || submission=""
  if [ -n "$submission" ]; then
    # Every submission this script makes goes in the ledger, accepted or not, before anything
    # else can fail: notary-audit.sh flags any accepted submission the ledger lacks.
    mkdir -p "$(dirname "$LEDGER")"
    printf '%s %s %s %s\n' "$submission" "${status:-unknown}" "$tag" \
      "$(date -u +%Y-%m-%dT%H:%M:%SZ)" >>"$LEDGER"
  fi
  if [ "$status" != Accepted ]; then
    cat "$json" >&2
    if [ -n "$submission" ]; then
      xcrun notarytool log "$submission" --keychain-profile "$PROFILE" >&2 || true
    fi
    fail "notarization of $(basename "$file") ended '${status:-without a status}'" \
      "(submission ${submission:-none})"
  fi
}

# Reads $1's signature into details, and fails unless it names the release team; $2 names the
# signature in the error.
check_team() {
  local signed_team
  details="$(codesign --display --verbose=2 "$1" 2>&1)"
  signed_team="$(sed -n 's/^TeamIdentifier=//p' <<<"$details")"
  [ "$signed_team" = "$team" ] || fail "$2 names team '$signed_team', not $team"
}

# Fails unless Gatekeeper accepts $2 as notarized under assessment type $1 (execute, open).
gatekeeper() {
  local args=(--assess --type "$1" --verbose=2) assessment
  [ "$1" != open ] || args+=(--context context:primary-signature)
  assessment="$(spctl "${args[@]}" "$2" 2>&1)" ||
    fail "Gatekeeper rejects $(basename "$2"): $assessment"
  grep '^source=Notarized Developer ID$' <<<"$assessment" >/dev/null ||
    fail "Gatekeeper accepts $(basename "$2") but not as notarized: $assessment"
}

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
src="$CACHE/src"
# Removes the build worktree, this run's or one a stopped run left; the target folder stays.
drop_source() {
  git -C "$ROOT" worktree remove --force "$src" 2>/dev/null || true
  git -C "$ROOT" worktree prune
}
trap 'rm -rf "$work"; drop_source' EXIT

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

step "building $tag in a fresh worktree"
drop_source
[ ! -e "$src" ] || fail "$src is in the way and is no worktree of this checkout; remove it"
mkdir -p "$CACHE"
git -C "$ROOT" worktree add --quiet --detach "$src" "$commit"
built="$(git -C "$src" rev-parse HEAD)"
[ "$built" = "$commit" ] || fail "the build worktree is at $built, not $tag ($commit)"
build_env=(HOME="$HOME" PATH="$PATH" TMPDIR="${TMPDIR:-/tmp}" CARGO_TARGET_DIR="$CACHE/target")
[ -z "${CARGO_HOME:-}" ] || build_env+=(CARGO_HOME="$CARGO_HOME")
[ -z "${RUSTUP_HOME:-}" ] || build_env+=(RUSTUP_HOME="$RUSTUP_HOME")
(cd "$src" && env -i "${build_env[@]}" scripts/build-app.sh --release --unsigned) ||
  fail "the release build of $tag failed; nothing was signed"

step "checking the bundle"
built_app="$src/build/release/RCGit.app"
[ -d "$built_app" ] && [ ! -L "$built_app" ] || fail "the build left no RCGit.app in build/release"
mkdir "$work/bundle"
app="$work/bundle/RCGit.app"
ditto "$built_app" "$app"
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
"$ROOT/scripts/release-commits.sh" "$previous" "$commit"
if [ "${RCGIT_RELEASE_CONFIRMED:-}" = "$commit" ]; then
  echo "confirmed in release.sh before $tag was pushed"
else
  printf 'Type %s to sign this build as team %s: ' "$tag" "$team"
  read -r answer || answer=""
  [ "$answer" = "$tag" ] || fail "not confirmed; nothing was signed"
fi

step "signing as team $team"
codesign --force --options runtime --timestamp --sign "$identity" "$app"
codesign --verify --strict --deep "$app"
check_team "$app" "the signature"
grep '^CodeDirectory .*flags=.*(runtime)' <<<"$details" >/dev/null ||
  fail "the signature lacks the hardened runtime"
entitlements="$(codesign --display --entitlements - --xml "$app" 2>/dev/null)" || entitlements=""
[ -z "$entitlements" ] || fail "the signature carries entitlements; a release carries none"

step "notarizing the app (this waits for Apple)"
submit="$work/RCGit-$version.zip"
ditto -c -k --sequesterRsrc --keepParent "$app" "$submit"
notarize "$submit"
app_submission="$submission"
xcrun stapler staple "$app"
xcrun stapler validate "$app"
gatekeeper execute "$app"

step "building the disk image"
# $work/bundle holds only RCGit.app, copied alone from the build.
ln -s /Applications "$work/bundle/Applications"
image="$work/RCGit-$version.dmg"
hdiutil create -volname RCGit -srcfolder "$work/bundle" -fs HFS+ -format UDZO -quiet "$image"
codesign --force --timestamp --sign "$identity" "$image"
codesign --verify --strict "$image"
check_team "$image" "the disk image's signature"

step "notarizing the disk image (this waits for Apple)"
notarize "$image"
image_submission="$submission"
xcrun stapler staple "$image"
xcrun stapler validate "$image"
gatekeeper open "$image"

step "packing"
out="$ROOT/build/release/$tag"
mkdir -p "$out"
zip="$out/RCGit-$version.zip"
dmg="$out/RCGit-$version.dmg"
rm -f "$zip"
ditto -c -k --sequesterRsrc --keepParent "$app" "$zip"
mv "$image" "$dmg"
zip_digest="$(shasum -a 256 "$zip" | cut -d' ' -f1)"
dmg_digest="$(shasum -a 256 "$dmg" | cut -d' ' -f1)"

notes="$out/notes.md"
{
  "$ROOT/scripts/release-notes.sh" "$previous" "$commit"
  echo
  echo "## Verify the download"
  echo
  echo "Install from \`RCGit-$version.dmg\`: open it and drag RCGit to Applications."
  echo "\`RCGit-$version.zip\` is the same app, for the in-app updater."
  echo
  echo "Signed with Developer ID team \`$team\` and notarized by Apple"
  echo "(app notarization \`$app_submission\`, disk image notarization \`$image_submission\`)."
  echo
  echo '```sh'
  echo "shasum -a 256 RCGit-$version.dmg   # $dmg_digest"
  echo "shasum -a 256 RCGit-$version.zip   # $zip_digest"
  echo "codesign --display --verbose=2 RCGit.app 2>&1 | grep TeamIdentifier   # $team"
  echo "spctl --assess --type execute --verbose=2 RCGit.app   # Notarized Developer ID"
  echo '```'
} >"$notes"

step "creating the draft release"
gh release create "$tag" "$dmg" "$zip" -R "$REPO" --draft --verify-tag \
  --title "rc-git $version" --notes-file "$notes"
if [ "$publish" = false ]; then
  printf 'Draft %s is ready. Publish it now? [y/N] ' "$tag"
  read -r answer || answer=""
  [[ $answer != [yY] ]] || publish=true
fi
if [ "$publish" = true ]; then
  gh release edit "$tag" -R "$REPO" --draft=false --latest
  echo "published $tag"
else
  echo "draft $tag is ready; review it on GitHub, then publish it:"
  echo "  gh release edit $tag -R $REPO --draft=false --latest"
fi
