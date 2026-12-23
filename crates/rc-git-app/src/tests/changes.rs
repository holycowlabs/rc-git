//! The Changes mode and the sync and guard sheets against the fakes: a commit takes exactly the
//! ticked selection, a watcher burst costs one rescan, a credential prompt answered,
//! dismissed or dropped, a typed-phrase challenge that blocks until it matches, Cancel Sync, and
//! the Background Tasks rows a fetch and a commit leave.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{AppContext, Entity, TestAppContext, VisualTestContext, WindowHandle};
use gpui_component::Root;
use rc_git_core::bstr::BString;
use rc_git_core::{
    BlobDiff, DiffHunk, DiffLine, DiffLineKind, EntryKind, LineEnd, StashEntry, StatusEntry,
    StatusReport, WorktreeStatus,
};
use rc_git_kit::back_forward::ContentMode;
use rc_git_kit::background_tasks::{BackgroundTask, TaskKind};
use rc_git_kit::change_tree::ChangeGrouping;
use rc_git_kit::changes::{ChangesModel, ChangesState};
use rc_git_kit::fake::{ActionCall, ActionKind, CallGate, FakeActions, FakeRepository, oid};
use rc_git_kit::guard_actions::{
    ActionError, Committed, Deleted, FetchOutcome, Identity, UpstreamStatus,
};
use rc_git_kit::guard_bridge::{CommitSelection, Credentials, HunkStamp};
use rc_git_kit::platform::api_tokens::MemoryApiTokenStore;
use rc_git_kit::platform::credentials::{CredentialStore, MemoryCredentialStore};
use rc_git_kit::platform::host_keys::MemoryHostKeyStore;
use rc_git_kit::platform::process::{Outcome, ScriptedRunner, Termination};
use rc_git_kit::platform::settings::MemorySettings;
use rc_git_kit::platform::watch::ManualWatchers;
use rc_git_kit::sync::{SyncModel, SyncState, reconcile_command};

use crate::app::{Opened, Services, Shell};
use crate::changes::list::ChangeListView;
use crate::history::{HistoryEvent, UncommittedAction};
use crate::menus::{
    CancelSync, Commit, DiscardAllChanges, Fetch, ShowChanges, ShowHistory, StashChanges, TickAll,
    ToggleDiffExpanded, ToggleSidebar, UntickAll,
};
use crate::sheets::OpenSheet;
use crate::sheets::credentials::CredentialSheet;
use crate::sheets::host_key::HostKeySheet;
use crate::sidebar::tasks::{TaskSection, TaskSectionEvent};
use crate::tests::support::{MAIN_COMMIT, repo, wait_until};
use crate::window::RepoWindow;
use crate::window::sync::{COPY_COMMAND, OPEN_IN_TERMINAL, OpenRunner, TERMINAL_FAILURE_TITLE};
use rc_git_kit::changes::CommitAuthorModel;

const PATH: &str = "/nonexistent-rc-git-changes";

fn entry(path: &str, status: WorktreeStatus) -> StatusEntry {
    StatusEntry {
        path: BString::from(path),
        kind: EntryKind::Blob,
        status,
        oid: (status != WorktreeStatus::Untracked).then(|| oid(0x60)),
        size: 1,
    }
}

fn line(kind: DiffLineKind, text: &str) -> DiffLine {
    DiffLine {
        kind,
        text: BString::from(text),
        eol: LineEnd::Lf,
    }
}

fn hunk(start: u32) -> DiffHunk {
    DiffHunk {
        old_start: start,
        old_lines: 1,
        new_start: start,
        new_lines: 1,
        lines: vec![
            line(DiffLineKind::Removed, "old"),
            line(DiffLineKind::Added, "new"),
        ],
    }
}

/// [`repo`] with a checkout: three changed files, `a.txt` with two hunks, and one stash.
fn changes_repo() -> FakeRepository {
    let repo = repo();
    {
        let mut state = repo.state();
        state.work_dir = Some(PATH.into());
        state.status_report = StatusReport {
            entries: vec![
                entry("a.txt", WorktreeStatus::Modified),
                entry("b.txt", WorktreeStatus::Untracked),
                entry("c.txt", WorktreeStatus::Deleted),
            ],
            scanned: 3,
            ..StatusReport::default()
        };
        state.worktree_diffs.insert(
            "a.txt".to_owned(),
            BlobDiff::Text {
                hunks: vec![hunk(1), hunk(10)],
            },
        );
        state.stashes = vec![StashEntry {
            index: 0,
            oid: oid(0x70),
            message: "WIP on main".to_owned(),
        }];
    }
    repo
}

fn upstream() -> UpstreamStatus {
    UpstreamStatus {
        branch: "main".to_owned(),
        remote: "origin".to_owned(),
        upstream_ref: "refs/remotes/origin/main".to_owned(),
        url: "https://git.example.com/repo.git".to_owned(),
        host: "git.example.com".to_owned(),
        ahead: 0,
        behind: 0,
        has_upstream: true,
        published: true,
        uses_ssh: false,
    }
}

/// Fake actions that answer every call the Changes and sync tests make.
fn actions() -> FakeActions {
    let actions = FakeActions::new();
    {
        let mut state = actions.state();
        state.identity = Some(Identity {
            name: "Ann".to_owned(),
            email: "ann@example.com".to_owned(),
        });
        state.committed = Some(Committed {
            oid: oid(0x80),
            branch: "main".to_owned(),
            index_refreshed: true,
            reflog_written: true,
        });
        state.deleted = Some(Deleted {
            full_name: "refs/stash".to_owned(),
            backup_ref: None,
        });
        state.upstream = Some(upstream());
        state.fetched = Some(FetchOutcome {
            remote: "origin".to_owned(),
            updated_refs: Vec::new(),
        });
    }
    actions
}

struct Opened1 {
    window: Entity<RepoWindow>,
    handle: WindowHandle<Root>,
    repo: FakeRepository,
    actions: FakeActions,
    watchers: Arc<ManualWatchers>,
    credentials: Arc<MemoryCredentialStore>,
}

impl Opened1 {
    fn visual(&self, cx: &mut TestAppContext) -> VisualTestContext {
        VisualTestContext::from_window(self.handle.into(), cx)
    }

    fn changes(&self, cx: &TestAppContext) -> Entity<ChangesModel> {
        cx.read(|cx| {
            let window = self.window.read(cx);
            let parts = window
                .changes()
                .unwrap_or_else(|| panic!("no Changes models"));
            parts.model.clone()
        })
    }

    fn sync(&self, cx: &TestAppContext) -> Entity<SyncModel> {
        cx.read(|cx| self.window.read(cx).sync_model().cloned())
            .unwrap_or_else(|| panic!("no sync model"))
    }

    fn calls(&self, kind: ActionKind) -> Vec<ActionCall> {
        self.actions
            .state()
            .calls
            .iter()
            .filter(|call| call.kind() == kind)
            .cloned()
            .collect()
    }

    fn sheet(&self, cx: &TestAppContext) -> Option<OpenSheet> {
        cx.read(|cx| self.window.read(cx).sheet().cloned())
    }

    fn task_section(&self, cx: &TestAppContext) -> Entity<TaskSection> {
        cx.read(|cx| self.window.read(cx).sidebar().read(cx).tasks().clone())
    }

    /// The running and the ended tasks the window's sidebar shows.
    fn tasks(&self, cx: &TestAppContext) -> (Vec<BackgroundTask>, Vec<BackgroundTask>) {
        let section = self.task_section(cx);
        cx.read(|cx| section.read(cx).shown(cx))
    }
}

