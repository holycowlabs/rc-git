//! The compact layout's Uncommitted Changes row in History over the fakes: it shows over `HEAD`
//! on a dirty tree, opens the working tree's files and diff in the detail, gives way to a
//! commit, and reads nothing while the layout is off.

use std::sync::Arc;

use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use rc_git_core::{
    BlobDiff, CommitFilter, DiffHunk, DiffLine, DiffLineKind, EntryKind, LineEnd, Oid, StatusEntry,
    StatusReport, WorktreeStatus,
};
use rc_git_kit::change_tree::ChangeGrouping;
use rc_git_kit::fake::{CallGate, FakeRepository, commit_summary, oid};
use rc_git_kit::platform::settings::MemorySettings;
use rc_git_kit::platform::stores::CompactLayoutPreference;

use crate::diff::DiffContent;
use crate::history::{DetailTab, HistoryPane};
use crate::menus::{ShowChanges, ShowFiles, ShowHistory};
use crate::tests::support::{Harness, MAIN_COMMIT, harness_with, repo, wait_until};
use crate::window::RepoWindow;

const PATH: &str = "/nonexistent-rc-git-uncommitted";

fn commit_oid(index: u8) -> Oid {
    oid(0x80 + index)
}

fn entry(path: &str, status: WorktreeStatus) -> StatusEntry {
    StatusEntry {
        path: path.into(),
        kind: EntryKind::Blob,
        status,
        oid: (status != WorktreeStatus::Untracked).then(|| oid(0x60)),
        size: 1,
    }
}

fn hunk() -> DiffHunk {
    let line = |kind, text: &str| DiffLine {
        kind,
        text: text.into(),
        eol: LineEnd::Lf,
    };
    DiffHunk {
        old_start: 1,
        old_lines: 1,
        new_start: 1,
        new_lines: 1,
        lines: vec![
            line(DiffLineKind::Removed, "old"),
            line(DiffLineKind::Added, "new"),
        ],
    }
}

/// Two commits under `main`, `HEAD` on the newer, and two changed files on disk.
fn dirty_repo() -> FakeRepository {
    let repo = repo();
    {
        let mut state = repo.state();
        state.work_dir = Some(PATH.into());
        state.commits.insert(
            oid(MAIN_COMMIT),
            vec![
                commit_summary(oid(MAIN_COMMIT), &[commit_oid(1)], "newer"),
                commit_summary(commit_oid(1), &[], "older"),
            ],
        );
        state.status_report = StatusReport {
            entries: vec![
                entry("a.txt", WorktreeStatus::Modified),
                entry("b.txt", WorktreeStatus::Untracked),
            ],
            scanned: 2,
            ..StatusReport::default()
        };
        state.worktree_diffs.insert(
            "a.txt".to_owned(),
            BlobDiff::Text {
                hunks: vec![hunk()],
            },
        );
    }
    repo
}

fn open_history(
    cx: &mut TestAppContext,
    fake: FakeRepository,
    compact: bool,
) -> (Harness, Entity<RepoWindow>, Entity<HistoryPane>) {
    let settings = Arc::new(MemorySettings::new());
    if compact {
        CompactLayoutPreference::new(settings.clone())
            .toggle()
            .unwrap();
    }
    let harness = harness_with(cx, &[(PATH, fake)], &settings);
    let id = harness.shell.update(cx, |shell, cx| shell.open(PATH, cx));
    assert!(id.is_some(), "{PATH} opens");
    let window = harness
        .shell
        .read_with(cx, |shell, _| shell.windows()[0].view.clone());
    wait_until(cx, |cx| {
        cx.read(|cx| window.read(cx).model().read(cx).head().is_some())
    });
    let handle = harness
        .shell
        .read_with(cx, |shell, _| shell.windows()[0].handle);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    visual.run_until_parked();
    let pane = cx.read(|cx| window.read(cx).history().clone());
    (harness, window, pane)
}

fn open_row(cx: &mut TestAppContext, pane: &Entity<HistoryPane>) {
    wait_until(cx, |cx| count(pane, cx).is_some());
    pane.update(cx, HistoryPane::open_worktree);
    cx.run_until_parked();
    assert!(cx.read(|cx| pane.read(cx).worktree_open()));
}

fn changes_model(
    cx: &TestAppContext,
    window: &Entity<RepoWindow>,
) -> Entity<rc_git_kit::changes::ChangesModel> {
    cx.read(|cx| {
        window
            .read(cx)
            .changes()
            .expect("a work tree")
            .model
            .clone()
    })
}

fn count(pane: &Entity<HistoryPane>, cx: &TestAppContext) -> Option<String> {
    cx.read(|cx| pane.read(cx).uncommitted_count(cx))
}

