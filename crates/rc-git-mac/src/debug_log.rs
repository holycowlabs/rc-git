//! The debug log file: `<folder>/debug.log`, rolled to `debug.log.1` before a line would pass
//! the cap. It is an app file outside any repository, the one write in this crate that the
//! workspace's disallowed-methods list needs an opt-out for; `scripts/check.sh` keeps every
//! other opt-out out of the crate's sources.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rc_git_kit::debug_log::{CAP, FILE_NAME, ROTATED_NAME, needs_rotation};

/// An open debug log. A failed write turns it off for the rest of the run.
pub struct DebugLog {
    folder: PathBuf,
    cap: u64,
    state: Mutex<State>,
}

enum State {
    On { file: File, len: u64 },
    Off,
}

impl DebugLog {
    /// Opens `<folder>/debug.log` for appending, creating the folder when missing.
    ///
    /// # Errors
    /// The message naming the operation and the path when the folder or file cannot be made.
    pub fn open(folder: &Path) -> Result<Self, String> {
        Self::with_cap(folder, CAP)
    }

    fn with_cap(folder: &Path, cap: u64) -> Result<Self, String> {
        #[expect(
            clippy::disallowed_methods,
            reason = "the debug log is an app file outside any repository; the user approved this one opt-out"
        )]
        let made = std::fs::create_dir_all(folder);
        made.map_err(|error| format!("cannot create folder {}: {error}", folder.display()))?;
        let (file, len) = open_file(&folder.join(FILE_NAME))?;
        Ok(Self {
            folder: folder.to_path_buf(),
            cap,
            state: Mutex::new(State::On { file, len }),
        })
    }

    /// The log file's path.
    #[must_use]
    pub fn path(&self) -> PathBuf {
        self.folder.join(FILE_NAME)
    }

    /// Appends `line`, rolling the file over first when it would pass the cap. After a failure
    /// the log is off and this does nothing, so one run reports one failure.
    ///
    /// # Errors
    /// The message naming the operation and the path of the first failure.
    pub fn write(&self, line: &str) -> Result<(), String> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let State::On { file, len } = &mut *state else {
            return Ok(());
        };
        let result = self.append(file, len, line);
        if result.is_err() {
            *state = State::Off;
        }
        result
    }

    fn append(&self, file: &mut File, len: &mut u64, line: &str) -> Result<(), String> {
        let path = self.path();
        if needs_rotation(*len, line.len(), self.cap) {
            let rotated = self.folder.join(ROTATED_NAME);
            #[expect(
                clippy::disallowed_methods,
                reason = "the debug log is an app file outside any repository; the user approved this one opt-out"
            )]
            let moved = std::fs::rename(&path, &rotated);
            moved.map_err(|error| {
                format!(
                    "cannot rename {} to {}: {error}",
                    path.display(),
                    rotated.display()
                )
            })?;
            (*file, *len) = open_file(&path)?;
        }
        file.write_all(line.as_bytes())
            .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
        *len += line.len() as u64;
        Ok(())
    }
}

fn open_file(path: &Path) -> Result<(File, u64), String> {
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[expect(
        clippy::disallowed_methods,
        reason = "the debug log is an app file outside any repository; the user approved this one opt-out"
    )]
    let opened = options.open(path);
    let file = opened.map_err(|error| format!("cannot open {}: {error}", path.display()))?;
    let len = file
        .metadata()
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?
        .len();
    Ok((file, len))
}

#[cfg(test)]
mod tests;
