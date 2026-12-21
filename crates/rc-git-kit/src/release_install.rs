//! Installing a downloaded release over the running one: unpack the zip, check the bundle is
//! rc-git's own signed and notarized release and newer than the running build, then swap it in
//! with two renames and the old bundle restored if the second fails.
//!
//! Nothing here writes. Unpacking, moving and removing are commands the bounded
//! [`ProcessRunner`] runs (`/usr/bin/ditto`, `/bin/mv`, `/bin/rm`), as the dev updater runs
//! `scripts/build-app.sh`; the signature check is a [`BundleVerifier`], which `rc-git-mac`
//! implements with the Security framework. Every path a command removes is one this module
//! named itself, never one read from the archive.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::app_build::RELEASE_BUNDLE_IDENTIFIER;
use crate::guard_bridge::CancelToken;
use crate::platform::process::{CommandSpec, Outcome, ProcessRunner};

/// The one bundle a release zip holds, as `scripts/sign-release.sh` packs it.
pub const ARCHIVE_BUNDLE: &str = "RCGit.app";

const DITTO: &str = "/usr/bin/ditto";
const MV: &str = "/bin/mv";
const RM: &str = "/bin/rm";

/// How long unpacking may take: a zip of a few tens of megabytes unpacks in seconds.
const UNPACK_LIMIT: Duration = Duration::from_mins(2);
/// How long a move or a removal may take. Both stay on one volume unless the user put the app
/// on another, where `mv` copies.
const MOVE_LIMIT: Duration = Duration::from_mins(2);

/// Checks that a bundle on disk is a release of rc-git: signed by the release team, with the
/// release bundle identifier, and notarized.
pub trait BundleVerifier: Send + Sync {
    /// Checks the bundle at `bundle`.
    ///
    /// # Errors
    /// A message naming the requirement or check the bundle failed.
    fn verify(&self, bundle: &Path) -> Result<(), String>;
}

/// The code requirement a release must satisfy, in Apple's requirement language: a Developer
/// ID Application certificate (the two Apple OIDs that mark one) issued to `team`, the release
/// bundle identifier, and a notarization ticket. `None` for a team that is not ten uppercase
/// letters and digits, such as the empty [`crate::app_build::RELEASE_TEAM_ID`] before a team
/// exists, so nothing can be built to match it.
#[must_use]
pub fn release_requirement(team: &str) -> Option<String> {
    let valid = team.len() == 10
        && team
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit());
    valid.then(|| {
        format!(
            "anchor apple generic \
             and certificate 1[field.1.2.840.113635.100.6.2.6] exists \
             and certificate leaf[field.1.2.840.113635.100.6.1.13] exists \
             and certificate leaf[subject.OU] = \"{team}\" \
             and identifier \"{RELEASE_BUNDLE_IDENTIFIER}\" \
             and notarized"
        )
    })
}

/// Reads the `Info.plist` string keys of the bundle at the path given; an unreadable plist reads
/// as empty.
pub type InfoReader<'a> = &'a (dyn Fn(&Path) -> HashMap<String, String> + Sync);

/// What an install runs its steps through.
#[derive(Clone, Copy)]
pub struct Installer<'a> {
    /// Runs `ditto`, `mv` and `rm`.
    pub runner: &'a dyn ProcessRunner,
    /// Checks the unpacked bundle's signature.
    pub verifier: &'a dyn BundleVerifier,
    /// Reads the unpacked bundle's `Info.plist`.
    pub read_info: InfoReader<'a>,
}

/// One install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallPlan {
    /// The downloaded release zip.
    pub archive: PathBuf,
    /// Where to unpack it: a path that does not exist yet, in a folder only this user can
    /// write. `ditto` creates it.
    pub unpack_dir: PathBuf,
    /// The running bundle, which the new one replaces.
    pub target: PathBuf,
    /// The running bundle's `CFBundleVersion`; the new one must be higher.
    pub running_build: u64,
}

/// A finished install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// The installed bundle's `CFBundleShortVersionString`.
    pub version: String,
    /// Its `CFBundleVersion`.
    pub build: u64,
    /// What could not be cleaned up afterwards (the old bundle, the unpacked folder): one
    /// line each, for the log. The install itself succeeded.
    pub leftovers: Vec<String>,
}

