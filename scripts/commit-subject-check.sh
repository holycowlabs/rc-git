#!/usr/bin/env bash
# Refuses a commit whose subject is not a conventional commit, `type(scope): what changed`
# (CONTRIBUTING.md, "Commits"). Merge commits are skipped; `master` refuses them anyway. A
# subject git writes for `git revert` (`Revert "..."`, `Reapply "..."`) passes.
#
#   scripts/commit-subject-check.sh            the commits HEAD has and no remote-tracking ref has
#   scripts/commit-subject-check.sh <range>    any revision range, e.g. origin/master..HEAD
#   scripts/commit-subject-check.sh -h|--help  print usage
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

usage="usage: commit-subject-check.sh [<revision-range>]"
case "${1:-}" in
-h | --help)
  echo "$usage"
  exit 0
  ;;
-*)
  echo "$usage" >&2
  exit 2
  ;;
esac
if [ "$#" -gt 1 ]; then
  echo "$usage" >&2
  exit 2
fi

if [ "$#" -gt 0 ]; then
  revs=("$1")
else
  revs=(HEAD --not --remotes)
fi

types='feat|fix|perf|refactor|test|docs|build|ci|chore|style|revert'
pattern="^($types)(\([a-z0-9/_,-]+\))?!?: [^ ]"
# Assigned first: a range git cannot resolve fails here with git's status, instead of reading
# as a range with nothing in it.
subjects="$(git log --no-merges --format='%h%x09%s' "${revs[@]}")"
bad=""

while IFS=$'\t' read -r sha subject; do
  [ -n "$sha" ] || continue
  [[ $subject =~ $pattern ]] && continue
  [[ $subject == 'Revert "'* || $subject == 'Reapply "'* ]] && continue
  bad+="  $sha $subject"$'\n'
done <<<"$subjects"

if [ -n "$bad" ]; then
  echo "error: these commit subjects are not 'type(scope): what changed':" >&2
  printf '%s' "$bad" >&2
  echo "Types: ${types//|/, }. Reword each one (rebase), then push again." >&2
  exit 1
fi
