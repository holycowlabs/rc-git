//! The compact layout's worktree status block: the text it decides, and the mainline comparison
//! the model reads only while the layout is on and only when a commit moved.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{AppContext, Entity, TestAppContext};
use rc_git_core::{AheadBehind, DefaultBranch, Head, Oid, RefKind, RefListing};
use rc_git_guard::actions::UpstreamStatus;
use rc_git_kit::back_forward::ContentMode;
use rc_git_kit::blocking::blocking;
use rc_git_kit::browser::BrowserModel;
use rc_git_kit::fake::{CallGate, FakeRepository, branch, oid};
use rc_git_kit::fake::{FakeActions, commit_summary};
use rc_git_kit::platform::credentials::MemoryCredentialStore;
use rc_git_kit::platform::host_keys::MemoryHostKeyStore;
use rc_git_kit::platform::settings::MemorySettings;
use rc_git_kit::sync::SyncModel;
use rc_git_kit::worktree_status::{
    AHEAD_BEHIND_SCAN, ALL_COMMITS, CommitLine, Comparison, FILES, HeaderComparison, LIST_LIMIT,
    LOCAL_CHANGES, LocalChanges, ModeShortcut, StatusRow, UNKNOWN_COUNT, UPSTREAM, WorktreeInputs,
    WorktreeStatus, WorktreeStatusModel, branch_tooltip, count_text, header_comparisons,
    mainline_ref, mode_shortcuts, more_label, not_pulled_from, not_pulled_title, not_pushed_title,
};

const HEAD_COMMIT: u8 = 0x11;
const MAIN_TIP: u8 = 0x22;
const NEXT_COMMIT: u8 = 0x33;
const FEATURE_TIP: u8 = 0x44;

fn counts(ahead: usize, behind: usize, complete: bool) -> AheadBehind {
    AheadBehind {
        ahead,
        behind,
        complete,
        scanned: ahead + behind,
        ahead_commits: Vec::new(),
        behind_commits: Vec::new(),
    }
}

fn on_branch(name: &str, target: Oid) -> Head {
    Head {
        ref_name: Some(format!("refs/heads/{name}")),
        target: Some(target),
        exact_ref_name: true,
    }
}

fn upstream(upstream_ref: &str, ahead: usize, behind: usize) -> UpstreamStatus {
    UpstreamStatus {
        branch: "feature".to_owned(),
        remote: "origin".to_owned(),
        upstream_ref: upstream_ref.to_owned(),
        url: "https://example.com/repo.git".to_owned(),
        host: "example.com".to_owned(),
        ahead,
        behind,
        has_upstream: true,
        published: true,
        uses_ssh: false,
    }
}

fn comparison(full_name: &str, counted: AheadBehind) -> Comparison {
    Comparison {
        full_name: full_name.to_owned(),
        short_name: full_name.trim_start_matches("refs/remotes/").to_owned(),
        head: oid(HEAD_COMMIT),
        tip: oid(MAIN_TIP),
        counts: counted,
    }
}

fn inputs<'a>(
    head: &'a Head,
    upstream: Option<&'a UpstreamStatus>,
    mainline: Option<&'a Comparison>,
) -> WorktreeInputs<'a> {
    WorktreeInputs {
        work_dir: Some(Path::new("/repos/feature-tree")),
        linked: true,
        head: Some(head),
        upstream,
        mainline,
        changes: LocalChanges::Counted {
            count: 4,
            complete: true,
            current: true,
        },
    }
}

#[test]
fn a_count_the_walk_could_not_finish_reads_as_a_floor() {
    assert_eq!(count_text(2, true), "2");
    assert_eq!(count_text(10_000, false), "10000+");
}

#[test]
fn the_local_changes_page_titles_its_sections_and_says_how_many_are_not_listed() {
    assert_eq!(not_pushed_title(2, true), "Not pushed (2)");
    assert_eq!(
        not_pulled_title("origin/main", 10_000, false),
        "Not pulled from origin/main (10000+)"
    );
    assert_eq!(more_label(50, 50, true), None);
    assert_eq!(more_label(50, 62, true).as_deref(), Some("and 12 more"));
    assert_eq!(more_label(50, 62, false).as_deref(), Some("12+ more"));
}