/// Why an install did not happen. Every variant but [`InstallError::NotRestored`] leaves the
/// running bundle where and as it was.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InstallError {
    /// The app runs from a randomized read-only copy macOS made of a quarantined download.
    #[error(
        "rc-git is running from a temporary copy macOS made ({0}); move RCGit.app into \
         Applications and open it from there to update"
    )]
    Translocated(String),
    /// The running bundle is not a folder ending in `.app`.
    #[error("cannot update {0}: it is not an app bundle")]
    NotABundle(String),
    /// The install was cancelled before the swap began.
    #[error("the update was cancelled")]
    Cancelled,
    /// `ditto` could not unpack the zip.
    #[error("could not unpack {archive}: ditto {failure}{detail}")]
    Unpack {
        /// The zip.
        archive: String,
        /// How ditto ended.
        failure: String,
        /// Its last line of output, after `": "`, when it printed one.
        detail: String,
    },
    /// The zip holds something other than exactly one `RCGit.app` folder.
    #[error("{archive} holds {found} instead of exactly one {ARCHIVE_BUNDLE}")]
    UnexpectedContents {
        /// The zip.
        archive: String,
        /// What was found, comma-separated.
        found: String,
    },
    /// The unpacked bundle is not rc-git's signed, notarized release.
    #[error("refused the downloaded bundle: {0}")]
    Signature(String),
    /// The unpacked bundle's `Info.plist` is not a release's.
    #[error("refused the downloaded bundle: its {key} is '{found}', expected {expected}")]
    Stamp {
        /// The key.
        key: &'static str,
        /// What it holds.
        found: String,
        /// What a release holds.
        expected: String,
    },
    /// The unpacked bundle is not newer than the running one.
    #[error("refused the downloaded bundle: build {found} is not newer than the running {running}")]
    NotNewer {
        /// Its build.
        found: u64,
        /// The running build.
        running: u64,
    },
    /// Moving the running bundle aside failed; nothing changed.
    #[error(
        "could not move {target} aside ({reason}); move RCGit.app to a folder you can write \
         to, such as Applications, or replace it by hand from the release page"
    )]
    MoveAside {
        /// The running bundle.
        target: String,
        /// Why.
        reason: String,
    },
    /// Moving the new bundle in failed, and the old one was put back.
    #[error(
        "could not move the new bundle to {target} ({reason}); the running version is back in place"
    )]
    MoveIn {
        /// The running bundle's path.
        target: String,
        /// Why.
        reason: String,
    },
    /// Moving the new bundle in failed, and so did putting the old one back.
    #[error(
        "could not move the new bundle to {target} ({reason}), nor the old one back from \
         {backup} ({restore}); move {backup} to {target} by hand"
    )]
    NotRestored {
        /// The running bundle's path, now empty.
        target: String,
        /// Where the old bundle is.
        backup: String,
        /// Why the new one did not move in.
        reason: String,
        /// Why the old one did not move back.
        restore: String,
    },
}

/// Checks before any download that `target` is a bundle an install could replace: a `.app`
/// folder that macOS is not running from a translocated copy of.
///
/// # Errors
/// [`InstallError::Translocated`] or [`InstallError::NotABundle`].
pub fn check_target(target: &Path) -> Result<(), InstallError> {
    let shown = target.display().to_string();
    if shown.contains("/AppTranslocation/") {
        return Err(InstallError::Translocated(shown));
    }
    let is_folder = std::fs::symlink_metadata(target).is_ok_and(|meta| meta.is_dir());
    let is_app = target
        .extension()
        .is_some_and(|extension| extension == "app");
    if !is_folder || !is_app {
        return Err(InstallError::NotABundle(shown));
    }
    Ok(())
}

/// Unpacks, checks and swaps in the release in `plan`. Cancellable until the swap begins;
/// the two renames always run to the end.
///
/// # Errors
/// An [`InstallError`] naming the step and path that failed.
pub fn install(
    plan: &InstallPlan,
    installer: Installer<'_>,
    cancel: &CancelToken,
) -> Result<Installed, InstallError> {
    check_target(&plan.target)?;
    let mut leftovers = Vec::new();
    let installed = unpack_check_swap(plan, installer, cancel, &mut leftovers);
    // Whatever happened, the unpacked copy is no longer needed: a full disk from a large
    // archive must not outlive the attempt. The old bundle never lives here.
    if exists(&plan.unpack_dir) {
        remove(installer.runner, &plan.unpack_dir, &mut leftovers);
    }
    let (version, build) = installed?;
    Ok(Installed {
        version,
        build,
        leftovers,
    })
}

