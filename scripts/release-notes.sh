#!/usr/bin/env bash
# Prints the release notes for a release: every CHANGELOG.md entry at <rev> that the previous
# release's CHANGELOG.md does not have, under its day and section headings, newest first as in
# the file. An entry is a "- " bullet with its indented continuation lines; one whose text
# changed counts as new. With no previous release, says so instead of printing the whole file.
#
#   scripts/release-notes.sh <previous-release-rev|-> <rev>
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if [ $# -ne 2 ]; then
  echo "usage: release-notes.sh <previous-release-rev|-> <rev>" >&2
  exit 2
fi
previous="$1"
rev="$2"

scratch="$(mktemp -d)"
trap 'rm -r "$scratch"' EXIT
changelog_at() {
  git -C "$ROOT" show "$1:CHANGELOG.md" >"$2" 2>/dev/null || {
    echo "error: cannot read CHANGELOG.md at '$1' in $ROOT" >&2
    exit 1
  }
}
changelog_at "$rev" "$scratch/new"
if [ "$previous" = - ]; then
  echo "The first release of rc-git. CHANGELOG.md in the repository lists everything so far."
  exit 0
fi
changelog_at "$previous" "$scratch/old"

# Pass 1 collects the old file's entries; pass 2 prints the new file's entries it lacks, each
# preceded by the day and section headings not printed yet.
awk '
  function flush() {
    if (entry == "") return
    if (in_old) {
      seen[entry] = 1
    } else if (!(entry in seen)) {
      if (day != printed_day) {
        if (printed_day != "") print ""
        print day
        printed_day = day
        printed_section = ""
      }
      if (section != printed_section) {
        print ""
        print section
        print ""
        printed_section = section
      }
      printf "%s", text
      found = 1
    }
    entry = ""
    text = ""
  }
  FNR == 1 { flush(); in_old = (FILENAME == ARGV[1]); day = ""; section = "" }
  /^## / { flush(); day = $0; section = ""; next }
  /^### / { flush(); section = $0; next }
  /^- / { flush(); entry = $0; text = $0 "\n"; next }
  /^  / && entry != "" { entry = entry " " substr($0, 3); text = text $0 "\n"; next }
  { flush() }
  END {
    flush()
    if (!found) print "No user-visible changes since the previous release."
  }
' "$scratch/old" "$scratch/new"
