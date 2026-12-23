//! The History pane's wiring against the fakes: one page at a time and only visible rows,
//! the commit detail, its tabs and its diff, the search box, the History commands and their
//! enablement, the blame window, and the saved splits.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{Entity, Focusable, IntoElement, TestAppContext, VisualTestContext};
use rc_git_core::{
    Blame, BlameRange, BlobDiff, ChangeKind, DiffHunk, DiffLine, DiffLineKind, EntryKind, LineEnd,
    Oid, RefKind, TreeChange,
};
use rc_git_kit::back_forward::{ContentMode, HistoryScope};
use rc_git_kit::browser::{BrowserModel, FileState, HISTORY_PAGE_SIZE};
use rc_git_kit::fake::{FakeRepository, branch, commit_summary, oid};
use rc_git_kit::layout_policy::{
    HISTORY_AUTHOR_WIDTH, HISTORY_COMMIT_FILES_SHARE, HISTORY_DATE_MIN_WIDTH, HISTORY_DETAIL_SHARE,
    HISTORY_DIFF_SHARE,
};
use rc_git_kit::models::FileDiffState;
use rc_git_kit::platform::keys::{
    HISTORY_AUTHOR_COLUMN, HISTORY_COLUMN_SPLIT, HISTORY_COMMIT_SPLIT, HISTORY_DATE_COLUMN,
    HISTORY_SPLIT,
};
use rc_git_kit::platform::settings::MemorySettings;
use rc_git_kit::platform::settings::SettingsStore;
use rc_git_kit::platform::stores::SubviewFrame;
use rc_git_kit::window_geometry::{SplitAxis, split_frames};

use crate::app::Tab;
use crate::diff::{DiffContent, DiffView, RowPrefix};
use crate::history::{DetailTab, HistoryPane, TYPING_PAUSE};
use crate::menus::{SearchCommits, ShowBlame, ShowFileHistory, ShowHistory, ToggleAllBranches};
use crate::tests::support::{
    FEATURE_COMMIT, Harness, MAIN_COMMIT, harness, harness_with, harness_with_worktrees,
    open_settled, repo, wait_until,
};
use crate::window::RepoWindow;

fn commit_oid(index: usize) -> Oid {
    let mut bytes = [0x70; 20];
    bytes[..8].copy_from_slice(&(index as u64).to_be_bytes());
    Oid::from_bytes(&bytes).unwrap()
}

/// [`repo`] with `count` commits under `main`, each the parent of the one before.
fn history_repo(count: usize) -> FakeRepository {
    let repo = repo();
    {
        let mut state = repo.state();
        let mut commits = Vec::with_capacity(count);
        for index in 0..count {
            let parents: Vec<Oid> = (index + 1 < count)
                .then(|| commit_oid(index + 1))
                .into_iter()
                .collect();
            commits.push(commit_summary(
                commit_oid(index),
                &parents,
                &format!("commit {index}"),
            ));
        }
        state.commits.insert(oid(MAIN_COMMIT), commits);
    }
    repo
}

fn only_tab(harness: &Harness, cx: &TestAppContext) -> Tab {
    let windows = harness
        .shell
        .read_with(cx, |shell, _| shell.windows().to_vec());
    assert_eq!(windows.len(), 1, "one window");
    windows[0].clone()
}

fn model(window: &Entity<RepoWindow>, cx: &TestAppContext) -> Entity<BrowserModel> {
    cx.read(|cx| window.read(cx).model().clone())
}

/// Waits for History's rows to load on their blocking thread, then draws them.
fn rows_shown(
    window: &Entity<RepoWindow>,
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
) {
    let model = model(window, cx);
    wait_until(cx, |cx| cx.read(|cx| model.read(cx).history_complete()));
    visual.run_until_parked();
}

