#!/usr/bin/env bash
# Runs scripts/release.sh against a scratch repository and a local "origin", with a fake gh on
# PATH and a stub sign-release.sh, so nothing is built, signed or published. Checks the tag it
# makes and pushes, the reuse of a tag a stopped run left, the refusals, and that signing runs
# only after a passing build.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
base="$ROOT/build/tests/release"
mkdir -p "$base"
sandbox="$(mktemp -d "$base/run.XXXXXX")"
trap 'rm -rf "$sandbox"' EXIT

failures=0
fail() {
  echo "FAIL: $*" >&2
  failures=$((failures + 1))
}

repo="$sandbox/repo"
origin="$sandbox/origin.git"
bin="$sandbox/bin"
state="$sandbox/state"
mkdir -p "$repo/scripts" "$repo/crates/rc-git-app" "$bin" "$state"
cp "$ROOT/scripts/release.sh" "$ROOT/scripts/release-version.sh" "$repo/scripts/"
cp "$ROOT/crates/rc-git-app/Info.plist" "$repo/crates/rc-git-app/"
cat >"$repo/scripts/sign-release.sh" <<EOF
#!/usr/bin/env bash
echo "sign \$*" >>"$state/calls"
EOF
chmod +x "$repo/scripts/sign-release.sh"

# No global or system git config: the user's hooks and signing key stay out of the scratch repo.
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@example.invalid
export GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@example.invalid
scratch_git() { git -C "$repo" "$@"; }
commit() {
  scratch_git add -A
  scratch_git commit --quiet -m "$1"
}
scratch_git init --quiet --initial-branch=master
commit "chore: first"
git init --quiet --bare "$origin"
scratch_git remote add origin "$origin"
scratch_git push --quiet origin master
head="$(scratch_git rev-parse HEAD)"

# gh: the run list answers once "$state/run" exists; run watch fails with "$state/build-fails".
cat >"$bin/gh" <<EOF
#!/usr/bin/env bash
echo "gh \$*" >>"$state/calls"
case "\$1 \$2" in
"run list")
  [ ! -f "$state/run" ] || echo 4242
  if [ -f "$state/appears" ]; then touch "$state/run"; fi
  ;;
"run watch") [ ! -f "$state/build-fails" ] ;;
esac
EOF
chmod +x "$bin/gh"

release() {
  RCGIT_RELEASE_WAIT=2 RCGIT_RELEASE_POLL=1 PATH="$bin:$PATH" /bin/bash "$repo/scripts/release.sh" "$@"
}
reset() { rm -f "$state"/calls "$state"/run "$state"/appears "$state"/build-fails; }
called() { grep -F -- "$1" "$state/calls" >/dev/null 2>&1; }
remote_tag() { git --git-dir="$origin" rev-parse --verify --quiet "refs/tags/$1^{commit}" || true; }

reset
touch "$state/appears"
if ! out="$(release 2>&1)"; then fail "a first release failed: $out"; fi
[[ "$(remote_tag v0.1.1)" == "$head" ]] || fail "v0.1.1 not pushed at origin/master: $out"
[[ "$(git --git-dir="$origin" cat-file -t refs/tags/v0.1.1)" == tag ]] || fail "v0.1.1 is not annotated"
called "gh run watch 4242 -R holycowlabs/rc-git --exit-status" || fail "did not wait for the build"
called "sign v0.1.1" || fail "did not sign: $out"
called "sign v0.1.1 --publish" && fail "published without --publish"

reset
touch "$state/run"
if ! out="$(release --publish 2>&1)"; then fail "a rerun on the pushed tag failed: $out"; fi
[[ $out == *"already on origin at origin/master"* ]] || fail "the pushed tag was not reused: $out"
called "sign v0.1.1 --publish" || fail "--publish was not passed on"

reset
touch "$state/run" "$state/build-fails"
if out="$(release 2>&1)"; then fail "a failed build still signed: $out"; fi
[[ $out == *"failed; nothing was signed"* ]] || fail "a failed build said: $out"
called "sign " && fail "signed after a failed build"

reset
if out="$(release 2>&1)"; then fail "a build that never started passed: $out"; fi
[[ $out == *"no release build started for v0.1.1 within 2s"* ]] || fail "no run said: $out"
called "sign " && fail "signed with no build"

reset
echo more >"$repo/more.txt"
commit "feat: second"
scratch_git push --quiet origin master
second="$(scratch_git rev-parse HEAD)"
scratch_git tag v0.1.2 "$head"
if out="$(release 2>&1)"; then fail "a local tag on another commit passed: $out"; fi
[[ $out == *"your local v0.1.2 points at $head"* ]] || fail "local tag said: $out"
[[ -z "$(remote_tag v0.1.2)" ]] || fail "pushed a local tag on the wrong commit"
scratch_git tag -d v0.1.2 >/dev/null
scratch_git push --quiet origin "$head:refs/tags/v0.1.2"
if out="$(release 2>&1)"; then fail "an origin tag on another commit passed: $out"; fi
[[ $out == *"origin already has v0.1.2 on $head, not origin/master ($second)"* ]] ||
  fail "origin tag said: $out"

if release --now >/dev/null 2>&1; then fail "an unknown flag was accepted"; fi

if [[ $failures -gt 0 ]]; then
  echo "$failures failure(s)" >&2
  exit 1
fi
echo "release.sh: all checks passed"
