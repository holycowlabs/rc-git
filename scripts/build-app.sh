#!/usr/bin/env bash
# Assembles RCGit.app from the rc-git-app binary. Cargo cannot emit an app bundle, and the
# bundle is what gives the app its name in the Dock and lets Finder open folders with it.
#
#   scripts/build-app.sh                       dev, app-dev profile -> RCGit.app
#   scripts/build-app.sh --profile release     dev, fat LTO         -> RCGit.app
#   scripts/build-app.sh --release             release, fat LTO     -> build/release/RCGit.app
#   scripts/build-app.sh --release --unsigned  the same, left unsigned for a later signing step
#
# A dev bundle is built into the checkout; /Applications/RCGit.app may be a symlink to it. It
# is stamped with the commit and the checkout it was built from: that stamp is what the app's
# "Rebuild and Relaunch" reads, and the rebuild runs this script again with no arguments.
#
# A release bundle carries the release bundle id and no checkout, so it never rebuilds itself
# and updates from GitHub releases instead. It refuses a tree with any change, and signs with
# the Developer ID named by RCGIT_SIGN_IDENTITY (hardened runtime, secure timestamp, no
# entitlements) unless --unsigned is given (docs/development.md, "Releases").
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP="$ROOT/RCGit.app"
DEV_BUNDLE_ID="com.timeturnback.rcgit.dev"
RELEASE_BUNDLE_ID="com.timeturnback.rcgit"
NAME="rc-git"
# app-dev is release minus fat LTO, so a rebuild relinks in seconds instead of a minute.
PROFILE=app-dev
CHANNEL=dev
UNSIGNED=false
PROFILE_GIVEN=false

usage() { echo "usage: build-app.sh [--profile app-dev|release] | --release [--unsigned]"; }

while [ $# -gt 0 ]; do
  case "$1" in
  --profile)
    case "${2:-}" in
    app-dev | release)
      PROFILE="$2"
      PROFILE_GIVEN=true
      ;;
    *)
      usage >&2
      exit 2
      ;;
    esac
    shift
    ;;
  --release) CHANNEL=release ;;
  --unsigned) UNSIGNED=true ;;
  -h | --help)
    usage
    exit 0
    ;;
  *)
    usage >&2
    exit 2
    ;;
  esac
  shift
done

if [ "$CHANNEL" = release ]; then
  if [ "$PROFILE_GIVEN" = true ]; then
    echo "error: --release always builds the release profile; drop --profile" >&2
    exit 2
  fi
  PROFILE=release
  BUNDLE_ID="$RELEASE_BUNDLE_ID"
  DISPLAY_NAME="$NAME"
  DEST="$ROOT/build/release/$(basename "$APP")"
  if [ "$UNSIGNED" = false ] && [ -z "${RCGIT_SIGN_IDENTITY:-}" ]; then
    echo "error: --release signs with RCGIT_SIGN_IDENTITY, which is unset;" \
      "set it to the Developer ID Application identity, or pass --unsigned" >&2
    exit 2
  fi
else
  if [ "$UNSIGNED" = true ]; then
    echo "error: --unsigned only goes with --release; a dev bundle is always ad-hoc signed" >&2
    exit 2
  fi
  BUNDLE_ID="$DEV_BUNDLE_ID"
  DISPLAY_NAME="$NAME dev"
  DEST="$APP"
fi

ICON="$ROOT/build/icons/rcgit.icns"
if [ ! -f "$ICON" ] || [ "$ROOT/scripts/make-icon.swift" -nt "$ICON" ]; then
  swift "$ROOT/scripts/make-icon.swift" --output "$ICON" >/dev/null
fi

# Read before the build, so a checkout, commit or stash made while it runs cannot land in the
# stamp. A tree git cannot read (an export, a dubious-ownership refusal) still builds, but says
# so: its stamp names no commit and cannot be matched by the update window.
git_err="$(mktemp)"
git_state() { git -C "$ROOT" "$@" 2>"$git_err"; }
dirty=false
if commit="$(git_state rev-parse HEAD)" &&
  count="$(git_state rev-list --count HEAD)" &&
  porcelain="$(git_state --no-optional-locks status --porcelain --untracked-files=no)"; then
  if [ -n "$porcelain" ]; then dirty=true; fi
else
  reason="$(head -n 1 "$git_err")"
  echo "warning: cannot read git state ($reason); stamping commit unknown, build 0" >&2
  commit=unknown
  count=0
fi
rm -f "$git_err"

# A release names the exact commit it was built from: no edit, staged or not, and no new file.
if [ "$CHANNEL" = release ]; then
  if [ "$commit" = unknown ]; then
    echo "error: --release needs a readable git checkout to name its commit" >&2
    exit 1
  fi
  if ! changes="$(git -C "$ROOT" --no-optional-locks status --porcelain --untracked-files=normal)"; then
    echo "error: --release could not read the checkout's status" >&2
    exit 1
  fi
  if [ -n "$changes" ]; then
    echo "error: --release refuses a checkout with changes; commit or remove them:" >&2
    printf '%s\n' "$changes" >&2
    exit 1
  fi
fi

# Title bar label (docs/development.md). The in-app rebuild runs through a login zsh, which
# never sees a variable set in .zshrc or a terminal; build/label keeps an override across it.
label_file="$ROOT/build/label"
label="${RCGIT_BUILD_LABEL:-}"
tint="${RCGIT_BUILD_TINT:-}"
if [ "$CHANNEL" = release ]; then
  label=""
  tint=""
elif [ -f "$label_file" ]; then
  [ -n "$label" ] || label="$(sed -n 1p "$label_file" | tr -d '\r')"
  [ -n "$tint" ] || tint="$(sed -n 2p "$label_file" | tr -d '\r')"
