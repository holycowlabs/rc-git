#!/usr/bin/env bash
# Runs scripts/build-app.sh in a scratch checkout with fake cargo and codesign on PATH, so
# nothing is compiled or signed: checks the argument rules, the release refusal of a changed
# tree, and what each channel stamps, signs and where it puts the bundle.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
base="$ROOT/build/tests/build-app"
mkdir -p "$base"
sandbox="$(mktemp -d "$base/run.XXXXXX")"
trap 'rm -r "$sandbox"' EXIT

failures=0
fail() {
  echo "FAIL: $*" >&2
  failures=$((failures + 1))
}

checkout="$sandbox/check out"
bin="$sandbox/bin"
state="$sandbox/state"
mkdir -p "$checkout/scripts" "$checkout/crates/rc-git-app" "$bin" "$state"
cp "$ROOT/scripts/build-app.sh" "$ROOT/scripts/make-icon.swift" "$checkout/scripts/"
cp "$ROOT/crates/rc-git-app/Info.plist" "$checkout/crates/rc-git-app/"
printf 'build/\ntarget/\n' >"$checkout/.gitignore"
# A cached icon newer than its script, so the build never runs swift.
mkdir -p "$checkout/build/icons"
touch "$checkout/build/icons/rcgit.icns"

scratch_git() {
  git -C "$checkout" -c core.hooksPath=/dev/null -c commit.gpgsign=false \
    -c user.name=test -c user.email=test@example.invalid "$@"
}
scratch_git init --quiet --initial-branch=master
scratch_git add -A
scratch_git commit --quiet -m "chore: scratch checkout"

