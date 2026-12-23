//! The compact layout's ahead/behind counts beside local branches: the label text, which remote
//! ref counts as a branch's upstream, and the model that reads only branches on screen, only
//! while the layout is on, and drops a read that went stale.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{AppContext, Entity, TestAppContext};
use rc_git_core::{AheadBehind, Head, Oid, RefKind, RefListing};
use rc_git_kit::blocking::blocking;
use rc_git_kit::branch_counts::{BRANCH_SCAN, BranchCountsModel, Upstreams, counts_label};
use rc_git_kit::browser::BrowserModel;
use rc_git_kit::fake::{CallGate, FakeRepository, branch, oid};
use rc_git_kit::platform::settings::MemorySettings;

const FEATURE_TIP: u8 = 0x11;
const FEATURE_UPSTREAM: u8 = 0x22;
const MAIN_TIP: u8 = 0x33;
const MAIN_UPSTREAM: u8 = 0x44;
const MOVED_TIP: u8 = 0x55;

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

#[test]
fn the_label_shows_each_side_that_is_not_level_capped_and_floored() {
    assert_eq!(counts_label(&counts(0, 0, true)), None);
    assert_eq!(
        counts_label(&counts(2, 0, true)).as_deref(),
        Some("\u{2191}2")
    );
    assert_eq!(
        counts_label(&counts(0, 1, true)).as_deref(),
        Some("\u{2193}1")
    );
    assert_eq!(
        counts_label(&counts(2, 1, true)).as_deref(),
        Some("\u{2191}2 \u{2193}1")
    );
    assert_eq!(
        counts_label(&counts(100, 3, false)).as_deref(),
        Some("\u{2191}99+ \u{2193}3+")
    );
}

#[test]
fn a_branch_tracks_the_same_named_remote_ref_and_head_its_sync_upstream() {
    let refs = vec![
        branch("feature", oid(1), RefKind::LocalBranch),
        branch("main", oid(2), RefKind::LocalBranch),
        branch("lonely", oid(3), RefKind::LocalBranch),
        branch("fork/main", oid(4), RefKind::RemoteBranch),
        branch("origin/main", oid(5), RefKind::RemoteBranch),
        branch("fork/feature", oid(6), RefKind::RemoteBranch),
        branch("origin/renamed", oid(7), RefKind::RemoteBranch),
        branch("v1", oid(8), RefKind::Tag),
    ];
    let upstream = |upstreams: &Upstreams<'_>, index: usize| {
        upstreams
            .of(&refs[index])
            .map(|entry| entry.short_name.clone())
    };
    let plain = Upstreams::new(&refs, None);
    assert_eq!(upstream(&plain, 0).as_deref(), Some("fork/feature"));
    assert_eq!(upstream(&plain, 1).as_deref(), Some("origin/main"));
    assert_eq!(upstream(&plain, 2), None);
    assert_eq!(upstream(&plain, 7), None, "a tag has no upstream");

    let head = Upstreams::new(
        &refs,
        Some(("refs/heads/feature", Some("refs/remotes/origin/renamed"))),
    );
    assert_eq!(upstream(&head, 0).as_deref(), Some("origin/renamed"));
    let unpublished = Upstreams::new(&refs, Some(("refs/heads/feature", None)));
    assert_eq!(upstream(&unpublished, 0), None);
    assert_eq!(upstream(&unpublished, 1).as_deref(), Some("origin/main"));
}

fn repo() -> FakeRepository {
    let repo = FakeRepository::new();
    {
        let mut state = repo.state();
        state.listing = RefListing {
            refs: vec![
                branch("feature", oid(FEATURE_TIP), RefKind::LocalBranch),
                branch("main", oid(MAIN_TIP), RefKind::LocalBranch),
                branch(
                    "origin/feature",
                    oid(FEATURE_UPSTREAM),
                    RefKind::RemoteBranch,
                ),
                branch("origin/main", oid(MAIN_UPSTREAM), RefKind::RemoteBranch),
            ],
            broken: Vec::new(),
        };
        state.head = Head {
            ref_name: Some("refs/heads/main".to_owned()),
            target: Some(oid(MAIN_TIP)),
            exact_ref_name: true,
        };
        let answers = &mut state.ahead_behinds;
        answers.insert(
            (oid(FEATURE_TIP), oid(FEATURE_UPSTREAM)),
            counts(2, 0, true),
        );
        answers.insert((oid(MAIN_TIP), oid(MAIN_UPSTREAM)), counts(0, 1, true));
        answers.insert((oid(MOVED_TIP), oid(FEATURE_UPSTREAM)), counts(3, 0, true));
    }
    repo
}