#[gpui::test]
fn the_row_counts_the_changes_over_head_and_opens_them(cx: &mut TestAppContext) {
    let (_harness, _window, pane) = open_history(cx, dirty_repo(), true);
    wait_until(cx, |cx| count(&pane, cx).is_some());
    assert_eq!(count(&pane, cx).as_deref(), Some("2"));
    pane.update(cx, HistoryPane::open_worktree);
    let diff = cx.read(|cx| pane.read(cx).diff().clone());
    wait_until(cx, |cx| {
        cx.read(|cx| matches!(diff.read(cx).content(), DiffContent::Hunks(_)))
    });
    assert!(cx.read(|cx| pane.read(cx).worktree_open()));
    assert_eq!(
        cx.read(|cx| pane.read(cx).file_labels()),
        ["a.txt", "b.txt"]
    );
    assert_eq!(
        cx.read(|cx| diff.read(cx).row_count()),
        3,
        "a header and 2 lines"
    );
}

#[gpui::test]
fn the_open_row_heads_its_files_with_one_bar(cx: &mut TestAppContext) {
    let (harness, _window, pane) = open_history(cx, dirty_repo(), true);
    open_row(cx, &pane);
    let handle = harness
        .shell
        .read_with(cx, |shell, _| shell.windows()[0].handle);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("type-chip").is_some(),
        "the row shows its file types"
    );
    let types = visual.read(|cx| pane.read(cx).uncommitted_types(cx));
    assert_eq!(types.chips, vec![("txt".to_owned(), 2)]);
    assert_eq!(types.more, 0);
    let bar = visual
        .debug_bounds("uncommitted-bar")
        .unwrap_or_else(|| panic!("the open row draws its bar"));
    assert_eq!(f32::from(bar.size.height).to_bits(), 44.0_f32.to_bits());
    assert!(
        visual.debug_bounds("files-count").is_none(),
        "no second bar over the files"
    );
}

#[gpui::test]
fn the_open_rows_files_and_diff_fill_the_detail_under_its_bar(cx: &mut TestAppContext) {
    let (harness, _window, pane) = open_history(cx, dirty_repo(), true);
    open_row(cx, &pane);
    let handle = harness
        .shell
        .read_with(cx, |shell, _| shell.windows()[0].handle);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    let bar = visual
        .debug_bounds("uncommitted-bar")
        .unwrap_or_else(|| panic!("the open row draws its bar"));
    let split = visual
        .debug_bounds("history-changes-split")
        .unwrap_or_else(|| panic!("the open row draws its files and diff"));
    assert!(
        split.size.height > bar.size.height * 2.,
        "files and diff take the detail's height, got {:?} under a {:?} bar",
        split.size.height,
        bar.size.height
    );
}

#[gpui::test]
fn opening_a_commit_closes_the_uncommitted_changes(cx: &mut TestAppContext) {
    let (_harness, window, pane) = open_history(cx, dirty_repo(), true);
    wait_until(cx, |cx| count(&pane, cx).is_some());
    pane.update(cx, HistoryPane::open_worktree);
    let model = cx.read(|cx| window.read(cx).model().clone());
    let older = cx.read(|cx| model.read(cx).history()[1].clone());
    model.update(cx, |model, cx| {
        model.load_commit_changes(older, cx).detach();
    });
    cx.run_until_parked();
    assert!(!cx.read(|cx| pane.read(cx).worktree_open()));
    assert_eq!(count(&pane, cx).as_deref(), Some("2"), "the row stays");
}

#[gpui::test]
fn without_the_compact_layout_history_scans_nothing_and_shows_no_row(cx: &mut TestAppContext) {
    let fake = dirty_repo();
    let (_harness, _window, pane) = open_history(cx, fake.clone(), false);
    cx.run_until_parked();
    assert_eq!(count(&pane, cx), None);
    assert_eq!(fake.state().status_calls, 0, "History reads no status");
}

#[gpui::test]
fn the_row_tops_the_list_before_heads_commit_is_loaded(cx: &mut TestAppContext) {
    let fake = dirty_repo();
    fake.state().commits.insert(
        oid(MAIN_COMMIT),
        vec![commit_summary(commit_oid(1), &[], "older")],
    );
    let (_harness, _window, pane) = open_history(cx, fake, true);
    wait_until(cx, |cx| count(&pane, cx).is_some());
    assert_eq!(cx.read(|cx| pane.read(cx).uncommitted_at(cx)), Some(0));
}

