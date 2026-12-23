//! The compact layout's worktree status block over the fakes: what it says, that it reads nothing
//! while the layout is off, and that the mode shortcuts under it switch the mode.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use rc_git_core::{AheadBehind, DefaultBranch, Head, RefKind};
use rc_git_kit::back_forward::ContentMode;
use rc_git_kit::branch_counts::BRANCH_SCAN;
use rc_git_kit::fake::{FakeActions, FakeRepository, branch, commit_summary, oid};
use rc_git_kit::guard_actions::UpstreamStatus;
use rc_git_kit::platform::settings::MemorySettings;
use rc_git_kit::platform::stores::CompactLayoutPreference;
use rc_git_kit::worktree_status::{
    AHEAD_BEHIND_SCAN, ALL_COMMITS, FILES, LIST_LIMIT, LOCAL_CHANGES, StatusRow, WorktreeStatus,
};

use crate::app::Shell;
use crate::menus::ShowHistory;
use crate::sidebar::SidebarEvent;
use crate::tests::support::{
    FEATURE_COMMIT, Harness, MAIN_COMMIT, harness_with_actions, harness_with_worktrees, repo,
    wait_until,
};
use crate::window::RepoWindow;

fn forked_repo() -> FakeRepository {
    let repo = repo();
    {
        let mut state = repo.state();
        state.work_dir = Some(PathBuf::from("/repo/tree"));
        state.head = Head {
            ref_name: Some("refs/heads/feature".to_owned()),
            target: Some(oid(FEATURE_COMMIT)),
            exact_ref_name: true,
        };
        state.listing.refs.push(branch(
            "origin/main",
            oid(MAIN_COMMIT),
            RefKind::RemoteBranch,
        ));
        state.default_branch = Some(DefaultBranch {
            name: "main".to_owned(),
            exact_name: true,
        });
        state.ahead_behinds.insert(
            (oid(FEATURE_COMMIT), oid(MAIN_COMMIT)),
            AheadBehind {
                ahead: 3,
                behind: 1,
                complete: true,
                scanned: 4,
                ahead_commits: Vec::new(),
                behind_commits: vec![commit_summary(oid(MAIN_COMMIT), &[], "Land the fix")],
            },
        );
    }
    repo
}

fn open(harness: &Harness, cx: &mut TestAppContext, path: &str) -> Entity<RepoWindow> {
    let id = harness.shell.update(cx, |shell, cx| shell.open(path, cx));
    assert!(id.is_some(), "{path} opens");
    let window = harness
        .shell
        .read_with(cx, |shell, _| shell.windows()[0].view.clone());
    wait_until(cx, |cx| {
        cx.read(|cx| window.read(cx).model().read(cx).head().is_some())
    });
    window
}

fn block(window: &Entity<RepoWindow>, cx: &TestAppContext) -> Option<WorktreeStatus> {
    cx.read(|cx| window.read(cx).sidebar().read(cx).worktree_status(cx))
}

