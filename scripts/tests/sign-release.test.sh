#!/usr/bin/env bash
# Runs scripts/sign-release.sh against a scratch repository and a local "origin", with fake gh,
# security, codesign, xcrun, spctl and hdiutil on PATH, so nothing is downloaded, signed or
# published. Checks each refusal stops before signing or publishing, what a good run publishes,
# the confirmation release.sh hands over, and the publish question.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
base="$ROOT/build/tests/sign-release"
mkdir -p "$base"
sandbox="$(mktemp -d "$base/run.XXXXXX")"
trap 'rm -rf "$sandbox"' EXIT

failures=0
fail() {
  echo "FAIL: $*" >&2
  failures=$((failures + 1))
}

TEAM=AB12CD34EF
repo="$sandbox/repo"
origin="$sandbox/origin.git"
bin="$sandbox/bin"
state="$sandbox/state"
mkdir -p "$repo/scripts" "$repo/crates/rc-git-app" "$repo/crates/rc-git-kit/src" "$bin" "$state"
cp "$ROOT/scripts/sign-release.sh" "$ROOT/scripts/release-version.sh" \
  "$ROOT/scripts/release-commits.sh" \
  "$ROOT/scripts/release-notes.sh" "$repo/scripts/"
cp "$ROOT/crates/rc-git-app/Info.plist" "$repo/crates/rc-git-app/"
printf '# Changelog\n\n## 2026-12-21\n\n### Added\n\n- Releases.\n' >"$repo/CHANGELOG.md"
printf 'build/\n' >"$repo/.gitignore"

scratch_git() {
  git -C "$repo" -c core.hooksPath=/dev/null -c commit.gpgsign=false -c tag.gpgsign=false \
    -c user.name=test -c user.email=test@example.invalid "$@"
}
set_team() {
  printf 'pub const RELEASE_TEAM_ID: &str = "%s";\n' "$1" >"$repo/crates/rc-git-kit/src/app_build.rs"
}
commit() {
  scratch_git add -A
  scratch_git commit --quiet -m "$1"
}
scratch_git init --quiet --initial-branch=master
set_team "$TEAM"
commit "chore: first"
git init --quiet --bare "$origin"
scratch_git remote add origin "$origin"
scratch_git push --quiet origin master
good_commit="$(scratch_git rev-parse HEAD)"
good_tag="v0.1.1"
scratch_git tag "$good_tag"
scratch_git push --quiet origin "$good_tag"

# The unsigned build the fake gh downloads: a bundle stamped like build-app.sh --release.
make_tar() {
  local commit="$1" extra="${2:-}" version="${3:-0.1.1}"
  echo "$version" >"$state/version"
  local stage="$sandbox/stage"
  rm -rf "$stage"
  mkdir -p "$stage/RCGit.app/Contents/MacOS"
  cp "$ROOT/crates/rc-git-app/Info.plist" "$stage/RCGit.app/Contents/Info.plist"
  local plist="$stage/RCGit.app/Contents/Info.plist"
  plutil -replace CFBundleIdentifier -string com.timeturnback.rcgit "$plist"
  plutil -replace CFBundleShortVersionString -string "$version" "$plist"
  plutil -replace RCGitChannel -string release "$plist"
  plutil -replace RCGitSourceCommit -string "$commit" "$plist"
  plutil -replace RCGitSourceRoot -string "" "$plist"
  printf '#!/bin/sh\n' >"$stage/RCGit.app/Contents/MacOS/RCGit"
  if [ "$extra" = symlink ]; then ln -s /etc/passwd "$stage/RCGit.app/Contents/MacOS/link"; fi
  tar -C "$stage" -cf "$state/unsigned.tar" RCGit.app
}

