#!/usr/bin/env bash
# Runs scripts/notary-audit.sh with fake xcrun and gh on PATH: a history whose submissions all
# match a release tag passes, and any other submission fails the audit.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
base="$ROOT/build/tests/notary-audit"
mkdir -p "$base"
sandbox="$(mktemp -d "$base/run.XXXXXX")"
trap 'rm -r "$sandbox"' EXIT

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
cat >"$bin/gh" <<'EOF'
#!/usr/bin/env bash
printf 'v0.1.5\nv0.1.9\n'
EOF
chmod +x "$bin/xcrun" "$bin/gh"

audit() {
  NOTARY_KEY_PATH=/dev/null NOTARY_KEY_ID=k NOTARY_ISSUER_ID=i PATH="$bin:$PATH" \
    /bin/bash "$ROOT/scripts/notary-audit.sh"
}
entry() { printf '{"name":"%s","id":"%s","status":"Accepted","createdDate":"2026-12-01"}' "$1" "$2"; }

printf '{"history":[%s,%s]}' "$(entry RCGit-0.1.5.zip a)" "$(entry RCGit-0.1.9.zip b)" \
  >"$sandbox/history.json"
if ! out="$(audit 2>&1)"; then fail "known submissions failed the audit: $out"; fi
[[ $out == *"2 submission(s), 0 no release tag accounts for"* ]] || fail "clean audit said: $out"

for stranger in RCGit-0.1.7.zip submit.zip RCGit-0.1.5.zip.evil; do
  printf '{"history":[%s,%s]}' "$(entry RCGit-0.1.5.zip a)" "$(entry "$stranger" c)" \
    >"$sandbox/history.json"
  if out="$(audit 2>&1)"; then fail "stranger $stranger passed the audit: $out"; fi
  [[ $out == *"STRANGER"*"$stranger (c)"* ]] || fail "stranger $stranger not named: $out"
done

printf '{"history":[]}' >"$sandbox/history.json"
if ! out="$(audit 2>&1)"; then fail "an empty history failed: $out"; fi

printf '{"error":"unauthorized"}' >"$sandbox/history.json"
if out="$(audit 2>&1)"; then fail "a history with no list passed: $out"; fi

if NOTARY_KEY_ID=k NOTARY_ISSUER_ID=i PATH="$bin:$PATH" /bin/bash "$ROOT/scripts/notary-audit.sh" \
  >/dev/null 2>&1; then
  fail "a missing NOTARY_KEY_PATH passed"
fi

if [[ $failures -gt 0 ]]; then
  echo "$failures failure(s)" >&2
  exit 1
fi
echo "notary-audit.sh: all checks passed"