#[gpui::test]
fn the_block_shows_the_linked_worktree_its_branch_and_the_mainline_counts(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    CompactLayoutPreference::new(settings.clone())
        .toggle()
        .unwrap();
    let repo = forked_repo();
    let harness = harness_with_worktrees(
        cx,
        &[("/repo/main", repo.clone())],
        &[("/repo/tree", "/repo/main")],
        &settings,
    );
    let window = open(&harness, cx, "/repo/tree");
    wait_until(cx, |cx| {
        block(&window, cx).is_some_and(|status| status.mainline.is_some() && status.changes_current)
    });
    assert_eq!(
        block(&window, cx),
        Some(WorktreeStatus {
            folder: "tree".to_owned(),
            linked: true,
            branch: "feature".to_owned(),
            upstream: None,
            mainline: Some(StatusRow {
                label: "vs origin/main".to_owned(),
                name: "origin/main".to_owned(),
                ahead: "3".to_owned(),
                behind: "1".to_owned(),
            }),
            changes: "0".to_owned(),
            changes_current: true,
        })
    );
    assert_eq!(
        cx.read(|cx| window.read(cx).refs().read(cx).head_tooltip_text(cx)),
        Some("vs origin/main \u{2191}3 \u{2193}1".to_owned()),
        "the vs-origin line moved from the header to the branch row's tooltip"
    );
    assert_eq!(
        repo.state().ahead_behind_calls,
        [(
            oid(FEATURE_COMMIT),
            oid(MAIN_COMMIT),
            LIST_LIMIT,
            AHEAD_BEHIND_SCAN
        )]
    );

    let page = cx.read(|cx| {
        let parts = window
            .read(cx)
            .changes()
            .map(|parts| parts.status_page.clone());
        parts.unwrap()
    });
    let [not_pushed, from_upstream, not_pulled] = cx.read(|cx| page.read(cx).sections(cx));
    assert_eq!(not_pushed, None, "no upstream, so nothing to push to");
    assert_eq!(from_upstream, None);
    let not_pulled = not_pulled.unwrap();
    assert_eq!(not_pulled.title, "Not pulled from origin/main (1)");
    let titles: Vec<_> = not_pulled
        .commits
        .iter()
        .map(|line| line.title.as_str())
        .collect();
    assert_eq!(titles, ["Land the fix"]);
    assert_eq!(not_pulled.more, None);

    let sidebar = cx.read(|cx| window.read(cx).sidebar().clone());
    let labels = |cx: &TestAppContext| {
        cx.read(|cx| {
            sidebar.read(cx).mode_shortcuts(cx).map(|rows| {
                rows.iter()
                    .map(|row| (row.label, row.active))
                    .collect::<Vec<_>>()
            })
        })
    };
    assert_eq!(
        labels(cx),
        Some(vec![
            (LOCAL_CHANGES, false),
            (ALL_COMMITS, false),
            (FILES, true)
        ])
    );
    for mode in [ContentMode::Changes, ContentMode::History] {
        sidebar.update(cx, |_, cx| cx.emit(SidebarEvent::ModeClicked(mode)));
        assert_eq!(cx.read(|cx| window.read(cx).mode()), mode);
    }
    assert_eq!(
        labels(cx),
        Some(vec![
            (LOCAL_CHANGES, false),
            (ALL_COMMITS, true),
            (FILES, false)
        ])
    );

    harness.shell.update(cx, Shell::toggle_compact_layout);
    assert_eq!(block(&window, cx), None);
    assert_eq!(labels(cx), None);
}

#[gpui::test]
fn the_sidebar_lights_all_commits_or_the_picked_ref_never_both(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    CompactLayoutPreference::new(settings.clone())
        .toggle()
        .unwrap();
    let harness = harness_with_worktrees(
        cx,
        &[("/repo/main", forked_repo())],
        &[("/repo/tree", "/repo/main")],
        &settings,
    );
    let window = open(&harness, cx, "/repo/tree");
    let sidebar = cx.read(|cx| window.read(cx).sidebar().clone());
    sidebar.update(cx, |_, cx| {
        cx.emit(SidebarEvent::ModeClicked(ContentMode::History));
    });
    let labels = |cx: &TestAppContext| {
        cx.read(|cx| {
            sidebar.read(cx).mode_shortcuts(cx).map(|rows| {
                rows.iter()
                    .map(|row| (row.label, row.active))
                    .collect::<Vec<_>>()
            })
        })
    };
    let model = cx.read(|cx| window.read(cx).model().clone());
    let branch = cx.read(|cx| model.read(cx).refs().refs[0].clone());
    model
        .update(cx, |model, cx| model.select(branch, cx))
        .detach();
    wait_until(cx, |cx| {
        cx.read(|cx| !model.read(cx).browsing_working_tree())
    });
    assert_eq!(
        labels(cx),
        Some(vec![
            (LOCAL_CHANGES, false),
            (ALL_COMMITS, false),
            (FILES, false)
        ]),
        "the picked ref row holds the one selection"
    );
    sidebar.update(cx, |_, cx| {
        cx.emit(SidebarEvent::ModeClicked(ContentMode::History));
    });
    wait_until(cx, |cx| {
        cx.read(|cx| model.read(cx).browsing_working_tree())
    });
    assert_eq!(cx.read(|cx| window.read(cx).mode()), ContentMode::History);
    assert_eq!(
        labels(cx),
        Some(vec![
            (LOCAL_CHANGES, false),
            (ALL_COMMITS, true),
            (FILES, false)
        ])
    );
}

