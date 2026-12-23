//! The Uncommitted Changes row the compact layout draws in History: on top of the list while
//! `HEAD`'s line leads the graph, else right above `HEAD`'s commit. Whether it shows, where, what
//! it says, the graph cells it and the commits draw, and the working tree's changes as the file
//! list of an open commit lists them.
//!
//! The row reads the change list's last scan and nothing else, so it costs no read of its own.

use std::collections::BTreeMap;

use rc_git_core::bstr::ByteSlice;
use rc_git_core::{ChangeKind, StatusEntry, TreeChange, WorktreeStatus};

use crate::commit_graph::{GraphBuilder, GraphEdge, GraphRow, Phase};
use crate::worktree_status::{LocalChanges, count_text};

/// The row's title, and the detail's while the row is open.
pub const TITLE: &str = "Uncommitted Changes";

/// What decides whether the row shows.
#[derive(Debug, Clone, Copy)]
pub struct RowInputs {
    /// Whether the compact layout is on.
    pub compact: bool,
    /// Whether the list is narrowed: a search, or a path scope.
    pub filtered: bool,
    /// Where the row goes, from [`place`]; `None` when it has no place in the list.
    pub place: Option<usize>,
    /// The change list's last scan.
    pub changes: LocalChanges,
}

/// The list index the row takes among `loaded` commits: the top while `HEAD`'s line leads the
/// graph, even before `HEAD`'s commit is loaded, else the index `HEAD`'s commit has.
#[must_use]
pub fn place(leads: bool, loaded: usize, head_index: Option<usize>) -> Option<usize> {
    if leads {
        (loaded > 0).then_some(0)
    } else {
        head_index
    }
}

/// How many files changed, `3`, or `None` when the row does not show:
/// the compact layout is off, the list is narrowed, the row has no place, or no scan has counted a
/// change.
#[must_use]
pub fn count(inputs: &RowInputs) -> Option<String> {
    open_place(inputs)?;
    match inputs.changes {
        LocalChanges::Counted {
            count, complete, ..
        } if count > 0 => Some(count_text(count, complete)),
        LocalChanges::Counted { .. } | LocalChanges::Unknown => None,
    }
}

/// Whether the row's open detail stays open: the row shows, or it would but the change list is
/// `between_scans` (hidden, or its first scan running) and so has no count yet.
#[must_use]
pub fn stays_open(inputs: &RowInputs, between_scans: bool) -> bool {
    count(inputs).is_some() || (between_scans && open_place(inputs).is_some())
}

/// The list index the row takes while it shows: the commit that had it and every one after it
/// move down a row.
#[must_use]
pub fn row_index(inputs: &RowInputs) -> Option<usize> {
    count(inputs).and(inputs.place)
}

fn open_place(inputs: &RowInputs) -> Option<usize> {
    inputs.place.filter(|_| inputs.compact && !inputs.filtered)
}

/// What list row `index` draws with the row at `row_at`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListRow {
    /// The loaded commit at this index.
    Commit(usize),
    /// The Uncommitted Changes row.
    Uncommitted,
}

/// What list row `index` draws while the row sits at `row_at` (`None`: it does not show).
#[must_use]
pub fn list_row(index: usize, row_at: Option<usize>) -> ListRow {
    match row_at {
        Some(at) if index == at => ListRow::Uncommitted,
        Some(at) if index > at => ListRow::Commit(index - 1),
        _ => ListRow::Commit(index),
    }
}

/// The list row of loaded commit `commit` while the row sits at `row_at`.
#[must_use]
pub fn list_index(commit: usize, row_at: Option<usize>) -> usize {
    commit + usize::from(row_at.is_some_and(|at| commit >= at))
}