cat >"$bin/gh" <<EOF
#!/usr/bin/env bash
echo "gh \$*" >>"$state/calls"
case "\$1 \$2" in
"run list") echo 4242 ;;
"run download")
  dir=""
  while [ \$# -gt 0 ]; do
    if [ "\$1" = -D ]; then dir="\$2"; fi
    shift
  done
  mkdir -p "\$dir"
  cp "$state/unsigned.tar" "\$dir/RCGit-\$(cat "$state/version")-unsigned.tar"
  ;;
"api repos/holycowlabs/rc-git/commits/"*)
  [ ! -f "$state/api-fails" ] || exit 1
  sha="\${2#repos/holycowlabs/rc-git/commits/}"
  sha="\${sha%/pulls}"
  if grep -Fx "\$sha" "$state/direct" >/dev/null 2>&1; then echo ""; else echo 42; fi
  ;;
"attestation verify") [ ! -f "$state/attestation-fails" ] ;;
"release create") cp "\$(sed -n 's/.*--notes-file \([^ ]*\).*/\1/p' <<<"\$*")" "$state/notes.md" ;;
esac
EOF
cat >"$bin/security" <<EOF
#!/usr/bin/env bash
echo '  1) 0123456789ABCDEF0123456789ABCDEF01234567 "Developer ID Application: Test (${TEAM})"'
echo '     1 valid identities found'
EOF
cat >"$bin/codesign" <<EOF
#!/usr/bin/env bash
echo "codesign \$*" >>"$state/calls"
case "\$*" in
*"--entitlements"*) ;;
*"--display"*)
  echo "TeamIdentifier=\$(cat "$state/signed-team" 2>/dev/null || echo $TEAM)" >&2
  echo "CodeDirectory v=20500 size=1 flags=0x10000(runtime) hashes=1+7" >&2
  ;;
esac
EOF
cat >"$bin/xcrun" <<EOF
#!/usr/bin/env bash
echo "xcrun \$*" >>"$state/calls"
# One submission id per kind of file: sub-zip for the app, sub-dmg for the disk image.
if [ "\$1 \$2" = "notarytool submit" ]; then
  kind="\${3##*.}"
  status="\$(cat "$state/notary-status-\$kind" 2>/dev/null || echo Accepted)"
  echo "{\"id\":\"sub-\$kind\",\"status\":\"\$status\"}"
