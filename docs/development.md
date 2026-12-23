# Development

## Setup

```sh
rustup toolchain install   # the version pinned in rust-toolchain.toml
brew install cargo-deny prek shellcheck shfmt actionlint zizmor
xcode-select --install     # or Xcode 27+ (what CI uses); make-icon.swift needs swift
scripts/build-app.sh       # builds RCGit.app in the checkout
```

Git hooks run through the global `core.hooksPath` dispatcher, which invokes `prek` whenever a
repository has `.pre-commit-config.yaml`; with it there is no per-repository install step.
Without a global dispatcher, run `prek install` once per clone; never run it where a global
`core.hooksPath` already owns the hook slot (prek refuses there anyway).

## Daily loop

```sh
cargo test --workspace                      # after any change
scripts/check.sh                            # CI's checks; CI also runs build-app.sh
```

`rust-toolchain.toml` pins Rust (with clippy and rustfmt), so a new release cannot change the
gate's verdict on its own. Bump it on purpose, in its own commit, and fix what the new lints
report in the same change.

## Running the app

There is one bundle, `RCGit.app`, built into the checkout.

```sh
scripts/dev.sh                             # build-app.sh, then start the app unless it runs
scripts/build-app.sh                       # app-dev profile: release minus fat LTO
scripts/build-app.sh --profile release     # fat LTO
ln -s "$PWD/RCGit.app" /Applications/RCGit.app   # once, so Spotlight and open -a find it
open -a RCGit ~/code/repo
cargo run -p rc-git-app -- ~/code/repo     # without a bundle; no self-update
```

`scripts/dev.sh` is the one command for the edit-run loop from a terminal: it runs
`scripts/build-app.sh` (arguments pass through), then starts the bundle when no process runs it,
or prints "already running" and exits 0, since a running app relaunches into the new build by
itself (Auto reload, below). It hands `RCGIT_DEBUG_LOG` to the app with `open --env`.

| | dev (`scripts/build-app.sh`) | release (`scripts/build-app.sh --release`) |
|---|---|---|
| Bundle | `<checkout>/RCGit.app`, symlinked from `/Applications/RCGit.app` | `build/release/RCGit.app`, shipped as a GitHub release |
| Identifier | `com.timeturnback.rcgit.dev` | `com.timeturnback.rcgit` |
| Name | rc-git dev | rc-git |
| `RCGitChannel` | `dev` | `release` |
| Profile | app-dev | release |
| Signature | ad-hoc | Developer ID, hardened runtime, no entitlements |
| Updates from | this checkout (below) | GitHub releases |
| Icon | blue commit graph | blue commit graph |

Tabs, recents, window frames, and trusted ssh host key fingerprints live in the preferences
domain of the identifier, so a dev bundle and an installed release keep separate state. The
CLI is built from the checkout and keeps its GitHub accounts in the dev domain, shared with the
dev app.

`--release` refuses a checkout with any change, untracked files included, and stamps no
checkout, so a released bundle never offers Rebuild and Relaunch. It signs with the identity
`RCGIT_SIGN_IDENTITY` names and refuses to start without one, unless `--unsigned` leaves the
bundle for a later signing step: `scripts/sign-release.sh` builds unsigned in a worktree of
the tag, then signs. `CARGO_TARGET_DIR`, when set, is where it looks for the binary.
`scripts/tests/build-app.test.sh` checks both channels with a fake `cargo` and `codesign`. Keychain items are per host, not per app, so a new code identity
asks for a remote's secret the first time it uses it.

### Separate settings: `--config-path`

```sh
mkdir -m 700 /tmp/rc-a /tmp/rc-b
open -n RCGit.app --args --config-path /tmp/rc-a ~/code/repo
open -n RCGit.app --args --config-path /tmp/rc-b ~/code/repo
rc-git --config-path /tmp/rc-a auth status
```

With `--config-path <dir>` the app and the CLI keep their settings in `<dir>/settings.plist`
instead of the identifier's domain: tabs, recents, window frames, host key approvals, GitHub
accounts. GitHub API tokens go under the keychain service `rc-git-cfg-<hash>`, named after the
folder's canonical path, so signing out in one folder never touches another's tokens. Git
passwords stay in the shared keychain store. Two instances with different folders run side by
side and share no files; **Rebuild and Relaunch…** starts the new build with the same folder.

The folder must exist, belong to you, and be writable by nobody else, and so must a
`settings.plist` already in it, and no other user may be able to rename it away through a
parent folder (`docs/safety.md`, "Config path"). A bad folder stops the app before any window
opens, with the reason on stderr: `open` drops that unless given `--stderr /dev/tty`, so run
the bundle's binary directly when it quits at once. The CLI exits 2 with the reason. The
token service follows the folder's path, so a moved or renamed folder keeps its accounts but
not their tokens: sign in again.