/// Opens [`changes_repo`] over [`actions`] and shows Changes, waiting for the list.
fn open_changes(cx: &mut TestAppContext) -> Opened1 {
    cx.executor().allow_parking();
    cx.update(gpui_component::init);
    let repo = changes_repo();
    let actions = actions();
    let watchers = Arc::new(ManualWatchers::new());
    let credentials = Arc::new(MemoryCredentialStore::new());
    let (opener_repo, opener_actions) = (repo.clone(), actions.clone());
    let services = Services {
        settings: Arc::new(MemorySettings::new()),
        opener: Rc::new(move |path: &str| {
            if path != PATH {
                return Err(format!("{path} is not a repository"));
            }
            Ok(Opened {
                reading: Arc::new(opener_repo.clone()),
                key: format!("{path}/.git"),
                tab_path: path.to_owned(),
                dirs: Some((format!("{path}/.git"), format!("{path}/.git"))),
                actions: Some(Arc::new(opener_actions.clone())),
            })
        }),
        watchers: watchers.clone(),
        credentials: credentials.clone(),
        host_keys: Arc::new(MemoryHostKeyStore::new()),
        api_tokens: Arc::new(MemoryApiTokenStore::new()),
        pull_requests: Arc::new(rc_git_kit::fake::FakePullRequests::with_link(
            rc_git_kit::pull_requests::link::RepositoryLink::Hidden,
        )),
        home: "/Users/me".to_owned(),
        app_name: "rc-git".to_owned(),
        code_identity: Arc::new(rc_git_kit::platform::code_identity::Recognized),
    };
    let shell = cx.new(|cx| Shell::new(services, cx));
    let id = shell.update(cx, |shell, cx| shell.open(PATH, cx));
    assert!(id.is_some(), "the checkout opens");
    let tab = shell.read_with(cx, |shell, _| shell.windows().first().cloned());
    let tab = tab.unwrap_or_else(|| panic!("a window"));
    let (window, handle) = (tab.view, tab.handle);
    let opened = Opened1 {
        window,
        handle,
        repo,
        actions,
        watchers,
        credentials,
    };
    opened.visual(cx).dispatch_action(ShowChanges);
    let model = opened.changes(cx);
    wait_until(cx, |cx| {
        let model = model.clone();
        cx.read(|cx| matches!(model.read(cx).status_state(), ChangesState::Loaded(_)))
    });
    opened
}

#[gpui::test]
fn a_commit_sends_exactly_the_ticked_selections(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let parts = cx.read(|cx| {
        let window = opened.window.read(cx);
        let parts = window.changes().unwrap_or_else(|| panic!("no Changes"));
        (parts.list.clone(), parts.pane.clone(), parts.model.clone())
    });
    let (list, pane, model) = parts;
    assert_eq!(
        cx.read(|cx| list.read(cx).labels()),
        ["a.txt", "b.txt", "c.txt"]
    );
    let rebuilds = cx.read(|cx| list.read(cx).rebuilds());

    // Untick b.txt, show a.txt's diff and untick its first hunk.
    cx.update(|cx| list.update(cx, |list, cx| list.toggle_tick(1, cx)));
    let mut visual = opened.visual(cx);
    let press = gpui::MouseDownEvent {
        button: gpui::MouseButton::Left,
        position: gpui::Point::default(),
        modifiers: gpui::Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    };
    list.update_in(&mut visual, |list, _, cx| list.press(0, &press, cx));
    let model_for_wait = model.clone();
    wait_until(cx, |cx| {
        let model = model_for_wait.clone();
        cx.read(|cx| {
            matches!(
                model.read(cx).diff_state(),
                rc_git_kit::changes::WorktreeDiffState::Loaded(..)
            )
        })
    });
    cx.update(|cx| pane.update(cx, |pane, cx| pane.toggle_hunk(0, cx)));
    assert!(cx.read(|cx| model.read(cx).is_partially_ticked("a.txt")));
    assert_eq!(
        cx.read(|cx| list.read(cx).rebuilds()),
        rebuilds,
        "a tick move redraws the rows it does not rebuild them"
    );

    let mut visual = opened.visual(cx);
    list.update_in(&mut visual, |list, window, cx| {
        list.set_message("Ship it", window, cx);
        list.commit(cx);
    });
    wait_until(cx, |_| !opened.calls(ActionKind::Commit).is_empty());
    let commits = opened.calls(ActionKind::Commit);
    let [
        ActionCall::Commit {
            message,
            selections,
            expected_head,
            ..
        },
    ] = commits.as_slice()
    else {
        panic!("one commit: {commits:?}");
    };
    assert_eq!(message, "Ship it");
    assert_eq!(*expected_head, Some(oid(MAIN_COMMIT)));
    assert_eq!(
        selections,
        &[
            CommitSelection::Hunks {
                path: "a.txt".to_owned(),
                hunks: vec![HunkStamp::from(&hunk(10))],
            },
            CommitSelection::Whole {
                path: "c.txt".to_owned(),
            },
        ]
    );
    wait_until(cx, |cx| cx.read(|cx| list.read(cx).message(cx).is_empty()));
    let (active, ended) = opened.tasks(cx);
    assert!(active.is_empty(), "the commit landed: {active:?}");
    let [commit] = ended.as_slice() else {
        panic!("one ended task: {ended:?}");
    };
    assert_eq!(commit.kind, TaskKind::Guarded);
    assert_eq!(commit.failure(), None);
    assert!(!commit.was_stopped());
}

#[gpui::test]
fn compact_layout_groups_the_changes_in_folders_until_a_grouping_is_saved(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let model = cx.read(|cx| {
        opened
            .window
            .read(cx)
            .changes()
            .map(|parts| parts.model.clone())
    });
    let model = model.unwrap_or_else(|| panic!("no Changes"));
    let grouping = |cx: &mut TestAppContext| cx.read(|cx| model.read(cx).grouping());
    assert_eq!(grouping(cx), ChangeGrouping::Flat);
    let set_compact = |on: bool, cx: &mut TestAppContext| {
        cx.update(|cx| cx.set_global(crate::style::CompactLayout(on)));
        opened
            .window
            .update(cx, |window, cx| window.set_compact_layout(on, cx));
    };
    set_compact(true, cx);
    assert_eq!(grouping(cx), ChangeGrouping::Folders);
    set_compact(false, cx);
    assert_eq!(grouping(cx), ChangeGrouping::Flat, "off: as before");
    model
        .update(cx, |model, cx| {
            model.set_grouping(ChangeGrouping::Folders, cx)
        })
        .unwrap();
    model
        .update(cx, |model, cx| model.set_grouping(ChangeGrouping::Flat, cx))
        .unwrap();
    set_compact(true, cx);
    assert_eq!(grouping(cx), ChangeGrouping::Flat, "the saved choice wins");
}

#[gpui::test]
fn commit_waits_for_a_message_and_stash_does_not(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let list = cx.read(|cx| {
        let window = opened.window.read(cx);
        window.changes().map(|parts| parts.list.clone())
    });
    let list = list.unwrap_or_else(|| panic!("no list"));
    let mut visual = opened.visual(cx);
    for blank in ["", " \n "] {
        list.update_in(&mut visual, |list, window, cx| {
            list.set_message(blank, window, cx);
            assert!(!list.can_commit(cx), "{blank:?} is no message");
            assert!(list.can_stash(cx), "a stash needs no message");
            list.commit(cx);
        });
        visual.run_until_parked();
        assert!(opened.calls(ActionKind::Commit).is_empty());
        assert!(!visual.has_pending_prompt(), "nothing to answer");
    }
    list.update_in(&mut visual, |list, window, cx| {
        list.set_message("Ship it", window, cx);
        assert!(list.can_commit(cx));
    });
}

#[gpui::test]
fn a_watcher_burst_costs_one_rescan(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let calls = opened.repo.state().status_calls;
    let gate = Arc::new(CallGate::new());
    opened.repo.state().status_gate = Some(gate.clone());
    let path = format!("{PATH}/a.txt");
    assert_eq!(
        opened.watchers.emit(&[&path]),
        1,
        "the worktree watcher fires"
    );
    cx.run_until_parked();
    assert!(gate.wait_until_arrived(), "the first rescan starts");
    for _ in 0..5 {
        opened.watchers.emit(&[&path]);
        cx.run_until_parked();
    }
    gate.open();
    let model = opened.changes(cx);
    wait_until(cx, |cx| {
        let model = model.clone();
        cx.read(|cx| !model.read(cx).is_scanning())
    });
    assert_eq!(
        opened.repo.state().status_calls,
        calls + 2,
        "a burst during one scan costs that scan and one more"
    );
}

