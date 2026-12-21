#!/usr/bin/env bash
# Runs scripts/release-notes.sh and scripts/release-version.sh against a scratch repository
# whose commits change CHANGELOG.md and Info.plist.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
base="$ROOT/build/tests/release-notes"
mkdir -p "$base"
sandbox="$(mktemp -d "$base/run.XXXXXX")"
trap 'rm -r "$sandbox"' EXIT

failures=0
fail() {
  echo "FAIL: $*" >&2
  failures=$((failures + 1))
}

repo="$sandbox/repo"
mkdir -p "$repo/scripts" "$repo/crates/rc-git-app"
cp "$ROOT/scripts/release-notes.sh" "$ROOT/scripts/release-version.sh" "$repo/scripts/"
cp "$ROOT/crates/rc-git-app/Info.plist" "$repo/crates/rc-git-app/"
scratch_git() {
  git -C "$repo" -c core.hooksPath=/dev/null -c commit.gpgsign=false \
    -c user.name=test -c user.email=test@example.invalid "$@"
}
commit() {
  scratch_git add -A
  scratch_git commit --quiet -m "$1"
}

scratch_git init --quiet --initial-branch=master
cat >"$repo/CHANGELOG.md" <<'EOF'
# Changelog

## 2026-12-01

### Added

- Old feature, whose entry
  wraps onto a second line.
EOF
commit "chore: first"
scratch_git tag v-first

cat >"$repo/CHANGELOG.md" <<'EOF'
# Changelog

## 2026-12-02

### Added

- New feature.

### Fixed

- A fix that
  wraps.

## 2026-12-01

### Added

- Old feature, whose entry
  wraps onto a second line.
- Same-day feature added after the release.
EOF
commit "feat: second"

expected="## 2026-12-02

### Added

- New feature.

### Fixed

- A fix that
  wraps.

## 2026-12-01

### Added

- Same-day feature added after the release."
out="$("$repo/scripts/release-notes.sh" v-first HEAD)"
[[ $out == "$expected" ]] || fail "notes since v-first:
$out"

out="$("$repo/scripts/release-notes.sh" HEAD HEAD)"
[[ $out == "No user-visible changes since the previous release." ]] || fail "no changes: $out"

out="$("$repo/scripts/release-notes.sh" - HEAD)"
[[ $out == "The first release of rc-git."* ]] || fail "first release: $out"

if "$repo/scripts/release-notes.sh" no-such-rev HEAD >/dev/null 2>&1; then
  fail "an unknown previous release did not fail"
fi
if "$repo/scripts/release-notes.sh" HEAD >/dev/null 2>&1; then
  fail "one argument did not fail"
fi

[[ "$("$repo/scripts/release-version.sh")" == 0.1.2 ]] ||
  fail "version of HEAD: $("$repo/scripts/release-version.sh")"
[[ "$("$repo/scripts/release-version.sh" v-first)" == 0.1.1 ]] ||
  fail "version of v-first: $("$repo/scripts/release-version.sh" v-first)"
if "$repo/scripts/release-version.sh" no-such-rev >/dev/null 2>&1; then
  fail "release-version.sh accepted an unknown rev"
fi
plutil -replace CFBundleShortVersionString -string "2.3.0" "$repo/crates/rc-git-app/Info.plist"
commit "build: start the 2.3 series"
[[ "$("$repo/scripts/release-version.sh")" == 2.3.3 ]] ||
  fail "new series: $("$repo/scripts/release-version.sh")"
plutil -replace CFBundleShortVersionString -string "2.3" "$repo/crates/rc-git-app/Info.plist"
commit "build: malformed version"
if "$repo/scripts/release-version.sh" >/dev/null 2>&1; then
  fail "release-version.sh accepted a two-part version"
fi

if [[ $failures -gt 0 ]]; then
  echo "$failures failure(s)" >&2
  exit 1
fi
echo "release-notes.sh, release-version.sh: all checks passed"