What the folder does not cover: state AppKit writes on its own (such as the open panel's last
folder) still goes to the identifier's domain, and the instances share one bundle identifier,
so a Finder drop or a login-time relaunch reaches any one of them, the relaunch without the
flag.

The icon comes from `scripts/make-icon.swift` — a commit-graph mark drawn with Core Graphics —
cached in `build/icons/` and regenerated whenever that script is newer.

Agents do not launch the app; see the working agreement in `AGENTS.md`. Reproduce with the
CLI: `cargo run -p rc-git-cli -- --time ls <repo>`. To see what a tab shows without the window,
`cargo run -p rc-git-cli -- dump <repo> [--view history] [--json]` prints it from the app's own
model; pass `--config-path <dir>` so your own settings do not change the output.
`cargo run -p rc-git-cli -- render <repo> --out shot.png` saves the window itself as a
PNG, drawn off screen. Add `--view history`, `--view changes` or `--commit <rev>` to see another
view, and `--dark` for the dark theme.

## Debug log

Set `RCGIT_DEBUG_LOG` to make the app write every line it logs (error, info, notice, and the
debug lines only the file gets) to a file, each with an RFC 3339 UTC timestamp and its level.

| Value | Result |
|---|---|
| unset, empty, `0` | off |
| `1` | `~/Library/Logs/rc-git/debug.log`, or `<dir>/debug.log` when the app runs with `--config-path <dir>` |
| an absolute folder | `<folder>/debug.log` |
| anything else | one error on stderr, log stays off |

The folder is created when missing. Before a write would push `debug.log` past 5 MiB it is
renamed to `debug.log.1`, replacing an older one, and a fresh file starts, so the logs take at
most about 10 MiB. A write failure prints one error naming the path and turns the file log off
for that run; the app keeps going. Rebuild and Relaunch passes the value on to the new
instance.

```sh
open --env RCGIT_DEBUG_LOG=1 RCGit.app
tail -f ~/Library/Logs/rc-git/debug.log
```

## Rebuilding from inside the app

