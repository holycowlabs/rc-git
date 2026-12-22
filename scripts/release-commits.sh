#!/usr/bin/env bash
# Prints the commits a release would ship, for the person confirming it: every commit since the
# previous release with its signature status (%G?, git help log), and the size of the change;
# with no previous release, the latest 30 commits. scripts/release.sh shows it before pushing a
# tag and scripts/sign-release.sh before signing.
#
#   scripts/release-commits.sh <previous-release-rev|-> <rev>
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if [ $# -ne 2 ]; then
  echo "usage: release-commits.sh <previous-release-rev|-> <rev>" >&2
  exit 2
fi
previous="$1"
rev="$2"

if [ "$previous" = - ]; then
  git -C "$ROOT" log --format='%h %G? %an  %s' -n 30 "$rev"
else
  git -C "$ROOT" log --format='%h %G? %an  %s' "$previous..$rev"
  git -C "$ROOT" diff --shortstat "$previous" "$rev"
fi