/// Opens `/repo/a` over `fake` and shows History.
fn open_history(
    cx: &mut TestAppContext,
    fake: FakeRepository,
) -> (Harness, Entity<RepoWindow>, Tab) {
    let harness = harness(cx, &[("/repo/a", fake)]);
    let window = open_settled(&harness, cx, "/repo/a");
    let tab = only_tab(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    visual.run_until_parked();
    (harness, window, tab)
}

fn modified(path: &str, old: u8, new: u8) -> TreeChange {
    TreeChange {
        kind: ChangeKind::Modified,
        path: path.into(),
        source_path: None,
        old: Some(oid(old)),
        new: Some(oid(new)),
        entry: EntryKind::Blob,
        old_entry: Some(EntryKind::Blob),
    }
}

fn hunks(lines: usize) -> Vec<DiffHunk> {
    let mut diff_lines = Vec::with_capacity(lines);
    for index in 0..lines {
        let kind = match index % 3 {
            0 => DiffLineKind::Context,
            1 => DiffLineKind::Removed,
            _ => DiffLineKind::Added,
        };
        diff_lines.push(DiffLine {
            kind,
            text: format!("line {index}").into(),
            eol: LineEnd::Lf,
        });
    }
    vec![DiffHunk {
        old_start: 1,
        old_lines: 1,
        new_start: 1,
        new_lines: 1,
        lines: diff_lines,
    }]
}

#[gpui::test]
fn history_loads_one_page_and_builds_only_the_rows_on_screen(cx: &mut TestAppContext) {
    let fake = history_repo(HISTORY_PAGE_SIZE * 3);
    let (_harness, window, _tab) = open_history(cx, fake.clone());
    let model = model(&window, cx);
    wait_until(cx, |cx| {
        cx.read(|cx| model.read(cx).history().len()) == HISTORY_PAGE_SIZE
    });
    for _ in 0..3 {
        cx.run_until_parked();
    }
    assert_eq!(
        cx.read(|cx| model.read(cx).history().len()),
        HISTORY_PAGE_SIZE,
        "rows on screen are far from the end, so no second page"
    );
    assert_eq!(fake.state().log_calls, 1, "one page, one read");
    let built = cx.read(|cx| window.read(cx).history().read(cx).built_rows());
    assert!(built > 0, "the list drew rows");
    assert!(
        built < HISTORY_PAGE_SIZE,
        "{built} rows built: only the rows on screen are"
    );
}

#[gpui::test]
fn a_short_history_draws_its_graph_and_asks_for_nothing_more(cx: &mut TestAppContext) {
    let fake = history_repo(3);
    let (_harness, window, _tab) = open_history(cx, fake.clone());
    let model = model(&window, cx);
    wait_until(cx, |cx| cx.read(|cx| model.read(cx).history_complete()));
    cx.run_until_parked();
    assert_eq!(fake.state().log_calls, 1);
    assert_eq!(cx.read(|cx| model.read(cx).graph_rows().len()), 3);
}

/// A three-commit history whose newest commit changes `src/a.rs` (30 diff lines) and
/// `README.md` (3 diff lines).
fn two_file_commit_repo() -> FakeRepository {
    let fake = history_repo(3);
    {
        let mut state = fake.state();
        state.tree_diffs.insert(
            commit_oid(0),
            vec![modified("src/a.rs", 1, 2), modified("README.md", 3, 4)],
        );
        state.blob_diffs.insert(
            (Some(oid(1)), Some(oid(2))),
            BlobDiff::Text { hunks: hunks(30) },
        );
        state.blob_diffs.insert(
            (Some(oid(3)), Some(oid(4))),
            BlobDiff::Text { hunks: hunks(3) },
        );
    }
    fake
}

/// Opens History over `fake` and its newest commit, once the first file's diff has loaded.
fn open_newest_commit(
    cx: &mut TestAppContext,
    fake: FakeRepository,
) -> (Harness, Entity<RepoWindow>, Tab, Entity<HistoryPane>) {
    let (harness, window, tab) = open_history(cx, fake);
    let model = model(&window, cx);
    wait_until(cx, |cx| cx.read(|cx| model.read(cx).history_complete()));
    let first = cx.read(|cx| model.read(cx).history()[0].clone());
    model.update(cx, |model, cx| {
        model.load_commit_changes(first, cx).detach();
    });
    let pane = cx.read(|cx| window.read(cx).history().clone());
    let diff = cx.read(|cx| pane.read(cx).diff().clone());
    wait_until(cx, |cx| {
        cx.read(|cx| matches!(diff.read(cx).content(), DiffContent::Hunks(_)))
    });
    (harness, window, tab, pane)
}

#[gpui::test]
fn an_open_commit_shows_its_files_and_the_first_diff(cx: &mut TestAppContext) {
    let (_harness, _window, _tab, pane) = open_newest_commit(cx, two_file_commit_repo());
    let diff = cx.read(|cx| pane.read(cx).diff().clone());
    pane.update(cx, |pane, cx| pane.set_detail_tab(DetailTab::Changes, cx));
    assert_eq!(
        cx.read(|cx| pane.read(cx).file_labels()),
        ["src", "  a.rs", "README.md"],
        "folders first, every folder open"
    );
    assert_eq!(
        cx.read(|cx| diff.read(cx).row_count()),
        31,
        "a header and 30 lines"
    );
    cx.run_until_parked();
    let built = cx.read(|cx| diff.read(cx).built_rows());
    assert!(built > 0, "the diff drew rows");
    let owner = cx.read(|cx| diff.read(cx).owning_hunk(5).map(|hunk| hunk.lines.len()));
    assert_eq!(owner, Some(30), "every row maps to its hunk");
}

#[gpui::test]
fn a_changed_files_row_is_as_wide_as_its_list_so_a_long_path_is_cut(cx: &mut TestAppContext) {
    let (_harness, _window, tab, pane) = open_newest_commit(cx, two_file_commit_repo());
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    pane.update(&mut visual, |pane, cx| {
        pane.set_detail_tab(DetailTab::Changes, cx);
    });
    visual.run_until_parked();
    let row = width_of(&mut visual, "changed-file");
    let list = width_of(&mut visual, "files-count");
    assert!((row - list).abs() < 1.0, "row {row} in a {list} wide list");
}

#[gpui::test]
fn a_changed_file_click_shows_its_diff_in_the_changes_tab(cx: &mut TestAppContext) {
    let (_harness, window, _tab, pane) = open_newest_commit(cx, two_file_commit_repo());
    assert_eq!(
        cx.read(|cx| pane.read(cx).detail_tab()),
        DetailTab::Commit,
        "a commit opens on its Commit tab"
    );
    let model = model(&window, cx);
    pane.update(cx, |pane, cx| {
        pane.open_file_diff(modified("README.md", 3, 4), cx);
    });
    assert_eq!(cx.read(|cx| pane.read(cx).detail_tab()), DetailTab::Changes);
    wait_until(cx, |cx| {
        cx.read(|cx| match model.read(cx).file_diff() {
            FileDiffState::Loaded(change, _) => change.path == "README.md",
            FileDiffState::Empty
            | FileDiffState::Loading(_)
            | FileDiffState::Submodule(_)
            | FileDiffState::Failed(..) => false,
        })
    });
    let diff = cx.read(|cx| pane.read(cx).diff().clone());
    wait_until(cx, |cx| cx.read(|cx| diff.read(cx).row_count() == 4));
}

#[gpui::test]
fn a_click_on_the_shown_file_keeps_its_diff(cx: &mut TestAppContext) {
    let fake = two_file_commit_repo();
    let (_harness, _window, _tab, pane) = open_newest_commit(cx, fake.clone());
    let reads = fake.state().diff_blobs_calls;
    pane.update(cx, |pane, cx| {
        pane.open_file_diff(modified("src/a.rs", 1, 2), cx);
    });
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| pane.read(cx).detail_tab()), DetailTab::Changes);
    assert_eq!(
        fake.state().diff_blobs_calls,
        reads,
        "the diff on screen is not read again"
    );
}

#[gpui::test]
fn file_tree_shows_the_open_commit_in_the_files_pane(cx: &mut TestAppContext) {
    let fake = two_file_commit_repo();
    fake.state()
        .tree_of
        .insert(commit_oid(0), oid(crate::tests::support::MAIN_TREE));
    let (_harness, window, _tab, pane) = open_newest_commit(cx, fake);
    let model = model(&window, cx);
    let first = cx.read(|cx| model.read(cx).history()[0].oid);
    pane.update(cx, HistoryPane::browse_open_commit);
    wait_until(cx, |cx| {
        cx.read(|cx| {
            window.read(cx).mode() == ContentMode::Files
                && model.read(cx).browsed_commit().map(|commit| commit.oid) == Some(first)
        })
    });
}

#[gpui::test]
fn an_unsized_commit_detail_opens_at_its_share_of_the_pane(cx: &mut TestAppContext) {
    let (_harness, _window, tab, pane) = open_newest_commit(cx, two_file_commit_repo());
    let visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.run_until_parked();
    let column = visual.read(|cx| pane.read(cx).column_split().clone());
    // The state records the list's size only until it is first measured, so read the
    // container, which the detail shares with the list.
    let (container, detail) = visual.read(|cx| {
        let state = column.read(cx);
        (
            f32::from(state.container_size()),
            f32::from(state.sizes()[1]),
        )
    });
    #[expect(clippy::cast_possible_truncation, reason = "a share near 0.7")]
    let share = HISTORY_DETAIL_SHARE as f32;
    let opened = detail / container;
    assert!(
        (opened - share).abs() < 0.02,
        "the detail opened at {opened} of the pane, not {share}"
    );
}

#[gpui::test]
fn an_unsized_commit_tab_opens_its_files_at_their_share(cx: &mut TestAppContext) {
    let (_harness, _window, tab, pane) = open_newest_commit(cx, two_file_commit_repo());
    let visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.run_until_parked();
    let commit = visual.read(|cx| pane.read(cx).commit_split().clone());
    let (container, files) = visual.read(|cx| {
        let state = commit.read(cx);
        (
            f32::from(state.container_size()),
            f32::from(state.sizes()[1]),
        )
    });
    #[expect(clippy::cast_possible_truncation, reason = "a share near 0.45")]
    let share = HISTORY_COMMIT_FILES_SHARE as f32;
    let opened = files / container;
    assert!(
        (opened - share).abs() < 0.02,
        "the files opened at {opened} of the tab, not {share}"
    );
}

