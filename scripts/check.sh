#!/usr/bin/env bash
# The checks CI runs, minus assembling the app bundle, which only CI does.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

usage() { echo "usage: check.sh"; }
case "$#:${1:-}" in
0:) ;;
1:-h | 1:--help)
  usage
  exit 0
  ;;
*)
  usage >&2
  exit 2
  ;;
esac

step() { printf '\n==> %s\n' "$*"; }
require() {
  command -v "$1" >/dev/null || {
    echo "error: $1 not found; install with: $2" >&2
    exit 1
  }
}

require cargo "rustup (https://rustup.rs)"
require cargo-deny "brew install cargo-deny"
require shellcheck "brew install shellcheck"
require shfmt "brew install shfmt"
require actionlint "brew install actionlint"
require zizmor "brew install zizmor"

step "cargo fmt"
cargo fmt --all -- --check
step "lint tables"
# rc-git-mac and rc-git-testkit hand-copy the workspace lint tables; each
# Cargo.toml says why.
lint_table() {
  awk -v section="[$2]" '$0 == section { f = 1; next } /^\[/ { f = 0 } f && /^[a-z_]+ =/' "$1" |
    sort
}
lint_drift() {
  echo "error: $1 drifted from the workspace lint table in Cargo.toml (diff above)" >&2
  exit 1
}
mac=crates/rc-git-mac/Cargo.toml
testkit=crates/rc-git-testkit/Cargo.toml
panic_lints='^(unwrap_used|expect_used|panic|panic_in_result_fn|unimplemented) ='
diff <(lint_table Cargo.toml workspace.lints.clippy) \
  <(lint_table "$mac" lints.clippy | grep -v '^undocumented_unsafe_blocks =') ||
  lint_drift "$mac [lints.clippy]"
diff <(lint_table Cargo.toml workspace.lints.rust | grep -v '^unsafe_code =') \
  <(lint_table "$mac" lints.rust | grep -v '^unsafe_op_in_unsafe_fn =') ||
  lint_drift "$mac [lints.rust]"
diff <(lint_table Cargo.toml workspace.lints.clippy | grep -Ev "$panic_lints") \
  <(lint_table "$testkit" lints.clippy) ||
  lint_drift "$testkit [lints.clippy]"
diff <(lint_table Cargo.toml workspace.lints.rust) <(lint_table "$testkit" lints.rust) ||
  lint_drift "$testkit [lints.rust]"
step "shell scripts"
shellcheck scripts/*.sh scripts/tests/*.sh
shfmt -d scripts/*.sh scripts/tests/*.sh
step "bounded runner"
scripts/tests/bounded.test.sh
step "changelog check"
scripts/tests/changelog-check.test.sh
step "commit subject check"
scripts/tests/commit-subject-check.test.sh
step "CI rerun"
scripts/tests/rerun-unacquired.test.sh
step "dev loop"
scripts/tests/dev.test.sh
step "build script"
scripts/tests/build-app.test.sh
step "release scripts"
scripts/tests/release-notes.test.sh
scripts/tests/notary-audit.test.sh
scripts/tests/sign-release.test.sh
scripts/tests/release.test.sh
# A release is signed with no entitlements (docs/safety.md, "Release signing"): no signing
# command may pass one, and no entitlements file may exist to pass.
if grep -nE -- '--entitlements[ =]+[^- ]' scripts/*.sh .github/workflows/*.yml; then
  echo "error: a signing command passes entitlements; a release must carry none" >&2
  exit 1
fi
if [[ -n "$(git ls-files '*.entitlements' '*.entitlements.plist')" ]]; then
  echo "error: the repository holds an entitlements file; a release must carry none" >&2
  exit 1
fi
step "no secrets in workflows"
# Release signing keys never go to GitHub: an Actions secret is readable by any workflow a
# repo admin's token can push and approve (docs/solutions/architecture-patterns/
# ci-signing-secret-reachable-by-stolen-admin-token.md). The workflows use the run's own
# github.token and nothing else.
if grep -rnE 'secrets[.[]' .github/workflows; then
  echo 'error: a workflow reads an Actions secret; release keys stay off GitHub' \
    '(docs/safety.md, "Release signing")' >&2
  exit 1
fi
step "github actions"
actionlint
zizmor --offline .github
step "guard write funnel"
# Writes live on the guard's Writer (built only from a Confirmation); network I/O in remote/.
if grep -rln 'clippy::disallowed_methods' crates/rc-git-guard/src |
  grep -vE '^crates/rc-git-guard/src/actions/(write\.rs|remote\.rs|remote/)'; then
  echo 'error: a disallowed-methods opt-out sits outside actions/write.rs and actions/remote;' \
    'make the write a Writer method (see .claude/rules/guard.md)' >&2
  exit 1
fi
step "debug log write funnel"
# The app's one file write outside the guard is the debug log; process.rs holds the bounded
# runner's spawn. Test files may plant fixtures.
if grep -rln 'clippy::disallowed_methods' crates/rc-git-mac/src crates/rc-git-kit/src crates/rc-git-app/src |
  grep -vE '^crates/rc-git-mac/src/(debug_log\.rs|process\.rs)$|(^|/)tests(\.rs|/)'; then
  echo 'error: a disallowed-methods opt-out sits outside rc-git-mac/src/debug_log.rs;' \
    'route the write through DebugLog or the guard (see docs/safety.md)' >&2
  exit 1
fi
step "curl confined to the GitHub client"
# libcurl is called directly only by the GitHub API client, which fixes https-only, no
# redirects, the caps and the timeouts in one place (docs/safety.md, "GitHub API"). clippy.toml
# bans the constructors; this also catches a type or an opt-out naming curl anywhere else.
curl_users="$(git grep -lF 'curl::' -- 'crates/*.rs' |
  grep -v '^crates/rc-git-guard/src/actions/remote/github/' || true)"
if [[ -n $curl_users ]]; then
  printf '%s\n' "$curl_users"
  echo 'error: curl is used outside crates/rc-git-guard/src/actions/remote/github/;' \
    'route the request through the GitHub client' >&2
  exit 1
fi
# Read from the dependency graph, not the manifests' text, so a [dependencies.curl] table, a
# renamed `package = "curl"` or a direct curl-sys shows up whatever its spelling.
dependents() {
  cargo tree --locked --workspace --all-features --target all -e normal,build,dev \
    -i "$1" --depth 1 --prefix none --format '{p}' |
    sed '1d; s/ .*//' | LC_ALL=C sort -u | paste -sd ' ' -
}
curl_dependents="$(dependents curl)"
if [[ $curl_dependents != 'gix-transport rc-git-guard' ]]; then
  echo "error: curl is a dependency of '$curl_dependents'; only gix-transport and" \
    'rc-git-guard may depend on it' >&2
  exit 1