#[gpui::test]
fn a_hidden_list_scans_nothing_until_shown(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    opened.visual(cx).dispatch_action(crate::menus::ShowFiles);
    cx.run_until_parked();
    let calls = opened.repo.state().status_calls;
    let path = format!("{PATH}/a.txt");
    for _ in 0..3 {
        opened.watchers.emit(&[&path]);
        cx.run_until_parked();
    }
    assert_eq!(opened.repo.state().status_calls, calls, "hidden: no scan");
    opened.visual(cx).dispatch_action(ShowChanges);
    let model = opened.changes(cx);
    wait_until(cx, |cx| {
        let model = model.clone();
        cx.read(|cx| !model.read(cx).is_scanning())
    });
    assert_eq!(
        opened.repo.state().status_calls,
        calls + 1,
        "shown: one catch-up scan"
    );
}

/// Starts a fetch whose first attempt the host refuses, and waits for the credentials sheet.
fn fetch_until_prompted(
    opened: &Opened1,
    cx: &mut TestAppContext,
) -> gpui::WeakEntity<crate::sheets::credentials::CredentialSheet> {
    opened.actions.state().fail_next.insert(
        ActionKind::Fetch,
        ActionError::AuthRequired {
            op: "fetch",
            host: "git.example.com".to_owned(),
        },
    );
    let sync = opened.sync(cx);
    wait_until(cx, |cx| {
        let sync = sync.clone();
        cx.read(|cx| sync.read(cx).remote_status().is_some())
    });
    opened.visual(cx).dispatch_action(Fetch);
    wait_until(cx, |cx| {
        matches!(opened.sheet(cx), Some(OpenSheet::Credentials(_)))
    });
    match opened.sheet(cx) {
        Some(OpenSheet::Credentials(sheet)) => sheet,
        _ => panic!("the credentials sheet is on screen"),
    }
}

#[gpui::test]
fn an_answered_credential_prompt_retries_with_it(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let sheet = fetch_until_prompted(&opened, cx);
    let sheet = sheet
        .upgrade()
        .unwrap_or_else(|| panic!("the sheet is alive"));
    let mut visual = opened.visual(cx);
    sheet.update_in(&mut visual, |sheet, window, cx| {
        sheet.fill("", "", window, cx);
        sheet.submit(window, cx);
    });
    assert_eq!(
        cx.read(|cx| sheet.read(cx).problem()),
        Some("Enter a username."),
        "an empty sheet names what is missing and stays"
    );
    let mut visual = opened.visual(cx);
    sheet.update_in(&mut visual, |sheet, window, cx| {
        sheet.fill("ann", "token", window, cx);
        sheet.submit(window, cx);
    });
    wait_until(cx, |_| opened.calls(ActionKind::Fetch).len() == 2);
    let fetches = opened.calls(ActionKind::Fetch);
    let Some(ActionCall::Fetch { remote }) = fetches.last() else {
        panic!("a retried fetch");
    };
    assert_eq!(
        remote.credentials,
        Some(Credentials {
            username: "ann".to_owned(),
            token: "token".to_owned(),
        })
    );
    let sync = opened.sync(cx);
    wait_until(cx, |cx| {
        let sync = sync.clone();
        cx.read(|cx| *sync.read(cx).state() == SyncState::Idle)
    });
    let stored = opened.credentials.credentials(
        "git.example.com",
        rc_git_kit::platform::credentials::CredentialKind::HttpsToken,
    );
    assert!(matches!(stored, Ok(Some(_))), "what worked is remembered");
}

#[gpui::test]
fn a_dropped_credential_prompt_fails_the_step_as_unavailable(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let sheet = fetch_until_prompted(&opened, cx);
    let mut visual = opened.visual(cx);
    visual.update(crate::sheets::close);
    for _ in 0..10 {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
    }
    assert!(sheet.upgrade().is_none(), "the closed sheet is dropped");
    let sync = opened.sync(cx);
    wait_until(cx, |cx| {
        let sync = sync.clone();
        cx.read(|cx| matches!(sync.read(cx).state(), SyncState::Failed { .. }))
    });
    assert_eq!(opened.calls(ActionKind::Fetch).len(), 1, "no retry");
    let (title, _) = cx
        .pending_prompt()
        .unwrap_or_else(|| panic!("the failure is shown"));
    assert_eq!(title, rc_git_kit::guard_copy::SYNC_FAILURE_TITLE);
    cx.simulate_prompt_answer("OK");
    wait_until(cx, |cx| {
        let sync = sync.clone();
        cx.read(|cx| *sync.read(cx).state() == SyncState::Idle)
    });
}

#[gpui::test]
fn a_dismissed_credential_prompt_cancels_the_step(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let sheet = fetch_until_prompted(&opened, cx);
    let sheet = sheet
        .upgrade()
        .unwrap_or_else(|| panic!("the sheet is alive"));
    let mut visual = opened.visual(cx);
    sheet.update_in(&mut visual, CredentialSheet::cancel);
    let sync = opened.sync(cx);
    wait_until(cx, |cx| {
        let sync = sync.clone();
        cx.read(|cx| matches!(sync.read(cx).state(), SyncState::Failed { .. }))
    });
    assert_eq!(opened.calls(ActionKind::Fetch).len(), 1, "no retry");
}

#[gpui::test]
fn a_typed_phrase_challenge_blocks_until_it_matches(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let (list, model) = cx.read(|cx| {
        let window = opened.window.read(cx);
        let parts = window.changes().unwrap_or_else(|| panic!("no Changes"));
        (parts.list.clone(), parts.model.clone())
    });
    wait_until(cx, |cx| {
        let model = model.clone();
        cx.read(|cx| !model.read(cx).stashes().is_empty())
    });
    cx.update(|cx| {
        list.update(cx, |list, cx| {
            list.pick_stash(0, cx);
            list.drop_picked_stash(cx);
        });
    });
    wait_until(cx, |cx| {
        matches!(opened.sheet(cx), Some(OpenSheet::Challenge(_)))
    });
    let Some(OpenSheet::Challenge(sheet)) = opened.sheet(cx) else {
        panic!("the challenge is on screen");
    };
    let sheet = sheet
        .upgrade()
        .unwrap_or_else(|| panic!("the sheet is alive"));
    let mut visual = opened.visual(cx);
    sheet.update_in(&mut visual, |sheet, window, cx| {
        sheet.type_phrase("dro", window, cx);
        assert!(!sheet.can_confirm(cx), "a partial phrase is refused");
        sheet.confirm(window, cx);
    });
    cx.run_until_parked();
    assert!(
        opened.calls(ActionKind::StashDrop).is_empty(),
        "nothing ran"
    );
    let mut visual = opened.visual(cx);
    sheet.update_in(&mut visual, |sheet, window, cx| {
        sheet.type_phrase("drop", window, cx);
        assert!(sheet.can_confirm(cx));
        sheet.confirm(window, cx);
    });
    wait_until(cx, |_| !opened.calls(ActionKind::StashDrop).is_empty());
    let drops = opened.calls(ActionKind::StashDrop);
    let [ActionCall::StashDrop { entry, input }] = drops.as_slice() else {
        panic!("one drop: {drops:?}");
    };
    assert_eq!(entry.oid, oid(0x70));
    assert_eq!(input.as_deref(), Some("drop"));
}

