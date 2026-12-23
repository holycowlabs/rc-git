#!/usr/bin/env bash
# Runs scripts/rerun-unacquired.sh against a fake `gh` that answers from files, applies --jq with
# the real jq and logs each POST. No network.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
sandbox="$(mktemp -d)"
trap 'rm -r "$sandbox"' EXIT

mkdir "$sandbox/bin"
cat >"$sandbox/bin/gh" <<'FAKE'
#!/usr/bin/env bash
set -euo pipefail
shift # api
method=GET path="" filter=.
while (($# > 0)); do
  case "$1" in
  -X) method="$2" && shift 2 ;;
  --jq) filter="$2" && shift 2 ;;
  -f) echo "$2" >>"$ANSWERS/fields" && shift 2 ;;
  *) path="${1%%\?*}" && shift ;;
  esac
done
path="${path#repos/o/r/}"
if [[ $method == POST ]]; then
  echo "$path" >>"$ANSWERS/posts"
  exit 0
fi
jq -r "$filter" "$ANSWERS/${path//\//_}.json"
FAKE
chmod +x "$sandbox/bin/gh"
export PATH="$sandbox/bin:$PATH" GITHUB_REPOSITORY=o/r RERUN_WAIT=0

failures=0
fail() {
  echo "FAIL: $*" >&2
  failures=$((failures + 1))
}

no_machine="The job was not acquired by Runner of type hosted even after multiple attempts"
newer_push="Canceling since a higher priority waiting request for CI-refs/heads/master exists"

answer() { printf '%s\n' "$2" >"$ANSWERS/$1.json"; }
annotate() { answer "check-runs_$1_annotations" "[{\"message\": \"$2\"}]"; }

# A run whose macOS job got no machine; each case changes one answer.
fresh() {
  export ANSWERS="$sandbox/$1"
  mkdir "$ANSWERS"
  answer actions_runs_7_attempts_1 '{"conclusion": "failure"}'
  answer actions_runs_7_attempts_1_jobs '{"jobs": [
    {"id": 1, "name": "Rust", "conclusion": "success", "steps": [{}]},
    {"id": 2, "name": "cargo deny", "conclusion": "skipped", "steps": []},
    {"id": 3, "name": "macOS app", "conclusion": "cancelled", "steps": []}]}'
  annotate 3 "$no_machine"
  answer actions_runs_7 '{"status": "completed", "run_attempt": 1, "event": "push",
    "head_branch": "a&b"}'
  answer actions_workflows_ci.yml_runs '{"workflow_runs": [{"id": 7}, {"id": 6}]}'
}

rerun() {
  status=0
  "$ROOT/scripts/rerun-unacquired.sh" "$@" >"$ANSWERS/out" 2>&1 || status=$?
}
expect_rerun() {
  ((status == 0)) || fail "$1: exit $status: $(cat "$ANSWERS/out")"
  [[ "$(cat "$ANSWERS/posts" 2>/dev/null)" == actions/runs/7/rerun-failed-jobs ]] ||
    fail "$1: not rerun exactly once: $(cat "$ANSWERS/out")"
}
expect_left() {
  ((status == 0)) || fail "$1: exit $status: $(cat "$ANSWERS/out")"
  [[ ! -e $ANSWERS/posts ]] || fail "$1: rerun"
  grep -F "$2" "$ANSWERS/out" >/dev/null || fail "$1: reason is not '$2': $(cat "$ANSWERS/out")"
}

fresh no-machine
rerun 7 1
expect_rerun no-machine
[[ "$(cat "$ANSWERS/fields")" == $'branch=a&b\nevent=push' ]] ||
  fail "no-machine: newest run not looked up by branch and event"

fresh second-rerun
mv "$ANSWERS/actions_runs_7_attempts_1.json" "$ANSWERS/actions_runs_7_attempts_2.json"
mv "$ANSWERS/actions_runs_7_attempts_1_jobs.json" "$ANSWERS/actions_runs_7_attempts_2_jobs.json"
answer actions_runs_7 '{"status": "completed", "run_attempt": 2, "event": "push",
  "head_branch": "master"}'
rerun 7 2
expect_rerun second-rerun

fresh last-attempt
rerun 7 3
expect_left last-attempt "attempt 3 is the last"

fresh cancelled-run
answer actions_runs_7_attempts_1 '{"conclusion": "cancelled"}'
rerun 7 1
expect_left cancelled-run "ended 'cancelled'"

fresh newer-push-cancelled-the-job
annotate 3 "$newer_push"
rerun 7 1
expect_left newer-push-cancelled-the-job "job 'macOS app' did not fail for lack of a machine"

fresh no-annotation
answer check-runs_3_annotations '[]'
rerun 7 1
expect_left no-annotation "job 'macOS app' did not fail for lack of a machine"

fresh also-a-real-failure
answer actions_runs_7_attempts_1_jobs '{"jobs": [
  {"id": 3, "name": "macOS app", "conclusion": "cancelled", "steps": []},
  {"id": 4, "name": "Rust", "conclusion": "failure", "steps": [{}]}]}'
rerun 7 1
expect_left also-a-real-failure "job 'Rust' ran and failed"

fresh forged-annotation
answer actions_runs_7_attempts_1_jobs '{"jobs": [
  {"id": 3, "name": "macOS app", "conclusion": "failure", "steps": [{}]}]}'
rerun 7 1
expect_left forged-annotation "job 'macOS app' ran and failed"

fresh rerun-by-hand-finished
answer actions_runs_7 '{"status": "completed", "run_attempt": 2, "event": "push",
  "head_branch": "master"}'
rerun 7 1
expect_left rerun-by-hand-finished "someone reran it"

fresh rerun-by-hand-running
answer actions_runs_7 '{"status": "in_progress", "run_attempt": 1, "event": "push",
  "head_branch": "master"}'
rerun 7 1
expect_left rerun-by-hand-running "someone reran it"

fresh newer-run
answer actions_workflows_ci.yml_runs '{"workflow_runs": [{"id": 8}, {"id": 7}]}'
rerun 7 1
expect_left newer-run "run 8 is newer"

fresh dry-run
rerun --dry-run 7 1
expect_left dry-run "would rerun"

fresh api-error
rm "$ANSWERS/check-runs_3_annotations.json"
rerun 7 1
((status != 0)) || fail "api-error: exit 0"
[[ ! -e $ANSWERS/posts ]] || fail "api-error: rerun"

fresh usage
for args in "" "7" "7 x" "7 1 2" "-x 7 1"; do
  # shellcheck disable=SC2086 # split into arguments on purpose
  rerun $args
  ((status == 2)) || fail "usage: '$args' exits $status, want 2"
done

if ((failures > 0)); then
  echo "$failures rerun-unacquired.sh check(s) failed" >&2
  exit 1
fi
echo "rerun-unacquired.sh: all checks passed"
