//! `rc-git render`: the app's own window for a repository, drawn off screen and saved as a
//! PNG. The drawing is `rc_git_app::render`; this module parses the flags and reports.

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use anyhow::{Result, anyhow};
use rc_git_app::render::{RenderView, render};
use rc_git_kit::repository::LiveRepository;

use crate::{USAGE, error_line, exit_code_for, split_args, usage_error};

struct Options {
    view: RenderView,
    out: PathBuf,
}

fn options(args: &[String]) -> Result<Options> {
    let parsed = split_args("render", args, &["--view", "--out"], &[])?;
    parsed.expect(0, 0, "<repo> --out <file.png> [--view files|history]")?;
    let view = match parsed.value(&["--view"]) {
        None | Some("files") => RenderView::Files,
        Some("history") => RenderView::History,
        Some(other) => {
            return Err(usage_error(format!(
                "--view takes files or history, not '{other}'\n\n{USAGE}"
            )));
        }
    };
    let out = parsed
        .value(&["--out"])
        .ok_or_else(|| usage_error(format!("render needs --out <file.png>\n\n{USAGE}")))?;
    Ok(Options {
        view,
        out: PathBuf::from(out),
    })
}

/// Runs `rc-git render <repo> [args]`.
pub(crate) fn run(repo: &str, args: &[String], time: bool) -> ExitCode {
    let started = Instant::now();
    let code = match draw(repo, args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            let _ = writeln!(io::stderr().lock(), "error: {}", error_line(&err));
            ExitCode::from(exit_code_for(&err))
        }
    };
    if time {
        let _ = writeln!(
            io::stderr().lock(),
            "time: render {:.2} ms",
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
    code
}

fn draw(repo: &str, args: &[String]) -> Result<()> {
    let options = options(args)?;
    LiveRepository::open(repo).map_err(|error| anyhow!(error.message().to_owned()))?;
    let settings = crate::auth::settings()?;
    render(repo, options.view, settings, &options.out).map_err(|message| anyhow!(message))
}