#[gpui::test]
fn local_changes_opens_on_a_line_with_the_branch_and_its_counts(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    CompactLayoutPreference::new(settings.clone())
        .toggle()
        .unwrap();
    let harness = harness_with_worktrees(
        cx,
        &[("/repo/main", forked_repo())],
        &[("/repo/tree", "/repo/main")],
        &settings,
    );
    let window = open(&harness, cx, "/repo/tree");
    wait_until(cx, |cx| {
        block(&window, cx).is_some_and(|status| status.mainline.is_some())
    });
    let page = cx.read(|cx| {
        window
            .read(cx)
            .changes()
            .map(|parts| parts.status_page.clone())
    });
    let page = page.unwrap();
    assert_eq!(cx.read(|cx| page.read(cx).status(cx)), block(&window, cx));
    let handle = harness
        .shell
        .read_with(cx, |shell, _| shell.windows()[0].handle);
    let sidebar = cx.read(|cx| window.read(cx).sidebar().clone());
    for mode in [ContentMode::Changes, ContentMode::History] {
        sidebar.update(cx, |_, cx| cx.emit(SidebarEvent::ModeClicked(mode)));
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();
        assert_eq!(
            visual.debug_bounds("local-status-header").is_some(),
            mode == ContentMode::Changes,
            "the line tops Local Changes only"
        );
        if mode == ContentMode::Changes {
            let page = visual.debug_bounds("local-status").unwrap();
            let slot = visual.debug_bounds("local-status-slot").unwrap();
            assert_eq!(page.size.height, slot.size.height, "no gap under the page");
        }
    }
}

#[gpui::test]
fn with_the_compact_layout_off_there_is_no_block_and_no_read(cx: &mut TestAppContext) {
    let repo = forked_repo();
    let harness = harness_with_worktrees(
        cx,
        &[("/repo/main", repo.clone())],
        &[],
        &Arc::new(MemorySettings::new()),
    );
    let window = open(&harness, cx, "/repo/main");
    cx.run_until_parked();
    assert_eq!(block(&window, cx), None);
    assert!(repo.state().ahead_behind_calls.is_empty());
}

#[gpui::test]
fn history_shows_ahead_and_behind_beside_a_local_branch_on_screen(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    CompactLayoutPreference::new(settings.clone())
        .toggle()
        .unwrap();
    let repo = forked_repo();
    {
        let mut state = repo.state();
        state.listing.refs.push(branch(
            "origin/feature",
            oid(MAIN_COMMIT),
            RefKind::RemoteBranch,
        ));
        state.ahead_behinds.insert(
            (oid(MAIN_COMMIT), oid(MAIN_COMMIT)),
            AheadBehind {
                ahead: 0,
                behind: 0,
                complete: true,
                scanned: 0,
                ahead_commits: Vec::new(),
                behind_commits: Vec::new(),
            },
        );
    }
    let harness = harness_with_worktrees(cx, &[("/repo/main", repo.clone())], &[], &settings);
    let window = open(&harness, cx, "/repo/main");
    let tab = harness
        .shell
        .read_with(cx, |shell, _| shell.windows()[0].clone());
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    let count = |name: &str, cx: &TestAppContext| {
        cx.read(|cx| window.read(cx).refs().read(cx).branch_count(name, cx))
    };
    wait_until(cx, |cx| count("refs/heads/feature", cx).is_some());
    assert_eq!(
        count("refs/heads/feature", cx).as_deref(),
        Some("\u{2191}3 \u{2193}1")
    );
    assert_eq!(count("refs/heads/main", cx), None, "level with origin/main");
    assert!(repo.state().ahead_behind_calls.contains(&(
        oid(FEATURE_COMMIT),
        oid(MAIN_COMMIT),
        0,
        BRANCH_SCAN
    )));
}

#[gpui::test]
fn the_last_range_a_frame_draws_names_the_branches_on_screen(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    CompactLayoutPreference::new(settings.clone())
        .toggle()
        .unwrap();
    let harness = harness_with_worktrees(cx, &[("/repo/main", forked_repo())], &[], &settings);
    let window = open(&harness, cx, "/repo/main");
    let tab = harness
        .shell
        .read_with(cx, |shell, _| shell.windows()[0].clone());
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    visual.run_until_parked();
    let refs = cx.read(|cx| window.read(cx).refs().clone());
    let labels = cx.read(|cx| refs.read(cx).labels());
    let row = |label: &str| labels.iter().position(|shown| shown.trim() == label);
    let feature = row("feature").unwrap();
    let main = row("main").unwrap();
    let first_told = |ranges: &[std::ops::Range<usize>], cx: &mut TestAppContext| {
        refs.update(cx, |refs, cx| {
            refs.take_told();
            refs.draw_ranges(ranges, cx);
        });
        refs.update(cx, |refs, _| refs.take_told().into_iter().next())
    };

    assert_eq!(
        first_told(&[0..1, 0..1, main..main + 1], cx),
        Some(vec!["refs/heads/main".to_owned()]),
        "the measure calls before the list's own call are not what it shows"
    );
    assert_eq!(
        first_told(&[0..1, 0..1, 0..1], cx),
        Some(Vec::new()),
        "a list one row tall shows its first row, which holds no branch"
    );
    assert_eq!(
        first_told(&[0..1, 0..1, feature..feature + 1], cx),
        Some(vec!["refs/heads/feature".to_owned()])
    );
}

