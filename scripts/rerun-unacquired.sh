#!/usr/bin/env bash
# Reruns the failed jobs of a CI run that is red only because GitHub had no machine for them.
# Such a job ends `cancelled` with no step run and an annotation that says so; a job a newer push
# cancelled looks the same but carries another annotation. Any other failure leaves the run red.
# .github/workflows/rerun-unacquired.yml calls it with a token that may rerun Actions runs.
#
#   scripts/rerun-unacquired.sh <run-id> <attempt>            decide, wait, rerun
#   scripts/rerun-unacquired.sh --dry-run <run-id> <attempt>  decide and say so, change nothing
#   scripts/rerun-unacquired.sh -h|--help                     print usage
#
# GITHUB_REPOSITORY names the repository (owner/name); RERUN_WAIT is the wait in seconds, 300
# unless set.
set -euo pipefail

usage="usage: rerun-unacquired.sh [--dry-run] <run-id> <attempt>"
dry_run=false
case "${1:-}" in
-h | --help)
  echo "$usage"
  exit 0
  ;;
--dry-run)
  dry_run=true
  shift
  ;;
esac
if [[ $# -ne 2 || ! $1 =~ ^[0-9]+$ || ! $2 =~ ^[0-9]+$ ]]; then
  echo "$usage" >&2
  exit 2
fi
run="$1"
attempt="$2"
repo="repos/${GITHUB_REPOSITORY:?set it to owner/name}"

max_attempts=6 # the first run and five reruns
unacquired="The job was not acquired by Runner of type hosted"

leave() {
  echo "run $run attempt $attempt: not rerun: $*"
  exit 0
}

((attempt < max_attempts)) || leave "attempt $max_attempts is the last"

conclusion="$(gh api "$repo/actions/runs/$run/attempts/$attempt" --jq .conclusion)"
[[ $conclusion == failure ]] || leave "the run ended '$conclusion'"

red="$(gh api "$repo/actions/runs/$run/attempts/$attempt/jobs?per_page=100" --jq '
  .jobs[] | select(.conclusion != "success" and .conclusion != "skipped")
  | [.id, (.steps | length), .name] | @tsv')"
[[ -n $red ]] || leave "no job failed"
while IFS=$'\t' read -r id steps name; do
  # a job that ran can print any annotation itself; one with no steps cannot
  ((steps == 0)) || leave "job '$name' ran and failed"
  messages="$(gh api "$repo/check-runs/$id/annotations" --jq '.[].message')"
  [[ $messages == *"$unacquired"* ]] || leave "job '$name' did not fail for lack of a machine"
done <<<"$red"

if $dry_run; then
  echo "run $run attempt $attempt: would rerun"
  exit 0
fi

sleep "${RERUN_WAIT:-300}"

now="$(gh api "$repo/actions/runs/$run" \
  --jq '[.status, .run_attempt, .event, .head_branch] | @tsv')"
IFS=$'\t' read -r status current event branch <<<"$now"
[[ $status == completed && $current == "$attempt" ]] || leave "someone reran it during the wait"
# A rerun joins its ref's concurrency group and would cancel the run of a newer push.
newest="$(gh api -X GET "$repo/actions/workflows/ci.yml/runs" \
  -f branch="$branch" -f event="$event" --jq '[.workflow_runs[].id] | max')"
[[ $newest == "$run" ]] || leave "run $newest is newer"

gh api -X POST "$repo/actions/runs/$run/rerun-failed-jobs" >/dev/null
echo "run $run attempt $attempt: rerunning the failed jobs"