#[gpui::test]
fn cancel_sync_idles_the_model(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let sync = opened.sync(cx);
    wait_until(cx, |cx| {
        let sync = sync.clone();
        cx.read(|cx| sync.read(cx).remote_status().is_some())
    });
    let gate = Arc::new(CallGate::new());
    opened
        .actions
        .state()
        .gates
        .insert(ActionKind::Fetch, gate.clone());
    opened.visual(cx).dispatch_action(Fetch);
    wait_until(cx, |_| opened.calls(ActionKind::Fetch).len() == 1);
    assert!(gate.wait_until_arrived(), "the fetch is running");
    assert!(cx.read(|cx| sync.read(cx).is_cancellable()));
    opened.visual(cx).dispatch_action(CancelSync);
    cx.run_until_parked();
    assert!(matches!(
        cx.read(|cx| sync.read(cx).state().clone()),
        SyncState::Cancelling(_)
    ));
    gate.open();
    wait_until(cx, |cx| {
        let sync = sync.clone();
        cx.read(|cx| *sync.read(cx).state() == SyncState::Idle)
    });
    assert!(!cx.has_pending_prompt(), "a cancel is not a failure");
    assert_eq!(opened.calls(ActionKind::Fetch).len(), 1);
    assert!(opened.calls(ActionKind::PullFastForward).is_empty());
}

#[gpui::test]
fn a_commit_with_nobody_to_record_asks_first_and_saves_the_answer(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    opened.actions.state().identity = None;
    let (list, author) = cx.read(|cx| {
        let window = opened.window.read(cx);
        let parts = window.changes().unwrap_or_else(|| panic!("no Changes"));
        (parts.list.clone(), parts.author.clone())
    });
    let author = author.unwrap_or_else(|| panic!("an author model"));
    cx.update(|cx| author.update(cx, CommitAuthorModel::refresh).detach());
    wait_until(cx, |cx| {
        let author = author.clone();
        cx.read(|cx| {
            author.read(cx).author() == Some(&rc_git_kit::commit_identity::CommitAuthor::Unset)
        })
    });
    let mut visual = opened.visual(cx);
    list.update_in(&mut visual, |list, window, cx| {
        list.set_message("First", window, cx);
        list.commit(cx);
    });
    wait_until(cx, |cx| {
        matches!(opened.sheet(cx), Some(OpenSheet::Identity(_)))
    });
    assert!(
        opened.calls(ActionKind::Commit).is_empty(),
        "nothing runs before the answer"
    );
    let Some(OpenSheet::Identity(sheet)) = opened.sheet(cx) else {
        panic!("the identity sheet is on screen");
    };
    let sheet = sheet
        .upgrade()
        .unwrap_or_else(|| panic!("the sheet is alive"));
    let mut visual = opened.visual(cx);
    sheet.update_in(&mut visual, |sheet, window, cx| {
        sheet.fill("Ann", "ann@example.com", window, cx);
        sheet.save(window, cx);
    });
    wait_until(cx, |_| !opened.calls(ActionKind::Commit).is_empty());
    let commits = opened.calls(ActionKind::Commit);
    let [
        ActionCall::Commit {
            author: recorded, ..
        },
    ] = commits.as_slice()
    else {
        panic!("one commit: {commits:?}");
    };
    assert_eq!(
        recorded.fallback,
        Some(Identity {
            name: "Ann".to_owned(),
            email: "ann@example.com".to_owned(),
        })
    );
    wait_until(cx, |cx| {
        let author = author.clone();
        cx.read(|cx| author.read(cx).saved().is_some())
    });
}

#[gpui::test]
fn new_branch_asks_for_a_name_then_creates_it(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let entry =
        rc_git_kit::fake::branch("main", oid(MAIN_COMMIT), rc_git_core::RefKind::LocalBranch);
    let mut visual = opened.visual(cx);
    opened.window.update_in(&mut visual, |window, w, cx| {
        window.run_ref_action(
            rc_git_kit::ref_menu::RefMenuAction::NewBranch,
            &entry,
            w,
            cx,
        );
    });
    wait_until(cx, |cx| {
        matches!(opened.sheet(cx), Some(OpenSheet::RefName(_)))
    });
    let Some(OpenSheet::RefName(sheet)) = opened.sheet(cx) else {
        panic!("the name sheet is on screen");
    };
    let sheet = sheet
        .upgrade()
        .unwrap_or_else(|| panic!("the sheet is alive"));
    let mut visual = opened.visual(cx);
    sheet.update_in(&mut visual, |sheet, window, cx| {
        sheet.fill("  ", window, cx);
        sheet.create(window, cx);
    });
    cx.run_until_parked();
    assert!(
        opened.calls(ActionKind::CreateBranch).is_empty(),
        "a blank name creates nothing"
    );
    let mut visual = opened.visual(cx);
    sheet.update_in(&mut visual, |sheet, window, cx| {
        sheet.fill(" topic ", window, cx);
        sheet.create(window, cx);
    });
    wait_until(cx, |_| !opened.calls(ActionKind::CreateBranch).is_empty());
    assert_eq!(
        opened.calls(ActionKind::CreateBranch),
        [ActionCall::CreateBranch {
            name: "topic".to_owned(),
            revspec: oid(MAIN_COMMIT).to_hex(),
        }]
    );
}

#[gpui::test]
fn check_out_switches_through_the_guard(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let entry =
        rc_git_kit::fake::branch("topic", oid(MAIN_COMMIT), rc_git_core::RefKind::LocalBranch);
    let mut visual = opened.visual(cx);
    opened.window.update_in(&mut visual, |window, w, cx| {
        window.run_ref_action(rc_git_kit::ref_menu::RefMenuAction::Checkout, &entry, w, cx);
    });
    wait_until(cx, |_| !opened.calls(ActionKind::Checkout).is_empty());
    assert_eq!(
        opened.calls(ActionKind::Checkout),
        [ActionCall::Checkout {
            branch: "topic".to_owned(),
        }]
    );
}

#[gpui::test]
fn a_double_click_checks_out_a_branch_head_is_not_on(cx: &mut TestAppContext) {
    use crate::sidebar::refs::{RefListEvent, RefListView};
    use rc_git_kit::ref_menu::RefMenuAction;

    let opened = open_changes(cx);
    let model = cx.read(|cx| opened.window.read(cx).model().clone());
    let mut visual = opened.visual(cx);
    let list = visual.update(|window, cx| cx.new(|cx| RefListView::new(model.clone(), window, cx)));
    let picker = visual.update(|window, cx| cx.new(|cx| RefListView::new(model, window, cx)));
    cx.update(|cx| picker.update(cx, RefListView::set_picker));
    let events = Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = events.clone();
    let _subscription = cx.update(|cx| {
        let seen_in_picker = seen.clone();
        [
            cx.subscribe(&list, move |_, event: &RefListEvent, _| {
                seen.borrow_mut().push(event.clone());
            }),
            cx.subscribe(&picker, move |_, event: &RefListEvent, _| {
                seen_in_picker.borrow_mut().push(event.clone());
            }),
        ]
    });
    let click = |list: &Entity<RefListView>, name: &str, count: usize, cx: &mut TestAppContext| {
        let labels = cx.read(|cx| list.read(cx).labels());
        let index = labels
            .iter()
            .position(|label| label == name)
            .unwrap_or_else(|| panic!("{name} is listed: {labels:?}"));
        cx.update(|cx| list.update(cx, |list, cx| list.click(index, count, cx)));
    };
    click(&list, "feature", 1, cx);
    click(&list, "feature", 2, cx);
    click(&list, "feature", 3, cx);
    click(&list, "main", 2, cx);
    click(&list, "v1", 2, cx);
    click(&picker, "feature", 2, cx);
    let events = events.borrow();
    let checkouts: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            RefListEvent::Action(RefMenuAction::Checkout, entry) => Some(entry.short_name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        checkouts,
        ["feature"],
        "only the sidebar's second click on feature: {events:?}"
    );
    assert!(
        matches!(events.first(), Some(RefListEvent::Picked(entry)) if entry.short_name == "feature"),
        "the first click picks: {events:?}"
    );
}