#[test]
fn unpulled_commits_are_listed_from_the_upstream_unless_it_is_the_mainline() {
    let names = |pair: [Option<&Comparison>; 2]| {
        pair.map(|other| other.map(|other| other.short_name.clone()))
    };
    let main = comparison("refs/remotes/origin/main", counts(0, 2, true));
    let feature = comparison("refs/remotes/origin/feature", counts(0, 1, true));
    assert_eq!(
        names(not_pulled_from(Some(&main), None)),
        [Some("origin/main".to_owned()), None],
        "on the mainline branch its upstream lists them"
    );
    assert_eq!(
        names(not_pulled_from(Some(&main), Some(&main))),
        [None, Some("origin/main".to_owned())],
        "the same commits are not listed twice"
    );
    assert_eq!(
        names(not_pulled_from(Some(&feature), Some(&main))),
        [
            Some("origin/feature".to_owned()),
            Some("origin/main".to_owned())
        ]
    );
    assert_eq!(names(not_pulled_from(None, None)), [None, None]);
}

#[test]
fn a_commit_line_shows_title_author_short_hash_and_date() {
    let commit = commit_summary(oid(0xab), &[], "Fix the thing");
    let line = CommitLine::new(&commit, |_| 0);
    assert_eq!(line.title, "Fix the thing");
    assert_eq!(line.author, "Test Author");
    assert_eq!(line.short_hash, "abababa");
    assert!(!line.date.is_empty());
}

#[test]
fn the_mainline_ref_prefers_origin_and_falls_back_to_another_remote() {
    let refs = vec![
        branch("upstream/main", oid(1), RefKind::RemoteBranch),
        branch("origin/main", oid(2), RefKind::RemoteBranch),
        branch("main", oid(3), RefKind::LocalBranch),
    ];
    let found = mainline_ref(&refs, "main").map(|entry| entry.target);
    assert_eq!(found, Some(oid(2)));
    let found = mainline_ref(&refs[..1], "main").map(|entry| entry.target);
    assert_eq!(found, Some(oid(1)));
    assert!(mainline_ref(&refs[2..], "main").is_none());
}

#[test]
fn the_block_names_the_folder_branch_both_comparisons_and_the_change_count() {
    let head = on_branch("feature", oid(HEAD_COMMIT));
    let tracking = upstream("refs/remotes/origin/feature", 2, 0);
    let mainline = comparison("refs/remotes/origin/main", counts(2, 1, true));
    let status = WorktreeStatus::new(&inputs(&head, Some(&tracking), Some(&mainline))).unwrap();
    assert_eq!(
        status,
        WorktreeStatus {
            folder: "feature-tree".to_owned(),
            linked: true,
            branch: "feature".to_owned(),
            upstream: Some(StatusRow {
                label: "vs origin/feature".to_owned(),
                name: "origin/feature".to_owned(),
                ahead: "2".to_owned(),
                behind: "0".to_owned(),
            }),
            mainline: Some(StatusRow {
                label: "vs origin/main".to_owned(),
                name: "origin/main".to_owned(),
                ahead: "2".to_owned(),
                behind: "1".to_owned(),
            }),
            changes: "4".to_owned(),
            changes_current: true,
        }
    );
}

#[test]
fn the_branch_tooltip_lists_the_upstream_then_the_mainline() {
    let head = on_branch("feature", oid(HEAD_COMMIT));
    let tracking = upstream("refs/remotes/origin/feature", 2, 0);
    let mainline = comparison("refs/remotes/origin/main", counts(2, 1, true));
    let status = WorktreeStatus::new(&inputs(&head, Some(&tracking), Some(&mainline))).unwrap();
    assert_eq!(
        branch_tooltip(&status).as_deref(),
        Some("vs origin/feature \u{2191}2 \u{2193}0\nvs origin/main \u{2191}2 \u{2193}1")
    );
    let unpublished = WorktreeStatus::new(&inputs(&head, None, None)).unwrap();
    assert_eq!(branch_tooltip(&unpublished), None);
}

