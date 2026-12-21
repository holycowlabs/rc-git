#!/usr/bin/env bash
# Signs, notarizes and packs a release bundle that `scripts/build-app.sh --release --unsigned`
# built. The release workflow runs it in a job that builds nothing: no cargo, no build script of
# any crate, runs where the signing key is (docs/safety.md, "Release signing").
#
#   scripts/sign-release.sh <RCGit.app> <version> <out-dir>
#
# Needs, from the environment:
#   RCGIT_SIGN_IDENTITY  the Developer ID Application identity (name or SHA-1) in the keychain
#   APPLE_TEAM_ID        the team that identity belongs to; the signature must name it
#   NOTARY_KEY_PATH      the App Store Connect API key (.p8) notarytool authenticates with
#   NOTARY_KEY_ID        its key id
#   NOTARY_ISSUER_ID     its issuer id
#
# Writes <out-dir>/RCGit-<version>.zip (the stapled bundle) and its .sha256. Every check that
# fails stops the script before anything is written to <out-dir>.
set -euo pipefail

RELEASE_BUNDLE_ID="com.timeturnback.rcgit"

if [ $# -ne 3 ]; then
  echo "usage: sign-release.sh <RCGit.app> <version> <out-dir>" >&2
  exit 2
fi
app="$1"
version="$2"
out="$3"
for name in RCGIT_SIGN_IDENTITY APPLE_TEAM_ID NOTARY_KEY_PATH NOTARY_KEY_ID NOTARY_ISSUER_ID; do
  if [ -z "${!name:-}" ]; then
    echo "error: $name is unset" >&2
    exit 2
  fi
done
if ! [[ $APPLE_TEAM_ID =~ ^[A-Z0-9]{10}$ ]]; then
  echo "error: APPLE_TEAM_ID '$APPLE_TEAM_ID' is not a 10-character team id" >&2
  exit 2
fi
if ! [[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "error: version '$version' is not major.minor.patch" >&2
  exit 2
fi
[ -d "$app" ] || {
  echo "error: no bundle at $app" >&2
  exit 1
}

key() { plutil -extract "$1" raw "$app/Contents/Info.plist"; }
expect() {
  local name="$1" actual="$2" wanted="$3"
  if [ "$actual" != "$wanted" ]; then
    echo "error: $app $name is '$actual', expected '$wanted'" >&2
    exit 1
  fi
}
expect CFBundleIdentifier "$(key CFBundleIdentifier)" "$RELEASE_BUNDLE_ID"
expect RCGitChannel "$(key RCGitChannel)" release
expect CFBundleShortVersionString "$(key CFBundleShortVersionString)" "$version"
expect RCGitSourceRoot "$(key RCGitSourceRoot)" ""

echo "signing $app as $RELEASE_BUNDLE_ID $version"
codesign --force --options runtime --timestamp --sign "$RCGIT_SIGN_IDENTITY" "$app"
codesign --verify --strict --deep --verbose=2 "$app"

details="$(codesign --display --verbose=2 "$app" 2>&1)"
team="$(sed -n 's/^TeamIdentifier=//p' <<<"$details")"
expect "signature's TeamIdentifier" "$team" "$APPLE_TEAM_ID"
grep '^CodeDirectory .*flags=.*(runtime)' <<<"$details" >/dev/null || {
  echo "error: $app is not signed with the hardened runtime" >&2
  exit 1
}
# A release carries no entitlements at all: each one widens what injected code could do.
entitlements="$(codesign --display --entitlements - --xml "$app" 2>/dev/null)" || entitlements=""
if [ -n "$entitlements" ]; then
  echo "error: $app is signed with entitlements; a release must carry none:" >&2
  echo "$entitlements" >&2
  exit 1
fi

work="$(mktemp -d)"
trap 'rm -r "$work"' EXIT
# The submission keeps the file name, which scripts/notary-audit.sh matches to a release tag.
submit="$work/RCGit-$version.zip"
ditto -c -k --sequesterRsrc --keepParent "$app" "$submit"

echo "notarizing (this waits for Apple)"
notary=(--key "$NOTARY_KEY_PATH" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER_ID")
xcrun notarytool submit "$submit" "${notary[@]}" --wait --timeout 1h \
  --output-format json >"$work/notary.json" || true
status="$(plutil -extract status raw "$work/notary.json" 2>/dev/null)" || status=""
submission="$(plutil -extract id raw "$work/notary.json" 2>/dev/null)" || submission=""
if [ "$status" != Accepted ]; then
  echo "error: notarization ended '${status:-without a status}' (submission ${submission:-none})" >&2
  cat "$work/notary.json" >&2
  if [ -n "$submission" ]; then
    xcrun notarytool log "$submission" "${notary[@]}" >&2 || true
  fi
  exit 1
fi
echo "notarized: submission $submission"

xcrun stapler staple "$app"
xcrun stapler validate "$app"
assessment="$(spctl --assess --type execute --verbose=2 "$app" 2>&1)" || {
  echo "error: Gatekeeper rejects the stapled bundle: $assessment" >&2
  exit 1
}
grep '^source=Notarized Developer ID$' <<<"$assessment" >/dev/null || {
  echo "error: Gatekeeper accepts the bundle but not as notarized: $assessment" >&2
  exit 1
}

mkdir -p "$out"
zip="$out/RCGit-$version.zip"
ditto -c -k --sequesterRsrc --keepParent "$app" "$zip"
(cd "$out" && shasum -a 256 "$(basename "$zip")" >"$(basename "$zip").sha256")
echo "wrote $zip"