#[gpui::test]
fn on_the_mainline_branch_the_commits_not_pulled_from_its_upstream_are_listed(
    cx: &mut TestAppContext,
) {
    let settings = Arc::new(MemorySettings::new());
    CompactLayoutPreference::new(settings.clone())
        .toggle()
        .unwrap();
    let repo = repo();
    let origin_tip = oid(0x60);
    {
        let mut state = repo.state();
        state.work_dir = Some(PathBuf::from("/repo/main"));
        state
            .listing
            .refs
            .push(branch("origin/main", origin_tip, RefKind::RemoteBranch));
        state.default_branch = Some(DefaultBranch {
            name: "main".to_owned(),
            exact_name: true,
        });
        state.ahead_behinds.insert(
            (oid(MAIN_COMMIT), origin_tip),
            AheadBehind {
                ahead: 0,
                behind: 2,
                complete: true,
                scanned: 2,
                ahead_commits: Vec::new(),
                behind_commits: vec![
                    commit_summary(origin_tip, &[], "Ship the release"),
                    commit_summary(oid(0x61), &[], "Bump the version"),
                ],
            },
        );
    }
    let actions = FakeActions::new();
    actions.state().upstream = Some(UpstreamStatus {
        branch: "main".to_owned(),
        remote: "origin".to_owned(),
        upstream_ref: "refs/remotes/origin/main".to_owned(),
        url: "https://example.com/repo.git".to_owned(),
        host: "example.com".to_owned(),
        ahead: 0,
        behind: 2,
        has_upstream: true,
        published: true,
        uses_ssh: false,
    });
    let harness = harness_with_actions(cx, &[("/repo/main", repo)], &settings, &actions);
    let window = open(&harness, cx, "/repo/main");
    let page = cx.read(|cx| {
        window
            .read(cx)
            .changes()
            .map(|parts| parts.status_page.clone())
    });
    let page = page.unwrap();
    let not_pulled = |cx: &TestAppContext| {
        cx.read(|cx| {
            page.read(cx)
                .sections(cx)
                .into_iter()
                .flatten()
                .find(|section| section.title.starts_with("Not pulled"))
        })
    };
    wait_until(cx, |cx| not_pulled(cx).is_some());
    let section = not_pulled(cx).unwrap();
    assert_eq!(section.title, "Not pulled from origin/main (2)");
    let titles: Vec<_> = section
        .commits
        .iter()
        .map(|line| line.title.as_str())
        .collect();
    assert_eq!(titles, ["Ship the release", "Bump the version"]);
}

#[gpui::test]
fn the_focused_sidebar_tree_takes_the_arrows_return_and_tab(cx: &mut TestAppContext) {
    use crate::sidebar::refs::RefListEvent;
    use rc_git_kit::ref_menu::RefMenuAction;

    let settings = Arc::new(MemorySettings::new());
    CompactLayoutPreference::new(settings.clone())
        .toggle()
        .unwrap();
    let harness = harness_with_worktrees(cx, &[("/repo/main", forked_repo())], &[], &settings);
    let window = open(&harness, cx, "/repo/main");
    let tab = harness
        .shell
        .read_with(cx, |shell, _| shell.windows()[0].clone());
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    visual.run_until_parked();
    let refs = visual.read(|cx| window.read(cx).refs().clone());
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = events.clone();
    let _subscription = visual.update(|_, cx| {
        cx.subscribe(&refs, move |_, event: &RefListEvent, _| {
            seen.borrow_mut().push(event.clone());
        })
    });
    let labels = |visual: &VisualTestContext| visual.read(|cx| refs.read(cx).labels());
    let highlight = |visual: &VisualTestContext| visual.read(|cx| refs.read(cx).highlight());
    let picked = |events: &[RefListEvent]| -> Vec<String> {
        events
            .iter()
            .map(|event| match event {
                RefListEvent::Picked(entry) => format!("pick {}", entry.short_name),
                RefListEvent::Action(RefMenuAction::Checkout, entry) => {
                    format!("checkout {}", entry.short_name)
                }
                other => format!("{other:?}"),
            })
            .collect()
    };
    visual.update(|window, cx| refs.update(cx, |refs, cx| refs.focus_tree(window, cx)));

    visual.simulate_keystrokes("down down");
    assert_eq!(highlight(&visual), Some(2), "{:?}", labels(&visual));
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("ref-selection-fill").is_some(),
        "the focused tree's selected row is blue"
    );
    assert_eq!(
        picked(&events.borrow()),
        ["pick feature"],
        "a section row only selects"
    );

    visual.simulate_keystrokes("left");
    assert_eq!(highlight(&visual), Some(1), "left goes to the section");
    visual.simulate_keystrokes("left");
    assert_eq!(
        labels(&visual)[1],
        "# Branches +",
        "left folds the open section"
    );
    assert_eq!(
        highlight(&visual),
        Some(1),
        "the folded section stays selected"
    );
    visual.simulate_keystrokes("right");
    assert_eq!(labels(&visual)[1], "# Branches");
    assert_eq!(highlight(&visual), Some(1));

    let history = visual.read(|cx| window.read(cx).history().clone());
    visual.simulate_keystrokes("tab");
    assert!(visual.update(|window, cx| history.focus_handle(cx).is_focused(window)));
    visual.simulate_keystrokes("tab");
    assert!(visual.update(|window, cx| refs.read(cx).tree_focused(window)));

    events.borrow_mut().clear();
    visual.simulate_keystrokes("down down enter");
    assert_eq!(
        picked(&events.borrow()),
        ["pick feature", "pick main", "checkout main"],
        "return checks out as a double-click does"
    );
}

