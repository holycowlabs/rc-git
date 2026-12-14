#!/usr/bin/env bash
# Runs scripts/dev.sh in a scratch checkout with a fake build-app.sh, and fake ps and open on
# PATH, so nothing is built or launched.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
base="$ROOT/build/tests/dev"
mkdir -p "$base"
sandbox="$(mktemp -d "$base/run.XXXXXX")"
trap 'rm -r "$sandbox"' EXIT

failures=0
fail() {
  echo "FAIL: $*" >&2
  failures=$((failures + 1))
}

checkout="$sandbox/check out [x]"
bin="$sandbox/bin"
state="$sandbox/state"
mkdir -p "$checkout/scripts" "$bin" "$state"
cp "$ROOT/scripts/dev.sh" "$checkout/scripts/"
mkdir -p "$checkout/RCGit.app/Contents"
cp "$ROOT/crates/rc-git-app/Info.plist" "$checkout/RCGit.app/Contents/"
executable="$checkout/RCGit.app/Contents/MacOS/RCGit"

cat >"$checkout/scripts/build-app.sh" <<EOF
#!/usr/bin/env bash
echo "\$*" >>"$state/builds"
EOF
cat >"$bin/ps" <<EOF
#!/usr/bin/env bash
echo "  1 /sbin/launchd"
echo " 77 ${checkout}/RCGit.app/Contents/MacOS/RCGit-other"
if [[ -f "$state/running" ]]; then echo " 4242 $executable"; fi
EOF
cat >"$bin/open" <<EOF
#!/usr/bin/env bash
echo "\$*" >>"$state/opens"
if [[ ! -f "$state/never-starts" ]]; then touch "$state/running"; fi
EOF
cat >"$bin/sleep" <<'EOF'
#!/usr/bin/env bash
EOF
chmod +x "$checkout/scripts/build-app.sh" "$bin/ps" "$bin/open" "$bin/sleep"

dev() { PATH="$bin:$PATH" /bin/bash "$checkout/scripts/dev.sh" "$@"; }
reset() { rm -f "${state:?}"/*; }

reset
if ! out="$(dev --profile release 2>&1)"; then fail "first run failed: $out"; fi
[[ $out == "started $checkout/RCGit.app (pid 4242)" ]] || fail "first run said: $out"
[[ "$(cat "$state/builds")" == "--profile release" ]] || fail "build args not passed on"
[[ "$(cat "$state/opens")" == "$checkout/RCGit.app" ]] || fail "opened: $(cat "$state/opens")"

if ! out="$(dev 2>&1)"; then fail "second run failed: $out"; fi
[[ $out == "already running (pid 4242); it relaunches into the new build itself" ]] ||
  fail "second run said: $out"
[[ "$(wc -l <"$state/builds")" -eq 2 ]] || fail "second run did not build"
[[ "$(wc -l <"$state/opens")" -eq 1 ]] || fail "second run opened the app again"

reset
if ! RCGIT_DEBUG_LOG=1 dev >/dev/null 2>&1; then fail "run with debug log failed"; fi
[[ "$(cat "$state/opens")" == "--env RCGIT_DEBUG_LOG=1 $checkout/RCGit.app" ]] ||
  fail "debug log not passed to open: $(cat "$state/opens")"

reset
touch "$state/never-starts"
if out="$(dev 2>&1)"; then fail "an app that never starts passed"; fi
[[ $out == *"no process ran $executable within 20s"* ]] || fail "never-starts said: $out"

reset
cat >"$checkout/scripts/build-app.sh" <<'EOF'
#!/usr/bin/env bash
exit 3
EOF
if dev >/dev/null 2>&1; then fail "a failed build passed"; fi
[[ ! -f "$state/opens" ]] || fail "a failed build still opened the app"

if [[ $failures -gt 0 ]]; then
  echo "$failures dev.sh case(s) failed" >&2
  exit 1
fi
echo "dev.sh: all cases pass"
