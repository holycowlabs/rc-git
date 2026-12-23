//! The shell's wiring against the fakes: opening, the ref list and picker, the lazy tree, the
//! hidden-files and wrap-lines toggles, modes, back and forward, and the tab restore.

use std::sync::Arc;

use gpui::{Entity, TestAppContext, VisualTestContext};
use gpui_component::ActiveTheme as _;
use gpui_component::tree::TreeEvent;
use rc_git_core::RefKind;
use rc_git_kit::back_forward::{ContentMode, Direction};
use rc_git_kit::browser::FileState;
use rc_git_kit::fake::{branch, oid};
use rc_git_kit::file_tree::ViewKind;
use rc_git_kit::layout_policy::SIDEBAR_MINIMUM_WIDTH;
use rc_git_kit::platform::keys::MAIN_SPLIT;
use rc_git_kit::platform::settings::MemorySettings;
use rc_git_kit::platform::stores::{
    CompactLayoutPreference, DefaultScreenPreference, SettingsTabStore, SharedSettings,
    SideBySideDiffPreference, SubviewFrame, TextZoomPreference, WorktreeStateStore,
    WrapLinesPreference,
};
use rc_git_kit::tabs::OpenTabs;
use rc_git_kit::text_zoom::TextZoom;
use rc_git_kit::window_geometry::sidebar_frames;

use crate::app::{Shell, Tab};
use crate::diff::SideBySideDiff;
use crate::list_rows::WrapLines;
use crate::menus::{ShowHistory, ToggleFullScreen, ToggleSideBySideDiff, ToggleSidebar};
use crate::sidebar::refs::RefListEvent;
use crate::style::CompactLayout;
use crate::tests::support::{
    FEATURE_COMMIT, Harness, harness, harness_identified, harness_with, open_settled, repo,
    wait_until,
};
use crate::window::{RepoWindow, SidebarLayout};

fn only_window(harness: &Harness, cx: &TestAppContext) -> Tab {
    let windows = harness
        .shell
        .read_with(cx, |shell, _| shell.windows().to_vec());
    assert_eq!(windows.len(), 1, "one window");
    windows[0].clone()
}

fn root_labels(window: &Entity<RepoWindow>, cx: &TestAppContext) -> Vec<String> {
    cx.read(|cx| {
        let tree = window.read(cx).sidebar().read(cx).tree().clone();
        let model = window.read(cx).model().clone();
        let tree = tree.read(cx);
        let model = model.read(cx);
        tree.file_tree()
            .view(&|row| model.is_visible(row))
            .into_iter()
            .map(|node| node.label)
            .collect()
    })
}

fn stops(harness: &Harness, cx: &TestAppContext) -> usize {
    harness
        .shell
        .read_with(cx, |shell, _| shell.navigator().list().stops().len())
}

#[gpui::test]
fn opening_a_repository_shows_its_refs(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", repo())]);
    let window = open_settled(&harness, cx, "/repo/a");
    let labels = cx.read(|cx| window.read(cx).refs().read(cx).labels());
    assert_eq!(
        labels,
        ["# Branches", "feature", "main", "# Tags", "v1"],
        "a bare repository has no Working Tree row"
    );
    let banner = cx.read(|cx| window.read(cx).sidebar().read(cx).banner(cx));
    assert_eq!(banner.title, "main");
    assert_eq!(root_labels(&window, cx), ["src", "README.md"]);
}

fn nested_repo() -> rc_git_kit::fake::FakeRepository {
    let repo = repo();
    repo.state().listing.refs.extend([
        branch("feat/a", oid(FEATURE_COMMIT), RefKind::LocalBranch),
        branch("origin/feat/a", oid(FEATURE_COMMIT), RefKind::RemoteBranch),
    ]);
    repo
}

fn ref_labels(window: &Entity<RepoWindow>, cx: &TestAppContext) -> Vec<String> {
    cx.read(|cx| window.read(cx).refs().read(cx).labels())
}

#[gpui::test]
fn the_sidebar_lists_refs_as_a_folder_tree_that_collapses_and_hides(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    let harness = harness_with(cx, &[("/repo/a", nested_repo())], &settings);
    let window = open_settled(&harness, cx, "/repo/a");
    assert_eq!(
        ref_labels(&window, cx),
        [
            "# Branches",
            "feat",
            "  a",
            "feature",
            "main",
            "# Remotes",
            "origin",
            "  feat",
            "    a",
            "# Tags",
            "v1"
        ]
    );
    let refs = cx.read(|cx| window.read(cx).refs().clone());
    refs.update(cx, |refs, cx| {
        refs.pick(1, cx);
        refs.toggle_hidden(3, cx);
    });
    let changed = [
        "# Branches",
        "feat +",
        "feature",
        "main (hidden)",
        "# Remotes",
        "origin",
        "  feat",
        "    a",
        "# Tags",
        "v1",
    ];
    assert_eq!(ref_labels(&window, cx), changed);

    let harness = harness_with(cx, &[("/repo/a", nested_repo())], &settings);
    let reopened = open_settled(&harness, cx, "/repo/a");
    assert_eq!(
        ref_labels(&reopened, cx),
        changed,
        "the state survives a relaunch"
    );
}