fi
EOF
cat >"$bin/hdiutil" <<EOF
#!/usr/bin/env bash
echo "hdiutil \$*" >>"$state/calls"
for last; do :; done
echo image >"\$last"
EOF
cat >"$bin/spctl" <<EOF
#!/usr/bin/env bash
echo "spctl \$*" >>"$state/calls"
echo "\${*: -1}: accepted"
echo "source=\$(cat "$state/gatekeeper-source" 2>/dev/null || echo 'Notarized Developer ID')"
EOF
chmod +x "$bin"/*

ledger="$state/ledger/notarizations"
# Answers the confirmation with the tag itself unless ANSWER says otherwise, and the publish
# question with PUBLISH (none by default: no answer leaves a draft).
sign() {
  printf '%s\n%s\n' "${ANSWER-${1:-}}" "${PUBLISH:-}" |
    RCGIT_RELEASE_LEDGER="$ledger" PATH="$bin:$PATH" /bin/bash "$repo/scripts/sign-release.sh" "$@"
}
reset() {
  rm -f "$state"/calls "$state"/notes.md "$state"/attestation-fails "$state"/signed-team \
    "$state"/notary-status-* "$state"/gatekeeper-source "$state"/direct "$state"/api-fails
  make_tar "$good_commit"
}
called() { grep -F -- "$1" "$state/calls" >/dev/null 2>&1; }

expect_refusal() {
  local message="$1" stage="$2"
  shift 2
  local out status=0
  out="$(sign "$@" 2>&1)" || status=$?
  [[ $status -ne 0 ]] || fail "sign-release.sh $* passed; expected: $message"
  [[ $out == *"$message"* ]] || fail "sign-release.sh $* said: $out"
  called "gh release create" && fail "sign-release.sh $* created a release after: $message"
  if [ "$stage" = before-signing ] && called "codesign --force"; then
    fail "sign-release.sh $* signed before refusing: $message"
  fi
  return 0
}

reset
if ! out="$(sign "$good_tag" 2>&1)"; then fail "good run failed: $out"; fi
called "codesign --force --options runtime --timestamp --sign 0123456789ABCDEF0123456789ABCDEF01234567" ||
  fail "did not sign with the team's identity"
called "gh attestation verify" || fail "did not verify the attestation"
grep -F -- "--source-digest $good_commit" "$state/calls" >/dev/null ||
  fail "attestation not pinned to the tag's commit"
grep -F -- "--cert-identity https://github.com/holycowlabs/rc-git/.github/workflows/release.yml@refs/tags/$good_tag" \
  "$state/calls" >/dev/null || fail "attestation not pinned to the exact workflow identity"
grep -F "sub-zip Accepted $good_tag " "$ledger" >/dev/null ||
  fail "app notarization not in the ledger"
grep -F "sub-dmg Accepted $good_tag " "$ledger" >/dev/null ||
  fail "image notarization not in the ledger"
called "hdiutil create -volname RCGit" || fail "no disk image built"
called "codesign --force --timestamp --sign 0123456789ABCDEF0123456789ABCDEF01234567 " ||
  fail "disk image not signed with the team's identity"
called "spctl --assess --type open --verbose=2 --context context:primary-signature" ||
  fail "Gatekeeper not asked to open the disk image"
out_dir="$repo/build/release/$good_tag"
called "gh release create $good_tag $out_dir/RCGit-0.1.1.dmg $out_dir/RCGit-0.1.1.zip" ||
  fail "draft not created with the disk image and the zip"
[[ -f "$out_dir/RCGit-0.1.1.dmg" && -f "$out_dir/RCGit-0.1.1.zip" ]] || fail "downloads not written"
[[ -e "$out_dir/RCGit-0.1.1.zip.sha256" ]] && fail "a .sha256 was written; GitHub lists digests"
grep -F -- "--draft" "$state/calls" >/dev/null || fail "release not created as a draft"
called "gh release edit" && fail "published with no answer to the publish question"
[[ $out == *"Type $good_tag to sign"* ]] || fail "did not ask to confirm: $out"
grep -F "team \`$TEAM\`" "$state/notes.md" >/dev/null || fail "notes do not name the team"
grep -F "app notarization \`sub-zip\`, disk image notarization \`sub-dmg\`" "$state/notes.md" \
  >/dev/null || fail "notes lack the submissions"
grep -F "RCGit-0.1.1.dmg" "$state/notes.md" >/dev/null || fail "notes do not name the disk image"
grep -F "The first release of rc-git." "$state/notes.md" >/dev/null || fail "notes lack the first-release line"

reset
PUBLISH=y sign "$good_tag" >/dev/null 2>&1 || fail "a run answering y failed"
called "gh release edit $good_tag -R holycowlabs/rc-git --draft=false --latest" ||
  fail "answering y did not publish"

reset
PUBLISH=n sign "$good_tag" >/dev/null 2>&1 || fail "a run answering n failed"
called "gh release edit" && fail "answering n published"

reset
if ! out="$(ANSWER="" RCGIT_RELEASE_CONFIRMED="$good_commit" sign "$good_tag" 2>&1)"; then
  fail "a run release.sh confirmed failed: $out"
fi
[[ $out == *"confirmed in release.sh"* ]] || fail "the handed-over confirmation was not used: $out"
called "codesign --force --options runtime" || fail "a confirmed run did not sign"

reset
ANSWER="" RCGIT_RELEASE_CONFIRMED=0000000000000000000000000000000000000000 \
  expect_refusal "not confirmed; nothing was signed" before-signing "$good_tag"

reset
sign "$good_tag" --publish >/dev/null 2>&1 || fail "--publish run failed"
called "gh release edit $good_tag -R holycowlabs/rc-git --draft=false --latest" ||
  fail "--publish did not publish"

reset
ANSWER=v0.1.0 expect_refusal "not confirmed; nothing was signed" before-signing "$good_tag"
ANSWER="" expect_refusal "not confirmed; nothing was signed" before-signing "$good_tag"

reset
expect_refusal "usage:" before-signing 0.1.1
expect_refusal "usage:" before-signing "$good_tag" --now

reset
scratch_git checkout --quiet -b side
echo side >"$repo/side.txt"
commit "chore: side"
scratch_git tag v0.1.2
scratch_git push --quiet origin v0.1.2
expect_refusal "is not on origin/master" before-signing v0.1.2
scratch_git checkout --quiet master

reset
scratch_git tag v0.1.9 "$good_commit"
scratch_git push --quiet origin v0.1.9
expect_refusal "names a commit whose version is 0.1.1" before-signing v0.1.9

reset
scratch_git tag v0.1.7 "$good_commit"
expect_refusal "origin's v0.1.7 is ''" before-signing v0.1.7

reset
touch "$state/attestation-fails"
expect_refusal "attestation does not match" before-signing "$good_tag"

reset
make_tar "$good_commit" symlink
expect_refusal "holds symlinks" before-signing "$good_tag"

reset
make_tar 0000000000000000000000000000000000000000
expect_refusal "RCGitSourceCommit is '0000000000000000000000000000000000000000'" before-signing \
  "$good_tag"

reset
echo ZZZZZZZZZZ >"$state/signed-team"
expect_refusal "names team 'ZZZZZZZZZZ'" after-signing "$good_tag"

reset
echo Invalid >"$state/notary-status-zip"
expect_refusal "notarization of RCGit-0.1.1.zip ended 'Invalid' (submission sub-zip)" \
  after-signing "$good_tag"
called "hdiutil" && fail "built a disk image of an app Apple refused"

reset
echo Invalid >"$state/notary-status-dmg"
expect_refusal "notarization of RCGit-0.1.1.dmg ended 'Invalid' (submission sub-dmg)" \
  after-signing "$good_tag"
grep -F "sub-dmg Invalid $good_tag " "$ledger" >/dev/null ||
  fail "a refused image is not in the ledger"

reset
echo "Developer ID" >"$state/gatekeeper-source"
expect_refusal "not as notarized" after-signing "$good_tag"

reset
set_team ""
commit "chore: no team"
scratch_git push --quiet origin master
scratch_git tag -d v0.1.2 >/dev/null
scratch_git push --quiet origin :refs/tags/v0.1.2
scratch_git tag v0.1.2
scratch_git push --quiet origin v0.1.2
expect_refusal "set it to your 10-character team id first" before-signing v0.1.2

# A later release checks every commit since the previous one came through a merged pull
# request into master.
set_team "$TEAM"
commit "feat: third"
scratch_git push --quiet origin master
third="$(scratch_git rev-parse HEAD)"
scratch_git tag v0.1.3
scratch_git push --quiet origin v0.1.3

reset
make_tar "$third" "" 0.1.3
if ! out="$(sign v0.1.3 2>&1)"; then fail "a release of merged commits failed: $out"; fi
[[ $out == *"from #42"* ]] || fail "the merged pull request is not named: $out"
called "gh api repos/holycowlabs/rc-git/commits/$third/pulls" || fail "did not ask for $third's pull request"

reset
make_tar "$third" "" 0.1.3
echo "$third" >"$state/direct"
expect_refusal "1 commit(s) since v0.1.2 came through no merged pull request" before-signing v0.1.3
called "gh run download" && fail "downloaded the build before refusing an unmerged commit"

reset
make_tar "$third" "" 0.1.3
touch "$state/api-fails"
expect_refusal "cannot ask GitHub which pull request" before-signing v0.1.3

if [[ $failures -gt 0 ]]; then
  echo "$failures failure(s)" >&2
  exit 1
fi
echo "sign-release.sh: all checks passed"