#[gpui::test]
fn a_trusted_host_key_retries_with_it(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    {
        let mut state = opened.actions.state();
        state.upstream = Some(UpstreamStatus {
            url: "git.example.com:repo.git".to_owned(),
            uses_ssh: true,
            ..upstream()
        });
        state.fail_next.insert(
            ActionKind::Fetch,
            ActionError::UnknownHostKey {
                op: "fetch",
                host: "git.example.com".to_owned(),
                key_type: "ssh-ed25519".to_owned(),
                fingerprint: "SHA256:abc".to_owned(),
            },
        );
    }
    let sync = opened.sync(cx);
    cx.update(|cx| sync.update(cx, SyncModel::refresh_status).detach());
    wait_until(cx, |cx| {
        let sync = sync.clone();
        cx.read(|cx| {
            sync.read(cx)
                .remote_status()
                .is_some_and(|status| status.uses_ssh)
        })
    });
    opened.visual(cx).dispatch_action(Fetch);
    wait_until(cx, |cx| {
        matches!(opened.sheet(cx), Some(OpenSheet::HostKey(_)))
    });
    let Some(OpenSheet::HostKey(sheet)) = opened.sheet(cx) else {
        panic!("the host-key sheet is on screen");
    };
    let sheet = sheet
        .upgrade()
        .unwrap_or_else(|| panic!("the sheet is alive"));
    let mut visual = opened.visual(cx);
    sheet.update_in(&mut visual, HostKeySheet::trust);
    wait_until(cx, |_| opened.calls(ActionKind::Fetch).len() == 2);
    let fetches = opened.calls(ActionKind::Fetch);
    let Some(ActionCall::Fetch { remote }) = fetches.last() else {
        panic!("a retried fetch");
    };
    assert_eq!(remote.accepted_host_key.as_deref(), Some("SHA256:abc"));
}

/// Pulls into a diverged branch and waits for the sheet that names the rebase.
fn pull_until_diverged(opened: &Opened1, cx: &mut TestAppContext) {
    opened.actions.state().fail_next.insert(
        ActionKind::PullFastForward,
        ActionError::Diverged {
            branch: "main".to_owned(),
            ahead: 1,
            behind: 1,
        },
    );
    let sync = opened.sync(cx);
    cx.update(|cx| sync.update(cx, SyncModel::pull).detach());
    wait_until(cx, |cx| cx.has_pending_prompt());
    let (title, _) = cx
        .pending_prompt()
        .unwrap_or_else(|| panic!("the diverged sheet is shown"));
    assert_eq!(title, rc_git_kit::guard_copy::DIVERGED_TITLE);
}

fn exited(status: i32, lines: &[&str]) -> Outcome {
    Outcome {
        status,
        termination: Termination::Exit,
        lines: lines.iter().map(|line| (*line).to_owned()).collect(),
        stopped: None,
    }
}

fn open_runner(cx: &mut TestAppContext) -> Arc<ScriptedRunner> {
    let runner = Arc::new(ScriptedRunner::new());
    let global = OpenRunner(runner.clone());
    cx.update(|cx| cx.set_global(global));
    runner
}

#[gpui::test]
fn open_in_terminal_copies_the_rebase_and_opens_the_checkout(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let runner = open_runner(cx);
    runner.push(exited(0, &[]));
    pull_until_diverged(&opened, cx);
    cx.simulate_prompt_answer(OPEN_IN_TERMINAL);
    wait_until(cx, |_| !runner.commands().is_empty());
    let commands = runner.commands();
    assert_eq!(commands[0].executable, "/usr/bin/open");
    assert_eq!(commands[0].arguments, ["-a", "Terminal", PATH]);
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some(reconcile_command(PATH).as_str()));
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt(), "an open that worked says nothing");
}

#[gpui::test]
fn a_terminal_that_does_not_open_is_reported(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let runner = open_runner(cx);
    runner.push(exited(1, &["Unable to find application named 'Terminal'"]));
    pull_until_diverged(&opened, cx);
    cx.simulate_prompt_answer(OPEN_IN_TERMINAL);
    wait_until(cx, |cx| cx.has_pending_prompt());
    let (title, detail) = cx
        .pending_prompt()
        .unwrap_or_else(|| panic!("the failure is shown"));
    assert_eq!(title, TERMINAL_FAILURE_TITLE);
    assert!(detail.contains("Unable to find application"), "{detail}");
}

#[gpui::test]
fn copy_command_opens_nothing(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let runner = open_runner(cx);
    pull_until_diverged(&opened, cx);
    cx.simulate_prompt_answer(COPY_COMMAND);
    cx.run_until_parked();
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some(reconcile_command(PATH).as_str()));
    assert!(runner.commands().is_empty());
}

#[gpui::test]
fn a_running_fetch_is_a_task_that_its_stop_control_stops(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let sync = opened.sync(cx);
    wait_until(cx, |cx| {
        let sync = sync.clone();
        cx.read(|cx| sync.read(cx).remote_status().is_some())
    });
    let gate = Arc::new(CallGate::new());
    opened
        .actions
        .state()
        .gates
        .insert(ActionKind::Fetch, gate.clone());
    opened.visual(cx).dispatch_action(Fetch);
    wait_until(cx, |_| opened.calls(ActionKind::Fetch).len() == 1);
    assert!(gate.wait_until_arrived(), "the fetch is running");
    let (active, ended) = opened.tasks(cx);
    let [fetch] = active.as_slice() else {
        panic!("one running task: {active:?}");
    };
    assert!(ended.is_empty());
    assert_eq!(fetch.title, "Fetch");
    assert_eq!(fetch.detail.as_deref(), Some("Fetching…"));
    assert!(fetch.can_stop());

    let section = opened.task_section(cx);
    let id = fetch.id;
    cx.update(|cx| section.update(cx, |_, cx| cx.emit(TaskSectionEvent::Stop(id))));
    cx.run_until_parked();
    assert!(matches!(
        cx.read(|cx| sync.read(cx).state().clone()),
        SyncState::Cancelling(_)
    ));
    let (active, _) = opened.tasks(cx);
    assert!(
        !active[0].can_stop(),
        "a stopping task offers no second stop"
    );

    gate.open();
    wait_until(cx, |cx| opened.tasks(cx).0.is_empty());
    let (_, ended) = opened.tasks(cx);
    let [fetch] = ended.as_slice() else {
        panic!("one ended task: {ended:?}");
    };
    assert!(fetch.was_stopped());
}

#[gpui::test]
fn a_typed_commit_message_keeps_a_new_build_waiting(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    assert!(!cx.read(|cx| opened.window.read(cx).is_busy(cx)));
    let list = cx.read(|cx| {
        let window = opened.window.read(cx);
        let parts = window.changes().unwrap_or_else(|| panic!("no Changes"));
        parts.list.clone()
    });
    let mut visual = opened.visual(cx);
    list.update_in(&mut visual, |list, window, cx| {
        list.set_message("half a thought", window, cx);
    });
    assert!(cx.read(|cx| opened.window.read(cx).is_busy(cx)));
}

fn compact_layout(opened: &Opened1, on: bool, cx: &mut TestAppContext) -> VisualTestContext {
    cx.update(|cx| cx.set_global(crate::style::CompactLayout(on)));
    let mut visual = opened.visual(cx);
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
    visual
}

#[gpui::test]
fn compact_layout_fills_the_selected_change_blue_only_while_the_list_has_focus(
    cx: &mut TestAppContext,
) {
    let opened = open_changes(cx);
    let mut visual = compact_layout(&opened, true, cx);
    let list = cx.read(|cx| {
        opened
            .window
            .read(cx)
            .changes()
            .map(|parts| parts.list.clone())
    });
    let list = list.unwrap_or_else(|| panic!("no list"));
    let press = gpui::MouseDownEvent {
        button: gpui::MouseButton::Left,
        position: gpui::Point::default(),
        modifiers: gpui::Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    };
    list.update_in(&mut visual, |list, _, cx| list.press(0, &press, cx));
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("selection-fill").is_none(),
        "selected, but the list has no focus yet: grey"
    );
    let bounds = visual
        .debug_bounds("change-list")
        .unwrap_or_else(|| panic!("the change list is drawn"));
    let below_the_rows = bounds.bottom_left() + gpui::point(bounds.size.width / 2., gpui::px(-10.));
    visual.simulate_click(below_the_rows, gpui::Modifiers::none());
    visual.run_until_parked();
    let fill = visual
        .debug_bounds("selection-fill")
        .unwrap_or_else(|| panic!("a click in the list focuses it, so the row fills blue"));
    assert!(
        fill.size.width > bounds.size.width - gpui::px(4.),
        "the fill spans the list, not only the name: {fill:?}"
    );
    visual.update(gpui::Window::blur);
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("selection-fill").is_none(),
        "the list lost focus, so the selection turns grey"
    );
}