#[gpui::test]
fn the_sidebar_tree_keeps_its_folders_while_filtered_and_its_ref_under_a_collapse(
    cx: &mut TestAppContext,
) {
    let harness = harness_with(
        cx,
        &[("/repo/a", nested_repo())],
        &Arc::new(MemorySettings::new()),
    );
    let window = open_settled(&harness, cx, "/repo/a");
    let tab = only_window(&harness, cx);
    let refs = cx.read(|cx| window.read(cx).refs().clone());
    refs.update(cx, |refs, cx| refs.pick(2, cx));
    let browsed = |cx: &TestAppContext| {
        cx.read(|cx| {
            let model = window.read(cx).model().read(cx);
            model.selected_ref().map(|entry| entry.short_name.clone())
        })
    };
    wait_until(cx, |cx| browsed(cx).as_deref() == Some("feat/a"));
    refs.update(cx, |refs, cx| refs.pick(1, cx));
    assert_eq!(ref_labels(&window, cx)[1], "feat +");

    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.update(|window_ref, cx| {
        window.update(cx, |view, cx| {
            view.switch_mode(ContentMode::History, cx);
            view.choose_ref(window_ref, cx);
        });
    });
    visual.simulate_keystrokes("down");
    cx.run_until_parked();
    assert_eq!(
        browsed(cx).as_deref(),
        Some("feat/a"),
        "no row to start from, so the arrow browses nothing"
    );

    visual.simulate_input("feat");
    let filtered = ref_labels(&window, cx);
    refs.update(cx, |refs, cx| refs.pick(1, cx));
    assert_eq!(
        ref_labels(&window, cx),
        filtered,
        "a folder click does nothing while filtered"
    );
    visual.simulate_keystrokes("escape");
    assert_eq!(
        ref_labels(&window, cx)[1],
        "feat +",
        "the saved collapse is unchanged"
    );
}

#[gpui::test]
fn a_second_open_of_the_same_repository_reuses_its_tab(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", repo())]);
    open_settled(&harness, cx, "/repo/a");
    harness
        .shell
        .update(cx, |shell, cx| shell.open("/repo/a/", cx));
    cx.run_until_parked();
    only_window(&harness, cx);
}

#[gpui::test]
fn a_path_that_does_not_open_opens_no_tab(cx: &mut TestAppContext) {
    let harness = harness(cx, &[]);
    let opened = harness
        .shell
        .update(cx, |shell, cx| shell.open("/nowhere", cx));
    assert_eq!(opened, None);
    let count = harness
        .shell
        .read_with(cx, |shell, _| shell.windows().len());
    assert_eq!(count, 0);
}

