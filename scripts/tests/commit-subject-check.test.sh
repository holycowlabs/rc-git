#!/usr/bin/env bash
# Runs scripts/commit-subject-check.sh against throwaway repositories. The script cds to its own
# repository root, so each case copies it into the scripts/ folder of a scratch repository and
# runs that copy. Git runs with no user or system config, no hooks and a fixed identity.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
base="$ROOT/build/tests/commit-subject-check"
mkdir -p "$base"
sandbox="$(mktemp -d "$base/run.XXXXXX")"
trap 'rm -r "$sandbox"' EXIT

export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com
export GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.com

failures=0
fail() {
  echo "FAIL: $*" >&2
  failures=$((failures + 1))
}

g() { git -C "$repo" -c core.hooksPath=/dev/null "$@"; }

fresh() {
  repo="$sandbox/$1"
  mkdir -p "$repo/scripts"
  cp "$ROOT/scripts/commit-subject-check.sh" "$repo/scripts/"
  g init -q -b master
  g add -A
  g commit -qm init
}

commit() {
  printf '%s\n' "$1" >>"$repo/a.txt"
  g add -A
  g commit -qm "$1"
}

check() {
  status=0
  (cd "$repo" && ./scripts/commit-subject-check.sh "$@") >"$repo.out" 2>"$repo.err" || status=$?
}

reported() { grep -F " $1" "$repo.err" >/dev/null; }

fresh passes
commit 'feat(app): add search'
commit 'fix(guard,ffi): keep the token'
commit 'build(deps): bump the rust-patch group'
commit 'refactor!: drop the old format'
commit 'docs: cite the commit ids'
commit 'Revert "feat(app): add search"'
commit 'Reapply "feat(app): add search"'
check HEAD~7..HEAD
((status == 0)) || fail "passes: exit $status, want 0: $(cat "$repo.err")"

fresh refused
commit 'Add search'
commit 'feature(app): add search'
commit 'fix(App): keep the selection'
commit 'fix:no space'
commit 'fixup! feat(app): add search'
check HEAD~5..HEAD
((status == 1)) || fail "refused: exit $status, want 1"
for s in 'Add search' 'feature(app): add search' 'fix(App): keep the selection' \
  'fix:no space' 'fixup! feat(app): add search'; do
  reported "$s" || fail "refused: '$s' is not named"
done

fresh merges
g checkout -qb side
commit 'docs: side work'
g checkout -q master
g merge -q --no-ff -m "Merge branch 'side'" side
check HEAD~1..HEAD
((status == 0)) || fail "merges: a merge commit is checked, exit $status"

fresh badrange
check nope..HEAD
((status == 128)) || fail "badrange: exit $status, want git's 128"

fresh pushed
commit 'Already pushed'
g update-ref refs/remotes/origin/master HEAD
commit 'Still local'
check
((status == 1)) || fail "pushed: exit $status, want 1"
reported 'Still local' || fail "pushed: the local commit is not named"
if reported 'Already pushed'; then
  fail "pushed: a commit on a remote-tracking ref is reported"
fi

fresh usage
check -x
((status == 2)) || fail "usage: an unknown flag exits $status, want 2"
check a..b c..d
((status == 2)) || fail "usage: two ranges exit $status, want 2"

if ((failures > 0)); then
  echo "$failures commit-subject-check.sh check(s) failed" >&2
  exit 1
fi
echo "commit-subject-check.sh: all checks passed"
