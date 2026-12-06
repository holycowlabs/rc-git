//! What one tab shows right after it opens a repository, as plain values, for `rc-git dump`:
//! text an agent can read and compare to check a change without looking at the window. It runs
//! the [`BrowserModel`] the window draws and reads it through the kit functions the views call,
//! so it follows the app rather than repeating it. Every list stops at the row count asked for,
//! as a window that tall would; nothing past the first history page is read.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{AppContext as _, AsyncApp};
use rc_git_core::{CommitSummary, EntryKind, Oid, WorktreeStatus};

use crate::branch_banner::BranchBanner;
use crate::browser::{BrowserEvent, BrowserModel};
use crate::file_tree::{FileTree, ViewKind};
use crate::platform::stores::SharedSettings;
use crate::ref_filter::{RefList, RefRow, listed_time, ref_rows};
use crate::ref_tree::RefTreeState;
use crate::repository::RepositoryReading;

/// Which mode the dumped tab is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DumpView {
    /// The sidebar's banner and file tree; the file pane is empty until a file opens.
    Files,
    /// The ref list in the sidebar and the first history page beside it.
    History,
}

/// The first rows of a list, and how much of it is left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rows<T> {
    /// The rows shown, in display order.
    pub shown: Vec<T>,
    /// Rows read but past the limit.
    pub more: usize,
    /// False when the list has rows not read yet (a history with more pages).
    pub complete: bool,
}

impl<T> Rows<T> {
    fn cut(mut all: Vec<T>, limit: usize, complete: bool) -> Self {
        let more = all.len().saturating_sub(limit);
        all.truncate(limit);
        Self {
            shown: all,
            more,
            complete,
        }
    }
}

/// One top-level row of the file tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeLine {
    /// The name as the row shows it.
    pub label: String,
    /// What the entry is; folders are [`EntryKind::Tree`].
    pub kind: EntryKind,
    /// How a file on disk relates to `HEAD`; `None` for a folder or a commit's file.
    pub status: Option<WorktreeStatus>,
}

/// One row of the ref list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefLine {
    /// The row.
    pub row: RefRow,
    /// Whether it is the row the tree browses, the one the list marks.
    pub current: bool,
}

/// One row of the history list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitLine {
    /// The commit.
    pub oid: Oid,
    /// The time the Date column shows, seconds since the Unix epoch.
    pub time: i64,
    /// The Author column.
    pub author: String,
    /// The subject.
    pub title: String,
}

impl From<&CommitSummary> for CommitLine {
    fn from(commit: &CommitSummary) -> Self {
        Self {
            oid: commit.oid,
            time: listed_time(commit, None),
            author: commit.author_name.clone(),
            title: commit.title.clone(),
        }
    }
}

/// What the tab shows. A part the mode does not show is `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dump {
    /// The mode.
    pub view: DumpView,
    /// The sidebar banner: what Files browses.
    pub banner: Option<BranchBanner>,
    /// The file tree's top level, folders collapsed (Files).
    pub tree: Option<Rows<TreeLine>>,
    /// The ref list (History).
    pub refs: Option<Rows<RefLine>>,
    /// The history list (History).
    pub history: Option<Rows<CommitLine>>,
    /// The errors the tab would show, in order.
    pub errors: Vec<String>,
}

/// Opens `repository` in a new tab the way a window does, switches it to `view`, and reads
/// what it shows, each list cut to `limit` rows. `ref_tree` is the repository's saved ref
/// tree state, which the ref list draws its folders, collapsed nodes and hidden refs from.
#[expect(
    clippy::too_many_arguments,
    reason = "each is one input the window has when it opens a tab"
)]
pub async fn dump(
    repository: Arc<dyn RepositoryReading>,
    settings: SharedSettings,
    ref_tree: &RefTreeState,
    view: DumpView,
    limit: usize,
    cx: &mut AsyncApp,
) -> Dump {
    let model = cx.new(|cx| BrowserModel::new(settings, cx));
    let errors = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&errors);
    let _subscription = cx.update(|cx| {
        cx.subscribe(&model, move |_, event: &BrowserEvent, _| {
            if let BrowserEvent::Error(message) = event {
                sink.borrow_mut().push(message.clone());
            }
        })
    });
    let has_work_dir = repository.work_dir().is_some();
    model
        .update(cx, |model, cx| model.attach(repository, cx))
        .await;

    let mut dump = Dump {
        view,
        banner: None,
        tree: None,
        refs: None,
        history: None,
        errors: Vec::new(),
    };
    match view {
        DumpView::Files => {
            dump.banner = Some(model.read_with(cx, |model, _| {
                BranchBanner::browsing(
                    model.selected_ref(),
                    model.browsed_commit(),
                    model.browsing_working_tree(),
                    model.head(),
                )
                .marking_refs_stale(model.refs_stale())
            }));
            let rows = match model.update(cx, |model, cx| model.dir_rows(None, "", cx)) {
                Some(read) => match read.await {
                    Ok(rows) => rows,
                    Err(error) => {
                        errors.borrow_mut().push(error.message().to_owned());
                        Vec::new()
                    }
                },
                None => Vec::new(),
            };
            let mut tree = FileTree::new();
            tree.set_root(rows);
            let lines = model.read_with(cx, |model, _| {
                tree.view(&|row| model.is_visible(row))
                    .into_iter()
                    .map(|node| match node.kind {
                        ViewKind::Leaf(row) => TreeLine {
                            label: node.label,
                            kind: row.entry.kind,
                            status: row.status,
                        },
                        ViewKind::Folder { .. } | ViewKind::Placeholder => TreeLine {
                            label: node.label,
                            kind: EntryKind::Tree,
                            status: None,
                        },
                    })
                    .collect()
            });
            dump.tree = Some(Rows::cut(lines, limit, true));
        }
        DumpView::History => {
            model.update(cx, BrowserModel::load_more_history).await;
            let (refs, history) = model.read_with(cx, |model, _| {
                let list = RefList::new(model.refs().clone());
                let refs = ref_rows(&list, has_work_dir, "", Some(ref_tree))
                    .into_iter()
                    .map(|row| RefLine {
                        current: row
                            .is_current(model.browsing_working_tree(), model.selected_ref()),
                        row,
                    })
                    .collect();
                let history: Vec<CommitLine> =
                    model.history().iter().map(CommitLine::from).collect();
                // unborn HEAD => no page loads and the model never marks the history complete
                let complete = model.history_complete()
                    || (history.is_empty() && model.history_error().is_none());
                (refs, (history, complete))
            });
            dump.refs = Some(Rows::cut(refs, limit, true));
            dump.history = Some(Rows::cut(history.0, limit, history.1));
        }
    }
    dump.errors = errors.take();
    dump
}
