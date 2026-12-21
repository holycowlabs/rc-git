#!/usr/bin/env bash
# Runs scripts/notary-audit.sh with a fake xcrun on PATH and a scratch ledger: accepted
# submissions whose ids the ledger holds pass, any other accepted one fails the audit whatever
# its name, and rejected ones are only listed.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
base="$ROOT/build/tests/notary-audit"
mkdir -p "$base"
sandbox="$(mktemp -d "$base/run.XXXXXX")"
trap 'rm -rf "$sandbox"' EXIT

failures=0
fail() {
  echo "FAIL: $*" >&2
  failures=$((failures + 1))
}

bin="$sandbox/bin"
mkdir -p "$bin"
cat >"$bin/xcrun" <<EOF
#!/usr/bin/env bash
cat "$sandbox/history.json"
EOF
chmod +x "$bin/xcrun"
ledger="$sandbox/ledger"
printf 'sub-1 Accepted v0.1.5 2026-12-01T00:00:00Z\nsub-2 Accepted v0.1.9 2026-12-02T00:00:00Z\n' >"$ledger"

audit() { RCGIT_RELEASE_LEDGER="$ledger" PATH="$bin:$PATH" /bin/bash "$ROOT/scripts/notary-audit.sh"; }
entry() {
  printf '{"name":"%s","id":"%s","status":"%s","createdDate":"2026-12-01"}' "$1" "$2" "${3:-Accepted}"
}
history() {
  local IFS=,
  printf '{"history":[%s]}' "$*" >"$sandbox/history.json"
}

history "$(entry RCGit-0.1.5.zip sub-1)" "$(entry RCGit-0.1.9.zip sub-2)" \
  "$(entry RCGit-0.1.9.zip sub-0 Invalid)"
if ! out="$(audit 2>&1)"; then fail "known submissions failed the audit: $out"; fi
[[ $out == *"3 submission(s); 0 accepted one(s)"* ]] || fail "clean audit said: $out"
[[ $out == *"rejected  "*"(sub-0)"* ]] || fail "a rejected submission not listed: $out"

# A thief names the upload after a real release; only the id counts.
history "$(entry RCGit-0.1.5.zip sub-1)" "$(entry RCGit-0.1.5.zip sub-evil)"
if out="$(audit 2>&1)"; then fail "a stranger named like a release passed: $out"; fi
[[ $out == *"STRANGER  "*"(sub-evil)"* ]] || fail "stranger not named: $out"

# An id that only appears inside another id does not count as named.
history "$(entry x.zip sub)"
if out="$(audit 2>&1)"; then fail "a prefix of a recorded id passed: $out"; fi

history
if ! out="$(audit 2>&1)"; then fail "an empty history failed: $out"; fi

printf '{"error":"unauthorized"}' >"$sandbox/history.json"
if out="$(audit 2>&1)"; then fail "a history with no list passed: $out"; fi

history "$(entry RCGit-0.1.5.zip sub-1)"
if out="$(RCGIT_RELEASE_LEDGER="$sandbox/none" PATH="$bin:$PATH" \
  /bin/bash "$ROOT/scripts/notary-audit.sh" 2>&1)"; then
  fail "a missing ledger passed: $out"
fi

if PATH="$bin:$PATH" /bin/bash "$ROOT/scripts/notary-audit.sh" extra >/dev/null 2>&1; then
  fail "an argument was accepted"
fi

if [[ $failures -gt 0 ]]; then
  echo "$failures failure(s)" >&2
  exit 1
fi
echo "notary-audit.sh: all checks passed"