#[gpui::test]
fn a_row_prefix_is_built_for_each_row_drawn(cx: &mut TestAppContext) {
    cx.update(gpui_component::init);
    let calls = Rc::new(Cell::new(0usize));
    let counted = Rc::clone(&calls);
    let prefix: RowPrefix = Rc::new(move |_, _, _| {
        counted.set(counted.get() + 1);
        gpui::div().into_any_element()
    });
    let window = cx.add_window(|_, cx| crate::diff::DiffView::new(cx));
    let view = window.root(cx).unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    view.update(&mut visual, |view, cx| {
        view.set_prefix(Some(prefix), cx);
        view.set_content(DiffContent::Hunks(hunks(5_000).into()), cx);
    });
    visual.run_until_parked();
    let built = visual.read(|cx| view.read(cx).built_rows());
    assert!(built > 0 && built < 5_001, "{built} rows built of 5001");
    assert_eq!(calls.get(), built, "one prefix per row built");
    let copied = visual.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.select_all(cx);
            view.selected_text()
        })
    });
    assert!(copied.starts_with("line 0\nline 1\nline 2\n"), "{copied}");
}

fn diff_view_showing(
    lines: usize,
    cx: &mut TestAppContext,
) -> (Entity<DiffView>, VisualTestContext) {
    cx.update(gpui_component::init);
    let window = cx.add_window(|_, cx| DiffView::new(cx));
    let view = window.root(cx).unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    view.update(&mut visual, |view, cx| {
        view.set_content(DiffContent::Hunks(hunks(lines).into()), cx);
    });
    visual.run_until_parked();
    (view, visual)
}

fn left_press(shift: bool) -> gpui::MouseDownEvent {
    gpui::MouseDownEvent {
        button: gpui::MouseButton::Left,
        position: gpui::Point::default(),
        modifiers: gpui::Modifiers {
            shift,
            ..gpui::Modifiers::default()
        },
        click_count: 1,
        first_mouse: false,
    }
}

#[gpui::test]
fn a_shift_press_with_nothing_selected_selects_nothing(cx: &mut TestAppContext) {
    let (view, mut visual) = diff_view_showing(10, cx);
    let copied = visual.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.press(5, &left_press(true), cx);
            view.selected_text()
        })
    });
    assert_eq!(copied, "");
}

#[gpui::test]
fn a_right_click_selects_its_whole_row(cx: &mut TestAppContext) {
    let (view, mut visual) = diff_view_showing(10, cx);
    let copied = visual.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.context_press(3, cx);
            view.selected_text()
        })
    });
    assert_eq!(copied, "line 2");
}

#[gpui::test]
fn a_right_click_inside_the_selection_keeps_it(cx: &mut TestAppContext) {
    let (view, mut visual) = diff_view_showing(10, cx);
    let copied = visual.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.select_all(cx);
            view.context_press(3, cx);
            view.selected_text()
        })
    });
    assert!(copied.starts_with("line 0\nline 1\n"), "{copied}");
}

#[gpui::test]
fn typing_searches_once_typing_pauses(cx: &mut TestAppContext) {
    let fake = history_repo(3);
    let (_harness, window, tab) = open_history(cx, fake);
    let model = model(&window, cx);
    wait_until(cx, |cx| cx.read(|cx| model.read(cx).history_complete()));
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(SearchCommits);
    visual.simulate_input("commit 1");
    visual.run_until_parked();
    assert_eq!(
        visual.read(|cx| model.read(cx).search_filter().cloned()),
        None,
        "nothing searches while typing"
    );
    visual.executor().advance_clock(TYPING_PAUSE);
    visual.run_until_parked();
    wait_until(cx, |cx| {
        cx.read(|cx| model.read(cx).search_filter().is_some() && !model.read(cx).is_searching())
    });
    let filter = cx.read(|cx| model.read(cx).search_filter().cloned());
    assert_eq!(
        filter.and_then(|filter| filter.message),
        Some("commit 1".to_owned())
    );
    assert_eq!(cx.read(|cx| model.read(cx).search_results().len()), 1);
}

#[gpui::test]
fn return_on_a_hex_word_jumps_to_that_revision(cx: &mut TestAppContext) {
    let fake = history_repo(3);
    {
        let mut state = fake.state();
        state.resolves.insert("abc1234".to_owned(), commit_oid(2));
        state.tree_diffs.insert(commit_oid(2), Vec::new());
    }
    let (_harness, window, tab) = open_history(cx, fake);
    let model = model(&window, cx);
    wait_until(cx, |cx| cx.read(|cx| model.read(cx).history_complete()));
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(SearchCommits);
    visual.simulate_input("abc1234");
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    wait_until(cx, |cx| {
        cx.read(|cx| model.read(cx).diff_commit().map(|commit| commit.oid)) == Some(commit_oid(2))
    });
}

