//! The app's one log sink: a failure no window shows (a settings write, a background read the
//! model reports, an open that has no window to alert in) is written here with what failed.
//! With `RCGIT_DEBUG_LOG` set, every line also goes to the debug log file.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use rc_git_kit::debug_log;
use rc_git_mac::DebugLog;

static FILE: OnceLock<DebugLog> = OnceLock::new();

/// Turns the debug log on from the `RCGIT_DEBUG_LOG` value, once at startup. A bad value or a
/// folder that cannot be opened is logged to stderr and leaves the log off.
pub fn init_debug(value: Option<&str>, home: &str, config_path: Option<&str>) {
    let folder = match debug_log::target(value, home, config_path) {
        Ok(Some(folder)) => folder,
        Ok(None) => return,
        Err(message) => return error(&message),
    };
    match DebugLog::open(&folder) {
        Ok(opened) => {
            FILE.get_or_init(|| opened);
        }
        Err(message) => error(&format!("debug log off: {message}")),
    }
}

/// Where the debug log is written, when it is on.
pub fn debug_path() -> Option<PathBuf> {
    FILE.get().map(DebugLog::path)
}

/// Logs `message` as an error.
#[expect(
    clippy::print_stderr,
    reason = "the app's one log sink; stderr reaches Console and the terminal that launched it"
)]
pub fn error(message: &str) {
    eprintln!("rc-git: error: {message}");
    to_file("error", message);
}

/// Logs output worth keeping while it runs (an update's build output), below a notice.
#[expect(
    clippy::print_stderr,
    reason = "the app's one log sink; stderr reaches Console and the terminal that launched it"
)]
pub fn info(message: &str) {
    eprintln!("rc-git: info: {message}");
    to_file("info", message);
}

/// Logs a step or state transition.
#[expect(
    clippy::print_stderr,
    reason = "the app's one log sink; stderr reaches Console and the terminal that launched it"
)]
pub fn notice(message: &str) {
    eprintln!("rc-git: {message}");
    to_file("notice", message);
}

/// Logs to the debug log file only, never to stderr.
pub fn debug(message: &str) {
    to_file("debug", message);
}

#[expect(
    clippy::print_stderr,
    reason = "the app's one log sink; a failed file write has nowhere else to say so"
)]
fn to_file(level: &str, message: &str) {
    let Some(file) = FILE.get() else { return };
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or(0);
    if let Err(failure) = file.write(&debug_log::format_line(seconds, level, message)) {
        eprintln!("rc-git: error: debug log off: {failure}");
    }
}