async fn attached(
    cx: &mut TestAppContext,
    repo: &FakeRepository,
) -> (Entity<BrowserModel>, Entity<BranchCountsModel>) {
    cx.executor().allow_parking();
    let browser = cx.new(|cx| BrowserModel::new(Arc::new(MemorySettings::new()), cx));
    let model = cx.new(|cx| BranchCountsModel::new(browser.clone(), cx));
    browser
        .update(cx, |browser, cx| browser.attach(Arc::new(repo.clone()), cx))
        .await;
    cx.run_until_parked();
    (browser, model)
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

fn label(cx: &TestAppContext, model: &Entity<BranchCountsModel>, name: &str) -> Option<String> {
    cx.read(|cx| model.read(cx).label(name))
}

fn shown(names: &[&str]) -> Vec<String> {
    names
        .iter()
        .map(|name| format!("refs/heads/{name}"))
        .collect()
}

#[gpui::test]
async fn nothing_is_read_while_the_compact_layout_is_off(cx: &mut TestAppContext) {
    let repo = repo();
    let (_, model) = attached(cx, &repo).await;
    model
        .update(cx, |model, cx| {
            model.set_visible(shown(&["feature", "main"]), cx)
        })
        .await;
    model.update(cx, BranchCountsModel::refresh).await;
    cx.run_until_parked();
    assert!(calls(&repo).is_empty());
    assert_eq!(label(cx, &model, "refs/heads/feature"), None);
}

#[gpui::test]
async fn only_branches_on_screen_are_read_once_until_a_tip_moves(cx: &mut TestAppContext) {
    let repo = repo();
    let (browser, model) = attached(cx, &repo).await;
    model
        .update(cx, |model, cx| model.set_enabled(true, cx))
        .await;
    model
        .update(cx, |model, cx| model.set_visible(shown(&["feature"]), cx))
        .await;
    cx.run_until_parked();
    let feature = (oid(FEATURE_TIP), oid(FEATURE_UPSTREAM), 0, BRANCH_SCAN);
    assert_eq!(calls(&repo), [feature]);
    assert_eq!(
        label(cx, &model, "refs/heads/feature").as_deref(),
        Some("\u{2191}2")
    );
    assert_eq!(label(cx, &model, "refs/heads/main"), None, "off screen");

    model
        .update(cx, |model, cx| {
            model.set_visible(shown(&["feature", "main"]), cx)
        })
        .await;
    cx.run_until_parked();
    let main = (oid(MAIN_TIP), oid(MAIN_UPSTREAM), 0, BRANCH_SCAN);
    assert_eq!(calls(&repo), [feature, main]);
    assert_eq!(
        label(cx, &model, "refs/heads/main").as_deref(),
        Some("\u{2193}1")
    );

    browser.update(cx, BrowserModel::refresh_refs).await;
    cx.run_until_parked();
    assert_eq!(calls(&repo).len(), 2, "no tip moved");

    repo.state().listing.refs[0].target = oid(MOVED_TIP);
    browser.update(cx, BrowserModel::refresh_refs).await;
    wait_until(cx, |cx| {
        label(cx, &model, "refs/heads/feature").as_deref() == Some("\u{2191}3")
    });
    assert_eq!(calls(&repo).len(), 3);

    model
        .update(cx, |model, cx| model.set_enabled(false, cx))
        .await;
    assert_eq!(label(cx, &model, "refs/heads/feature"), None);
}

#[gpui::test]
async fn a_read_in_flight_when_the_layout_turns_off_is_dropped(cx: &mut TestAppContext) {
    let repo = repo();
    let gate = Arc::new(CallGate::new());
    repo.state().ahead_behind_gate = Some(Arc::clone(&gate));
    let (_, model) = attached(cx, &repo).await;
    model
        .update(cx, |model, cx| model.set_enabled(true, cx))
        .await;
    let first = model.update(cx, |model, cx| model.set_visible(shown(&["feature"]), cx));
    let waiting = Arc::clone(&gate);
    let came = blocking(&cx.executor(), move || waiting.wait_until_arrived()).await;
    assert!(came, "the read never reached its gate");

    model
        .update(cx, |model, cx| model.set_enabled(false, cx))
        .await;
    gate.open();
    first.await;
    cx.run_until_parked();
    assert_eq!(label(cx, &model, "refs/heads/feature"), None);

    model
        .update(cx, |model, cx| model.set_enabled(true, cx))
        .await;
    wait_until(cx, |cx| label(cx, &model, "refs/heads/feature").is_some());
    assert_eq!(calls(&repo).len(), 2, "read again once back on");
}

#[gpui::test]
async fn a_failed_read_is_reported_until_a_read_succeeds(cx: &mut TestAppContext) {
    let repo = repo();
    let pair = (oid(FEATURE_TIP), oid(FEATURE_UPSTREAM));
    let answer = repo.state().ahead_behinds.remove(&pair).unwrap();
    let (_, model) = attached(cx, &repo).await;
    model
        .update(cx, |model, cx| model.set_enabled(true, cx))
        .await;
    model
        .update(cx, |model, cx| model.set_visible(shown(&["feature"]), cx))
        .await;
    cx.run_until_parked();
    let error = cx.read(|cx| model.read(cx).error().map(str::to_owned));
    assert!(error.is_some_and(|message| message.contains("missing")));

    repo.state().ahead_behinds.insert(pair, answer);
    model.update(cx, BranchCountsModel::refresh).await;
    cx.run_until_parked();
    assert_eq!(
        label(cx, &model, "refs/heads/feature").as_deref(),
        Some("\u{2191}2")
    );
    assert_eq!(
        cx.read(|cx| model.read(cx).error().map(str::to_owned)),
        None
    );
}