fi
curl_sys_dependents="$(dependents curl-sys)"
if [[ $curl_sys_dependents != 'curl' ]]; then
  echo "error: curl-sys is a dependency of '$curl_sys_dependents'; only curl may depend on it" >&2
  exit 1
fi
# The plain-http allowance for a loopback GitHub host is decided in one place.
loopback_users="$(git grep -l 'dev-loopback-http' -- 'crates/*.rs' || true)"
if [[ $loopback_users != 'crates/rc-git-guard/src/actions/remote/github/host.rs' ]]; then
  printf '%s\n' "$loopback_users"
  echo 'error: the dev-loopback-http feature may be read only by the GitHub client host.rs' >&2
  exit 1
fi
step "one token header writer, one redirect reader, two storage requests at most"
# The token reaches a request only through api_headers in github/http.rs. The job log's download
# and the updater's release asset download go to a host GitHub names, so their request types
# (DownloadRequest, FileDownload) have no token field and the job log's header builder reads none;
# the updater's release reads go to the API host as a PublicRequest, which has no token field
# either. A second Authorization writer, or a token in any of them, fails here.
http_rs=crates/rc-git-guard/src/actions/remote/github/http.rs
auth_writers="$(git grep -c 'Authorization: Bearer {' -- 'crates/*.rs' || true)"
if [[ $auth_writers != "$http_rs:1" ]]; then
  printf '%s\n' "$auth_writers"
  echo "error: the Authorization header must be written once, in $http_rs api_headers" >&2
  exit 1
fi
# A broader tripwire: the word itself, in any case, anywhere in the GitHub client's code outside
# its tests and comments, except the one writer above and the OAuth `authorization_pending` code,
# so a second writer spelled another way is noticed. A header name built from pieces still slips
# past every grep here; the tests are the real proof: no storage request carries Authorization
# and a 416 answered twice ends after exactly two requests (logs_tests.rs), and a redirect target
# receives no token (tests.rs).
github_dir=crates/rc-git-guard/src/actions/remote/github
auth_text="$(git grep -n -i 'authorization' -- "$github_dir/" "$github_dir.rs" |
  grep -v -E '^[^:]*(_tests|/tests)\.rs:' |
  grep -v -E '^[^:]+:[0-9]+:[[:space:]]*//' |
  grep -v -F 'authorization_pending' || true)"
if [[ $(wc -l <<<"$auth_text") -ne 1 || $auth_text != "$http_rs:"*'Authorization: Bearer {'* ]]; then
  printf '%s\n' "$auth_text"
  echo "error: Authorization appears in the GitHub client outside $http_rs api_headers" >&2
  exit 1
