//! The debug log's pure half: where `RCGIT_DEBUG_LOG` points, when the file rolls over, and
//! what a line looks like. The write itself lives in `rc-git-mac`.

use std::path::PathBuf;

use crate::dates::civil_from_days;

/// The environment variable that turns the log on.
pub const ENV: &str = "RCGIT_DEBUG_LOG";

/// The log file's name inside the folder.
pub const FILE_NAME: &str = "debug.log";

/// What the full file is renamed to; an older one is replaced.
pub const ROTATED_NAME: &str = "debug.log.1";

/// The size the file may not grow past.
pub const CAP: u64 = 5 * 1024 * 1024;

const DEFAULT_FOLDER: &str = "Library/Logs/rc-git";

/// The folder the log goes in, or `None` when it is off. Unset, empty and `0` are off, `1` is
/// the default folder (`config_path` when the app runs with one, else `~/Library/Logs/rc-git`),
/// anything else is the folder itself.
///
/// # Errors
/// The message naming [`ENV`] and the value when it is neither `0`, `1` nor an absolute path,
/// or when `1` needs `home` and it is empty.
pub fn target(
    value: Option<&str>,
    home: &str,
    config_path: Option<&str>,
) -> Result<Option<PathBuf>, String> {
    match value {
        None | Some("" | "0") => Ok(None),
        Some("1") => match config_path {
            Some(path) => Ok(Some(PathBuf::from(path))),
            None if home.is_empty() => {
                Err(format!("{ENV}=1 needs HOME to find the default folder"))
            }
            None => Ok(Some(PathBuf::from(home).join(DEFAULT_FOLDER))),
        },
        Some(folder) if folder.starts_with('/') => Ok(Some(PathBuf::from(folder))),
        Some(other) => Err(format!(
            "{ENV}='{other}' must be 0, 1 or an absolute folder path"
        )),
    }
}

/// Whether appending `incoming` bytes to a file of `current_len` would pass `cap`. An empty
/// file never rolls over, so a line longer than the cap is still written.
#[must_use]
pub fn needs_rotation(current_len: u64, incoming: usize, cap: u64) -> bool {
    current_len > 0 && current_len.saturating_add(incoming as u64) > cap
}

/// `2026-12-06T21:39:05Z info message\n`: `unix_seconds` as RFC 3339 UTC, the level, the text.
#[must_use]
pub fn format_line(unix_seconds: i64, level: &str, message: &str) -> String {
    let date = civil_from_days(unix_seconds.div_euclid(86_400));
    let seconds = unix_seconds.rem_euclid(86_400);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z {level} {message}\n",
        date.year,
        date.month,
        date.day,
        seconds / 3_600,
        seconds % 3_600 / 60,
        seconds % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(value: Option<&str>, config: Option<&str>) -> Result<Option<PathBuf>, String> {
        target(value, "/home/me", config)
    }

    #[test]
    fn unset_empty_and_zero_are_off() {
        assert_eq!(folder(None, None), Ok(None));
        assert_eq!(folder(Some(""), None), Ok(None));
        assert_eq!(folder(Some("0"), Some("/cfg")), Ok(None));
    }

    #[test]
    fn one_is_the_default_folder() {
        assert_eq!(
            folder(Some("1"), None),
            Ok(Some(PathBuf::from("/home/me/Library/Logs/rc-git")))
        );
    }

    #[test]
    fn one_with_a_config_path_is_that_folder() {
        assert_eq!(
            folder(Some("1"), Some("/cfg")),
            Ok(Some(PathBuf::from("/cfg")))
        );
    }

    #[test]
    fn one_without_home_or_config_is_an_error() {
        assert!(target(Some("1"), "", None).unwrap_err().contains("HOME"));
        assert_eq!(
            target(Some("1"), "", Some("/cfg")),
            Ok(Some(PathBuf::from("/cfg")))
        );
    }

    #[test]
    fn an_absolute_value_is_the_folder_even_with_a_config_path() {
        assert_eq!(
            folder(Some("/var/log/x"), Some("/cfg")),
            Ok(Some(PathBuf::from("/var/log/x")))
        );
    }

    #[test]
    fn a_relative_value_is_refused_by_name() {
        for value in ["logs", "./logs", "~/logs", "true"] {
            let error = folder(Some(value), None).unwrap_err();
            assert!(error.contains(ENV) && error.contains(value), "{error}");
        }
    }

    #[test]
    fn rotation_happens_only_when_the_line_would_pass_the_cap() {
        assert!(!needs_rotation(90, 10, 100));
        assert!(needs_rotation(91, 10, 100));
        assert!(needs_rotation(100, 1, 100));
        assert!(!needs_rotation(0, 500, 100));
        assert!(!needs_rotation(0, 0, 100));
    }

    #[test]
    fn a_line_has_an_rfc_3339_utc_stamp_and_a_level() {
        assert_eq!(
            format_line(1_796_593_145, "info", "built"),
            "2026-12-06T21:39:05Z info built\n"
        );
        assert_eq!(
            format_line(0, "error", "x"),
            "1970-01-01T00:00:00Z error x\n"
        );
    }
}