#[gpui::test]
fn turning_the_compact_layout_off_closes_the_uncommitted_changes(cx: &mut TestAppContext) {
    let (_harness, window, pane) = open_history(cx, dirty_repo(), true);
    open_row(cx, &pane);
    let changes = changes_model(cx, &window);
    let shown = cx.read(|cx| changes.read(cx).grouping());
    let other = ChangeGrouping::ALL
        .into_iter()
        .find(|grouping| *grouping != shown)
        .unwrap();
    changes
        .update(cx, |changes, cx| changes.set_grouping(other, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(cx.read(|cx| pane.read(cx).worktree_open()));
    cx.update(|cx| cx.set_global(crate::style::CompactLayout(false)));
    window.update(cx, |window, cx| window.set_compact_layout(false, cx));
    cx.run_until_parked();
    assert!(!cx.read(|cx| pane.read(cx).worktree_open()));
}

#[gpui::test]
fn a_search_closes_the_uncommitted_changes(cx: &mut TestAppContext) {
    let (_harness, window, pane) = open_history(cx, dirty_repo(), true);
    open_row(cx, &pane);
    let model = cx.read(|cx| window.read(cx).model().clone());
    let filter = CommitFilter {
        message: Some("newer".into()),
        ..CommitFilter::default()
    };
    model.update(cx, |model, cx| model.search(filter, cx).detach());
    cx.run_until_parked();
    assert!(!cx.read(|cx| pane.read(cx).worktree_open()));
}

#[gpui::test]
fn a_scan_stopped_by_leaving_history_keeps_the_uncommitted_changes_open(cx: &mut TestAppContext) {
    let fake = dirty_repo();
    let (harness, window, pane) = open_history(cx, fake.clone(), true);
    open_row(cx, &pane);
    let gate = Arc::new(CallGate::new());
    fake.state().status_gate = Some(gate.clone());
    let changes = changes_model(cx, &window);
    changes.update(cx, |changes, cx| changes.refresh(cx).detach());
    cx.run_until_parked();
    assert!(gate.wait_until_arrived(), "the rescan starts");
    let handle = harness
        .shell
        .read_with(cx, |shell, _| shell.windows()[0].handle);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.dispatch_action(ShowFiles);
    visual.run_until_parked();
    assert!(
        cx.read(|cx| pane.read(cx).worktree_open()),
        "hidden mid-scan"
    );
    gate.open();
    visual.dispatch_action(ShowHistory);
    visual.run_until_parked();
    wait_until(cx, |cx| count(&pane, cx).is_some());
    assert!(
        cx.read(|cx| pane.read(cx).worktree_open()),
        "back on History"
    );
}

#[gpui::test]
fn the_uncommitted_changes_leave_the_detail_tab_as_it_was(cx: &mut TestAppContext) {
    let (_harness, window, pane) = open_history(cx, dirty_repo(), true);
    pane.update(cx, |pane, cx| pane.set_detail_tab(DetailTab::Commit, cx));
    open_row(cx, &pane);
    let model = cx.read(|cx| window.read(cx).model().clone());
    let older = cx.read(|cx| model.read(cx).history()[1].clone());
    model.update(cx, |model, cx| {
        model.load_commit_changes(older, cx).detach();
    });
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| pane.read(cx).detail_tab()), DetailTab::Commit);
}

#[gpui::test]
fn a_shown_file_gone_from_a_rescan_gives_way_to_the_first_left(cx: &mut TestAppContext) {
    let fake = dirty_repo();
    let (_harness, window, pane) = open_history(cx, fake.clone(), true);
    open_row(cx, &pane);
    let changes = changes_model(cx, &window);
    assert_eq!(
        cx.read(|cx| changes.read(cx).selected_path().map(str::to_owned)),
        Some("a.txt".to_owned())
    );
    fake.state().status_report.entries.remove(0);
    changes.update(cx, |changes, cx| changes.refresh(cx).detach());
    wait_until(cx, |cx| {
        cx.read(|cx| {
            changes
                .read(cx)
                .status_state()
                .listed_entries()
                .map(<[_]>::len)
        }) == Some(1)
    });
    assert!(cx.read(|cx| pane.read(cx).worktree_open()));
    assert_eq!(
        cx.read(|cx| changes.read(cx).selected_path().map(str::to_owned)),
        Some("b.txt".to_owned())
    );
}

#[gpui::test]
fn an_open_row_picks_no_file_for_the_changes_view(cx: &mut TestAppContext) {
    let fake = dirty_repo();
    let (harness, window, pane) = open_history(cx, fake.clone(), true);
    open_row(cx, &pane);
    let changes = changes_model(cx, &window);
    let handle = harness
        .shell
        .read_with(cx, |shell, _| shell.windows()[0].handle);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.dispatch_action(ShowChanges);
    visual.run_until_parked();
    fake.state().status_report.entries.remove(0);
    changes.update(cx, |changes, cx| changes.refresh(cx).detach());
    wait_until(cx, |cx| {
        cx.read(|cx| {
            changes
                .read(cx)
                .status_state()
                .listed_entries()
                .map(<[_]>::len)
        }) == Some(1)
    });
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| changes.read(cx).selected_path().map(str::to_owned)),
        None,
        "Changes keeps its own empty pick"
    );
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    visual.run_until_parked();
    assert_eq!(
        cx.read(|cx| changes.read(cx).selected_path().map(str::to_owned)),
        Some("b.txt".to_owned()),
        "back in History the open row picks the first file left"
    );
}

