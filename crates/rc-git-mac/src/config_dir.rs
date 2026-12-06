//! `--config-path <dir>`: a folder that holds one instance's settings in place of the app's
//! own defaults domain, and names the keychain service its GitHub API tokens live under. Git
//! passwords stay in the shared keychain store.
//!
//! The settings carry accepted ssh host keys and GitHub accounts, so a folder another user can
//! write could approve a host key for this one. The folder must already exist, be owned by the
//! user running rc-git, and be writable by nobody else; so must a settings file already in it,
//! and no other user may be able to rename the folder away through one of its parents.

use std::fmt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use crate::api_tokens::KeychainApiTokenStore;
use crate::settings::Preferences;

unsafe extern "C" {
    fn geteuid() -> u32;
}

/// The settings file's name inside the folder, without the `.plist` `CFPreferences` adds.
const SETTINGS_NAME: &str = "settings";

const SERVICE_PREFIX: &str = "rc-git-cfg-";

const SHARED_WRITE: u32 = 0o022;

/// A config folder that passed the ownership checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigDir {
    path: String,
}

/// Why a folder cannot be used as a config path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigDirError {
    /// The path as given.
    pub path: String,
    /// What is wrong with it.
    pub reason: String,
}

impl fmt::Display for ConfigDirError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "config path '{}': {}", self.path, self.reason)
    }
}

impl std::error::Error for ConfigDirError {}

impl ConfigDir {
    /// Checks `path` and resolves it to its canonical form, so `/tmp/a` and `/private/tmp/a`
    /// are the same folder with the same settings and keychain service.
    ///
    /// # Errors
    /// [`ConfigDirError`] naming the path when it is relative, missing, not a folder, owned by
    /// another user, or writable by a group or other users, or when a settings file already in
    /// it is.
    pub fn open(path: &str) -> Result<Self, ConfigDirError> {
        let refuse = |reason: String| ConfigDirError {
            path: path.to_owned(),
            reason,
        };
        if !path.starts_with('/') {
            return Err(refuse("must be an absolute path".to_owned()));
        }
        let canonical = std::fs::canonicalize(path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                refuse(format!(
                    "cannot read it ({error}); create it with `mkdir -m 700`"
                ))
            } else {
                refuse(format!("cannot read it: {error}"))
            }
        })?;
        let metadata = std::fs::metadata(&canonical)
            .map_err(|error| refuse(format!("cannot read it: {error}")))?;
        if !metadata.is_dir() {
            return Err(refuse("is not a folder".to_owned()));
        }
        owned_and_private(&metadata, "the folder").map_err(refuse)?;
        for parent in canonical.ancestors().skip(1) {
            let metadata = std::fs::metadata(parent)
                .map_err(|error| refuse(format!("cannot read {}: {error}", parent.display())))?;
            safe_parent(&metadata, parent).map_err(refuse)?;
        }
        let canonical = canonical
            .to_str()
            .ok_or_else(|| refuse("its canonical path is not valid UTF-8".to_owned()))?
            .to_owned();
        let settings = Path::new(&canonical).join(format!("{SETTINGS_NAME}.plist"));
        match std::fs::symlink_metadata(&settings) {
            Ok(metadata) if metadata.is_file() => {
                owned_and_private(&metadata, "its settings.plist").map_err(refuse)?;
            }
            Ok(_) => return Err(refuse("its settings.plist is not a plain file".to_owned())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(refuse(format!("cannot read its settings.plist: {error}"))),
        }
        Ok(Self { path: canonical })
    }

    /// The canonical folder path.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The settings stored in `settings.plist` inside the folder.
    ///
    /// # Errors
    /// [`rc_git_kit::platform::settings::SettingsError`] when the domain cannot be opened.
    pub fn settings(&self) -> Result<Preferences, rc_git_kit::platform::settings::SettingsError> {
        Preferences::domain(&format!("{}/{SETTINGS_NAME}", self.path))
    }

    /// The keychain service this folder's GitHub API tokens live under:
    /// `rc-git-cfg-<FNV-1a 64 of the canonical path, hex>`.
    #[must_use]
    pub fn keychain_service(&self) -> String {
        format!("{SERVICE_PREFIX}{:016x}", fnv1a(self.path.as_bytes()))
    }

    /// The GitHub API tokens of this folder, apart from rc-git's own.
    ///
    /// # Errors
    /// The keychain store's refusal of the service name; it is always a valid name, so this
    /// only fails if the naming rule there changes.
    pub fn api_tokens(&self) -> Result<KeychainApiTokenStore, ConfigDirError> {
        KeychainApiTokenStore::with_service(&self.keychain_service()).map_err(|reason| {
            ConfigDirError {
                path: self.path.clone(),
                reason,
            }
        })
    }
}

fn owned_and_private(metadata: &std::fs::Metadata, what: &str) -> Result<(), String> {
    // SAFETY: geteuid takes no arguments, cannot fail, and touches no memory of ours.
    let user = unsafe { geteuid() };
    if metadata.uid() != user {
        return Err(format!(
            "{what} is owned by uid {}, not by you (uid {user})",
            metadata.uid()
        ));
    }
    if metadata.mode() & SHARED_WRITE != 0 {
        return Err(format!(
            "{what} is writable by a group or other users (mode {:o}); run `chmod go-w` on it",
            metadata.mode() & 0o7777
        ));
    }
    Ok(())
}

/// A parent another user could rename entries in could swap the folder after the check, as
/// `CFPreferences` resolves the path again on every read and write: like ssh's `StrictModes`,
/// each parent must be root's or the user's and writable only by its owner, or root's and
/// sticky (`/tmp`).
fn safe_parent(metadata: &std::fs::Metadata, parent: &Path) -> Result<(), String> {
    // SAFETY: geteuid takes no arguments, cannot fail, and touches no memory of ours.
    let user = unsafe { geteuid() };
    let owner = metadata.uid();
    let shared = metadata.mode() & SHARED_WRITE != 0;
    let sticky = metadata.mode() & 0o1000 != 0;
    if (owner == 0 || owner == user) && (!shared || (owner == 0 && sticky)) {
        return Ok(());
    }
    Err(format!(
        "its parent {} is owned by uid {owner} with mode {:o}; another user could replace the \
         folder",
        parent.display(),
        metadata.mode() & 0o7777
    ))
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests;