#[gpui::test]
fn compact_layout_fills_the_picked_stash_blue_only_while_the_stashes_have_focus(
    cx: &mut TestAppContext,
) {
    let opened = open_changes(cx);
    let mut visual = compact_layout(&opened, true, cx);
    let rows = visual
        .debug_bounds("stash-rows")
        .unwrap_or_else(|| panic!("the stash list is drawn"));
    visual.simulate_click(
        rows.origin + gpui::point(gpui::px(20.), gpui::px(10.)),
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    let fill = visual
        .debug_bounds("selection-fill")
        .unwrap_or_else(|| panic!("the clicked stash fills blue"));
    assert_eq!(fill.size.height, gpui::px(20.), "as tall as a History row");
    visual.update(gpui::Window::blur);
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("selection-fill").is_none(),
        "the stashes lost focus, so the selection turns grey"
    );
}

#[gpui::test]
fn the_changes_sync_row_shows_only_without_the_compact_bar(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let mut visual = compact_layout(&opened, true, cx);
    assert!(visual.debug_bounds("changes-sync").is_none());
    let mut visual = compact_layout(&opened, false, cx);
    assert!(visual.debug_bounds("changes-sync").is_some());
}

#[gpui::test]
fn compact_layout_tick_boxes_take_the_selection_blue_and_turn_white_on_it(cx: &mut TestAppContext) {
    let _opened = open_changes(cx);
    cx.update(|cx| {
        use gpui_component::ActiveTheme;
        let theme = cx.theme();
        let blue = crate::theme::selection_fill(theme);
        let (fill, mark, _) = crate::changes::tick_colors(false, true, theme);
        assert_eq!((fill, mark), (blue, gpui::white()));
        let (fill, mark, empty) = crate::changes::tick_colors(true, true, theme);
        assert_eq!((fill, mark, empty), (gpui::white(), blue, gpui::white()));
        let (fill, _, _) = crate::changes::tick_colors(false, false, theme);
        assert_eq!(fill, theme.muted_foreground, "off: grey as before");
    });
}

#[gpui::test]
fn the_compact_bar_replaces_the_mode_switch_and_navigation_until_turned_off(
    cx: &mut TestAppContext,
) {
    let opened = open_changes(cx);
    let mut visual = compact_layout(&opened, true, cx);
    for selector in [
        "compact-fetch",
        "compact-pull",
        "compact-push",
        "compact-stash",
        "compact-title",
        "compact-branch",
    ] {
        assert!(visual.debug_bounds(selector).is_some(), "{selector} shows");
    }
    assert!(visual.debug_bounds("mode-switch").is_none());
    assert!(visual.debug_bounds("navigation").is_none());

    let mut visual = compact_layout(&opened, false, cx);
    assert!(visual.debug_bounds("mode-switch").is_some());
    assert!(visual.debug_bounds("navigation").is_some());
    assert!(visual.debug_bounds("compact-fetch").is_none());
}

#[gpui::test]
fn the_compact_bar_draws_its_button_names_at_twelve_points(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let mut visual = compact_layout(&opened, true, cx);
    for selector in [
        "toolbar-label-Fetch",
        "toolbar-label-Pull",
        "toolbar-label-Push",
        "toolbar-label-Stash",
        "toolbar-label-Branch",
        "toolbar-label-Default Branch",
        "toolbar-label-Sync",
    ] {
        let label = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        assert_eq!(
            label.size.height,
            gpui::px(15.),
            "{selector}: 12 pt text at the button's 1.25 line height"
        );
    }
}

#[gpui::test]
fn the_compact_bar_puts_the_push_count_in_a_badge(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let sync = opened.sync(cx);
    wait_until(cx, |cx| {
        let sync = sync.clone();
        cx.read(|cx| sync.read(cx).remote_status().is_some())
    });
    let mut visual = compact_layout(&opened, true, cx);
    assert!(
        visual.debug_bounds("count-badge").is_none(),
        "nothing to push"
    );
    opened.actions.state().upstream = Some(UpstreamStatus {
        ahead: 3,
        ..upstream()
    });
    cx.update(|cx| sync.update(cx, SyncModel::refresh_status).detach());
    wait_until(cx, |cx| {
        let sync = sync.clone();
        cx.read(|cx| {
            sync.read(cx)
                .remote_status()
                .is_some_and(|status| status.ahead == 3)
        })
    });
    let mut visual = compact_layout(&opened, true, cx);
    let badge = visual
        .debug_bounds("count-badge")
        .unwrap_or_else(|| panic!("the push count shows in a badge"));
    let push = visual.debug_bounds("compact-push").unwrap();
    assert!(push.contains(&badge.center()), "the badge sits in Push");
}

#[gpui::test]
fn the_compact_bar_fetch_runs_the_guarded_fetch_the_menu_runs(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let sync = opened.sync(cx);
    wait_until(cx, |cx| {
        let sync = sync.clone();
        cx.read(|cx| sync.read(cx).remote_status().is_some())
    });
    let mut visual = compact_layout(&opened, true, cx);
    let fetch = visual
        .debug_bounds("compact-fetch")
        .unwrap_or_else(|| panic!("compact-fetch is drawn"));
    visual.simulate_click(fetch.center(), gpui::Modifiers::none());
    wait_until(cx, |_| opened.calls(ActionKind::Fetch).len() == 1);
    let tasks = opened.tasks(cx);
    let titles: Vec<_> = tasks
        .0
        .iter()
        .chain(tasks.1.iter())
        .map(|task| task.title.clone())
        .collect();
    assert_eq!(
        titles,
        ["Fetch"],
        "the same sync workflow as Repository > Fetch"
    );
}

#[gpui::test]
fn the_compact_bar_stash_stashes_the_ticked_files_as_the_commit_box_does(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let model = opened.changes(cx);
    let ticked = cx.read(|cx| model.read(cx).ticked_paths());
    assert!(!ticked.is_empty());
    let mut visual = compact_layout(&opened, true, cx);
    let stash = visual
        .debug_bounds("compact-stash")
        .unwrap_or_else(|| panic!("compact-stash is drawn"));
    visual.simulate_click(stash.center(), gpui::Modifiers::none());
    wait_until(cx, |cx| {
        matches!(opened.sheet(cx), Some(OpenSheet::Challenge(_)))
    });
    assert!(
        opened.calls(ActionKind::StashPush).is_empty(),
        "the guard asks first"
    );
    let Some(OpenSheet::Challenge(sheet)) = opened.sheet(cx) else {
        panic!("the stash challenge is on screen");
    };
    let sheet = sheet
        .upgrade()
        .unwrap_or_else(|| panic!("the sheet is alive"));
    let mut visual = opened.visual(cx);
    sheet.update_in(
        &mut visual,
        crate::sheets::challenge::ChallengeSheet::confirm,
    );
    wait_until(cx, |_| !opened.calls(ActionKind::StashPush).is_empty());
    let stashes = opened.calls(ActionKind::StashPush);
    let [ActionCall::StashPush { paths, message, .. }] = stashes.as_slice() else {
        panic!("one stash: {stashes:?}");
    };
    assert_eq!(paths, &ticked);
    assert_eq!(message, &None);
}

