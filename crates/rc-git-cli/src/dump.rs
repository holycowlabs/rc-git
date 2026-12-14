//! `rc-git dump`: what a new tab on a repository shows, as text or JSON, so an agent can check a
//! UI change without looking at the window. The tab is rc-git-kit's own model, run in a
//! windowless GPUI app; this module only prints what [`rc_git_kit::dump`] read.

use std::io::{self, Write};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Result, anyhow};
use rc_git_kit::branch_banner::BranchBanner;
use rc_git_kit::dates::format_list_date_time;
use rc_git_kit::diff_text::worktree_letter;
use rc_git_kit::dump::{CommitLine, Dump, DumpView, RefLine, Rows, TreeLine, dump};
use rc_git_kit::history_text::short_hash;
use rc_git_kit::platform::stores::RefTreeStore;
use rc_git_kit::ref_filter::RefRow;
use rc_git_kit::ref_tree::RefNode;
use rc_git_kit::repository::{LiveRepository, RepositoryReading};
use serde_json::{Value, json};

use crate::{
    EXIT_ERROR, USAGE, error_line, exit_code_for, kind_name, ref_kind_name, split_args,
    usage_error, write_stdout,
};

const DEFAULT_ROWS: usize = 40;

#[derive(Clone, Copy)]
struct Options {
    view: DumpView,
    rows: usize,
    json: bool,
}

fn options(args: &[String]) -> Result<Options> {
    let parsed = split_args("dump", args, &["--view", "--rows"], &["--json"])?;
    parsed.expect(0, 0, "<repo> [--view files|history] [--rows N] [--json]")?;
    let view = match parsed.value(&["--view"]) {
        None | Some("files") => DumpView::Files,
        Some("history") => DumpView::History,
        Some(other) => {
            return Err(usage_error(format!(
                "--view takes files or history, not '{other}'\n\n{USAGE}"
            )));
        }
    };
    Ok(Options {
        view,
        rows: parsed.number("--rows")?.unwrap_or(DEFAULT_ROWS),
        json: parsed.has("--json"),
    })
}

/// Runs `rc-git dump <repo> [args]`. GPUI's app loop never returns, so on success this ends
/// the process itself once the output is written.
pub(crate) fn run(repo: &str, args: &[String], time: bool) -> ExitCode {
    match prepare(repo, args) {
        Ok((repository, common_dir, options)) => serve(repository, &common_dir, options, time),
        Err(err) => {
            let _ = writeln!(io::stderr().lock(), "error: {}", error_line(&err));
            ExitCode::from(exit_code_for(&err))
        }
    }
}

fn prepare(repo: &str, args: &[String]) -> Result<(Arc<dyn RepositoryReading>, String, Options)> {
    let options = options(args)?;
    let repository =
        LiveRepository::open(repo).map_err(|error| anyhow!(error.message().to_owned()))?;
    let common_dir = rc_git_kit::canonical_path::resolve(repository.common_dir());
    Ok((
        Arc::new(repository),
        common_dir.to_string_lossy().into_owned(),
        options,
    ))
}

fn serve(
    repository: Arc<dyn RepositoryReading>,
    common_dir: &str,
    options: Options,
    time: bool,
) -> ExitCode {
    let settings = match crate::auth::settings() {
        Ok(settings) => settings,
        Err(err) => {
            let _ = writeln!(io::stderr().lock(), "error: {}", error_line(&err));
            return ExitCode::from(EXIT_ERROR);
        }
    };
    let ref_tree = RefTreeStore::new(Arc::clone(&settings), common_dir).load();
    let started = Instant::now();
    gpui_platform::headless().run(move |cx| {
        cx.spawn(async move |cx| {
            let dumped = dump(
                repository,
                settings,
                &ref_tree,
                options.view,
                options.rows,
                cx,
            )
            .await;
            let out = if options.json {
                let mut text = json(&dumped).to_string();
                text.push('\n');
                text
            } else {
                text(&dumped)
            };
            let mut code = if dumped.errors.is_empty() {
                0
            } else {
                i32::from(EXIT_ERROR)
            };
            if let Err(err) = write_stdout(out.as_bytes()) {
                let _ = writeln!(io::stderr().lock(), "error: {}", error_line(&err));
                code = i32::from(EXIT_ERROR);
            }
            if time {
                let _ = writeln!(
                    io::stderr().lock(),
                    "time: dump {:.2} ms",
                    started.elapsed().as_secs_f64() * 1000.0
                );
            }
            #[expect(clippy::exit, reason = "GPUI's run loop never returns to main")]
            std::process::exit(code);
        })
        .detach();
    });
    ExitCode::SUCCESS
}

fn view_name(view: DumpView) -> &'static str {
    match view {
        DumpView::Files => "files",
        DumpView::History => "history",
    }
}

