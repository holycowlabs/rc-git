//! The Fork layout's Uncommitted Changes row: when it shows, what it says, its graph cells,
//! and the working tree's changes as the History file list draws them.

use rc_git_core::{ChangeKind, EntryKind, StatusEntry, WorktreeStatus};
use rc_git_kit::commit_graph::{GraphEdge, GraphRow, Phase};
use rc_git_kit::fake::oid;
use rc_git_kit::uncommitted_row::{
    RowInputs, count, graph_rows, stays_open, tree_change, type_chips,
};
use rc_git_kit::worktree_status::LocalChanges;

fn counted(count: usize, complete: bool) -> LocalChanges {
    LocalChanges::Counted {
        count,
        complete,
        current: true,
    }
}

fn inputs() -> RowInputs {
    RowInputs {
        fork: true,
        filtered: false,
        first: Some(oid(1)),
        head: Some(oid(1)),
        changes: counted(3, true),
    }
}

#[test]
fn a_dirty_tree_over_head_shows_the_count() {
    assert_eq!(count(&inputs()).as_deref(), Some("3"));
}

#[test]
fn a_scan_stopped_at_its_cap_shows_a_floor() {
    let inputs = RowInputs {
        changes: counted(500, false),
        ..inputs()
    };
    assert_eq!(count(&inputs).as_deref(), Some("500+"));
}

#[test]
fn the_row_hides_without_the_fork_layout() {
    let inputs = RowInputs {
        fork: false,
        ..inputs()
    };
    assert_eq!(count(&inputs), None);
}

#[test]
fn the_row_hides_over_a_search_or_a_path_scope() {
    let inputs = RowInputs {
        filtered: true,
        ..inputs()
    };
    assert_eq!(count(&inputs), None);
}

#[test]
fn the_row_hides_when_the_list_does_not_start_at_head() {
    let other = RowInputs {
        first: Some(oid(2)),
        ..inputs()
    };
    let unborn = RowInputs {
        head: None,
        first: None,
        ..inputs()
    };
    assert_eq!(count(&other), None);
    assert_eq!(count(&unborn), None);
}

#[test]
fn the_row_hides_on_a_clean_or_unscanned_tree() {
    let clean = RowInputs {
        changes: counted(0, true),
        ..inputs()
    };
    let unknown = RowInputs {
        changes: LocalChanges::Unknown,
        ..inputs()
    };
    assert_eq!(count(&clean), None);
    assert_eq!(count(&unknown), None);
}

#[test]
fn the_row_hangs_off_heads_lane() {
    let head = GraphRow {
        commit_lane: 1,
        color_index: 4,
        edges: vec![
            GraphEdge::new(0, 0, 2, Phase::Through),
            GraphEdge::new(1, 1, 4, Phase::Out),
        ],
        is_merge: false,
    };
    let (row, joined) = graph_rows(&head);
    assert_eq!(row.commit_lane, 1);
    assert_eq!(row.color_index, 4);
    assert_eq!(row.edges, vec![GraphEdge::new(1, 1, 4, Phase::Out)]);
    assert_eq!(joined.edges[0], GraphEdge::new(1, 1, 4, Phase::Into));
    assert_eq!(joined.edges[1..], head.edges[..]);
    assert_eq!(joined.commit_lane, head.commit_lane);
}

fn entry(path: &str, status: WorktreeStatus, tracked: bool) -> StatusEntry {
    StatusEntry {
        path: path.into(),
        kind: EntryKind::Blob,
        status,
        oid: tracked.then(|| oid(9)),
        size: 1,
    }
}

#[test]
fn worktree_entries_read_as_changes_from_head() {
    let modified = tree_change(&entry("src/a.rs", WorktreeStatus::Modified, true));
    let untracked = tree_change(&entry("new.rs", WorktreeStatus::Untracked, false));
    let deleted = tree_change(&entry("gone.rs", WorktreeStatus::Deleted, true));
    assert_eq!(modified.kind, ChangeKind::Modified);
    assert_eq!(modified.path, "src/a.rs");
    assert_eq!(modified.old, Some(oid(9)));
    assert_eq!(untracked.kind, ChangeKind::Added);
    assert_eq!(untracked.old_entry, None);
    assert_eq!(deleted.kind, ChangeKind::Deleted);
    assert_eq!(deleted.entry, EntryKind::Blob);
}

#[test]
fn an_open_row_stays_open_between_scans_only_while_it_could_show() {
    let between = RowInputs {
        changes: LocalChanges::Unknown,
        ..inputs()
    };
    assert!(stays_open(&inputs(), false));
    assert!(stays_open(&between, true));
    assert!(!stays_open(&between, false), "a failed scan closes it");
    let clean = RowInputs {
        changes: counted(0, true),
        ..inputs()
    };
    assert!(!stays_open(&clean, false));
    let off = RowInputs {
        fork: false,
        ..between
    };
    assert!(!stays_open(&off, true));
}

fn changed(paths: &[&str]) -> Vec<StatusEntry> {
    paths
        .iter()
        .map(|path| entry(path, WorktreeStatus::Modified, true))
        .collect()
}

fn chip(kind: &str, count: usize) -> (String, usize) {
    (kind.to_owned(), count)
}

#[test]
fn type_chips_put_the_commonest_type_first_and_break_ties_by_name() {
    let entries = changed(&["a.rs", "b/c.rs", "x.toml", "README.md", "d.rs"]);
    let chips = type_chips(&entries, 3);
    assert_eq!(
        chips.chips,
        vec![chip("rs", 3), chip("md", 1), chip("toml", 1)]
    );
    assert_eq!(chips.more, 0);
}

#[test]
fn type_chips_past_the_cap_count_their_files_as_more() {
    let entries = changed(&["a.rs", "b.rs", "c.md", "d.toml", "e.sh", "f.sh", "g.yml"]);
    let chips = type_chips(&entries, 3);
    assert_eq!(
        chips.chips,
        vec![chip("rs", 2), chip("sh", 2), chip("md", 1)]
    );
    assert_eq!(chips.more, 2);
}

#[test]
fn a_file_without_an_extension_is_its_own_type() {
    let entries = changed(&["Makefile", "sub/Makefile", ".gitignore", "CLAUDE.local.md"]);
    let chips = type_chips(&entries, 3);
    assert_eq!(
        chips.chips,
        vec![chip("Makefile", 2), chip(".gitignore", 1), chip("md", 1)]
    );
}

#[test]
fn deleted_and_untracked_files_count_too() {
    let entries = vec![
        entry("gone.rs", WorktreeStatus::Deleted, true),
        entry("new.rs", WorktreeStatus::Untracked, false),
    ];
    assert_eq!(type_chips(&entries, 3).chips, vec![chip("rs", 2)]);
}