fi
if [ -z "$label" ] && [ "$CHANNEL" = dev ]; then
  branch="$(git -C "$ROOT" symbolic-ref --quiet --short HEAD 2>/dev/null)" || branch=""
  case "$branch" in
  master | main) ;;
  *) label="${branch##*/}" ;;
  esac
fi
if [ -n "$tint" ] && ! [[ $tint =~ ^#[0-9A-Fa-f]{6}$ ]]; then
  echo "warning: build tint '$tint' is not #rrggbb; using the label's own color" >&2
  tint=""
fi

# A release builds exactly the dependencies Cargo.lock pins.
locked=()
[ "$CHANNEL" = dev ] || locked=(--locked)
cargo build --manifest-path "$ROOT/Cargo.toml" -p rc-git-app --profile "$PROFILE" ${locked[@]+"${locked[@]}"}
# CARGO_TARGET_DIR: scripts/sign-release.sh keeps one target folder across releases.
BIN="${CARGO_TARGET_DIR:-$ROOT/target}/$PROFILE/RCGit"
[ -x "$BIN" ] || {
  echo "error: binary not found at $BIN" >&2
  exit 1
}

# Assemble under build/ and swap at the end. "Rebuild and Relaunch" runs this script from
# the bundle it is replacing, and a bundle deleted out from under a live process loses
# every resource it has not already loaded. Plain -r (not -rf) so a wrong path fails loudly.
STAGE="$ROOT/build/stage/$CHANNEL-$(basename "$APP")"
BACKUP="$ROOT/build/stage/previous-$CHANNEL-$(basename "$APP")"
[ ! -d "$STAGE" ] || rm -r "$STAGE"
[ ! -d "$BACKUP" ] || rm -r "$BACKUP"
mkdir -p "$STAGE/Contents/MacOS" "$STAGE/Contents/Resources"
cp "$BIN" "$STAGE/Contents/MacOS/RCGit"
cp "$ROOT/crates/rc-git-app/Info.plist" "$STAGE/Contents/Info.plist"
cp "$ICON" "$STAGE/Contents/Resources/AppIcon.icns"

plist="$STAGE/Contents/Info.plist"

# Sets a key whether or not the template already carries it. plutil takes the value as its
# own argv word, so quotes and backslashes in a path are stored byte for byte.
stamped_keys=()
stamped_values=()
stamp() {
  local key="$1" value="$2"
  plutil -replace "$key" -string "$value" "$plist"
  stamped_keys+=("$key")
  stamped_values+=("$value")
}

verify_stamps() {
  local i key actual
  for i in "${!stamped_keys[@]}"; do
    key="${stamped_keys[$i]}"
    actual="$(plutil -extract "$key" raw "$plist")" || actual=""
    if [ "$actual" != "${stamped_values[$i]}" ]; then
      echo "error: Info.plist key $key reads back as '$actual', expected '${stamped_values[$i]}'" >&2
      exit 1
    fi
  done
}

# The version's patch is the commit count, so a commit on master is the only thing that
# moves it and nothing has to be bumped by hand. crates/rc-git-app/Info.plist carries the major and minor;
# CFBundleVersion stays the bare count, which is the monotonic build number macOS wants.
series="$(plutil -extract CFBundleShortVersionString raw "$plist" 2>/dev/null || echo 0.1.0)"

# A release stamps an empty source root: AppBuild reads it as none, so the bundle never offers
# to rebuild from a checkout the user does not have.
source_root="$ROOT"
[ "$CHANNEL" = dev ] || source_root=""

stamp CFBundleIdentifier "$BUNDLE_ID"
stamp CFBundleName "$NAME"
stamp CFBundleDisplayName "$DISPLAY_NAME"
stamp CFBundleShortVersionString "${series%.*}.$count"
stamp CFBundleVersion "$count"
stamp RCGitChannel "$CHANNEL"
stamp RCGitSourceRoot "$source_root"
stamp RCGitSourceCommit "$commit"
stamp RCGitSourceDirty "$dirty"
stamp RCGitBuildDate "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
stamp RCGitBuildLabel "$label"
stamp RCGitBuildTint "$tint"
verify_stamps

# Dev: an ad-hoc signature, enough for local use with no developer account. Release: the
# Developer ID, with the hardened runtime and a secure timestamp that notarization requires,
# and no entitlements at all (scripts/check.sh refuses one).
if [ "$CHANNEL" = dev ]; then
  codesign --force --sign - "$STAGE" || {
    echo "error: ad-hoc codesign of $STAGE failed; kept the existing $DEST" >&2
    exit 1
  }
elif [ "$UNSIGNED" = false ]; then
  codesign --force --options runtime --timestamp --sign "$RCGIT_SIGN_IDENTITY" "$STAGE" || {
    echo "error: Developer ID codesign of $STAGE failed; kept the existing $DEST" >&2
    exit 1
  }
fi

# The swap: two renames on the same filesystem. The old bundle moves aside under build/, the
# new one takes its place, and only then is the old one deleted. If the second rename fails,
# the old bundle moves back.
mkdir -p "$(dirname "$DEST")"
[ ! -d "$DEST" ] || mv "$DEST" "$BACKUP"
if ! mv "$STAGE" "$DEST"; then
  echo "error: could not move $STAGE into place; restoring the previous $DEST" >&2
  [ ! -d "$BACKUP" ] || mv "$BACKUP" "$DEST"
  exit 1
fi
[ ! -d "$BACKUP" ] || rm -r "$BACKUP"

echo "built $DEST"