#[gpui::test]
fn picking_a_ref_in_the_picker_loads_its_tree(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", repo())]);
    let window = open_settled(&harness, cx, "/repo/a");
    let tab = only_window(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.update(|window_ref, cx| {
        window.update(cx, |view, cx| view.choose_ref(window_ref, cx));
    });
    let picker = cx.read(|cx| window.read(cx).picker().cloned());
    let picker = picker.unwrap_or_else(|| panic!("⌘B opens the picker in Files"));
    picker.update(cx, |_, cx| {
        cx.emit(RefListEvent::Picked(branch(
            "feature",
            oid(FEATURE_COMMIT),
            RefKind::LocalBranch,
        )));
    });
    wait_until(cx, |cx| root_labels(&window, cx) == ["feature.txt"]);
    assert!(
        cx.read(|cx| window.read(cx).picker().is_none()),
        "a pick closes it"
    );
}

#[gpui::test]
fn the_picker_stays_shut_in_changes(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", repo())]);
    let window = open_settled(&harness, cx, "/repo/a");
    let tab = only_window(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.update(|window_ref, cx| {
        window.update(cx, |view, cx| {
            view.set_mode(ContentMode::Changes, cx);
            view.choose_ref(window_ref, cx);
        });
    });
    assert!(cx.read(|cx| window.read(cx).picker().is_none()));
}

#[gpui::test]
fn expanding_a_folder_reads_one_tree_once(cx: &mut TestAppContext) {
    let repo = repo();
    let harness = harness(cx, &[("/repo/a", repo.clone())]);
    let window = open_settled(&harness, cx, "/repo/a");
    let tree = cx.read(|cx| window.read(cx).sidebar().read(cx).tree().clone());
    let state = cx.read(|cx| tree.read(cx).tree_state().clone());
    let before = repo.state().tree_entry_calls;
    state.update(cx, |_, cx| cx.emit(TreeEvent::Expanded("1".into())));
    let children = |cx: &TestAppContext| {
        cx.read(|cx| {
            let model = window.read(cx).model().read(cx);
            let view = tree.read(cx).file_tree().view(&|row| model.is_visible(row));
            match &view[0].kind {
                ViewKind::Folder { children, .. } => children
                    .iter()
                    .map(|child| child.label.clone())
                    .collect::<Vec<_>>(),
                ViewKind::Leaf(_) | ViewKind::Placeholder => Vec::new(),
            }
        })
    };
    wait_until(cx, |cx| children(cx) == ["main.rs"]);
    assert_eq!(repo.state().tree_entry_calls, before + 1);
    state.update(cx, |_, cx| {
        cx.emit(TreeEvent::Collapsed("1".into()));
        cx.emit(TreeEvent::Expanded("1".into()));
    });
    cx.run_until_parked();
    assert_eq!(
        repo.state().tree_entry_calls,
        before + 1,
        "a folder read once is not read again"
    );
}

#[gpui::test]
fn the_hidden_files_toggle_refilters_without_a_read(cx: &mut TestAppContext) {
    let repo = repo();
    let harness = harness(cx, &[("/repo/a", repo.clone())]);
    let window = open_settled(&harness, cx, "/repo/a");
    let reads = repo.state().tree_entry_calls;
    harness.shell.update(cx, Shell::toggle_hidden_files);
    cx.run_until_parked();
    assert_eq!(root_labels(&window, cx), [".git", "src", "README.md"]);
    harness.shell.update(cx, Shell::toggle_hidden_files);
    cx.run_until_parked();
    assert_eq!(root_labels(&window, cx), ["src", "README.md"]);
    assert_eq!(repo.state().tree_entry_calls, reads);
}

#[gpui::test]
fn the_wrap_lines_toggle_starts_from_the_saved_choice_and_flips_every_diff(
    cx: &mut TestAppContext,
) {
    let settings = Arc::new(MemorySettings::new());
    WrapLinesPreference::new(settings.clone())
        .set(false)
        .unwrap();
    let harness = harness_with(cx, &[], &settings);
    let wraps = |cx: &TestAppContext| {
        cx.read(|cx| {
            (
                WrapLines::on(cx),
                harness.shell.read(cx).menu_state(cx).wraps_lines,
            )
        })
    };
    assert_eq!(
        wraps(cx),
        (false, false),
        "the saved choice turned the default off, before any toggle"
    );
    harness.shell.update(cx, Shell::toggle_wrap_lines);
    assert_eq!(wraps(cx), (true, true));
    assert!(WrapLinesPreference::new(settings.clone()).wraps(), "saved");
    harness.shell.update(cx, Shell::toggle_wrap_lines);
    assert_eq!(wraps(cx), (false, false));
}

#[gpui::test]
fn the_compact_layout_toggle_flips_back_when_saving_fails(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    let harness = harness_with(cx, &[], &settings);
    settings.fail_writes(true);
    let on = |cx: &TestAppContext| {
        cx.read(|cx| {
            (
                CompactLayout::on(cx),
                harness.shell.read(cx).menu_state(cx).compact_layout,
            )
        })
    };
    harness.shell.update(cx, Shell::toggle_compact_layout);
    assert_eq!(on(cx), (true, true));
    harness.shell.update(cx, Shell::toggle_compact_layout);
    assert_eq!(on(cx), (false, false));
}

#[gpui::test]
fn the_compact_layout_toggle_starts_off_and_flips_the_checkmark_and_the_saved_choice(
    cx: &mut TestAppContext,
) {
    let settings = Arc::new(MemorySettings::new());
    let harness = harness_with(cx, &[], &settings);
    let on = |cx: &TestAppContext| {
        cx.read(|cx| {
            (
                CompactLayout::on(cx),
                harness.shell.read(cx).menu_state(cx).compact_layout,
            )
        })
    };
    assert_eq!(on(cx), (false, false));
    harness.shell.update(cx, Shell::toggle_compact_layout);
    assert_eq!(on(cx), (true, true));
    assert!(CompactLayoutPreference::new(settings.clone()).on(), "saved");
    harness.shell.update(cx, Shell::toggle_compact_layout);
    assert_eq!(on(cx), (false, false));
}

#[gpui::test]
fn the_side_by_side_toggle_waits_for_the_compact_layout_and_saves_the_choice(
    cx: &mut TestAppContext,
) {
    let settings = Arc::new(MemorySettings::new());
    let harness = harness_with(cx, &[], &settings);
    let side = |cx: &TestAppContext| {
        cx.read(|cx| {
            (
                SideBySideDiff::on(cx),
                harness.shell.read(cx).menu_state(cx).side_by_side_diff,
            )
        })
    };
    assert_eq!(side(cx), (false, false));
    harness.shell.update(cx, Shell::toggle_side_by_side_diff);
    assert_eq!(
        side(cx),
        (false, false),
        "nothing while Compact Layout is off"
    );
    harness.shell.update(cx, Shell::toggle_compact_layout);
    harness.shell.update(cx, Shell::toggle_side_by_side_diff);
    assert_eq!(side(cx), (true, true));
    assert!(
        SideBySideDiffPreference::new(settings.clone()).on(),
        "saved"
    );
    harness.shell.update(cx, Shell::toggle_compact_layout);
    assert_eq!(
        side(cx),
        (false, true),
        "kept, but drawn only in Compact Layout"
    );
}

#[gpui::test]
fn the_side_by_side_command_is_grey_until_the_compact_layout_is_on(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", repo())]);
    open_settled(&harness, cx, "/repo/a");
    let tab = only_window(&harness, cx);
    let available = |cx: &mut TestAppContext| {
        sized(&tab, 900., cx).update(|window, cx| {
            window.is_action_available(&ToggleSideBySideDiff, cx)
                || cx.is_action_available(&ToggleSideBySideDiff)
        })
    };
    assert!(!available(cx));
    harness.shell.update(cx, Shell::toggle_compact_layout);
    assert!(available(cx));
    sized(&tab, 900., cx).dispatch_action(ToggleSideBySideDiff);
    cx.run_until_parked();
    assert!(cx.read(SideBySideDiff::on));
    harness.shell.update(cx, Shell::toggle_compact_layout);
    assert!(!available(cx));
}

#[gpui::test]
fn the_side_by_side_toggle_flips_back_when_saving_fails(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    let harness = harness_with(cx, &[], &settings);
    harness.shell.update(cx, Shell::toggle_compact_layout);
    settings.fail_writes(true);
    let side = |cx: &TestAppContext| {
        cx.read(|cx| {
            (
                SideBySideDiff::on(cx),
                harness.shell.read(cx).menu_state(cx).side_by_side_diff,
            )
        })
    };
    harness.shell.update(cx, Shell::toggle_side_by_side_diff);
    assert_eq!(side(cx), (true, true));
    harness.shell.update(cx, Shell::toggle_side_by_side_diff);
    assert_eq!(side(cx), (false, false));
}

#[gpui::test]
fn text_zoom_starts_from_the_saved_level_and_steps_the_rem_of_every_window(
    cx: &mut TestAppContext,
) {
    let settings = Arc::new(MemorySettings::new());
    let saved = TextZoom::ACTUAL_SIZE.zoomed_in();
    TextZoomPreference::new(settings.clone())
        .set(saved)
        .unwrap();
    let harness = harness_with(cx, &[], &settings);
    let rem = |cx: &TestAppContext| cx.read(|cx| f32::from(cx.theme().font_size));
    assert!((rem(cx) - 16. * 1.1).abs() < 1e-3, "{}", rem(cx));
    harness.shell.update(cx, Shell::zoom_in);
    assert!((rem(cx) - 16. * 1.2).abs() < 1e-3, "{}", rem(cx));
    assert_eq!(
        TextZoomPreference::new(settings.clone()).zoom().percent(),
        120,
        "saved"
    );
    harness.shell.update(cx, Shell::zoom_out);
    harness.shell.update(cx, Shell::zoom_out);
    assert!((rem(cx) - 16.).abs() < 1e-3, "{}", rem(cx));
    harness.shell.update(cx, Shell::zoom_in);
    harness.shell.update(cx, Shell::actual_size);
    assert!((rem(cx) - 16.).abs() < 1e-3, "{}", rem(cx));
    assert_eq!(
        TextZoomPreference::new(settings).zoom(),
        TextZoom::ACTUAL_SIZE
    );
}

#[gpui::test]
fn a_text_zoom_that_cannot_save_still_zooms(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    let harness = harness_with(cx, &[], &settings);
    settings.fail_writes(true);
    harness.shell.update(cx, Shell::zoom_in);
    harness.shell.update(cx, Shell::zoom_in);
    let rem = cx.read(|cx| f32::from(cx.theme().font_size));
    assert!((rem - 16. * 1.2).abs() < 1e-3, "{rem}");
}

#[gpui::test]
fn diff_lines_wrap_until_the_user_turns_it_off(cx: &mut TestAppContext) {
    let harness = harness(cx, &[]);
    let wraps = cx.read(|cx| {
        (
            WrapLines::on(cx),
            harness.shell.read(cx).menu_state(cx).wraps_lines,
        )
    });
    assert_eq!(wraps, (true, true));
}

#[gpui::test]
fn selecting_a_file_row_opens_one_blob(cx: &mut TestAppContext) {
    let repo = repo();
    let harness = harness(cx, &[("/repo/a", repo.clone())]);
    let window = open_settled(&harness, cx, "/repo/a");
    let tree = cx.read(|cx| window.read(cx).sidebar().read(cx).tree().clone());
    let state = cx.read(|cx| tree.read(cx).tree_state().clone());
    let before = repo.state().read_blob_calls;
    state.update(cx, |state, cx| {
        let index = state.index_of(&"2".into());
        state.set_selected_index(index, cx);
    });
    wait_until(cx, |cx| {
        cx.read(|cx| {
            matches!(
                window.read(cx).model().read(cx).file_state(),
                FileState::Text(..)
            )
        })
    });
    assert_eq!(repo.state().read_blob_calls, before + 1);
    let preview = cx.read(|cx| window.read(cx).pane().read(cx).preview().cloned());
    assert!(preview.is_some(), "README.md shows as the markdown preview");
}

#[gpui::test]
fn a_mode_switch_from_the_menu_is_one_stop_and_back_returns(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", repo())]);
    let window = open_settled(&harness, cx, "/repo/a");
    let tab = only_window(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.update(|window_ref, _| window_ref.activate_window());
    visual.run_until_parked();
    let start = stops(&harness, cx);
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    visual.run_until_parked();
    assert_eq!(cx.read(|cx| window.read(cx).mode()), ContentMode::History);
    assert_eq!(stops(&harness, cx), start + 1, "one click, one stop");
    harness
        .shell
        .update(cx, |shell, cx| shell.go(Direction::Back, cx));
    wait_until(cx, |cx| {
        cx.read(|cx| window.read(cx).mode()) == ContentMode::Files
    });
    assert_eq!(
        stops(&harness, cx),
        start + 1,
        "a step back records nothing"
    );
}

#[gpui::test]
fn the_restore_reopens_saved_tabs_in_order_and_names_the_failures(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    let saved = vec![
        "/repo/a".to_owned(),
        "/repo/b".to_owned(),
        "/tmp/rc-git-gone".to_owned(),
        "/repo/c".to_owned(),
    ];
    OpenTabs::new(SettingsTabStore::new(settings.clone())).save(&saved, 1);
    let harness = harness_with(
        cx,
        &[
            ("/repo/a", repo()),
            ("/repo/b", repo()),
            ("/repo/c", repo()),
        ],
        &settings,
    );
    harness.shell.update(cx, Shell::restore_tabs);
    cx.run_until_parked();
    let paths: Vec<String> = cx.read(|cx| {
        harness
            .shell
            .read(cx)
            .windows()
            .iter()
            .filter_map(|tab| tab.view.read(cx).shown().map(|shown| shown.path.clone()))
            .collect()
    });
    assert_eq!(paths, ["/repo/a", "/repo/b", "/repo/c"]);
    let tabs = OpenTabs::new(SettingsTabStore::new(settings));
    assert_eq!(
        tabs.paths(),
        ["/repo/a", "/repo/b", "/repo/c"],
        "a repository gone from a mounted folder is dropped"
    );
    assert_eq!(tabs.selected_index(), 1);
    let notices: Vec<bool> = cx.read(|cx| {
        harness
            .shell
            .read(cx)
            .windows()
            .iter()
            .map(|tab| tab.view.read(cx).notice().is_some())
            .collect()
    });
    assert_eq!(
        notices,
        [false, true, false],
        "the selected tab names the failure"
    );
}

#[gpui::test]
fn a_restored_tab_opens_on_the_pane_it_was_last_on(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    let saved = vec![
        "/repo/a".to_owned(),
        "/repo/b".to_owned(),
        "/repo/c".to_owned(),
    ];
    OpenTabs::new(SettingsTabStore::new(settings.clone())).save(&saved, 0);
    let shared: SharedSettings = settings.clone();
    WorktreeStateStore::new(Arc::clone(&shared), "/repo/b")
        .save_screen(ContentMode::History)
        .unwrap();
    WorktreeStateStore::new(Arc::clone(&shared), "/repo/c")
        .save_screen(ContentMode::Changes)
        .unwrap();
    let harness = harness_with(
        cx,
        &[
            ("/repo/a", repo()),
            ("/repo/b", repo()),
            ("/repo/c", repo()),
        ],
        &settings,
    );
    harness.shell.update(cx, Shell::restore_tabs);
    cx.run_until_parked();
    let tabs = cx.read(|cx| harness.shell.read(cx).windows().to_vec());
    let modes: Vec<ContentMode> =
        cx.read(|cx| tabs.iter().map(|tab| tab.view.read(cx).mode()).collect());
    assert_eq!(
        modes,
        [ContentMode::Files, ContentMode::History, ContentMode::Files],
        "nothing saved opens Files; Changes needs a working tree"
    );
    tabs[0]
        .view
        .update(cx, |view, cx| view.switch_mode(ContentMode::History, cx));
    assert_eq!(
        WorktreeStateStore::new(shared, "/repo/a").screen(),
        Some(ContentMode::History),
        "a pane switch is remembered for the next open"
    );
}

#[gpui::test]
fn opening_a_repository_again_shows_the_pane_it_was_last_on(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    let shared: SharedSettings = settings.clone();
    WorktreeStateStore::new(shared, "/repo/a")
        .save_screen(ContentMode::History)
        .unwrap();
    let harness = harness_with(cx, &[("/repo/a", repo())], &settings);
    let window = open_settled(&harness, cx, "/repo/a");
    assert_eq!(cx.read(|cx| window.read(cx).mode()), ContentMode::History);
}

#[gpui::test]
fn a_tab_with_no_remembered_pane_opens_on_the_default_screen(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    let shared: SharedSettings = settings.clone();
    DefaultScreenPreference::new(Arc::clone(&shared))
        .set(ContentMode::History)
        .unwrap();
    WorktreeStateStore::new(Arc::clone(&shared), "/repo/b")
        .save_screen(ContentMode::Files)
        .unwrap();
    let harness = harness_with(cx, &[("/repo/a", repo()), ("/repo/b", repo())], &settings);
    let fresh = open_settled(&harness, cx, "/repo/a");
    let remembered = open_settled(&harness, cx, "/repo/b");
    assert_eq!(cx.read(|cx| fresh.read(cx).mode()), ContentMode::History);
    assert_eq!(
        cx.read(|cx| remembered.read(cx).mode()),
        ContentMode::Files,
        "the remembered pane wins over the default"
    );
    assert_eq!(
        WorktreeStateStore::new(shared, "/repo/a").screen(),
        None,
        "opening on the default is not remembered, so the tab follows a later change"
    );
}

#[gpui::test]
fn a_restore_with_nothing_saved_opens_one_empty_tab(cx: &mut TestAppContext) {
    let harness = harness(cx, &[]);
    harness.shell.update(cx, Shell::restore_tabs);
    cx.run_until_parked();
    let tab = only_window(&harness, cx);
    assert!(cx.read(|cx| tab.view.read(cx).shown().is_none()));
}

#[gpui::test]
fn a_narrow_window_collapses_the_sidebar_and_widening_reopens_it(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", repo())]);
    open_settled(&harness, cx, "/repo/a");
    let tab = only_window(&harness, cx);
    sized(&tab, 900., cx);
    assert!(!sidebar_collapsed(&tab, cx));
    sized(&tab, 559., cx);
    assert!(sidebar_collapsed(&tab, cx), "below the sidebar threshold");
    sized(&tab, 900., cx);
    assert!(
        !sidebar_collapsed(&tab, cx),
        "the policy re-opens what it closed"
    );
}

#[gpui::test]
fn the_sidebar_keeps_its_width_when_the_window_widens(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", repo())]);
    open_settled(&harness, cx, "/repo/a");
    let tab = only_window(&harness, cx);
    let width = |cx: &TestAppContext| {
        cx.read(|cx| tab.view.read(cx).sidebar_split_width(cx))
            .expect("the sidebar is laid out")
    };
    let minimum = crate::style::points(SIDEBAR_MINIMUM_WIDTH);
    sized(&tab, 700., cx);
    assert_eq!(
        width(cx),
        minimum,
        "a new sidebar opens at its minimum width"
    );
    sized(&tab, 1600., cx);
    assert_eq!(
        width(cx),
        minimum,
        "a wider window widens the content, not the sidebar"
    );
}

/// `tab`'s window `width` wide, settled, to toggle the sidebar in or read its collapse.
fn sized(tab: &Tab, width: f32, cx: &mut TestAppContext) -> VisualTestContext {
    let visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.simulate_resize(gpui::size(gpui::px(width), gpui::px(600.)));
    visual.run_until_parked();
    visual
}

fn sidebar_collapsed(tab: &Tab, cx: &TestAppContext) -> bool {
    cx.read(|cx| tab.view.read(cx).layout().collapsed())
}

#[test]
fn a_loaded_sidebar_keeps_its_saved_width_and_opens_even_when_saved_closed() {
    let settings = Arc::new(MemorySettings::new());
    let frames = sidebar_frames(300.0, true, 1000.0, 700.0);
    SubviewFrame::save_split(&*settings, MAIN_SPLIT, &frames).expect("saves");
    let layout = SidebarLayout::load(settings);
    assert!(!layout.collapsed());
    assert!((layout.width() - 300.0).abs() < f64::EPSILON);
}

#[gpui::test]
fn a_new_window_opens_its_sidebar_after_another_window_closed_its_own(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", repo()), ("/repo/b", repo())]);
    open_settled(&harness, cx, "/repo/a");
    let first = only_window(&harness, cx);
    sized(&first, 900., cx).dispatch_action(ToggleSidebar);
    cx.run_until_parked();
    assert!(sidebar_collapsed(&first, cx), "closed by hand");
    open_settled(&harness, cx, "/repo/b");
    let windows = harness
        .shell
        .read_with(cx, |shell, _| shell.windows().to_vec());
    let second = windows.last().expect("b has a window").clone();
    sized(&second, 900., cx);
    assert!(
        !sidebar_collapsed(&second, cx),
        "the saved collapse is not carried into a new window"
    );
}

#[gpui::test]
fn the_view_menu_titles_follow_the_sidebar_and_full_screen(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", repo())]);
    open_settled(&harness, cx, "/repo/a");
    let tab = only_window(&harness, cx);
    let shown = |title: &str, cx: &TestAppContext| {
        cx.read(gpui::App::get_menus)
            .expect("a menu bar")
            .iter()
            .flat_map(|menu| &menu.items)
            .any(|item| matches!(item, gpui::OwnedMenuItem::Action { name, .. } if name == title))
    };
    sized(&tab, 900., cx);
    assert!(shown("Hide Sidebar", cx));
    sized(&tab, 900., cx).dispatch_action(ToggleSidebar);
    cx.run_until_parked();
    assert!(shown("Show Sidebar", cx) && !shown("Hide Sidebar", cx));
    sized(&tab, 900., cx).dispatch_action(ToggleSidebar);
    cx.run_until_parked();
    sized(&tab, 500., cx);
    assert!(shown("Show Sidebar", cx), "the narrow window closed it");

    assert!(shown("Enter Full Screen", cx));
    sized(&tab, 900., cx).dispatch_action(ToggleFullScreen);
    sized(&tab, 1200., cx);
    assert!(shown("Exit Full Screen", cx) && !shown("Enter Full Screen", cx));
    sized(&tab, 1200., cx).dispatch_action(ToggleFullScreen);
    sized(&tab, 900., cx);
    assert!(shown("Enter Full Screen", cx));
}

#[gpui::test]
fn an_empty_tab_that_takes_a_repository_opens_its_sidebar(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", repo())]);
    harness.shell.update(cx, Shell::restore_tabs);
    cx.run_until_parked();
    let tab = only_window(&harness, cx);
    sized(&tab, 900., cx).dispatch_action(ToggleSidebar);
    cx.run_until_parked();
    assert!(sidebar_collapsed(&tab, cx), "closed by hand");
    open_settled(&harness, cx, "/repo/a");
    assert_eq!(
        only_window(&harness, cx).id(),
        tab.id(),
        "the empty tab took it"
    );
    assert!(!sidebar_collapsed(&tab, cx));
}

#[gpui::test]
fn a_repository_opened_in_a_narrow_window_opens_the_sidebar_once_it_widens(
    cx: &mut TestAppContext,
) {
    let harness = harness(cx, &[("/repo/a", repo())]);
    harness.shell.update(cx, Shell::restore_tabs);
    cx.run_until_parked();
    let tab = only_window(&harness, cx);
    sized(&tab, 900., cx).dispatch_action(ToggleSidebar);
    cx.run_until_parked();
    sized(&tab, 500., cx);
    open_settled(&harness, cx, "/repo/a");
    assert!(sidebar_collapsed(&tab, cx), "too narrow for the sidebar");
    sized(&tab, 900., cx);
    assert!(!sidebar_collapsed(&tab, cx), "widening opens it");
}

#[gpui::test]
fn a_moved_ref_reloads_through_the_watcher(cx: &mut TestAppContext) {
    let repo = repo();
    let harness = harness(cx, &[("/repo/a", repo.clone())]);
    open_settled(&harness, cx, "/repo/a");
    let before = repo.state().refs_calls;
    let fired = harness.watchers.emit(&["/repo/a/.git/refs/heads/main"]);
    assert_eq!(fired, 1);
    wait_until(cx, |_| repo.state().refs_calls == before + 1);
}

/// A shell showing a and b, with b's window closed; answers the shell, b's closed tab, and
/// the settings the shell saves its tabs to.
fn with_b_closed(cx: &mut TestAppContext) -> (Harness, Tab, Arc<MemorySettings>) {
    let settings = Arc::new(MemorySettings::new());
    let harness = harness_with(cx, &[("/repo/a", repo()), ("/repo/b", repo())], &settings);
    open_settled(&harness, cx, "/repo/a");
    open_settled(&harness, cx, "/repo/b");
    let closing = harness
        .shell
        .read_with(cx, |shell, _| shell.windows()[1].clone());
    closing
        .handle
        .update(cx, |_, window, _| window.remove_window())
        .unwrap_or_else(|error| panic!("closing /repo/b: {error:#}"));
    cx.run_until_parked();
    (harness, closing, settings)
}

#[gpui::test]
fn a_closed_window_leaves_the_shell_and_its_repository_reopens(cx: &mut TestAppContext) {
    let (harness, closing, settings) = with_b_closed(cx);
    only_window(&harness, cx);
    let saved = OpenTabs::new(SettingsTabStore::new(settings)).paths();
    assert_eq!(
        saved,
        ["/repo/a"],
        "a tab closed on its own leaves the saved tabs"
    );

    let reopened = harness
        .shell
        .update(cx, |shell, cx| shell.open("/repo/b", cx));
    cx.run_until_parked();
    let reopened = reopened.expect("/repo/b reopens");
    assert_ne!(reopened, closing.id(), "a new window, not the closed one");
    let live = cx.update(|cx| {
        cx.windows()
            .iter()
            .any(|window| window.window_id() == reopened)
    });
    assert!(live, "the reopened window is open");
}

#[gpui::test]
fn reopen_closed_tab_brings_back_a_closed_window(cx: &mut TestAppContext) {
    let (harness, closing, _) = with_b_closed(cx);

    harness.shell.update(cx, Shell::reopen_closed_tab);
    cx.run_until_parked();
    let (paths, reopened) = harness.shell.read_with(cx, |shell, cx| {
        let paths: Vec<String> = shell
            .windows()
            .iter()
            .filter_map(|tab| tab.view.read(cx).shown().map(|shown| shown.path.clone()))
            .collect();
        (paths, shell.windows()[1].id())
    });
    assert_eq!(paths, ["/repo/a", "/repo/b"]);
    assert_ne!(reopened, closing.id(), "a new window, not the closed one");
}

#[gpui::test]
fn a_wrap_lines_toggle_that_cannot_save_still_checks_what_the_diffs_show(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    let harness = harness_with(cx, &[], &settings);
    settings.fail_writes(true);
    let wraps = |cx: &TestAppContext| {
        cx.read(|cx| {
            (
                WrapLines::on(cx),
                harness.shell.read(cx).menu_state(cx).wraps_lines,
            )
        })
    };
    harness.shell.update(cx, Shell::toggle_wrap_lines);
    assert_eq!(wraps(cx), (false, false), "the checkmark follows the diffs");
    harness.shell.update(cx, Shell::toggle_wrap_lines);
    assert_eq!(wraps(cx), (true, true), "a second toggle flips back");
}

#[gpui::test]
fn a_hidden_files_toggle_that_cannot_save_still_flips_each_time(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    let harness = harness_with(cx, &[("/repo/a", repo())], &settings);
    let window = open_settled(&harness, cx, "/repo/a");
    settings.fail_writes(true);
    let shows = |cx: &TestAppContext| {
        cx.read(|cx| harness.shell.read(cx).menu_state(cx).shows_hidden_files)
    };
    harness.shell.update(cx, Shell::toggle_hidden_files);
    cx.run_until_parked();
    assert!(shows(cx));
    assert_eq!(root_labels(&window, cx), [".git", "src", "README.md"]);
    harness.shell.update(cx, Shell::toggle_hidden_files);
    cx.run_until_parked();
    assert!(!shows(cx), "a second toggle flips back");
    assert_eq!(root_labels(&window, cx), ["src", "README.md"]);
}

#[gpui::test]
fn expand_diff_does_nothing_in_files(cx: &mut TestAppContext) {
    let harness = harness(cx, &[("/repo/a", repo())]);
    let window = open_settled(&harness, cx, "/repo/a");
    assert_eq!(cx.read(|cx| window.read(cx).mode()), ContentMode::Files);
    window.update(cx, RepoWindow::toggle_diff_expanded);
    assert!(!cx.read(|cx| window.read(cx).diff_expanded(cx)));
    window.update(cx, |window, cx| window.set_mode(ContentMode::History, cx));
    assert!(
        !cx.read(|cx| window.read(cx).diff_expanded(cx)),
        "History opens with its panes, as the user left them"
    );
}

#[test]
fn the_live_opener_keys_a_folder_inside_a_repository_as_the_repository() {
    let fixture = rc_git_testkit::Fixture::standard();
    let (_holder, bare) = fixture.bare_copy();
    let opener = crate::app::live_opener();
    let open = |path: &std::path::Path| {
        opener(&path.to_string_lossy()).unwrap_or_else(|error| panic!("{error}"))
    };
    for (root, inner) in [
        (fixture.path().to_path_buf(), fixture.path().join("src")),
        (bare.clone(), bare.join("refs/heads")),
    ] {
        let (root, inner) = (open(&root), open(&inner));
        assert_eq!(inner.key, root.key);
        assert_eq!(inner.tab_path, root.tab_path);
    }
}

struct Unrecognized;

impl rc_git_kit::platform::code_identity::CodeIdentity for Unrecognized {
    fn check(&self) -> Result<(), String> {
        Err("macOS has no signed code for this process (pid 7, status 100002)".to_owned())
    }
}

#[gpui::test]
fn an_unrecognized_process_gets_an_alert_instead_of_a_silent_open_panel(cx: &mut TestAppContext) {
    let harness = harness_identified(cx, Arc::new(Unrecognized));
    harness.shell.update(cx, Shell::choose_repository);
    cx.run_until_parked();
    assert!(!cx.did_prompt_for_paths(), "the panel is not asked for");
    only_window(&harness, cx);
    let (title, detail) = cx
        .pending_prompt()
        .unwrap_or_else(|| panic!("the failure is shown"));
    assert_eq!(title, "The Open panel could not be shown");
    assert!(detail.contains("status 100002"), "{detail}");
    assert!(detail.contains("Quit rc-git and open it again"), "{detail}");
}

#[gpui::test]
fn a_recognized_process_asks_the_open_panel_and_a_cancel_says_nothing(cx: &mut TestAppContext) {
    let harness = harness(cx, &[]);
    harness.shell.update(cx, Shell::choose_repository);
    cx.run_until_parked();
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|_| None);
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    let count = harness
        .shell
        .read_with(cx, |shell, _| shell.windows().len());
    assert_eq!(count, 0);
}

/// The compact toolbar's title, its repository name and its arrow, for `path` on `branch_name`.
fn compact_title(
    cx: &mut TestAppContext,
    path: &str,
    branch_name: &str,
) -> [gpui::Bounds<gpui::Pixels>; 3] {
    let fake = repo();
    fake.state().head.ref_name = Some(format!("refs/heads/{branch_name}"));
    let harness = harness(cx, &[(path, fake)]);
    open_settled(&harness, cx, path);
    let handle = harness
        .shell
        .read_with(cx, |shell, _| shell.windows()[0].handle);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    harness
        .shell
        .update(&mut visual, Shell::toggle_compact_layout);
    visual.run_until_parked();
    ["compact-title", "compact-repository", "compact-title-arrow"]
        .map(|selector| visual.debug_bounds(selector).unwrap())
}

#[gpui::test]
fn the_compact_title_draws_the_repository_name_whole_beside_a_short_branch(
    cx: &mut TestAppContext,
) {
    let [_, beside_short, _] = compact_title(cx, "/repo/weekly-reports", "main");
    let [_, beside_long, _] = compact_title(cx, "/repo/weekly-reports", &"long-branch-".repeat(20));
    assert_eq!(beside_short.size.width, beside_long.size.width);
    let [_, one_letter, _] = compact_title(cx, "/repo/w", "main");
    let whole = one_letter.size.width * 14.;
    assert!(
        (beside_short.size.width - whole).abs() < gpui::px(14.),
        "{} of {whole}",
        beside_short.size.width
    );
}

#[gpui::test]
fn the_compact_title_keeps_its_arrow_after_a_long_branch(cx: &mut TestAppContext) {
    let [title, _, arrow] = compact_title(cx, "/repo/a", &"long-branch-".repeat(20));
    assert!(arrow.size.width > gpui::px(0.));
    assert!(
        arrow.right() <= title.right(),
        "arrow {arrow:?} in {title:?}"
    );
}