#[gpui::test]
fn discard_hunk_in_a_hunk_bar_asks_and_leaves_the_tick_alone(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let model = opened.changes(cx);
    let list = cx.read(|cx| {
        let window = opened.window.read(cx);
        window
            .changes()
            .unwrap_or_else(|| panic!("no Changes"))
            .list
            .clone()
    });
    let mut visual = opened.visual(cx);
    let press = gpui::MouseDownEvent {
        button: gpui::MouseButton::Left,
        position: gpui::Point::default(),
        modifiers: gpui::Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    };
    list.update_in(&mut visual, |list, _, cx| list.press(0, &press, cx));
    wait_until(cx, |cx| {
        let model = model.clone();
        cx.read(|cx| {
            matches!(
                model.read(cx).diff_state(),
                rc_git_kit::changes::WorktreeDiffState::Loaded(..)
            )
        })
    });
    let mut visual = opened.visual(cx);
    visual.run_until_parked();
    let action = visual
        .debug_bounds("diff-header-action-1")
        .unwrap_or_else(|| panic!("the second hunk's bar holds the action"));
    visual.simulate_click(action.center(), gpui::Modifiers::none());
    wait_until(cx, |cx| {
        matches!(opened.sheet(cx), Some(OpenSheet::Challenge(_)))
    });
    assert!(opened.calls(ActionKind::DiscardHunks).is_empty());
    assert!(
        !cx.read(|cx| model.read(cx).is_partially_ticked("a.txt")),
        "the press did not reach the row, which would untick the hunk"
    );
    let Some(OpenSheet::Challenge(sheet)) = opened.sheet(cx) else {
        panic!("discarding asks first");
    };
    let sheet = sheet
        .upgrade()
        .unwrap_or_else(|| panic!("the sheet is alive"));
    let mut visual = opened.visual(cx);
    sheet.update_in(
        &mut visual,
        super::super::sheets::challenge::ChallengeSheet::confirm,
    );
    wait_until(cx, |_| !opened.calls(ActionKind::DiscardHunks).is_empty());
    let calls = opened.calls(ActionKind::DiscardHunks);
    let [ActionCall::DiscardHunks { path, stamps, .. }] = calls.as_slice() else {
        panic!("one discard: {calls:?}");
    };
    assert_eq!(path, "a.txt");
    assert_eq!(
        *stamps,
        [rc_git_kit::guard_bridge::HunkStamp::from(&hunk(10))]
    );
}

#[gpui::test]
fn the_compact_bar_branch_asks_for_a_name_as_new_branch_does(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let mut visual = compact_layout(&opened, true, cx);
    let branch = visual
        .debug_bounds("compact-branch")
        .unwrap_or_else(|| panic!("compact-branch is drawn"));
    visual.simulate_click(branch.center(), gpui::Modifiers::none());
    wait_until(cx, |cx| {
        matches!(opened.sheet(cx), Some(OpenSheet::RefName(_)))
    });
}

#[gpui::test]
fn the_uncommitted_row_menu_opens_local_changes_and_discards_every_listed_file(
    cx: &mut TestAppContext,
) {
    let opened = open_changes(cx);
    let model = opened.changes(cx);
    wait_until(cx, |cx| {
        let model = model.clone();
        cx.read(|cx| !model.read(cx).listed_paths().is_empty())
    });
    let listed = cx.read(|cx| model.read(cx).listed_paths());
    let history = cx.read(|cx| opened.window.read(cx).history().clone());
    let emit = |cx: &mut TestAppContext, action| {
        history.update(cx, |_, cx| cx.emit(HistoryEvent::Uncommitted(action)));
        cx.run_until_parked();
    };
    opened.window.update(cx, |window, cx| {
        window.switch_mode(ContentMode::History, cx);
    });
    emit(cx, UncommittedAction::Commit);
    assert_eq!(
        cx.read(|cx| opened.window.read(cx).mode()),
        ContentMode::Changes
    );

    emit(cx, UncommittedAction::DiscardAll);
    let Some(OpenSheet::Challenge(sheet)) = opened.sheet(cx) else {
        panic!("discarding asks first");
    };
    assert!(opened.calls(ActionKind::DiscardFiles).is_empty());
    let sheet = sheet
        .upgrade()
        .unwrap_or_else(|| panic!("the sheet is alive"));
    let mut visual = opened.visual(cx);
    sheet.update_in(
        &mut visual,
        super::super::sheets::challenge::ChallengeSheet::confirm,
    );
    wait_until(cx, |_| !opened.calls(ActionKind::DiscardFiles).is_empty());
    let calls = opened.calls(ActionKind::DiscardFiles);
    let [ActionCall::DiscardFiles { paths, .. }] = calls.as_slice() else {
        panic!("one discard: {calls:?}");
    };
    assert_eq!(*paths, listed);
}

fn change_list(opened: &Opened1, cx: &TestAppContext) -> Entity<ChangeListView> {
    cx.read(|cx| {
        let window = opened.window.read(cx);
        window
            .changes()
            .unwrap_or_else(|| panic!("no Changes"))
            .list
            .clone()
    })
}

#[gpui::test]
fn the_change_list_takes_arrows_space_and_delete(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let model = opened.changes(cx);
    let list = change_list(&opened, cx);
    let mut visual = opened.visual(cx);
    let selected = |visual: &VisualTestContext| {
        let mut keys: Vec<String> =
            visual.read(|cx| list.read(cx).selected.iter().cloned().collect());
        keys.sort();
        keys
    };
    let ticked = |visual: &VisualTestContext| visual.read(|cx| model.read(cx).ticked_paths());

    visual.simulate_keystrokes("down");
    assert!(selected(&visual).is_empty(), "the list has no focus yet");
    list.update_in(&mut visual, |list, window, cx| {
        window.focus(&list.focus, cx);
    });

    visual.simulate_keystrokes("down");
    assert_eq!(selected(&visual), ["a.txt"]);
    assert_eq!(
        visual.read(|cx| model.read(cx).selected_path().map(str::to_owned)),
        Some("a.txt".to_owned()),
        "the diff follows the arrows"
    );
    visual.simulate_keystrokes("down shift-down");
    assert_eq!(selected(&visual), ["b.txt", "c.txt"]);

    visual.simulate_keystrokes("space");
    assert_eq!(ticked(&visual), ["a.txt"]);
    visual.simulate_keystrokes("space");
    assert_eq!(ticked(&visual), ["a.txt", "b.txt", "c.txt"]);

    visual.simulate_keystrokes("shift-up");
    assert_eq!(
        selected(&visual),
        ["b.txt"],
        "Shift+Up shrinks back to the anchor"
    );

    visual.simulate_keystrokes("shift-down backspace");
    wait_until(cx, |cx| {
        matches!(opened.sheet(cx), Some(OpenSheet::Challenge(_)))
    });
    assert!(
        opened.calls(ActionKind::DiscardFiles).is_empty(),
        "the guard asks first"
    );
    let Some(OpenSheet::Challenge(sheet)) = opened.sheet(cx) else {
        panic!("discarding asks first");
    };
    let sheet = sheet
        .upgrade()
        .unwrap_or_else(|| panic!("the sheet is alive"));
    let mut visual = opened.visual(cx);
    sheet.update_in(
        &mut visual,
        crate::sheets::challenge::ChallengeSheet::confirm,
    );
    wait_until(cx, |_| !opened.calls(ActionKind::DiscardFiles).is_empty());
    let calls = opened.calls(ActionKind::DiscardFiles);
    let [ActionCall::DiscardFiles { paths, .. }] = calls.as_slice() else {
        panic!("one discard: {calls:?}");
    };
    assert_eq!(*paths, ["b.txt", "c.txt"]);
}

