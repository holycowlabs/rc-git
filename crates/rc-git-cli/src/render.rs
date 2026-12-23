//! `rc-git render`: the app's own window for a repository, drawn off screen and saved as a
//! PNG. The drawing is `rc_git_app::render`; this module parses the flags and reports.

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use anyhow::{Result, anyhow};
use rc_git_app::render::{RenderView, ThemeMode, render};
use rc_git_kit::repository::{LiveRepository, RepositoryError, RepositoryReading};

use crate::{USAGE, error_line, exit_code_for, split_args, usage_error};

struct Options {
    view: RenderView,
    commit: Option<String>,
    theme: ThemeMode,
    out: PathBuf,
}

fn options(args: &[String]) -> Result<Options> {
    let parsed = split_args(
        "render",
        args,
        &["--view", "--commit", "--out"],
        &["--dark"],
    )?;
    parsed.expect(
        0,
        0,
        "<repo> --out <file.png> [--view files|history|changes] [--commit <rev>] [--dark]",
    )?;
    let view = match parsed.value(&["--view"]) {
        None | Some("files") => RenderView::Files,
        Some("history") => RenderView::History,
        Some("changes") => RenderView::Changes,
        Some(other) => {
            return Err(usage_error(format!(
                "--view takes files, history or changes, not '{other}'\n\n{USAGE}"
            )));
        }
    };
    let commit = parsed.value(&["--commit"]).map(str::to_owned);
    if commit.is_some() && !matches!(parsed.value(&["--view"]), None | Some("history")) {
        return Err(usage_error(format!(
            "--commit draws the history view, so it takes no other --view\n\n{USAGE}"
        )));
    }
    let out = parsed
        .value(&["--out"])
        .ok_or_else(|| usage_error(format!("render needs --out <file.png>\n\n{USAGE}")))?;
    Ok(Options {
        view,
        commit,
        theme: if parsed.has("--dark") {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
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
    let message = |error: RepositoryError| anyhow!(error.message().to_owned());
    let repository = LiveRepository::open(repo).map_err(message)?;
    let view = match &options.commit {
        None => options.view,
        Some(rev) => {
            let oid = repository.resolve(rev).map_err(message)?;
            RenderView::Commit(repository.commit(oid).map_err(message)?.oid)
        }
    };
    let settings = crate::auth::settings()?;
    render(repo, view, options.theme, settings, &options.out).map_err(|message| anyhow!(message))
}