# cargo "builds" by writing the binary where the profile puts it, under CARGO_TARGET_DIR when
# set, naming that folder inside the binary; it records the profile.
cat >"$bin/cargo" <<EOF
#!/usr/bin/env bash
profile=""
locked=""
while [ \$# -gt 0 ]; do
  if [ "\$1" = --profile ]; then profile="\$2"; fi
  if [ "\$1" = --locked ]; then locked=" locked"; fi
  shift
done
echo "\$profile\$locked" >>"$state/cargo"
target="\${CARGO_TARGET_DIR:-$checkout/target}"
mkdir -p "\$target/\$profile"
printf '#!/bin/sh\n# built in %s\n' "\$target" >"\$target/\$profile/RCGit"
chmod +x "\$target/\$profile/RCGit"
EOF
cat >"$bin/codesign" <<EOF
#!/usr/bin/env bash
echo "\$*" >>"$state/codesign"
EOF
chmod +x "$bin/cargo" "$bin/codesign"

build() {
  env -u RCGIT_SIGN_IDENTITY -u CARGO_TARGET_DIR PATH="$bin:$PATH" \
    /bin/bash "$checkout/scripts/build-app.sh" "$@"
}
reset() { rm -f "${state:?}"/*; }
key() { plutil -extract "$2" raw "$1/Contents/Info.plist" 2>/dev/null || echo "<missing>"; }

expect_refusal() {
  local code="$1" message="$2"
  shift 2
  reset
  local out status=0
  out="$(build "$@" 2>&1)" || status=$?
  [[ $status -eq $code ]] || fail "build-app.sh $* exited $status, expected $code: $out"
  [[ $out == *"$message"* ]] || fail "build-app.sh $* said: $out"
  [[ ! -f "$state/cargo" ]] || fail "build-app.sh $* ran cargo before refusing"
}

expect_refusal 2 "--unsigned only goes with --release" --unsigned
expect_refusal 2 "drop --profile" --release --profile app-dev
expect_refusal 2 "RCGIT_SIGN_IDENTITY, which is unset" --release
expect_refusal 2 "usage:" --nonsense

echo "edit" >>"$checkout/crates/rc-git-app/Info.plist"
expect_refusal 1 "refuses a checkout with changes" --release --unsigned
scratch_git checkout --quiet -- crates/rc-git-app/Info.plist
touch "$checkout/untracked.rs"
expect_refusal 1 "untracked.rs" --release --unsigned
rm "$checkout/untracked.rs"

release="$checkout/build/release/RCGit.app"
reset
if ! out="$(build --release --unsigned 2>&1)"; then fail "unsigned release failed: $out"; fi
[[ "$(cat "$state/cargo")" == "release locked" ]] ||
  fail "release built profile $(cat "$state/cargo"), not release with --locked"
[[ ! -f "$state/codesign" ]] || fail "--unsigned still ran codesign: $(cat "$state/codesign")"
[[ -d $release ]] || fail "no bundle at $release"
[[ ! -d "$checkout/RCGit.app" ]] || fail "a release build touched the dev bundle"
[[ "$(key "$release" CFBundleIdentifier)" == com.timeturnback.rcgit ]] ||
  fail "release id: $(key "$release" CFBundleIdentifier)"
[[ "$(key "$release" RCGitChannel)" == release ]] || fail "release channel stamp"
[[ "$(key "$release" RCGitSourceRoot)" == "" ]] || fail "release stamped a source root"
[[ "$(key "$release" RCGitBuildLabel)" == "" ]] || fail "release stamped a label"
[[ "$(key "$release" CFBundleShortVersionString)" == 0.1.1 ]] ||
  fail "release version: $(key "$release" CFBundleShortVersionString)"

# scripts/sign-release.sh builds into a target folder outside the checkout.
reset
shared="$sandbox/shared-target"
if ! out="$(env -u RCGIT_SIGN_IDENTITY CARGO_TARGET_DIR="$shared" PATH="$bin:$PATH" \
  /bin/bash "$checkout/scripts/build-app.sh" --release --unsigned 2>&1)"; then
  fail "release with CARGO_TARGET_DIR failed: $out"
fi
grep -Fx "# built in $shared" "$release/Contents/MacOS/RCGit" >/dev/null ||
  fail "the bundle does not hold the binary built in CARGO_TARGET_DIR"

reset
if ! out="$(RCGIT_SIGN_IDENTITY="Developer ID Application: Test (TEAM123456)" \
  PATH="$bin:$PATH" /bin/bash "$checkout/scripts/build-app.sh" --release 2>&1)"; then
  fail "signed release failed: $out"
fi
[[ "$(cat "$state/codesign")" == "--force --options runtime --timestamp --sign Developer ID Application: Test (TEAM123456) $checkout/build/stage/release-RCGit.app" ]] ||
  fail "release codesign args: $(cat "$state/codesign")"

reset
echo "work in progress" >>"$checkout/scripts/make-icon.swift"
touch "$checkout/build/icons/rcgit.icns"
if ! out="$(build 2>&1)"; then fail "dev build failed: $out"; fi
dev_app="$checkout/RCGit.app"
[[ "$(cat "$state/cargo")" == app-dev ]] || fail "dev built profile $(cat "$state/cargo")"
[[ "$(cat "$state/codesign")" == "--force --sign - $checkout/build/stage/dev-RCGit.app" ]] ||
  fail "dev codesign args: $(cat "$state/codesign")"
[[ "$(key "$dev_app" CFBundleIdentifier)" == com.timeturnback.rcgit.dev ]] ||
  fail "dev id: $(key "$dev_app" CFBundleIdentifier)"
[[ "$(key "$dev_app" RCGitChannel)" == dev ]] || fail "dev channel stamp"
[[ "$(key "$dev_app" RCGitSourceRoot)" == "$checkout" ]] ||
  fail "dev source root: $(key "$dev_app" RCGitSourceRoot)"
[[ "$(key "$dev_app" RCGitSourceDirty)" == true ]] || fail "dev build of a changed tree not dirty"

if [[ $failures -gt 0 ]]; then
  echo "$failures failure(s)" >&2
  exit 1
fi
echo "build-app.sh: all checks passed"