#[gpui::test]
fn left_and_right_fold_a_change_folder(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let model = opened.changes(cx);
    opened.repo.state().status_report.entries = vec![
        entry("src/a.rs", WorktreeStatus::Modified),
        entry("src/b.rs", WorktreeStatus::Modified),
        entry("top.rs", WorktreeStatus::Modified),
    ];
    model
        .update(cx, |model, cx| {
            model.set_grouping(ChangeGrouping::Folders, cx)
        })
        .unwrap_or_else(|error| panic!("{error}"));
    let list = change_list(&opened, cx);
    model.update(cx, |model, cx| model.refresh(cx).detach());
    wait_until(cx, |cx| {
        cx.read(|cx| list.read(cx).labels() == ["src", "a.rs", "b.rs", "top.rs"])
    });
    let mut visual = opened.visual(cx);
    list.update_in(&mut visual, |list, window, cx| {
        window.focus(&list.focus, cx);
    });
    visual.simulate_keystrokes("down down down left");
    let state = |visual: &VisualTestContext| {
        visual.read(|cx| {
            let list = list.read(cx);
            (list.cursor.clone(), list.labels())
        })
    };
    let names = |labels: &[&str]| labels.iter().map(|&name| name.to_owned()).collect();
    let src = Some("src/".to_owned());
    let all: Vec<String> = names(&["src", "a.rs", "b.rs", "top.rs"]);
    assert_eq!(
        state(&visual),
        (src.clone(), all.clone()),
        "Left on a file goes to its folder"
    );
    visual.simulate_keystrokes("left");
    assert_eq!(state(&visual), (src.clone(), names(&["src", "top.rs"])));
    visual.simulate_keystrokes("space");
    assert_eq!(
        visual.read(|cx| model.read(cx).ticked_paths()),
        ["top.rs"],
        "a folded folder still covers its files"
    );
    visual.simulate_keystrokes("right");
    assert_eq!(state(&visual), (src, all));
}

#[gpui::test]
fn tab_reaches_the_change_list(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let list = change_list(&opened, cx);
    let mut visual = opened.visual(cx);
    let reached = (0..40).any(|_| {
        visual.simulate_keystrokes("tab");
        list.update_in(&mut visual, |list, window, _| list.focus.is_focused(window))
    });
    assert!(reached);
}

#[gpui::test]
fn the_sidebar_command_waits_while_the_diff_fills_the_window(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let mut visual = opened.visual(cx);
    let available = |visual: &mut VisualTestContext| {
        visual.run_until_parked();
        visual.update(|window, cx| window.is_action_available(&ToggleSidebar, cx))
    };
    assert!(available(&mut visual));
    visual.dispatch_action(ToggleDiffExpanded);
    assert!(!available(&mut visual), "no sidebar to show or hide");
    visual.dispatch_action(ToggleDiffExpanded);
    assert!(available(&mut visual));
}

#[gpui::test]
fn keys_typed_with_a_rows_menu_open_leave_the_selection_alone(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let model = opened.changes(cx);
    let list = change_list(&opened, cx);
    let mut visual = opened.visual(cx);
    list.update_in(&mut visual, |list, window, cx| {
        window.focus(&list.focus, cx);
    });
    visual.simulate_keystrokes("down");
    let ticked = visual.read(|cx| model.read(cx).ticked_paths());

    let bounds = visual
        .debug_bounds("change-list")
        .unwrap_or_else(|| panic!("no change list"));
    let second = gpui::point(bounds.left() + gpui::px(60.), bounds.top() + gpui::px(39.));
    let none = gpui::Modifiers::none();
    visual.simulate_mouse_down(second, gpui::MouseButton::Right, none);
    visual.simulate_mouse_up(second, gpui::MouseButton::Right, none);
    visual.run_until_parked();
    assert!(
        list.update_in(&mut visual, |list, window, _| {
            !list.focus.is_focused(window)
        }),
        "the row's menu took the focus"
    );

    visual.simulate_keystrokes("space");
    assert_eq!(visual.read(|cx| model.read(cx).ticked_paths()), ticked);
    visual.simulate_keystrokes("backspace");
    visual.run_until_parked();
    assert!(opened.sheet(cx).is_none(), "nothing was asked");
}

#[gpui::test]
fn the_repository_menu_ticks_commits_and_discards_only_while_changes_shows(
    cx: &mut TestAppContext,
) {
    let opened = open_changes(cx);
    let model = opened.changes(cx);
    let list = change_list(&opened, cx);
    let mut visual = opened.visual(cx);
    visual.run_until_parked();
    let available = |visual: &mut VisualTestContext, action: &dyn gpui::Action| {
        visual.run_until_parked();
        visual.update(|window, cx| window.is_action_available(action, cx))
    };
    assert!(!available(&mut visual, &Commit), "no message yet");
    assert!(available(&mut visual, &StashChanges));

    visual.dispatch_action(UntickAll);
    assert!(visual.read(|cx| model.read(cx).ticked_paths().is_empty()));
    assert!(!available(&mut visual, &StashChanges), "nothing is ticked");
    visual.dispatch_action(TickAll);
    assert_eq!(visual.read(|cx| model.read(cx).ticked_paths()).len(), 3);

    list.update_in(&mut visual, |list, window, cx| {
        list.set_message("Ship it", window, cx);
    });
    assert!(available(&mut visual, &Commit));
    visual.dispatch_action(ShowHistory);
    assert!(!available(&mut visual, &Commit));
    assert!(!available(&mut visual, &TickAll));
    assert!(!available(&mut visual, &DiscardAllChanges));
    assert!(
        !available(&mut visual, &StashChanges),
        "no list and no Stash button on screen"
    );
    visual.update(|_, cx| {
        cx.set_global(crate::style::CompactLayout(true));
        cx.refresh_windows();
    });
    assert!(
        available(&mut visual, &StashChanges),
        "the toolbar has Stash"
    );
    visual.update(|_, cx| {
        cx.set_global(crate::style::CompactLayout(false));
        cx.refresh_windows();
    });
    visual.dispatch_action(ShowChanges);
    assert!(available(&mut visual, &DiscardAllChanges));

    let listed: [&dyn gpui::Action; 4] = [&Commit, &TickAll, &UntickAll, &DiscardAllChanges];
    for hide in [&ToggleSidebar as &dyn gpui::Action, &ToggleDiffExpanded] {
        for shown in [false, true] {
            visual.update(|window, cx| window.dispatch_action(hide.boxed_clone(), cx));
            for action in listed {
                assert_eq!(
                    available(&mut visual, action),
                    shown,
                    "{} after {}",
                    action.name(),
                    hide.name()
                );
            }
        }
    }

    visual.update(|_, cx| {
        let bindings = crate::menus::key_bindings(cx).unwrap_or_else(|error| panic!("{error}"));
        cx.bind_keys(bindings);
    });
    for (typing, commits) in [(false, 1), (true, 2)] {
        list.update_in(&mut visual, |list, window, cx| {
            list.set_message("Ship it", window, cx);
            if typing {
                list.focus_message(window, cx);
            } else {
                window.focus(&list.focus, cx);
            }
        });
        visual.run_until_parked();
        visual.simulate_keystrokes("cmd-enter");
        wait_until(cx, |cx| cx.read(|cx| list.read(cx).message(cx).is_empty()));
        cx.run_until_parked();
        assert_eq!(
            opened.calls(ActionKind::Commit).len(),
            commits,
            "one commit a press, typing: {typing}"
        );
        let model = model.clone();
        wait_until(cx, |cx| {
            cx.read(|cx| model.read(cx).tick_summary().has_selection)
        });
    }
}

#[gpui::test]
fn hiding_what_had_the_keyboard_keeps_the_window_commands(cx: &mut TestAppContext) {
    let opened = open_changes(cx);
    let list = change_list(&opened, cx);
    let mut visual = opened.visual(cx);
    let hides: [(&dyn gpui::Action, &dyn gpui::Action); 3] = [
        (&ToggleSidebar, &ToggleSidebar),
        (&ToggleDiffExpanded, &ToggleDiffExpanded),
        (&ShowHistory, &ShowChanges),
    ];
    for typing in [false, true] {
        for (hide, undo) in hides {
            list.update_in(&mut visual, |list, window, cx| {
                if typing {
                    list.focus_message(window, cx);
                } else {
                    window.focus(&list.focus, cx);
                }
            });
            visual.run_until_parked();
            visual.update(|window, cx| window.dispatch_action(hide.boxed_clone(), cx));
            visual.run_until_parked();
            for action in [undo, &ShowChanges, &Fetch] {
                assert!(
                    visual.update(|window, cx| window.is_action_available(action, cx)),
                    "{} after {}, typing: {typing}",
                    action.name(),
                    hide.name()
                );
            }
            visual.update(|window, cx| window.dispatch_action(undo.boxed_clone(), cx));
            visual.run_until_parked();
        }
    }
}
