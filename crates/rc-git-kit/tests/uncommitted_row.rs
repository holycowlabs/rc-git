//! The compact layout's Uncommitted Changes row: when it shows, what it says, its graph cells,
//! and the working tree's changes as the History file list draws them.

use rc_git_core::{ChangeKind, EntryKind, StatusEntry, WorktreeStatus};
use rc_git_kit::commit_graph::{GraphBuilder, GraphEdge, GraphRow, Phase};
use rc_git_kit::fake::{commit_summary, oid};
use rc_git_kit::uncommitted_row::{
    ListRow, RowInputs, commit_graph_row, count, graph_rows, list_index, list_row, own_graph_row,
    place, row_index, stays_open, tree_change, type_chips,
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
        compact: true,
        filtered: false,
        place: Some(0),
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
fn the_row_hides_without_the_compact_layout() {
    let inputs = RowInputs {
        compact: false,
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
fn the_row_hides_without_a_place_in_the_list() {
    let unloaded = RowInputs {
        place: None,
        ..inputs()
    };
    assert_eq!(count(&unloaded), None);
    assert_eq!(row_index(&unloaded), None);
}

#[test]
fn the_row_sits_at_its_place_on_a_dirty_tree() {
    let below_a_newer_branch = RowInputs {
        place: Some(2),
        ..inputs()
    };
    assert_eq!(count(&below_a_newer_branch).as_deref(), Some("3"));
    assert_eq!(row_index(&below_a_newer_branch), Some(2));
    let clean = RowInputs {
        changes: counted(0, true),
        ..below_a_newer_branch
    };
    assert_eq!(row_index(&clean), None);
}

#[test]
fn rows_after_the_uncommitted_row_move_down_one() {
    let at = Some(2);
    let rows: Vec<_> = (0..5).map(|index| list_row(index, at)).collect();
    assert_eq!(
        rows,
        [
            ListRow::Commit(0),
            ListRow::Commit(1),
            ListRow::Uncommitted,
            ListRow::Commit(2),
            ListRow::Commit(3),
        ]
    );
    for commit in 0..4 {
        assert_eq!(
            list_row(list_index(commit, at), at),
            ListRow::Commit(commit)
        );
    }
    assert_eq!(list_row(3, None), ListRow::Commit(3));
    assert_eq!(list_index(3, None), 3);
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
    assert_eq!(
        row.edges,
        vec![
            GraphEdge::new(0, 0, 2, Phase::Through),
            GraphEdge::new(1, 1, 4, Phase::Out)
        ]
    );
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
fn lanes_entering_heads_row_pass_straight_through_the_row() {
    let head = GraphRow {
        commit_lane: 0,
        color_index: 1,
        edges: vec![
            GraphEdge::new(2, 1, 3, Phase::Through),
            GraphEdge::new(1, 0, 5, Phase::Into),
            GraphEdge::new(0, 0, 1, Phase::Out),
        ],
        is_merge: false,
    };
    let (row, _) = graph_rows(&head);
    assert_eq!(
        row.edges,
        vec![
            GraphEdge::new(2, 2, 3, Phase::Through),
            GraphEdge::new(1, 1, 5, Phase::Through),
            GraphEdge::new(0, 0, 1, Phase::Out),
        ]
    );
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
        compact: false,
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

#[test]
fn the_row_tops_the_list_while_heads_line_leads_else_sits_over_heads_commit() {
    assert_eq!(place(true, 5, None), Some(0), "HEAD's commit is not loaded");
    assert_eq!(place(true, 0, None), None, "nothing is loaded yet");
    assert_eq!(place(false, 5, Some(2)), Some(2));
    assert_eq!(place(false, 5, None), None);
}

#[test]
fn a_leading_line_runs_from_the_row_to_heads_commit_only_while_the_row_shows() {
    let [other, head, base] = [1, 2, 3].map(oid);
    let commits = [
        commit_summary(other, &[base], "newer, on another branch"),
        commit_summary(head, &[base], "HEAD"),
        commit_summary(base, &[], "base"),
    ];
    let mut led = GraphBuilder::led_by(head);
    led.append(&commits);
    let own = own_graph_row(&led, 0).unwrap();
    assert_eq!((own.commit_lane, own.color_index), (0, 0));
    assert_eq!(own.edges, [GraphEdge::new(0, 0, 0, Phase::Out)]);
    let line = GraphEdge::new(0, 0, 0, Phase::Through);
    let into = GraphEdge::new(0, 0, 0, Phase::Into);
    let drawn = |index, row_at| commit_graph_row(&led, index, row_at).unwrap().edges;
    assert!(drawn(0, Some(0)).contains(&line));
    assert!(drawn(1, Some(0)).contains(&into));
    assert!(
        !drawn(0, None).contains(&line),
        "a clean tree draws no line"
    );
    assert!(!drawn(1, None).contains(&into));
    assert_eq!(
        drawn(2, None),
        drawn(2, Some(0)),
        "below HEAD nothing changes"
    );

    let mut plain = GraphBuilder::new();
    plain.append(&commits);
    assert_eq!(own_graph_row(&plain, 1).unwrap().commit_lane, 1);
    let joined = commit_graph_row(&plain, 1, Some(1)).unwrap();
    assert!(joined.edges.contains(&GraphEdge::new(1, 1, 1, Phase::Into)));
}