fi
download_request="$(awk '/^pub\(super\) struct DownloadRequest/,/^}/' "$http_rs")"
download_headers="$(awk '/^fn download_headers/,/^}/' "$http_rs")"
file_download="$(awk '/^pub\(super\) struct FileDownload \{/,/^}/' "$http_rs")"
public_request="$(awk '/^pub\(super\) struct PublicRequest/,/^}/' "$http_rs")"
if [[ -z $download_request || -z $download_headers || -z $file_download || -z $public_request ||
  $download_request$download_headers$file_download$public_request == *[Tt]oken* ||
  $download_headers == *Authorization* ]]; then
  echo "error: $http_rs DownloadRequest, download_headers, FileDownload and PublicRequest" \
    "must carry no token" >&2
  exit 1
fi
# The storage host gets at most two requests per log read: the ranged GET, and one GET without a
# range only after a 416 refusing it. http's download is called by logs.rs's download_log alone,
# from exactly those two lines; a third call, or one anywhere else, fails here.
logs_rs=crates/rc-git-guard/src/actions/remote/github/logs.rs
download_calls="$(git grep -c -E '(^|[^_[:alnum:]])download\(' -- 'crates/*.rs' |
  grep -v -F "$http_rs:" | paste -sd ' ' - || true)"
download_log="$(awk '/^fn download_log/,/^}/' "$logs_rs")"
log_calls="$(grep -c -E '(^|[^_[:alnum:]])download\(' <<<"$download_log" || true)"
if [[ $download_calls != "$logs_rs:2" || $log_calls != 2 ]]; then
  printf '%s\n' "$download_calls"
  echo "error: only $logs_rs download_log may call download, twice at most" >&2
  exit 1
fi
# The release asset's storage host gets exactly one request per download: http's
# download_to_file, called by release.rs's download_release_asset alone, from exactly one line.
release_rs=crates/rc-git-guard/src/actions/remote/github/release.rs
file_download_calls="$(git grep -c 'download_to_file(' -- 'crates/*.rs' | paste -sd ' ' - || true)"
download_release="$(awk '/^pub fn download_release_asset/,/^}/' "$release_rs")"
release_download_calls="$(grep -c 'download_to_file(' <<<"$download_release" || true)"
if [[ $file_download_calls != "$http_rs:1 $release_rs:1" || $release_download_calls != 1 ]]; then
  printf '%s\n' "$file_download_calls"
  echo "error: only $release_rs download_release_asset may call download_to_file, once" >&2
  exit 1
fi
# Two calls read a redirect's Location, each through its own entry point, each called from one
# place: the job log's (Session::job_log_location) and the release asset's, without a token
# (release.rs asset_location). read_redirect in http.rs is the one reader behind both; every
# other call refuses a 3xx.
redirect_callers="$(git grep -c 'send_reading_redirect(' -- 'crates/*.rs' | paste -sd ' ' - || true)"
public_redirect_callers="$(git grep -c 'send_public_reading_redirect(' -- 'crates/*.rs' |
  paste -sd ' ' - || true)"
asset_location="$(awk '/^fn asset_location/,/^}/' "$release_rs")"
asset_redirect_calls="$(grep -c 'send_public_reading_redirect(' <<<"$asset_location" || true)"
location_readers="$(git grep -c 'header("location")' -- 'crates/rc-git-guard/*.rs' || true)"
api_rs=crates/rc-git-guard/src/actions/remote/github/api.rs
if [[ $redirect_callers != "$api_rs:1 $http_rs:1" ||
  $public_redirect_callers != "$http_rs:1 $release_rs:1" || $asset_redirect_calls != 1 ||
  $location_readers != "$http_rs:1" ]]; then
  printf '%s\n%s\n%s\n' "$redirect_callers" "$public_redirect_callers" "$location_readers"
  echo "error: only Session::job_log_location may call send_reading_redirect, only release.rs" \
    "asset_location may call send_public_reading_redirect, and only http.rs read_redirect" \
    "may read a Location header" >&2
  exit 1
fi
step "rust doc comment width"
# rustfmt never wraps comments, so a doc line over max_width passes cargo fmt --check.
# perl -CSD counts characters; macOS awk counts bytes, so a line holding ⌘ read as too long.
# shellcheck disable=SC2016 # the single-quoted $ARGV and $_ are perl's, run through xargs
long_docs="$(git ls-files -z 'crates/*.rs' | xargs -0 perl -CSD -ne \
  'chomp; print "$ARGV:$.: $_\n" if length($_) > 100 && m{^\s*//[/!]}; close ARGV if eof')"
if [[ -n $long_docs ]]; then
  printf '%s\n' "$long_docs"
  echo 'error: Rust doc comment lines over 100 columns; rewrap them' >&2
  exit 1