#[gpui::test]
fn up_at_the_top_of_the_sidebar_tree_stays_in_history(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    CompactLayoutPreference::new(settings.clone())
        .toggle()
        .unwrap();
    let harness = harness_with_worktrees(cx, &[("/repo/main", forked_repo())], &[], &settings);
    let window = open(&harness, cx, "/repo/main");
    let tab = harness
        .shell
        .read_with(cx, |shell, _| shell.windows()[0].clone());
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    visual.run_until_parked();
    let refs = visual.read(|cx| window.read(cx).refs().clone());
    visual.update(|window, cx| refs.update(cx, |refs, cx| refs.focus_tree(window, cx)));
    visual.simulate_keystrokes("down down up up up");
    visual.run_until_parked();
    assert_eq!(
        visual.read(|cx| window.read(cx).mode()),
        ContentMode::History,
        "the arrows never land on the Working Tree row"
    );
    assert!(visual.update(|window, cx| refs.read(cx).tree_focused(window)));
}

#[gpui::test]
fn tab_in_history_keeps_the_keyboard_while_the_sidebar_is_hidden(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    CompactLayoutPreference::new(settings.clone())
        .toggle()
        .unwrap();
    let harness = harness_with_worktrees(cx, &[("/repo/main", forked_repo())], &[], &settings);
    let window = open(&harness, cx, "/repo/main");
    let tab = harness
        .shell
        .read_with(cx, |shell, _| shell.windows()[0].clone());
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.dispatch_action(ShowHistory);
    visual.run_until_parked();
    visual.dispatch_action(crate::menus::ToggleSidebar);
    visual.run_until_parked();
    let history = visual.read(|cx| window.read(cx).history().clone());
    visual.update(|window, cx| window.focus(&history.focus_handle(cx), cx));
    visual.simulate_keystrokes("tab");
    assert!(
        visual.update(|window, cx| history.focus_handle(cx).is_focused(window)),
        "a hidden sidebar takes no focus"
    );
}

#[gpui::test]
fn files_counts_the_local_changes_without_opening_changes(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    CompactLayoutPreference::new(settings.clone())
        .toggle()
        .unwrap();
    let harness = harness_with_worktrees(cx, &[("/repo/main", forked_repo())], &[], &settings);
    let window = open(&harness, cx, "/repo/main");
    wait_until(cx, |cx| {
        block(&window, cx).is_some_and(|block| block.changes == "0" && block.changes_current)
    });
}

#[gpui::test]
fn files_names_a_long_branch_on_one_row(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    CompactLayoutPreference::new(settings.clone())
        .toggle()
        .unwrap();
    let repo = forked_repo();
    repo.state().head.ref_name = Some(format!("refs/heads/{}", "long-name/".repeat(12)));
    let harness = harness_with_worktrees(cx, &[("/repo/main", repo)], &[], &settings);
    open(&harness, cx, "/repo/main");
    let tab = harness
        .shell
        .read_with(cx, |shell, _| shell.windows()[0].clone());
    let mut visual = VisualTestContext::from_window(tab.handle.into(), cx);
    visual.run_until_parked();
    let banner = visual.debug_bounds("ref-banner").unwrap();
    let height = visual.update(|_, cx| crate::style::pixels(crate::style::COMPACT_ROW_HEIGHT, cx));
    assert_eq!(banner.size.height, height);
    let detail = visual.debug_bounds("ref-banner-detail").unwrap();
    assert!(
        detail.right() < banner.right(),
        "the branch ends before the picker's arrows"
    );
}