fn text(dump: &Dump) -> String {
    let mut lines = vec![format!("view\t{}", view_name(dump.view))];
    if let Some(banner) = &dump.banner {
        lines.push(format!(
            "banner\t{}\t{}",
            banner.title,
            banner.detail.as_deref().unwrap_or("-")
        ));
    }
    if let Some(tree) = &dump.tree {
        lines.extend(tree.shown.iter().map(|line| {
            format!(
                "tree\t{}\t{}\t{}",
                kind_name(line.kind),
                line.status.and_then(worktree_letter).unwrap_or("-"),
                line.label
            )
        }));
        lines.extend(more("tree", tree));
    }
    if let Some(refs) = &dump.refs {
        lines.extend(refs.shown.iter().map(|line| ref_cells(line).text()));
        lines.extend(more("refs", refs));
    }
    if let Some(history) = &dump.history {
        lines.extend(history.shown.iter().map(|line| {
            format!(
                "commit\t{}\t{}\t{}\t{}",
                short_hash(&line.oid),
                format_list_date_time(line.time, 0),
                line.author,
                line.title
            )
        }));
        lines.extend(more("history", history));
    }
    lines.extend(dump.errors.iter().map(|error| format!("error\t{error}")));
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

struct RefCells<'a> {
    row: &'static str,
    depth: usize,
    hidden: bool,
    /// `Some` for a section or folder: whether it shows its children.
    expanded: Option<bool>,
    kind: Option<&'static str>,
    current: bool,
    name: &'a str,
    full_name: Option<&'a str>,
}

impl RefCells<'_> {
    /// `<row> <depth> <shown|hidden> <open|closed or kind> <- or *> <name>`, tab separated.
    fn text(&self) -> String {
        let shown = if self.hidden { "hidden" } else { "shown" };
        let state = match (self.expanded, self.kind) {
            (Some(true), _) => "open",
            (Some(false), _) => "closed",
            (None, kind) => kind.unwrap_or("-"),
        };
        let mark = if self.current { "*" } else { "-" };
        format!(
            "{}\t{}\t{shown}\t{state}\t{mark}\t{}",
            self.row, self.depth, self.name
        )
    }

    fn json(&self) -> Value {
        let mut value = json!({
            "row": self.row,
            "name": self.name,
            "depth": self.depth,
            "hidden": self.hidden,
        });
        if let Some(expanded) = self.expanded {
            value["expanded"] = json!(expanded);
        } else {
            value["kind"] = json!(self.kind);
            value["full_name"] = json!(self.full_name);
            value["current"] = json!(self.current);
        }
        value
    }
}

fn ref_cells(line: &RefLine) -> RefCells<'_> {
    let section = |name, depth, expanded, hidden| RefCells {
        row: "section",
        depth,
        hidden,
        expanded: Some(expanded),
        kind: None,
        current: false,
        name,
        full_name: None,
    };
    let reference = |kind, name, full_name, depth, hidden| RefCells {
        row: "ref",
        depth,
        hidden,
        expanded: None,
        kind: Some(kind),
        current: line.current,
        name,
        full_name,
    };
    match &line.row {
        RefRow::WorkingTree => reference("worktree", "Working Tree", None, 0, false),
        RefRow::Header(title) => section(title, 0, true, false),
        RefRow::Ref(entry) => reference(
            ref_kind_name(entry.kind),
            &entry.short_name,
            Some(&entry.full_name),
            0,
            false,
        ),
        RefRow::Unreadable(broken) => reference(
            "unreadable",
            &broken.full_name,
            Some(&broken.full_name),
            0,
            false,
        ),
        RefRow::Node(node) => match &node.node {
            RefNode::Section { title, .. } => section(title, 0, node.expanded, node.hidden),
            RefNode::Folder { name } => RefCells {
                row: "folder",
                ..section(name, node.depth, node.expanded, node.hidden)
            },
            RefNode::Ref(entry) => reference(
                ref_kind_name(entry.kind),
                &entry.short_name,
                Some(&entry.full_name),
                node.depth,
                node.hidden,
            ),
        },
    }
}

fn more<T>(list: &str, rows: &Rows<T>) -> Option<String> {
    let state = if rows.complete { "complete" } else { "partial" };
    (rows.more > 0 || !rows.complete).then(|| format!("more\t{list}\t{}\t{state}", rows.more))
}

fn json(dump: &Dump) -> Value {
    json!({
        "view": view_name(dump.view),
        "banner": dump.banner.as_ref().map(banner_json),
        "tree": dump.tree.as_ref().map(|rows| rows_json(rows, tree_json)),
        "refs": dump.refs.as_ref().map(|rows| rows_json(rows, ref_json)),
        "history": dump.history.as_ref().map(|rows| rows_json(rows, commit_json)),
        "errors": dump.errors,
    })
}

fn rows_json<T>(rows: &Rows<T>, row: fn(&T) -> Value) -> Value {
    json!({
        "rows": rows.shown.iter().map(row).collect::<Vec<_>>(),
        "more": rows.more,
        "complete": rows.complete,
    })
}

fn banner_json(banner: &BranchBanner) -> Value {
    json!({ "title": banner.title, "detail": banner.detail })
}

fn tree_json(line: &TreeLine) -> Value {
    json!({
        "name": line.label,
        "kind": kind_name(line.kind),
        "status": line.status.and_then(worktree_letter),
    })
}

fn ref_json(line: &RefLine) -> Value {
    ref_cells(line).json()
}

fn commit_json(line: &CommitLine) -> Value {
    json!({
        "oid": line.oid.to_hex(),
        "time": line.time,
        "author": line.author,
        "title": line.title,
    })
}