#[test]
fn the_header_line_names_the_upstream_then_the_mainline() {
    let head = on_branch("feature", oid(HEAD_COMMIT));
    let tracking = upstream("refs/remotes/origin/feature", 2, 0);
    let mainline = comparison("refs/remotes/origin/main", counts(2, 1, true));
    let status = WorktreeStatus::new(&inputs(&head, Some(&tracking), Some(&mainline))).unwrap();
    assert_eq!(
        header_comparisons(&status),
        [
            HeaderComparison {
                counts: "\u{2191}2 \u{2193}0".to_owned(),
                against: UPSTREAM.to_owned(),
            },
            HeaderComparison {
                counts: "\u{2191}2 \u{2193}1".to_owned(),
                against: "origin/main".to_owned(),
            },
        ]
    );
    let unpublished = WorktreeStatus::new(&inputs(&head, None, None)).unwrap();
    assert!(header_comparisons(&unpublished).is_empty());
}

#[test]
fn rows_that_do_not_apply_are_hidden() {
    let head = on_branch("main", oid(HEAD_COMMIT));
    let tracking = upstream("refs/remotes/origin/main", 0, 0);
    let mainline = comparison("refs/remotes/origin/main", counts(0, 0, true));
    let status = WorktreeStatus::new(&inputs(&head, Some(&tracking), Some(&mainline))).unwrap();
    assert!(status.upstream.is_some());
    assert_eq!(
        status.mainline, None,
        "the mainline is the upstream already"
    );

    let unpublished = UpstreamStatus {
        published: false,
        ..upstream("refs/remotes/origin/feature", 0, 0)
    };
    let status = WorktreeStatus::new(&inputs(&head, Some(&unpublished), None)).unwrap();
    assert_eq!((status.upstream, status.mainline), (None, None));

    let bare = WorktreeInputs {
        work_dir: None,
        ..inputs(&head, None, None)
    };
    assert_eq!(WorktreeStatus::new(&bare), None);
}

#[test]
fn a_detached_head_an_incomplete_walk_and_an_unscanned_list_read_as_such() {
    let head = Head {
        ref_name: None,
        target: Some(oid(0xab)),
        exact_ref_name: true,
    };
    let mainline = comparison("refs/remotes/origin/main", counts(10_000, 3, false));
    let status = WorktreeStatus::new(&WorktreeInputs {
        changes: LocalChanges::Unknown,
        ..inputs(&head, None, Some(&mainline))
    })
    .unwrap();
    assert_eq!(status.branch, "detached at abababa");
    let row = status.mainline.unwrap();
    assert_eq!((row.ahead.as_str(), row.behind.as_str()), ("10000+", "3+"));
    assert_eq!(
        (status.changes.as_str(), status.changes_current),
        (UNKNOWN_COUNT, false)
    );
}

#[test]
fn the_shortcuts_carry_the_change_count_and_light_the_mode_shown() {
    let head = on_branch("feature", oid(HEAD_COMMIT));
    let status = WorktreeStatus::new(&WorktreeInputs {
        changes: LocalChanges::Counted {
            count: 4,
            complete: true,
            current: false,
        },
        ..inputs(&head, None, None)
    });
    let rows = mode_shortcuts(status.as_ref(), Some(ContentMode::History));
    assert_eq!(
        rows,
        [
            ModeShortcut {
                mode: ContentMode::Changes,
                label: LOCAL_CHANGES,
                count: Some("4".to_owned()),
                count_current: false,
                active: false,
            },
            ModeShortcut {
                mode: ContentMode::History,
                label: ALL_COMMITS,
                count: None,
                count_current: false,
                active: true,
            },
            ModeShortcut {
                mode: ContentMode::Files,
                label: FILES,
                count: None,
                count_current: false,
                active: false,
            },
        ]
    );
    assert!(
        mode_shortcuts(status.as_ref(), None)
            .iter()
            .all(|row| !row.active),
        "a ref row holds the selection"
    );
    let bare: Vec<_> = mode_shortcuts(None, Some(ContentMode::Files))
        .into_iter()
        .map(|row| row.mode)
        .collect();
    assert_eq!(bare, [ContentMode::History, ContentMode::Files]);
}