#[gpui::test]
fn the_file_commands_follow_the_open_file(cx: &mut TestAppContext) {
    let fake = history_repo(3);
    {
        let mut state = fake.state();
        state.path_histories.insert(
            (oid(MAIN_COMMIT), "README.md".to_owned()),
            vec![commit_summary(commit_oid(1), &[], "readme")],
        );
    }
    let harness = harness(cx, &[("/repo/a", fake)]);
    let window = open_settled(&harness, cx, "/repo/a");
    let tab = only_tab(&harness, cx);
    let model = model(&window, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    let available = |visual: &mut VisualTestContext, action: &dyn gpui::Action| {
        visual.update(|window, cx| window.is_action_available(action, cx))
    };
    assert!(!available(&mut visual, &ShowBlame), "no file, no blame");
    assert!(!available(&mut visual, &ShowFileHistory));
    assert!(
        available(&mut visual, &SearchCommits),
        "⇧⌘F is Find in Repository in Files"
    );
    model.update(&mut visual, |model, cx| {
        model.open_path("README.md", None, cx).detach();
    });
    wait_until(cx, |cx| {
        cx.read(|cx| matches!(model.read(cx).file_state(), FileState::Text(..)))
    });
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.run_until_parked();
    assert!(available(&mut visual, &ShowBlame));
    assert!(available(&mut visual, &ShowFileHistory));
    visual.dispatch_action(ShowFileHistory);
    visual.run_until_parked();
    wait_until(cx, |cx| cx.read(|cx| model.read(cx).history_complete()));
    assert_eq!(cx.read(|cx| window.read(cx).mode()), ContentMode::History);
    assert_eq!(
        cx.read(|cx| model.read(cx).history_scope().clone()),
        HistoryScope::Path("README.md".to_owned())
    );
    assert_eq!(cx.read(|cx| model.read(cx).history().len()), 1);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    assert!(available(&mut visual, &SearchCommits));
}

#[gpui::test]
fn show_blame_opens_the_blame_window_with_its_ranges(cx: &mut TestAppContext) {
    let fake = history_repo(3);
    {
        let mut state = fake.state();
        state.blames.insert(
            "README.md".to_owned(),
            Blame::Ranges(vec![BlameRange {
                commit: commit_oid(1),
                start_line: 1,
                line_count: 3,
                boundary: false,
            }]),
        );
    }
    let harness = harness(cx, &[("/repo/a", fake)]);
    let window = open_settled(&harness, cx, "/repo/a");
    let tab = only_tab(&harness, cx);
    let model = model(&window, cx);
    model.update(cx, |model, cx| {
        model.open_path("README.md", None, cx).detach();
    });
    wait_until(cx, |cx| {
        cx.read(|cx| matches!(model.read(cx).file_state(), FileState::Text(..)))
    });
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.run_until_parked();
    visual.dispatch_action(ShowBlame);
    wait_until(cx, |cx| {
        cx.read(|cx| {
            window
                .read(cx)
                .blame()
                .view()
                .is_some_and(|view| view.read(cx).spans().len() == 1)
        })
    });
    assert_eq!(cx.windows().len(), 2, "blame is a second window");
    model.update(cx, BrowserModel::cancel_blame);
}

#[gpui::test]
fn the_splits_open_at_the_saved_sizes_and_save_a_drag(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    SubviewFrame::save_split(
        &*settings,
        HISTORY_SPLIT,
        &split_frames(SplitAxis::SideBySide, 500.0, 360.0, 700.0),
    )
    .unwrap();
    SubviewFrame::save_split(
        &*settings,
        HISTORY_COMMIT_SPLIT,
        &split_frames(SplitAxis::SideBySide, 400.0, 300.0, 700.0),
    )
    .unwrap();
    SubviewFrame::save_split(
        &*settings,
        HISTORY_COLUMN_SPLIT,
        &split_frames(SplitAxis::Stacked, 300.0, 250.0, 500.0),
    )
    .unwrap();
    let harness = harness_with(cx, &[("/repo/a", history_repo(3))], &settings);
    let window = open_settled(&harness, cx, "/repo/a");
    let tab = only_tab(&harness, cx);
    let pane = cx.read(|cx| window.read(cx).history().clone());
    assert_eq!(
        cx.read(|cx| pane.read(cx).saved_splits()),
        (Some(360.0), Some(300.0), Some(250.0))
    );
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    visual.run_until_parked();
    let model = model(&window, cx);
    wait_until(cx, |cx| cx.read(|cx| model.read(cx).history_complete()));
    let first = cx.read(|cx| model.read(cx).history()[0].clone());
    model.update(cx, |model, cx| {
        model.load_commit_changes(first, cx).detach();
    });
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.run_until_parked();
    let commit_split = visual.read(|cx| pane.read(cx).commit_split().clone());
    let opened = visual.read(|cx| f32::from(commit_split.read(cx).sizes()[1]));
    assert_eq!(
        opened.to_bits(),
        300.0_f32.to_bits(),
        "the Commit tab's files open at the saved width"
    );
    commit_split.update_in(&mut visual, |state, window, cx| {
        state.resize_panel(0, gpui::px(420.), window, cx);
    });
    visual.run_until_parked();
    let saved = SubviewFrame::load_split(&*settings, HISTORY_COMMIT_SPLIT).unwrap();
    let dragged = visual.read(|cx| pane.read(cx).saved_splits().1);
    assert_eq!(
        dragged.map(f64::to_bits),
        Some(saved[1].frame.width.to_bits()),
        "the drag is saved under rc-git.history-commit.v1"
    );
    assert_eq!(saved[0].frame.width.to_bits(), 420.0_f64.to_bits());
    pane.update(&mut visual, |pane, cx| {
        pane.set_detail_tab(DetailTab::Changes, cx);
    });
    visual.run_until_parked();
    let diff_split = visual.read(|cx| pane.read(cx).diff_split().clone());
    diff_split.update_in(&mut visual, |state, window, cx| {
        state.resize_panel(0, gpui::px(520.), window, cx);
    });
    visual.run_until_parked();
    let saved = SubviewFrame::load_split(&*settings, HISTORY_SPLIT).unwrap();
    let dragged = visual.read(|cx| pane.read(cx).saved_splits().0);
    assert_eq!(
        dragged.map(f64::to_bits),
        Some(saved[1].frame.width.to_bits()),
        "the drag is saved under rc-git.history.v6"
    );
    let column = visual.read(|cx| f64::from(f32::from(diff_split.read(cx).sizes()[0])));
    assert_eq!(saved[0].frame.width.to_bits(), column.to_bits());
}

#[gpui::test]
fn an_unsized_changes_tab_opens_its_diff_at_its_share_of_the_tab(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", history_repo(3))]);
    let window = open_settled(&harness, cx, "/repo/a");
    let tab = only_tab(&harness, cx);
    let pane = cx.read(|cx| window.read(cx).history().clone());
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    visual.run_until_parked();
    let model = model(&window, cx);
    wait_until(cx, |cx| cx.read(|cx| model.read(cx).history_complete()));
    let first = cx.read(|cx| model.read(cx).history()[0].clone());
    model.update(cx, |model, cx| {
        model.load_commit_changes(first, cx).detach();
    });
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    pane.update(&mut visual, |pane, cx| {
        pane.set_detail_tab(DetailTab::Changes, cx);
    });
    visual.run_until_parked();
    let tab_width = width_of(&mut visual, "history-changes-split");
    let window_width =
        visual.update(|window, _| f64::from(f32::from(window.viewport_size().width)));
    assert!(
        tab_width < window_width,
        "the sidebar takes part of the window"
    );
    let diff = width_of(&mut visual, "history-diff");
    assert!(
        (diff - tab_width * f64::from(HISTORY_DIFF_SHARE)).abs() < 1.0,
        "diff {diff} of a {tab_width} wide tab"
    );
}

fn width_of(visual: &mut VisualTestContext, selector: &'static str) -> f64 {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    f64::from(f32::from(bounds.size.width))
}

#[gpui::test]
fn the_date_column_opens_fitted_and_a_drag_widens_and_saves_it(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    let harness = harness_with(cx, &[("/repo/a", history_repo(3))], &settings);
    open_settled(&harness, cx, "/repo/a");
    let tab = only_tab(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    visual.run_until_parked();
    let fitted = width_of(&mut visual, "date-column");
    assert!(
        fitted > HISTORY_DATE_MIN_WIDTH,
        "fitted to a date: {fitted}"
    );
    assert_eq!(
        width_of(&mut visual, "author-column").to_bits(),
        HISTORY_AUTHOR_WIDTH.to_bits()
    );
    let handle = visual.debug_bounds("date-column-handle").unwrap().center();
    let to = handle - gpui::point(gpui::px(40.), gpui::px(0.));
    let none = gpui::Modifiers::none();
    visual.simulate_mouse_down(handle, gpui::MouseButton::Left, none);
    visual.simulate_mouse_move(
        handle - gpui::point(gpui::px(10.), gpui::px(0.)),
        gpui::MouseButton::Left,
        none,
    );
    visual.simulate_mouse_move(to, gpui::MouseButton::Left, none);
    visual.simulate_mouse_up(to, gpui::MouseButton::Left, none);
    visual.run_until_parked();
    let dragged = width_of(&mut visual, "date-column");
    assert_eq!(dragged.to_bits(), (fitted + 40.0).to_bits());
    assert_eq!(
        settings.double(HISTORY_DATE_COLUMN).to_bits(),
        dragged.to_bits(),
        "the drag is saved"
    );
    assert_eq!(
        settings.value(HISTORY_AUTHOR_COLUMN),
        None,
        "the author column was not dragged, so it keeps no width"
    );
}

#[gpui::test]
fn zooming_in_widens_the_author_column_and_refits_the_date(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", history_repo(3))]);
    open_settled(&harness, cx, "/repo/a");
    let tab = only_tab(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    visual.run_until_parked();
    let date = width_of(&mut visual, "date-column");
    harness.shell.update(&mut visual, |shell, cx| {
        for _ in 0..10 {
            shell.zoom_in(cx);
        }
    });
    visual.run_until_parked();
    assert_eq!(
        width_of(&mut visual, "author-column").to_bits(),
        (HISTORY_AUTHOR_WIDTH * 2.0).to_bits()
    );
    assert!(width_of(&mut visual, "date-column") > date * 1.5);
}

#[gpui::test]
fn a_click_on_a_column_handle_saves_no_width(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    let harness = harness_with(cx, &[("/repo/a", history_repo(3))], &settings);
    open_settled(&harness, cx, "/repo/a");
    let tab = only_tab(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    visual.run_until_parked();
    let fitted = width_of(&mut visual, "date-column");
    let handle = visual.debug_bounds("date-column-handle").unwrap().center();
    let none = gpui::Modifiers::none();
    visual.simulate_mouse_down(handle, gpui::MouseButton::Left, none);
    visual.simulate_mouse_up(handle, gpui::MouseButton::Left, none);
    visual.run_until_parked();
    assert_eq!(
        width_of(&mut visual, "date-column").to_bits(),
        fitted.to_bits()
    );
    assert_eq!(
        settings.value(HISTORY_DATE_COLUMN),
        None,
        "a click is not a drag, so the column keeps following its fitted width"
    );
}

#[gpui::test]
fn compact_layout_rows_are_20_points_and_follow_the_text_zoom(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", history_repo(3))]);
    let window = open_settled(&harness, cx, "/repo/a");
    let tab = only_tab(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    rows_shown(&window, &mut visual, cx);
    let height = |visual: &mut VisualTestContext| {
        let bounds = visual
            .debug_bounds("commit-header")
            .unwrap_or_else(|| panic!("the commit header is drawn"));
        f32::from(bounds.size.height)
    };
    assert_eq!(
        height(&mut visual).to_bits(),
        28.0_f32.to_bits(),
        "off: today's rows"
    );
    harness
        .shell
        .update(&mut visual, crate::app::Shell::toggle_compact_layout);
    visual.run_until_parked();
    assert_eq!(height(&mut visual).to_bits(), 20.0_f32.to_bits());
    harness.shell.update(&mut visual, |shell, cx| {
        for _ in 0..10 {
            shell.zoom_in(cx);
        }
    });
    visual.run_until_parked();
    assert_eq!(
        height(&mut visual).to_bits(),
        40.0_f32.to_bits(),
        "the row scales with the text"
    );
    harness
        .shell
        .update(&mut visual, crate::app::Shell::toggle_compact_layout);
    visual.run_until_parked();
    assert_eq!(height(&mut visual).to_bits(), 56.0_f32.to_bits());
}

#[gpui::test]
fn compact_layout_moves_the_commit_after_the_author_and_refits_the_date(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", history_repo(3))]);
    let window = open_settled(&harness, cx, "/repo/a");
    let tab = only_tab(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    rows_shown(&window, &mut visual, cx);
    let between = |visual: &mut VisualTestContext| {
        let author = visual.debug_bounds("author-column").unwrap();
        let date = visual.debug_bounds("date-column").unwrap();
        f32::from(date.left() - author.right())
    };
    let gap = f32::from(crate::style::ROW_GAP);
    assert_eq!(
        between(&mut visual).to_bits(),
        gap.to_bits(),
        "off: date follows author"
    );
    let date = width_of(&mut visual, "date-column");
    harness
        .shell
        .update(&mut visual, crate::app::Shell::toggle_compact_layout);
    visual.run_until_parked();
    assert!(
        between(&mut visual) > 72.0,
        "the commit column sits between author and date"
    );
    assert!(
        width_of(&mut visual, "date-column") > date,
        "refitted to the longer compact date"
    );
}

#[gpui::test]
fn compact_layout_slims_the_ref_badges_and_widens_the_column_gaps(cx: &mut TestAppContext) {
    let fake = history_repo(3);
    fake.state().commits.get_mut(&oid(MAIN_COMMIT)).unwrap()[0].oid = oid(MAIN_COMMIT);
    let harness = harness(cx, &[("/repo/a", fake)]);
    let window = open_settled(&harness, cx, "/repo/a");
    let tab = only_tab(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    rows_shown(&window, &mut visual, cx);
    let measure = |visual: &mut VisualTestContext| {
        let badge = visual
            .debug_bounds("ref-badge")
            .unwrap_or_else(|| panic!("the newest commit carries a ref badge"));
        let author = visual.debug_bounds("author-column").unwrap();
        let date = visual.debug_bounds("date-column").unwrap();
        (
            f32::from(badge.size.height),
            f32::from(date.left() - author.right()),
        )
    };
    let (off_badge, off_gap) = measure(&mut visual);
    assert!(off_badge > 14.0, "off: the badge spans the text line");
    assert_eq!(
        off_gap.to_bits(),
        f32::from(crate::style::ROW_GAP).to_bits()
    );
    harness
        .shell
        .update(&mut visual, crate::app::Shell::toggle_compact_layout);
    visual.run_until_parked();
    let (badge, gap) = measure(&mut visual);
    assert_eq!(badge.to_bits(), 14.0_f32.to_bits());
    assert_eq!(
        gap.to_bits(),
        (60.0_f32 + 2.0 * 12.0).to_bits(),
        "the commit column with a 12 point gap on each side"
    );
}

#[gpui::test]
fn compact_layout_narrows_the_commit_column_to_the_system_font_hash(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", history_repo(3))]);
    let window = open_settled(&harness, cx, "/repo/a");
    let tab = only_tab(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    rows_shown(&window, &mut visual, cx);
    assert_eq!(
        width_of(&mut visual, "hash-column").to_bits(),
        72.0_f64.to_bits(),
        "off: the Menlo column"
    );
    harness
        .shell
        .update(&mut visual, crate::app::Shell::toggle_compact_layout);
    visual.run_until_parked();
    assert_eq!(
        width_of(&mut visual, "hash-column").to_bits(),
        60.0_f64.to_bits()
    );
}

#[gpui::test]
fn compact_layout_sets_the_whole_commit_row_in_one_text_size(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", history_repo(3))]);
    let window = open_settled(&harness, cx, "/repo/a");
    let tab = only_tab(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    rows_shown(&window, &mut visual, cx);
    let heights = |visual: &mut VisualTestContext| {
        let title = visual.debug_bounds("commit-title").unwrap().size.height;
        let hash = visual.debug_bounds("hash-column").unwrap().size.height;
        (f32::from(title), f32::from(hash))
    };
    let (title, hash) = heights(&mut visual);
    assert!(title > hash, "off: the title is a size larger");
    harness
        .shell
        .update(&mut visual, crate::app::Shell::toggle_compact_layout);
    visual.run_until_parked();
    let (title, hash) = heights(&mut visual);
    assert_eq!(title.to_bits(), hash.to_bits());
}

#[gpui::test]
fn compact_layout_draws_16_point_initials_inside_the_row(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", history_repo(3))]);
    let window = open_settled(&harness, cx, "/repo/a");
    let tab = only_tab(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    rows_shown(&window, &mut visual, cx);
    assert!(
        visual.debug_bounds("initials").is_none(),
        "off: no initials"
    );
    harness
        .shell
        .update(&mut visual, crate::app::Shell::toggle_compact_layout);
    visual.run_until_parked();
    let square = visual.debug_bounds("initials").unwrap();
    assert_eq!(f32::from(square.size.width).to_bits(), 16.0_f32.to_bits());
    assert_eq!(f32::from(square.size.height).to_bits(), 16.0_f32.to_bits());
}

#[gpui::test]
fn compact_layout_drops_the_row_hover_tint(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", history_repo(3))]);
    let window = open_settled(&harness, cx, "/repo/a");
    let tab = only_tab(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    rows_shown(&window, &mut visual, cx);
    assert!(
        visual.debug_bounds("row-hover").is_some(),
        "off: rows tint under the pointer"
    );
    harness
        .shell
        .update(&mut visual, crate::app::Shell::toggle_compact_layout);
    visual.run_until_parked();
    assert!(visual.debug_bounds("row-hover").is_none());
}

#[gpui::test]
fn compact_layout_fills_the_selected_commit_blue_only_while_the_list_has_focus(
    cx: &mut TestAppContext,
) {
    let harness = harness(cx, &[("/repo/a", history_repo(3))]);
    let window = open_settled(&harness, cx, "/repo/a");
    let tab = only_tab(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    rows_shown(&window, &mut visual, cx);
    let click_first_row = |visual: &mut VisualTestContext| {
        let header = visual.debug_bounds("commit-header").unwrap();
        let row = header.center() + gpui::point(gpui::px(0.), header.size.height);
        visual.simulate_click(row, gpui::Modifiers::none());
        visual.run_until_parked();
    };
    click_first_row(&mut visual);
    assert!(
        visual.debug_bounds("selection-fill").is_none(),
        "off: the selection stays grey"
    );
    harness
        .shell
        .update(&mut visual, crate::app::Shell::toggle_compact_layout);
    visual.run_until_parked();
    click_first_row(&mut visual);
    assert!(
        visual.debug_bounds("selection-fill").is_some(),
        "the clicked row is selected in the focused list"
    );
    visual.dispatch_action(SearchCommits);
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("selection-fill").is_none(),
        "the search field took focus, so the selection turns grey"
    );
}

#[gpui::test]
fn compact_layout_hides_the_search_bar_until_find_and_escape_drops_the_search(
    cx: &mut TestAppContext,
) {
    let harness = harness(cx, &[("/repo/a", history_repo(3))]);
    let window = open_settled(&harness, cx, "/repo/a");
    let tab = only_tab(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("history-search").is_some(),
        "off: the bar is always on"
    );
    harness
        .shell
        .update(&mut visual, crate::app::Shell::toggle_compact_layout);
    visual.run_until_parked();
    assert!(visual.debug_bounds("history-search").is_none());
    visual.dispatch_action(crate::menus::Find);
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("history-search").is_some(),
        "Find shows it"
    );
    visual.simulate_input("fix");
    visual.executor().advance_clock(TYPING_PAUSE);
    visual.run_until_parked();
    let model = model(&window, cx);
    wait_until(cx, |cx| {
        cx.read(|cx| model.read(cx).search_filter().is_some() && !model.read(cx).is_searching())
    });
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    assert!(visual.debug_bounds("history-search").is_none());
    assert!(
        cx.read(|cx| model.read(cx).search_filter().is_none()),
        "Escape drops the search with the bar"
    );
    visual.dispatch_action(SearchCommits);
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("history-search").is_some(),
        "Search Commits shows it too"
    );
}

#[gpui::test]
fn compact_layout_draws_message_and_author_as_one_segmented_control(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", history_repo(3))]);
    open_settled(&harness, cx, "/repo/a");
    let tab = only_tab(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("search-scope").is_none(),
        "off: two buttons"
    );
    harness
        .shell
        .update(&mut visual, crate::app::Shell::toggle_compact_layout);
    visual.dispatch_action(SearchCommits);
    visual.run_until_parked();
    let switch = visual
        .debug_bounds("search-scope")
        .unwrap_or_else(|| panic!("the segmented control is drawn"));
    assert_eq!(
        f32::from(switch.size.width).to_bits(),
        (2.0_f32 * 64.0 + 3.0 * 2.0).to_bits(),
        "two equal segments inside a 2 point track"
    );
}

#[gpui::test]
fn compact_layout_keeps_the_search_bar_while_a_search_filters_the_list(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", history_repo(3))]);
    let window = open_settled(&harness, cx, "/repo/a");
    let tab = only_tab(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    visual.run_until_parked();
    let bar = visual.debug_bounds("history-search").unwrap();
    let field = gpui::point(bar.left() + gpui::px(40.), bar.center().y);
    visual.simulate_click(field, gpui::Modifiers::none());
    visual.run_until_parked();
    visual.simulate_input("fix");
    visual.executor().advance_clock(TYPING_PAUSE);
    visual.run_until_parked();
    let model = model(&window, cx);
    wait_until(cx, |cx| {
        cx.read(|cx| model.read(cx).search_filter().is_some() && !model.read(cx).is_searching())
    });
    harness
        .shell
        .update(&mut visual, crate::app::Shell::toggle_compact_layout);
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("history-search").is_some(),
        "a search typed in the classic layout keeps its bar"
    );
}

#[gpui::test]
fn compact_layout_header_line_dates_the_commit_and_links_its_pull_request(cx: &mut TestAppContext) {
    let fake = two_file_commit_repo();
    {
        let mut state = fake.state();
        let commits = state.commits.get_mut(&oid(MAIN_COMMIT)).unwrap();
        commits[0].title = "commit 0 (#61)".to_owned();
    }
    let (harness, window, tab, pane) = open_newest_commit(cx, fake);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    pane.update(&mut visual, |pane, cx| {
        pane.set_detail_tab(DetailTab::Changes, cx);
        pane.set_pull_requests_linked(true, cx);
    });
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("summary-date").is_none(),
        "off: no date"
    );
    assert!(visual.debug_bounds("summary-pull-request").is_none());
    harness
        .shell
        .update(&mut visual, crate::app::Shell::toggle_compact_layout);
    visual.run_until_parked();
    assert!(visual.debug_bounds("summary-date").is_some());
    let link = visual.debug_bounds("summary-pull-request").unwrap();
    visual.simulate_click(link.center(), gpui::Modifiers::none());
    visual.run_until_parked();
    let opened: Vec<u64> = visual.read(|cx| {
        window
            .read(cx)
            .pull_requests()
            .read(cx)
            .tabs()
            .iter()
            .map(rc_git_kit::pull_requests::state::DetailState::number)
            .collect()
    });
    assert_eq!(opened, [61]);
    pane.update(&mut visual, |pane, cx| {
        pane.set_pull_requests_linked(false, cx);
    });
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("summary-pull-request").is_none(),
        "no link without pull requests to open"
    );
}

#[gpui::test]
fn compact_layout_draws_change_letters_in_colored_squares(cx: &mut TestAppContext) {
    let (harness, _window, tab, pane) = open_newest_commit(cx, two_file_commit_repo());
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    pane.update(&mut visual, |pane, cx| {
        pane.set_detail_tab(DetailTab::Changes, cx);
    });
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("status-square").is_none(),
        "off: plain letters"
    );
    harness
        .shell
        .update(&mut visual, crate::app::Shell::toggle_compact_layout);
    visual.run_until_parked();
    let square = visual.debug_bounds("status-square").unwrap();
    assert_eq!(square.size.width, square.size.height);
}

#[gpui::test]
fn change_kinds_take_the_theme_green_yellow_red_and_blue(cx: &mut TestAppContext) {
    let _harness = harness(cx, &[]);
    cx.update(|cx| {
        use gpui_component::ActiveTheme;
        let theme = cx.theme().clone();
        let color = |kind| crate::status::change_color(kind, cx);
        assert_eq!(color(ChangeKind::Added), theme.green);
        assert_eq!(color(ChangeKind::Modified), theme.yellow);
        assert_eq!(color(ChangeKind::Deleted), theme.red);
        assert_eq!(color(ChangeKind::Renamed), theme.blue);
    });
}

fn history_titles(model: &Entity<BrowserModel>, cx: &TestAppContext) -> Vec<String> {
    cx.read(|cx| {
        model
            .read(cx)
            .history()
            .iter()
            .map(|commit| commit.title.clone())
            .collect()
    })
}

#[gpui::test]
fn all_branches_lists_a_second_branch_until_the_sidebar_hides_it(cx: &mut TestAppContext) {
    let fake = history_repo(3);
    fake.state().commits.insert(
        oid(FEATURE_COMMIT),
        vec![commit_summary(oid(FEATURE_COMMIT), &[], "feature 0")],
    );
    let settings = Arc::new(MemorySettings::new());
    let harness = harness_with(cx, &[("/repo/a", fake.clone())], &settings);
    let window = open_settled(&harness, cx, "/repo/a");
    let model = model(&window, cx);
    let tab = only_tab(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ToggleAllBranches);
    visual.run_until_parked();
    assert_eq!(
        cx.read(|cx| window.read(cx).mode()),
        ContentMode::History,
        "turning it on from Files opens History"
    );
    assert!(cx.read(|cx| harness.shell.read(cx).menu_state(cx).all_branches));
    wait_until(cx, |cx| {
        history_titles(&model, cx).contains(&"feature 0".to_owned())
    });
    assert_eq!(history_titles(&model, cx).len(), 4);

    let refs = cx.read(|cx| window.read(cx).refs().clone());
    refs.update(cx, |refs, cx| refs.toggle_hidden(1, cx));
    wait_until(cx, |cx| {
        cx.read(|cx| model.read(cx).history_complete()) && history_titles(&model, cx).len() == 3
    });
    assert!(!history_titles(&model, cx).contains(&"feature 0".to_owned()));

    let harness = harness_with(cx, &[("/repo/a", fake)], &settings);
    let reopened = open_settled(&harness, cx, "/repo/a");
    assert!(
        cx.read(|cx| reopened.read(cx).shows_all_branches(cx)),
        "the switch survives a relaunch"
    );
}

#[gpui::test]
fn all_branches_follows_a_switch_in_another_tab_of_the_same_repository(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    let harness = harness_with_worktrees(
        cx,
        &[("/repo/a", repo()), ("/repo/b", repo())],
        &[("/repo/a-wt", "/repo/a")],
        &settings,
    );
    let main = open_settled(&harness, cx, "/repo/a");
    let linked = open_settled(&harness, cx, "/repo/a-wt");
    let other = open_settled(&harness, cx, "/repo/b");
    let shows = |window: &Entity<RepoWindow>, cx: &TestAppContext| {
        cx.read(|cx| window.read(cx).shows_all_branches(cx))
    };
    let main_tab = harness.shell.read_with(cx, |shell, _| {
        shell
            .windows()
            .iter()
            .find(|tab| tab.view == main)
            .cloned()
            .unwrap_or_else(|| panic!("{} tabs", shell.windows().len()))
    });
    let mut visual = VisualTestContext::from_window(main_tab.handle.into(), cx);

    visual.dispatch_action(ToggleAllBranches);
    visual.run_until_parked();
    assert!(shows(&main, cx));
    assert!(shows(&linked, cx), "the other worktree's tab follows");
    assert!(
        !shows(&other, cx),
        "another repository keeps its own switch"
    );
    assert_eq!(
        cx.read(|cx| linked.read(cx).mode()),
        ContentMode::Files,
        "only the tab that switched opens History"
    );

    visual.dispatch_action(ToggleAllBranches);
    visual.run_until_parked();
    assert!(!shows(&linked, cx), "turning it off follows too");
}

fn side_by_side_view(
    compact_layout: bool,
    lines: usize,
    cx: &mut TestAppContext,
) -> (Entity<DiffView>, VisualTestContext) {
    cx.update(|cx| {
        cx.set_global(crate::style::CompactLayout(compact_layout));
        cx.set_global(crate::diff::SideBySideDiff(true));
    });
    diff_view_showing(lines, cx)
}

#[gpui::test]
fn side_by_side_pairs_the_rows_and_builds_only_the_ones_on_screen(cx: &mut TestAppContext) {
    let (view, visual) = side_by_side_view(true, 5_000, cx);
    let (pairs, built) = visual.read(|cx| {
        let view = view.read(cx);
        (view.side_row_count(), view.built_rows())
    });
    assert_eq!(
        pairs,
        Some(1 + 1_667 * 2),
        "a header, then each context row and each removed and added pair"
    );
    assert!(built > 0 && built < 3_336, "{built} rows built");
}

#[gpui::test]
fn side_by_side_waits_for_the_compact_layout(cx: &mut TestAppContext) {
    let (view, visual) = side_by_side_view(false, 10, cx);
    assert_eq!(visual.read(|cx| view.read(cx).side_row_count()), None);
}

#[gpui::test]
fn a_side_by_side_header_press_names_its_hunk_and_selects_nothing(cx: &mut TestAppContext) {
    let (view, mut visual) = side_by_side_view(true, 4, cx);
    let events = Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = Rc::clone(&events);
    visual.update(|_, cx| {
        cx.subscribe(&view, move |_, event: &crate::diff::DiffViewEvent, _| {
            seen.borrow_mut().push(*event);
        })
        .detach();
    });
    let copied = visual.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.press(0, &left_press(false), cx);
            view.select_all(cx);
            view.selected_text()
        })
    });
    assert_eq!(copied, "");
    assert_eq!(
        *events.borrow(),
        [
            crate::diff::DiffViewEvent::RowClicked { row: 0, hunk: 0 },
            crate::diff::DiffViewEvent::HeaderClicked { hunk: 0 },
        ]
    );
}

struct LabelAboveDiff {
    diff: Entity<DiffView>,
}

impl gpui::Render for LabelAboveDiff {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        use gpui::{ParentElement as _, Styled as _};
        gpui::div()
            .size_full()
            .flex()
            .flex_col()
            .child(gpui_base::TextSelectionLayer)
            .child(
                gpui::div()
                    .w(gpui::px(240.))
                    .h(gpui::px(32.))
                    .child(gpui_base::SelectableText::new("label", "alpha beta")),
            )
            .child(gpui::div().flex_1().child(self.diff.clone()))
    }
}

#[gpui::test]
fn a_shift_press_on_a_side_row_drops_a_label_selection(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.set_global(crate::style::CompactLayout(true));
        cx.set_global(crate::diff::SideBySideDiff(true));
    });
    let window = cx.add_window(|_, cx| {
        let diff = gpui::AppContext::new(cx, DiffView::new);
        LabelAboveDiff { diff }
    });
    let host = window.root(cx).unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let diff = visual.read(|cx| host.read(cx).diff.clone());
    diff.update(&mut visual, |view, cx| {
        view.set_content(DiffContent::Hunks(hunks(4).into()), cx);
    });
    visual.run_until_parked();
    let pressed = Rc::new(Cell::new(false));
    let seen = Rc::clone(&pressed);
    visual.update(|_, cx| {
        cx.subscribe(&diff, move |_, _: &crate::diff::DiffViewEvent, _| {
            seen.set(true);
        })
        .detach();
    });
    let none = gpui::Modifiers::none();
    let left = gpui::MouseButton::Left;
    visual.simulate_mouse_down(gpui::point(gpui::px(1.), gpui::px(12.)), left, none);
    visual.simulate_mouse_move(gpui::point(gpui::px(220.), gpui::px(12.)), Some(left), none);
    visual.simulate_mouse_up(gpui::point(gpui::px(220.), gpui::px(12.)), left, none);
    let selected = visual.update(|window, cx| {
        let _ = window.draw(cx);
        gpui_base::TextSelection::has_selection(window, cx)
    });
    assert!(selected, "the label text is selected");
    let shift = gpui::Modifiers::shift();
    visual.simulate_mouse_down(gpui::point(gpui::px(100.), gpui::px(60.)), left, shift);
    visual.simulate_mouse_up(gpui::point(gpui::px(100.), gpui::px(60.)), left, shift);
    assert!(pressed.get(), "the press lands on a side row");
    let selected = visual.update(gpui_base::TextSelection::has_selection);
    assert!(!selected, "a shift press on a side row drops it");
}