The bundle is stamped with the checkout and commit it was built from, and the app menu's
**Rebuild and Relaunch…** rebuilds it from there (it opens the window first; ⌥⌘R, "Rebuild and
Relaunch Now", starts it without the button):

1. **Preflight.** The login shell must find `cargo`, and the checkout must be readable. The
   log names each half before it runs, and the toolchain probe is killed after 20 seconds: a
   login shell that hangs fails the rebuild with what to run in a terminal instead of spinning
   forever.
2. **Build** by running `scripts/build-app.sh` with no arguments, its output streaming into the
   window. It builds the working tree exactly as it stands — no fetch, no network, no
   credentials, no dirty check — because putting work in progress into the running app is the
   point. The log names the branch and the tracked files with uncommitted changes; new
   untracked files are built too but not listed. Pull the checkout yourself to update.
3. **Relaunch.** Tabs are saved, the new bundle is launched, and this one quits. The bundle
   identifier does not change, so the new instance reopens the same tabs — though only the
   open repositories and the selected tab are restored, not what each tab was showing.

That is the edit-run loop: edit, ⌥⌘R, look.

`scripts/build-app.sh` assembles into `build/stage/` and swaps at the end. The running app
runs that script to replace itself, and a bundle deleted out from under a live process loses
every resource it has not already loaded.

The app is ad-hoc signed, so every rebuild is a new code identity and the login keychain
re-prompts for each remote host's stored token ("Always Allow" makes it once per rebuild).
A stable signing identity in `scripts/build-app.sh` is the real fix; until then the prompt
churn is expected during development.

### Auto reload

A stamped bundle also watches its checkout (`FSEvents` on the checkout, `target/`, `build/` and
`.git/` excluded). When `scripts/build-app.sh` run from a terminal replaces `RCGit.app` there,
the app reads the new bundle's `Info.plist` from disk and compares its stamp with its own. A
different, complete stamp is a new build; a bundle caught between the script's two renames reads
unstamped and is ignored.

Settings ▸ New Builds picks what happens next. Checked (the default), the app relaunches into the
new build as soon as nothing is in progress, with the same tab hand-off as Rebuild and Relaunch.
Unchecked, every repository window shows a banner with an Update button instead. A relaunch
waits, banner shown, while any window has a sync, a guarded write (checkout, commit, stash) or a
pull request action (merge, auto-merge, re-run, branch delete) running, a sheet open or a commit
message typed, or while the Settings window shows the GitHub sign-in; it looks again every 2
seconds and relaunches
once all are clear, unless Settings switched to the banner meanwhile. A relaunch that fails
leaves the banner and does not retry by itself. Bundle changes during the app's own Rebuild and
Relaunch are ignored, since that relaunches by itself.

Relaunch soon: once its bundle is replaced, the old process is half-broken. The system's open
and save panels check the caller's code identity against its bundle on disk and refuse
("Unable to display open panel ... Connection interrupted"), so ⌘O does nothing until Update.

## Changelog

`CHANGELOG.md` at the root lists user-visible changes, newest first: one `## YYYY-MM-DD`
heading per day with `### Added`, `### Changed` and `### Fixed` under it. Help ▸ Changelog shows
it in a read-only window that draws it with the file pane's markdown preview.

`rc_git_kit::changelog` embeds the file with `include_str!`, so the app shows the changelog of
the build it is, `cargo run` included, and `scripts/build-app.sh` copies nothing. Cargo
rebuilds when the file changes. An uncommitted edit to it makes the checkout dirty like any
other tracked file, so the build is stamped with a `+` and never passes for the commit it
names. The same module's `problems` checks the file's shape, and a kit test runs it on the
shipped file.

`scripts/changelog-check.sh` refuses a `feat` or `fix` commit that leaves `CHANGELOG.md`
alone; commits from before the file existed are skipped. With no argument it checks the commits
no remote-tracking ref has, which is what the pre-push hook runs. CI runs it on the pushed or
pull-request range, and `scripts/tests/changelog-check.test.sh` (run by `scripts/check.sh`)
tests it against scratch repositories. Amend the entry into the offending commit, or add it in
a fixup and rebase.

## Commit subjects

`scripts/commit-subject-check.sh` refuses a commit whose subject is not a conventional commit,
`type(scope): what changed` (`CONTRIBUTING.md`, "Commits"). Merge commits and the subjects
`git revert` writes pass. It takes the same arguments as `changelog-check.sh`, runs at the same
points (the pre-push hook with no argument, CI on the pushed or pull-request range), and
`scripts/tests/commit-subject-check.test.sh` (run by `scripts/check.sh`) tests it. Reword the
offending commit with an interactive rebase, then push again.

## Lint configuration

| File | Governs |
|---|---|
| `Cargo.toml` `[workspace.lints]` | rustc and clippy levels for all crates but rc-git-mac and rc-git-testkit, whose hand copies `scripts/check.sh` diffs against it |
| `clippy.toml` | banned write APIs, test allowances |
| `rustfmt.toml` | 100 columns, 2024 edition style |
| `deny.toml` | advisories, license allowlist, sources |
| `.editorconfig` | 2-space shell and YAML, so `shfmt` agrees with the editor |
| `.pre-commit-config.yaml` | what runs before each commit, and the changelog check before each push |

## Continuous integration

`.github/workflows/ci.yml` runs a tree check and four jobs: Rust on Linux (fmt, clippy, core standalone, test,
doc, all but the GPUI crates), cargo deny, macOS (`cargo test --workspace`, clippy and doc for
rc-git-kit, rc-git-app and rc-git-mac, then `scripts/build-app.sh` on master pushes only), and
scripts (shellcheck, shfmt, actionlint, zizmor, the changelog check). Pull requests restore the
Rust cache from master and never save one. A pull request that touches only `docs/`,
`scripts/`, `.claude/`, other workflows or top-level Markdown (not `CHANGELOG.md`, which tests
read) skips the macOS build, and the required check still passes. A master push whose tree
already passed CI on a pull request head (a rebase merge of a branch that was on top of master)
skips the checks: a first `Tree check` job asks the Actions API for a successful pull request
run with the same tree id whose macOS build ran (not skipped as above), and on a match only
`scripts/build-app.sh` runs, which pull requests never run; that run saves no Rust cache. If
the tree check itself fails, or the push changes `Cargo.lock`, a `Cargo.toml` or
`rust-toolchain.toml`, every check runs, so master still saves a fresh Rust cache for pull
requests. A new push cancels the older run of the same pull
request or of master: only the latest master commit gets a verdict, and it includes the
older commits. When a run is red only because GitHub had no machine for a job,
`.github/workflows/rerun-unacquired.yml` waits five minutes and reruns that job, at most five
times.
Actions are pinned to commit hashes; Dependabot bumps them and Cargo dependencies weekly.

## Versions

Rust crates share `workspace.package.version`.

The app's version needs no bump. `crates/rc-git-app/Info.plist` carries the major and minor of
`CFBundleShortVersionString`; `scripts/build-app.sh` replaces the patch with the commit
count, so `0.1.0` in the template ships as `0.1.42` and every commit on master moves it.
Edit the template only to start a new series. The window titlebar shows that version beside
its title, with a `+` when the checkout was dirty at build time.

`scripts/build-app.sh` stamps the rest into the bundle's `Info.plist`: `CFBundleVersion`
(the same commit count, as the monotonic build number), `RCGitChannel` (`dev` or `release`),
`RCGitSourceRoot` (empty in a release),
`RCGitSourceCommit`, `RCGitSourceDirty`, `RCGitBuildDate`, `RCGitBuildLabel`, and
`RCGitBuildTint`. `AppBuild` (rc-git-kit) reads
them; a bundle with no stamp has no checkout to rebuild from, so its rebuild items are
disabled. `scripts/check.sh` fails when the keys it stamps and the ones `AppBuild` reads drift,
and when the macOS floor in `.cargo/config.toml` and `Info.plist` disagree.

### Build label

A bundle built from a branch other than `master` or `main` shows a label beside the version in
the titlebar, in its own color, so bundles built from different worktrees are easy to tell
apart. A master build, or one from a detached HEAD, shows none.

The first match wins:

1. `RCGIT_BUILD_LABEL` in the environment of `scripts/build-app.sh`.
2. Line 1 of `build/label` in the checkout (`build/` is gitignored).
3. The branch name after its last `/`: `feature/blame-cache` shows `blame-cache`.

The color is `RCGIT_BUILD_TINT`, else line 2 of `build/label`, as `#rrggbb`; without one the
app picks one of eight colors from the label, the same color every build. "Rebuild and
Relaunch" runs the script through a login `zsh`, which reads `.zshenv` and `.zprofile` but
never `.zshrc` or a variable set in a terminal, so put a lasting override in `build/label`:

```sh
printf 'review\n#2f6fcb\n' > build/label
RCGIT_BUILD_LABEL=try-1 scripts/build-app.sh     # this build only
```

## Releases

A release is the tagged commit, built, signed, notarized and published from the maintainer's
Mac by `scripts/sign-release.sh`. No Apple key is ever on GitHub, and nothing there builds a
release. A release carries `RCGit-<version>.dmg`, which people install
from, and `RCGit-<version>.zip`, which the updater downloads. Released copies update themselves
from GitHub releases (app menu ▸ Check for Updates…); a dev bundle never does: it rebuilds from
its checkout with Rebuild and Relaunch (⌥⌘R). `docs/safety.md`, "Release signing", has the
threat model and the incident runbook.

### One-time setup

In your own macOS account, in this order:

1. Turn on two-factor authentication for the Apple Account of the developer team, ideally with
   hardware security keys.
2. Create a Developer ID Application certificate: in Keychain Access, Certificate Assistant ▸
   Request a Certificate From a Certificate Authority, saved to disk; on developer.apple.com,
   Certificates ▸ +, Developer ID Application (G2 Sub-CA), upload the request, then download the
   certificate and double-click it into your login keychain. When codesign first asks for the
   key, choose Allow, not Always Allow, so nothing else uses it without asking you. Export a
   backup `.p12` with a long random password into your password manager, then delete the file.
3. In App Store Connect, Users and Access ▸ Integrations, create a Team API key with the
   Developer role, keep the `.p8` in your password manager, store it as a notarytool profile,
   and delete the download:

   ```sh
   xcrun notarytool store-credentials rc-git-notary \
     --key AuthKey_XXXXXXXXXX.p8 --key-id XXXXXXXXXX --issuer <issuer-uuid>
   ```

4. `RELEASE_TEAM_ID` in `crates/rc-git-kit/src/app_build.rs` names the team (`KB95BF227R`).
   Change it only through a pull request, and only if the team itself changes: every copy
   already installed checks updates against the team it shipped with.
5. Run `scripts/secure-repo.sh --apply` as a repository admin, then `--check`: tag rulesets,
   immutable releases, secret scanning and push protection, private vulnerability reporting, a
   read-only workflow token, and no Apple key among the Actions secrets.

### Cutting a release

```sh
scripts/release.sh
```

It asks you twice. First it lists the commits on `origin/master` since the previous release
and waits for you to type the tag, `v<version>` (`scripts/release-version.sh`). Read the list:
a pushed release tag cannot be moved or deleted. Then it tags `origin/master`, pushes the tag
and runs `scripts/sign-release.sh`, which checks every commit since the previous release came
through a merged pull request, builds the tag in a fresh worktree (`docs/safety.md`, "Release
signing"), signs and notarizes the app,
builds, signs and notarizes the disk image, and leaves a draft release with notes from
`CHANGELOG.md` (`scripts/release-notes.sh`). Last it asks whether to publish the draft; answer
`y`, or review it on GitHub and publish it with the command it prints. A run that stopped after
pushing the tag picks up that tag when run again, after you confirm it. Run
`scripts/notary-audit.sh` after each release: it fails on a notarization your ledger does not
list.
