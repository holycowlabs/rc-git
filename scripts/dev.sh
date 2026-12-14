#!/usr/bin/env bash
# Builds RCGit.app in this checkout and makes sure it runs, so running it twice is safe.
#
#   scripts/dev.sh [--profile app-dev|release]
#
# Arguments go to build-app.sh. A running app relaunches into the new bundle by itself, so then
# the build is all this does. `open` does not hand the shell's environment to the app, so
# RCGIT_DEBUG_LOG is passed with --env.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP="$ROOT/RCGit.app"
START_WAIT=20

"$ROOT/scripts/build-app.sh" "$@"
EXECUTABLE="$APP/Contents/MacOS/$(plutil -extract CFBundleExecutable raw -o - "$APP/Contents/Info.plist")"

# ps prints the full executable path as comm on macOS; compared as a plain string, never a
# pattern, so a checkout path with regex characters still matches only itself.
running_pid() {
  ps -axo pid=,comm= | while read -r pid comm; do
    if [[ $comm == "$EXECUTABLE" ]]; then
      echo "$pid"
      return
    fi
  done
}

pid="$(running_pid)"
if [[ -n $pid ]]; then
  echo "already running (pid $pid); it relaunches into the new build itself"
  exit 0
fi

open_args=()
if [[ -n ${RCGIT_DEBUG_LOG:-} ]]; then
  open_args+=(--env "RCGIT_DEBUG_LOG=$RCGIT_DEBUG_LOG")
fi
open ${open_args[@]+"${open_args[@]}"} "$APP"
for _ in $(seq "$START_WAIT"); do
  pid="$(running_pid)"
  if [[ -n $pid ]]; then
    echo "started $APP (pid $pid)"
    exit 0
  fi
  sleep 1
done
echo "error: opened $APP but no process ran $EXECUTABLE within ${START_WAIT}s" >&2
exit 1