fi
step "cargo clippy"
# clippy reports a clippy.toml path that resolves to nothing as a config warning -D misses.
clippy_out="$(cargo clippy --locked --workspace --all-targets --all-features \
  -- -D warnings 2>&1)" || {
  printf '%s\n' "$clippy_out"
  exit 1
}
printf '%s\n' "$clippy_out"
if grep -q 'does not refer to a reachable' <<<"$clippy_out"; then
  echo 'error: clippy.toml names a path that resolves to nothing;' \
    'fix it or mark it allow-invalid with a reason' >&2
  exit 1
fi
step "core standalone"
# Workspace builds unify the guard's transport features into gix; this builds core without them.
cargo check --locked -p rc-git-core --all-targets
step "cargo test"
cargo test --locked --workspace
step "cargo doc"
RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps --document-private-items --quiet
step "cargo deny"
cargo deny --locked check
step "dev-only features"
# Captured first: grep -q closing the pipe early would fail cargo tree under pipefail.
for pkg in rc-git-app rc-git-cli; do
  features="$(cargo tree --locked -e features,normal -i gix-transport -p "$pkg")"
  if [[ $features == *http-client-insecure-credentials* ]]; then
    echo "error: dev-only gix-transport/http-client-insecure-credentials reached the $pkg" \
      "build; keep it in [dev-dependencies]" >&2
    exit 1
  fi
  # Plain http to a loopback GitHub host: tests only. A shipped build speaks https everywhere.
  guard_features="$(cargo tree --locked -e features,normal -i rc-git-guard -p "$pkg")"
  if [[ $guard_features == *dev-loopback-http* ]]; then
    echo "error: dev-only rc-git-guard/dev-loopback-http reached the $pkg build;" \
      "keep it in [dev-dependencies]" >&2
    exit 1
  fi
  # The pull request reads' request bodies, for other crates' tests only.
  if [[ $guard_features == *'rc-git-guard feature "test-support"'* ]]; then
    echo "error: dev-only rc-git-guard/test-support reached the $pkg build;" \
      "keep it in [dev-dependencies]" >&2
    exit 1
  fi
done
step "bundle stamp"
# AppBuild relaunches BUNDLE_NAME after a rebuild and reads the keys build-app.sh stamps.
app_build=crates/rc-git-kit/src/app_build.rs
bundle_name="$(sed -n 's/.*const BUNDLE_NAME: &.static str = "\([^"]*\)".*/\1/p' "$app_build")"
# shellcheck disable=SC2016 # a literal $ROOT, matched in the script text
script_app="$(sed -n 's|^APP="\$ROOT/\([^"]*\)"$|\1|p' scripts/build-app.sh)"
if [[ -z $bundle_name || $bundle_name != "$script_app" ]]; then
  echo "error: $app_build BUNDLE_NAME '$bundle_name' differs from" \
    "scripts/build-app.sh APP '$script_app'; set them alike" >&2
  exit 1
fi
# The CLI shares the dev app's GitHub accounts through the defaults domain the dev bundle id
# names; the updater checks a download against the release bundle id.
for channel in DEV RELEASE; do
  kit_bundle_id="$(sed -n "s/^pub const ${channel}_BUNDLE_IDENTIFIER: &str = \"\([^\"]*\)\";\$/\1/p" "$app_build")"
  script_bundle_id="$(sed -n "s/^${channel}_BUNDLE_ID=\"\([^\"]*\)\"\$/\1/p" scripts/build-app.sh)"
  if [[ -z $kit_bundle_id || $kit_bundle_id != "$script_bundle_id" ]]; then
    echo "error: $app_build ${channel}_BUNDLE_IDENTIFIER '$kit_bundle_id' differs from" \
      "scripts/build-app.sh ${channel}_BUNDLE_ID '$script_bundle_id'; set them alike" >&2
    exit 1
  fi
done
plist_keys="$(sed -n 's/.*string("\(RCGit[A-Za-z]*\)").*/\1/p' "$app_build")"
[[ -n $plist_keys ]] || {
  echo "error: found no string(\"RCGit...\") Info.plist reads in $app_build" >&2
  exit 1
}
for key in $plist_keys; do
  grep "^stamp $key " scripts/build-app.sh >/dev/null || {
    echo "error: $app_build reads Info.plist key $key," \
      "but scripts/build-app.sh never stamps it" >&2
    exit 1
  }
done
step "macOS platform floor"
cargo_floor="$(sed -n 's/^MACOSX_DEPLOYMENT_TARGET = { value = "\([0-9.]*\)".*/\1/p' \
  .cargo/config.toml)"
plist_floor="$(plutil -extract LSMinimumSystemVersion raw crates/rc-git-app/Info.plist)"
if [[ -z $cargo_floor || $cargo_floor != "$plist_floor" ]]; then
  echo "error: macOS floor differs: .cargo/config.toml '$cargo_floor'," \
    "crates/rc-git-app/Info.plist '$plist_floor'; set both alike" >&2
  exit 1
fi

printf '\nall checks passed\n'