fn unpack_check_swap(
    plan: &InstallPlan,
    installer: Installer<'_>,
    cancel: &CancelToken,
    leftovers: &mut Vec<String>,
) -> Result<(String, u64), InstallError> {
    let staged = unpack(plan, installer, cancel)?;
    if cancel.is_signalled() {
        return Err(InstallError::Cancelled);
    }
    installer
        .verifier
        .verify(&staged)
        .map_err(InstallError::Signature)?;
    let stamp = read_stamp(&staged, installer, plan.running_build)?;
    if cancel.is_signalled() {
        return Err(InstallError::Cancelled);
    }
    swap(plan, &staged, installer, leftovers)?;
    Ok(stamp)
}

/// Unpacks the zip and returns the one bundle in it.
fn unpack(
    plan: &InstallPlan,
    installer: Installer<'_>,
    cancel: &CancelToken,
) -> Result<PathBuf, InstallError> {
    let archive = plan.archive.display().to_string();
    let mut unzip = command(
        DITTO,
        &["-x", "-k", &archive, &plan.unpack_dir.display().to_string()],
        &plan.target,
    );
    unzip.timeout = Some(UNPACK_LIMIT);
    let outcome = installer.runner.run(&unzip, cancel, None);
    if outcome.stopped.is_some() && cancel.is_signalled() {
        return Err(InstallError::Cancelled);
    }
    if !outcome.succeeded() {
        return Err(InstallError::Unpack {
            archive,
            failure: outcome.failure(),
            detail: last_line(&outcome),
        });
    }
    let mut names = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&plan.unpack_dir) {
        for entry in entries.flatten() {
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    names.sort();
    let staged = plan.unpack_dir.join(ARCHIVE_BUNDLE);
    let is_folder = std::fs::symlink_metadata(&staged).is_ok_and(|meta| meta.is_dir());
    if names != [ARCHIVE_BUNDLE] || !is_folder {
        let found = if names.is_empty() {
            "nothing".to_owned()
        } else {
            names.join(", ")
        };
        return Err(InstallError::UnexpectedContents { archive, found });
    }
    Ok(staged)
}

/// Reads the unpacked bundle's identifier, channel and build, and refuses one that is not a
/// newer release. Returns its version and build.
fn read_stamp(
    staged: &Path,
    installer: Installer<'_>,
    running_build: u64,
) -> Result<(String, u64), InstallError> {
    let info = (installer.read_info)(staged);
    let value = |key: &str| info.get(key).cloned().unwrap_or_default();
    let expect = |key: &'static str, expected: &str| {
        let found = value(key);
        if found == expected {
            Ok(())
        } else {
            Err(InstallError::Stamp {
                key,
                found,
                expected: expected.to_owned(),
            })
        }
    };
    expect("CFBundleIdentifier", RELEASE_BUNDLE_IDENTIFIER)?;
    expect("RCGitChannel", "release")?;
    let build_text = value("CFBundleVersion");
    let Ok(build) = build_text.parse::<u64>() else {
        return Err(InstallError::Stamp {
            key: "CFBundleVersion",
            found: build_text,
            expected: "a build number".to_owned(),
        });
    };
    if build <= running_build {
        return Err(InstallError::NotNewer {
            found: build,
            running: running_build,
        });
    }
    Ok((value("CFBundleShortVersionString"), build))
}