fn repo(head: Head) -> FakeRepository {
    let repo = FakeRepository::new();
    {
        let mut state = repo.state();
        state.listing = RefListing {
            refs: vec![
                branch("feature", oid(HEAD_COMMIT), RefKind::LocalBranch),
                branch("main", oid(MAIN_TIP), RefKind::LocalBranch),
                branch("origin/main", oid(MAIN_TIP), RefKind::RemoteBranch),
            ],
            broken: Vec::new(),
        };
        state.head = head;
        state.default_branch = Some(DefaultBranch {
            name: "main".to_owned(),
            exact_name: true,
        });
        state
            .ahead_behinds
            .insert((oid(HEAD_COMMIT), oid(MAIN_TIP)), counts(1, 2, true));
        state
            .ahead_behinds
            .insert((oid(NEXT_COMMIT), oid(MAIN_TIP)), counts(2, 2, true));
        state
            .ahead_behinds
            .insert((oid(HEAD_COMMIT), oid(FEATURE_TIP)), counts(1, 0, true));
    }
    repo
}

async fn attached(
    cx: &mut TestAppContext,
    repo: &FakeRepository,
) -> (Entity<BrowserModel>, Entity<WorktreeStatusModel>) {
    cx.executor().allow_parking();
    let browser = cx.new(|cx| BrowserModel::new(Arc::new(MemorySettings::new()), cx));
    let status = cx.new(|cx| WorktreeStatusModel::new(browser.clone(), cx));
    let repository = Arc::new(repo.clone());
    browser
        .update(cx, |model, cx| model.attach(repository, cx))
        .await;
    cx.run_until_parked();
    (browser, status)
}

async fn enable(cx: &mut TestAppContext, status: &Entity<WorktreeStatusModel>) {
    status
        .update(cx, |model, cx| model.set_enabled(true, cx))
        .await;
    cx.run_until_parked();
}

/// Runs the app until `done` holds. The reads run on real threads, which `run_until_parked`
/// does not wait for; the deadline only bounds a hang and never decides an outcome.
fn wait_until(cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for the read");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn calls(repo: &FakeRepository) -> Vec<(Oid, Oid, usize, usize)> {
    repo.state().ahead_behind_calls.clone()
}

fn mainline_counts(cx: &TestAppContext, status: &Entity<WorktreeStatusModel>) -> Option<usize> {
    cx.read(|cx| {
        status
            .read(cx)
            .mainline()
            .map(|comparison| comparison.counts.ahead)
    })
}

#[gpui::test]
async fn nothing_is_read_while_the_compact_layout_is_off(cx: &mut TestAppContext) {
    let repo = repo(on_branch("feature", oid(HEAD_COMMIT)));
    let (browser, status) = attached(cx, &repo).await;
    browser.update(cx, BrowserModel::refresh_refs).await;
    status.update(cx, WorktreeStatusModel::refresh).await;
    cx.run_until_parked();
    assert!(calls(&repo).is_empty());
    assert_eq!(mainline_counts(cx, &status), None);
}

#[gpui::test]
async fn turning_it_on_compares_head_with_the_mainline_once_until_a_commit_moves(
    cx: &mut TestAppContext,
) {
    let repo = repo(on_branch("feature", oid(HEAD_COMMIT)));
    let (browser, status) = attached(cx, &repo).await;
    enable(cx, &status).await;
    let first = (
        oid(HEAD_COMMIT),
        oid(MAIN_TIP),
        LIST_LIMIT,
        AHEAD_BEHIND_SCAN,
    );
    assert_eq!(calls(&repo), [first]);
    assert_eq!(mainline_counts(cx, &status), Some(1));

    browser.update(cx, BrowserModel::refresh_refs).await;
    cx.run_until_parked();
    assert_eq!(calls(&repo), [first], "neither commit moved");

    repo.state().head = on_branch("feature", oid(NEXT_COMMIT));
    browser.update(cx, BrowserModel::refresh_refs).await;
    wait_until(cx, |cx| mainline_counts(cx, &status) == Some(2));
    assert_eq!(calls(&repo).len(), 2);

    status
        .update(cx, |model, cx| model.set_enabled(false, cx))
        .await;
    assert_eq!(mainline_counts(cx, &status), None);
}