/// The graph row the Uncommitted Changes row draws at list index `at`.
#[must_use]
pub fn own_graph_row(graph: &GraphBuilder, at: usize) -> Option<GraphRow> {
    if graph.lead().is_some() {
        return Some(GraphRow {
            commit_lane: 0,
            color_index: 0,
            edges: vec![GraphEdge::new(0, 0, 0, Phase::Out)],
            is_merge: false,
        });
    }
    graph.rows().get(at).map(|head| graph_rows(head).0)
}

/// The graph row commit `index` draws while the Uncommitted Changes row sits at `row_at`
/// (`None`: it does not show).
#[must_use]
pub fn commit_graph_row(
    graph: &GraphBuilder,
    index: usize,
    row_at: Option<usize>,
) -> Option<GraphRow> {
    let row = graph.drawn_row(index, row_at.is_some())?;
    if graph.lead().is_none() && row_at == Some(index) {
        return Some(graph_rows(&row).1);
    }
    Some(row)
}

/// The graph rows of the row and of `HEAD`'s row under it: the row's dot sits in `HEAD`'s lane
/// with a line leaving it down, every lane that enters `HEAD`'s row from the top passes straight
/// through it, and `HEAD`'s row gains the line coming in from the top.
#[must_use]
pub fn graph_rows(head: &GraphRow) -> (GraphRow, GraphRow) {
    let lane = head.commit_lane;
    let passing = head
        .edges
        .iter()
        .filter(|edge| matches!(edge.phase, Phase::Through | Phase::Into))
        .map(|edge| GraphEdge::new(edge.from, edge.from, edge.color_index, Phase::Through));
    let row = GraphRow {
        commit_lane: lane,
        color_index: head.color_index,
        edges: passing
            .chain([GraphEdge::new(lane, lane, head.color_index, Phase::Out)])
            .collect(),
        is_merge: false,
    };
    let mut joined = head.clone();
    joined
        .edges
        .insert(0, GraphEdge::new(lane, lane, head.color_index, Phase::Into));
    (row, joined)
}

/// `entry` as a change from `HEAD`'s tree to the disk, so the History file list draws it like a
/// commit's: an untracked file reads as added.
#[must_use]
pub fn tree_change(entry: &StatusEntry) -> TreeChange {
    let kind = match entry.status {
        WorktreeStatus::Untracked | WorktreeStatus::Ignored => ChangeKind::Added,
        WorktreeStatus::Deleted => ChangeKind::Deleted,
        WorktreeStatus::Modified | WorktreeStatus::Unchanged => ChangeKind::Modified,
    };
    TreeChange {
        kind,
        path: entry.path.clone(),
        source_path: None,
        old: entry.oid,
        new: None,
        entry: entry.kind,
        old_entry: entry.oid.map(|_| entry.kind),
    }
}

/// How many file-type chips the row shows before it sums the rest as more.
pub const TYPE_CHIPS: usize = 3;

/// The chips the row shows after [`TITLE`]: the commonest file types among the changes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TypeChips {
    /// Each type and its file count, most files first, ties by name.
    pub chips: Vec<(String, usize)>,
    /// The files whose type has no chip.
    pub more: usize,
}

/// The row's file-type chips for `entries`, at most `cap` of them. A file's type is its
/// extension (`CLAUDE.local.md` is `md`), or its whole name when it has none (`Makefile`).
#[must_use]
pub fn type_chips(entries: &[StatusEntry], cap: usize) -> TypeChips {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for entry in entries {
        *counts.entry(file_type(&entry.path)).or_default() += 1;
    }
    let mut chips: Vec<(String, usize)> = counts.into_iter().collect();
    chips.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let more = chips.iter().skip(cap).map(|(_, count)| count).sum();
    chips.truncate(cap);
    TypeChips { chips, more }
}

fn file_type(path: &[u8]) -> String {
    let name = path.rsplit_str("/").next().unwrap_or(path);
    let kind = match name.rfind_byte(b'.') {
        Some(dot) if dot > 0 && dot + 1 < name.len() => &name[dot + 1..],
        _ => name,
    };
    kind.to_str_lossy().into_owned()
}
