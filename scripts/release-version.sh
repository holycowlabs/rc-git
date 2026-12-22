#!/usr/bin/env bash
# Prints the version scripts/build-app.sh stamps for a commit: the major and minor of
# CFBundleShortVersionString in that commit's crates/rc-git-app/Info.plist, then the commit
# count. scripts/sign-release.sh refuses a tag that is not "v" plus this, and the person cutting
# a release runs it to name the tag (docs/development.md, "Releases").
#
#   scripts/release-version.sh                  the version of HEAD
#   scripts/release-version.sh origin/master    the version of any commit
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
rev="${1:-HEAD}"
if [ $# -gt 1 ]; then
  echo "usage: release-version.sh [rev]" >&2
  exit 2
fi

commit="$(git -C "$ROOT" rev-parse --verify --quiet "$rev^{commit}")" || {
  echo "error: '$rev' names no commit in $ROOT" >&2
  exit 1
}
count="$(git -C "$ROOT" rev-list --count "$commit")"
plist="$(mktemp)"
trap 'rm -f "$plist"' EXIT
git -C "$ROOT" show "$commit:crates/rc-git-app/Info.plist" >"$plist" || {
  echo "error: commit $commit has no crates/rc-git-app/Info.plist" >&2
  exit 1
}
series="$(plutil -extract CFBundleShortVersionString raw "$plist")" || {
  echo "error: commit $commit's Info.plist has no CFBundleShortVersionString" >&2
  exit 1
}
if ! [[ $series =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "error: CFBundleShortVersionString '$series' in $commit is not major.minor.patch" >&2
  exit 1
fi
echo "${series%.*}.$count"