#[gpui::test]
async fn on_the_mainline_branch_itself_nothing_is_compared(cx: &mut TestAppContext) {
    let repo = repo(on_branch("main", oid(MAIN_TIP)));
    let (_, status) = attached(cx, &repo).await;
    enable(cx, &status).await;
    assert!(calls(&repo).is_empty());
    assert_eq!(mainline_counts(cx, &status), None);
}

#[gpui::test]
async fn a_failed_read_is_reported_and_retried_on_the_next_refresh(cx: &mut TestAppContext) {
    let repo = repo(on_branch("feature", oid(HEAD_COMMIT)));
    repo.state().ahead_behinds.clear();
    let (_, status) = attached(cx, &repo).await;
    enable(cx, &status).await;
    let error = cx.read(|cx| status.read(cx).error().map(str::to_owned));
    assert!(error.is_some_and(|message| message.contains("missing")));
    status.update(cx, WorktreeStatusModel::refresh).await;
    assert_eq!(calls(&repo).len(), 2);
}

#[gpui::test]
async fn a_read_overtaken_by_a_newer_one_is_dropped(cx: &mut TestAppContext) {
    let repo = repo(on_branch("feature", oid(HEAD_COMMIT)));
    let gate = Arc::new(CallGate::new());
    repo.state().ahead_behind_gate = Some(Arc::clone(&gate));
    let (browser, status) = attached(cx, &repo).await;
    let first = status.update(cx, |model, cx| model.set_enabled(true, cx));
    let waiting = Arc::clone(&gate);
    let came = blocking(&cx.executor(), move || waiting.wait_until_arrived()).await;
    assert!(came, "the first read never reached its gate");

    repo.state().head = on_branch("feature", oid(NEXT_COMMIT));
    browser.update(cx, BrowserModel::refresh_refs).await;
    wait_until(cx, |cx| mainline_counts(cx, &status) == Some(2));

    gate.open();
    first.await;
    cx.run_until_parked();
    assert_eq!(
        mainline_counts(cx, &status),
        Some(2),
        "the stale count was dropped"
    );
}

#[gpui::test]
async fn the_upstream_from_the_sync_status_is_compared_too(cx: &mut TestAppContext) {
    let repo = repo(on_branch("feature", oid(HEAD_COMMIT)));
    repo.state().listing.refs.push(branch(
        "origin/feature",
        oid(FEATURE_TIP),
        RefKind::RemoteBranch,
    ));
    let actions = FakeActions::new();
    actions.state().upstream = Some(upstream("refs/remotes/origin/feature", 1, 0));
    let sync = cx.new(|_| {
        SyncModel::new(
            Arc::new(actions.clone()),
            Arc::new(MemoryCredentialStore::new()),
            Arc::new(MemoryHostKeyStore::new()),
        )
    });
    let (_, status) = attached(cx, &repo).await;
    status.update(cx, |model, cx| model.set_sync(sync.clone(), cx));
    enable(cx, &status).await;
    sync.update(cx, SyncModel::refresh_status).await;
    wait_until(cx, |cx| cx.read(|cx| status.read(cx).upstream().is_some()));
    let upstream = cx.read(|cx| status.read(cx).upstream().cloned()).unwrap();
    assert_eq!(upstream.short_name, "origin/feature");
    assert_eq!(upstream.counts.ahead, 1);
    assert!(calls(&repo).contains(&(
        oid(HEAD_COMMIT),
        oid(FEATURE_TIP),
        LIST_LIMIT,
        AHEAD_BEHIND_SCAN
    )));
}