#[gpui::test]
fn switching_unified_and_side_by_side_keeps_the_top_line(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(crate::style::CompactLayout(true));
        cx.set_global(crate::diff::SideBySideDiff(false));
    });
    let (view, mut visual) = diff_view_showing(5_000, cx);
    let redraw = |side: bool, visual: &mut VisualTestContext| {
        visual.update(|window, cx| {
            cx.set_global(crate::diff::SideBySideDiff(side));
            window.refresh();
        });
        visual.run_until_parked();
        visual.update(|window, _| window.refresh());
        visual.run_until_parked();
    };
    visual.update(|_, cx| view.read(cx).row_scroll().scroll_to_row(301));
    redraw(false, &mut visual);
    assert_eq!(visual.read(|cx| view.read(cx).row_scroll().top_row()), 301);

    redraw(true, &mut visual);
    assert_eq!(
        visual.read(|cx| view.read(cx).side_top_row()),
        201,
        "context line 300 pairs into side row 201"
    );

    visual.update(|_, cx| view.read(cx).scroll_side_to(402));
    redraw(true, &mut visual);
    assert_eq!(visual.read(|cx| view.read(cx).side_top_row()), 402);

    redraw(false, &mut visual);
    assert_eq!(
        visual.read(|cx| view.read(cx).row_scroll().top_row()),
        602,
        "side row 402 starts with removed line 601"
    );
}