/// Moves the running bundle aside, the new one in, and removes the old one; puts the old one
/// back when the new one does not move in. The moves ignore cancellation: a swap stopped
/// halfway would leave no app at all.
fn swap(
    plan: &InstallPlan,
    staged: &Path,
    installer: Installer<'_>,
    leftovers: &mut Vec<String>,
) -> Result<(), InstallError> {
    let target = plan.target.display().to_string();
    let backup = backup_path(&plan.target, plan.running_build);
    if exists(&backup) {
        // A backup left by an install that stopped after its first move; this run names the
        // same path, so it is ours to remove before reusing it.
        remove(installer.runner, &backup, leftovers);
    }
    let backup_text = backup.display().to_string();
    // mv moves into a folder that already exists at the destination, so every move first
    // checks its destination is free.
    if exists(&backup) {
        return Err(InstallError::MoveAside {
            target,
            reason: format!("an earlier backup at {backup_text} could not be removed"),
        });
    }
    let never = CancelToken::new();
    let aside = installer
        .runner
        .run(&move_command(&plan.target, &backup), &never, None);
    if !aside.succeeded() {
        return Err(InstallError::MoveAside {
            target,
            reason: reason(&aside),
        });
    }
    let moved_in = installer
        .runner
        .run(&move_command(staged, &plan.target), &never, None);
    if !moved_in.succeeded() {
        if exists(&plan.target) {
            return Err(InstallError::NotRestored {
                target,
                backup: backup_text,
                reason: reason(&moved_in),
                restore: "a partial copy of the new bundle is in the way".to_owned(),
            });
        }
        let restored = installer
            .runner
            .run(&move_command(&backup, &plan.target), &never, None);
        if restored.succeeded() {
            return Err(InstallError::MoveIn {
                target,
                reason: reason(&moved_in),
            });
        }
        return Err(InstallError::NotRestored {
            target,
            backup: backup_text,
            reason: reason(&moved_in),
            restore: reason(&restored),
        });
    }
    // Check again what now sits at the target: another process of the same user could have
    // changed the unpacked copy between the check and the move.
    if let Err(reason) = installer.verifier.verify(&plan.target) {
        let rejected = plan.unpack_dir.join(format!("rejected-{ARCHIVE_BUNDLE}"));
        let aside = installer
            .runner
            .run(&move_command(&plan.target, &rejected), &never, None);
        let restored = aside.succeeded()
            && installer
                .runner
                .run(&move_command(&backup, &plan.target), &never, None)
                .succeeded();
        if restored {
            return Err(InstallError::Signature(format!(
                "{reason} (after it was moved into place; the running version is back)"
            )));
        }
        return Err(InstallError::NotRestored {
            target,
            backup: backup_text,
            reason: format!("the bundle failed its check after the move: {reason}"),
            restore: reason_of_restore(&aside),
        });
    }
    remove(installer.runner, &backup, leftovers);
    Ok(())
}

fn reason_of_restore(aside: &Outcome) -> String {
    if aside.succeeded() {
        "the old bundle did not move back".to_owned()
    } else {
        format!(
            "the rejected bundle did not move out of the way ({})",
            reason(aside)
        )
    }
}

/// Where the running bundle waits while the new one moves in: a hidden sibling, so the move
/// stays on the bundle's own volume, named after the build it holds.
#[must_use]
pub fn backup_path(target: &Path, running_build: u64) -> PathBuf {
    let name = target
        .file_name()
        .map_or_else(|| ARCHIVE_BUNDLE.into(), |name| name.to_string_lossy());
    target.with_file_name(format!(".{name}.replaced-{running_build}"))
}

fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

fn move_command(from: &Path, to: &Path) -> CommandSpec {
    let mut spec = command(
        MV,
        &["--", &from.display().to_string(), &to.display().to_string()],
        to,
    );
    spec.timeout = Some(MOVE_LIMIT);
    spec
}

/// Removes a path this module named; a failure becomes a leftover line, not an error.
fn remove(runner: &dyn ProcessRunner, path: &Path, leftovers: &mut Vec<String>) {
    let shown = path.display().to_string();
    let mut spec = command(RM, &["-rf", "--", &shown], path);
    spec.timeout = Some(MOVE_LIMIT);
    let outcome = runner.run(&spec, &CancelToken::new(), None);
    if !outcome.succeeded() {
        leftovers.push(format!("could not remove {shown}: {}", reason(&outcome)));
    }
}

/// A command run from the folder holding `near`, which exists whenever the command runs.
fn command(executable: &str, arguments: &[&str], near: &Path) -> CommandSpec {
    let directory = near
        .parent()
        .map_or_else(|| "/".to_owned(), |parent| parent.display().to_string());
    CommandSpec::new(executable, arguments, &directory)
}

fn reason(outcome: &Outcome) -> String {
    format!("{}{}", outcome.failure(), last_line(outcome))
        .trim_start()
        .to_owned()
}

fn last_line(outcome: &Outcome) -> String {
    outcome
        .lines
        .iter()
        .rev()
        .find(|line| !line.trim().is_empty())
        .map_or_else(String::new, |line| format!(": {}", line.trim()))
}

#[cfg(test)]
mod tests;