#[gpui::test]
fn the_arrow_keys_move_between_the_row_and_heads_commit(cx: &mut TestAppContext) {
    let (harness, window, pane) = open_history(cx, dirty_repo(), true);
    open_row(cx, &pane);
    let model = cx.read(|cx| window.read(cx).model().clone());
    let handle = harness
        .shell
        .read_with(cx, |shell, _| shell.windows()[0].handle);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.update(|window, cx| window.focus(&pane.focus_handle(cx), cx));
    visual.simulate_keystrokes("down");
    visual.run_until_parked();
    assert!(!visual.read(|cx| pane.read(cx).worktree_open()));
    assert_eq!(
        visual.read(|cx| model.read(cx).diff_commit().map(|commit| commit.oid)),
        Some(oid(MAIN_COMMIT))
    );
    visual.simulate_keystrokes("up");
    visual.run_until_parked();
    assert!(visual.read(|cx| pane.read(cx).worktree_open()));
}

#[gpui::test]
fn the_row_tops_the_list_over_a_newer_branchs_commit(cx: &mut TestAppContext) {
    let fake = dirty_repo();
    fake.state().commits.insert(
        oid(MAIN_COMMIT),
        vec![
            commit_summary(commit_oid(9), &[oid(MAIN_COMMIT)], "on a newer branch"),
            commit_summary(oid(MAIN_COMMIT), &[commit_oid(1)], "newer"),
            commit_summary(commit_oid(1), &[], "older"),
        ],
    );
    let (harness, window, pane) = open_history(cx, fake, true);
    wait_until(cx, |cx| count(&pane, cx).is_some());
    assert_eq!(cx.read(|cx| pane.read(cx).uncommitted_at(cx)), Some(0));
    let model = cx.read(|cx| window.read(cx).model().clone());
    let handle = harness
        .shell
        .read_with(cx, |shell, _| shell.windows()[0].handle);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.update(|window, cx| window.focus(&pane.focus_handle(cx), cx));
    let open = |visual: &mut VisualTestContext| {
        visual.read(|cx| model.read(cx).diff_commit().map(|commit| commit.oid))
    };
    visual.simulate_keystrokes("down");
    visual.run_until_parked();
    assert!(
        visual.read(|cx| pane.read(cx).worktree_open()),
        "the first row is the uncommitted changes"
    );
    visual.simulate_keystrokes("down");
    visual.run_until_parked();
    assert_eq!(open(&mut visual), Some(commit_oid(9)));
    visual.simulate_keystrokes("down");
    visual.run_until_parked();
    assert_eq!(open(&mut visual), Some(oid(MAIN_COMMIT)));
}

#[gpui::test]
fn the_arrow_keys_start_from_the_open_row_while_a_scan_hides_it(cx: &mut TestAppContext) {
    let fake = dirty_repo();
    fake.state().commits.insert(
        oid(MAIN_COMMIT),
        vec![
            commit_summary(commit_oid(9), &[oid(MAIN_COMMIT)], "on a newer branch"),
            commit_summary(oid(MAIN_COMMIT), &[commit_oid(1)], "newer"),
            commit_summary(commit_oid(1), &[], "older"),
        ],
    );
    let (harness, window, pane) = open_history(cx, fake.clone(), true);
    open_row(cx, &pane);
    let gate = Arc::new(CallGate::new());
    fake.state().status_gate = Some(gate.clone());
    let handle = harness
        .shell
        .read_with(cx, |shell, _| shell.windows()[0].handle);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    let changes = changes_model(cx, &window);
    changes.update(cx, |changes, cx| changes.refresh(cx).detach());
    cx.run_until_parked();
    assert!(gate.wait_until_arrived(), "the rescan starts");
    for visible in [false, true] {
        changes.update(&mut visual, |changes, cx| {
            changes.set_visible(visible, cx).detach();
        });
        visual.run_until_parked();
    }
    assert_eq!(cx.read(|cx| pane.read(cx).uncommitted_at(cx)), None);
    assert!(cx.read(|cx| pane.read(cx).worktree_open()));
    let model = cx.read(|cx| window.read(cx).model().clone());
    visual.update(|window, cx| window.focus(&pane.focus_handle(cx), cx));
    visual.simulate_keystrokes("down");
    visual.run_until_parked();
    assert_eq!(
        visual.read(|cx| model.read(cx).diff_commit().map(|commit| commit.oid)),
        Some(commit_oid(9)),
        "down from the hidden row opens the commit under it"
    );
    gate.open();
}