#[gpui::test]
fn compact_layout_home_end_page_keys_move_and_return_browses_the_commit(cx: &mut TestAppContext) {
    let fake = history_repo(60);
    fake.state()
        .tree_of
        .insert(commit_oid(0), oid(crate::tests::support::MAIN_TREE));
    let harness = harness(cx, &[("/repo/a", fake)]);
    let window = open_settled(&harness, cx, "/repo/a");
    let tab = only_tab(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    harness
        .shell
        .update(&mut visual, crate::app::Shell::toggle_compact_layout);
    visual.dispatch_action(ShowHistory);
    rows_shown(&window, &mut visual, cx);
    let model = model(&window, cx);
    let loaded = cx.read(|cx| model.read(cx).history().len());
    let open = |visual: &mut VisualTestContext| {
        visual.read(|cx| {
            let history = model.read(cx).history();
            let oid = model.read(cx).diff_commit()?.oid;
            history.iter().position(|commit| commit.oid == oid)
        })
    };
    let pane = cx.read(|cx| window.read(cx).history().clone());
    visual.update(|window, cx| window.focus(&pane.focus_handle(cx), cx));
    let press = |visual: &mut VisualTestContext, key: &str| {
        visual.simulate_keystrokes(key);
        visual.run_until_parked();
    };
    press(&mut visual, "end");
    assert_eq!(
        open(&mut visual),
        Some(loaded - 1),
        "End: the last loaded row"
    );
    press(&mut visual, "home");
    assert_eq!(open(&mut visual), Some(0), "Home: the first row");
    press(&mut visual, "pagedown");
    let paged = open(&mut visual).unwrap();
    assert!(paged > 1, "Page Down moves a screen, not a row: {paged}");
    press(&mut visual, "pageup");
    assert_eq!(open(&mut visual), Some(0));
    press(&mut visual, "enter");
    wait_until(cx, |cx| {
        cx.read(|cx| window.read(cx).mode() == ContentMode::Files)
    });
}

#[gpui::test]
fn compact_layout_joins_a_branch_and_its_remote_into_one_badge(cx: &mut TestAppContext) {
    let fake = history_repo(3);
    {
        let mut state = fake.state();
        state.commits.get_mut(&oid(MAIN_COMMIT)).unwrap()[0].oid = oid(MAIN_COMMIT);
        for name in ["origin/HEAD", "origin/main"] {
            state
                .listing
                .refs
                .push(branch(name, oid(MAIN_COMMIT), RefKind::RemoteBranch));
        }
    }
    let harness = harness(cx, &[("/repo/a", fake)]);
    let window = open_settled(&harness, cx, "/repo/a");
    let tab = only_tab(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    rows_shown(&window, &mut visual, cx);
    assert!(
        visual.debug_bounds("ref-badge-cloud").is_none(),
        "off: every ref has its own badge"
    );
    harness
        .shell
        .update(&mut visual, crate::app::Shell::toggle_compact_layout);
    visual.run_until_parked();
    let cloud = visual
        .debug_bounds("ref-badge-cloud")
        .unwrap_or_else(|| panic!("main's badge has the cloud"));
    let tag = visual.debug_bounds("ref-badge").unwrap();
    assert!(
        cloud.right() < tag.left(),
        "v1 is the last badge, after main's"
    );
    let gap = f32::from(tag.left() - cloud.right());
    let inset = f32::from(crate::style::COMPACT_BADGE_INSET + crate::style::COMPACT_BADGE_GAP);
    assert_eq!(
        gap.to_bits(),
        inset.to_bits(),
        "no origin badge between them"
    );
}
