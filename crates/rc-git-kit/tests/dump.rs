//! `dump`: what a new tab shows, read through the browser model against real fixtures.
#![expect(
    clippy::unwrap_used,
    reason = "the helpers open fixtures that always exist"
)]

use std::sync::Arc;

use gpui::TestAppContext;
use rc_git_core::{EntryKind, Oid, WorktreeStatus};
use rc_git_kit::dump::{Dump, DumpView, TreeLine, dump};
use rc_git_kit::platform::settings::MemorySettings;
use rc_git_kit::platform::stores::HiddenFilesPreference;
use rc_git_kit::ref_filter::RefRow;
use rc_git_kit::ref_tree::{RefNode, RefTreeState};
use rc_git_kit::repository::LiveRepository;
use rc_git_testkit::{COMMIT_1_TITLE, COMMIT_2_TITLE, Fixture};

async fn run(
    cx: &mut TestAppContext,
    path: &std::path::Path,
    settings: Arc<MemorySettings>,
    view: DumpView,
    limit: usize,
) -> Dump {
    cx.executor().allow_parking();
    let repository = Arc::new(LiveRepository::open(path).unwrap());
    let tree = RefTreeState::default();
    cx.spawn(|mut cx| async move { dump(repository, settings, &tree, view, limit, &mut cx).await })
        .await
}

async fn history_with_tree(
    cx: &mut TestAppContext,
    path: &std::path::Path,
    tree: RefTreeState,
) -> Dump {
    cx.executor().allow_parking();
    let repository = Arc::new(LiveRepository::open(path).unwrap());
    cx.spawn(|mut cx| async move {
        let settings = Arc::new(MemorySettings::default());
        dump(repository, settings, &tree, DumpView::History, 40, &mut cx).await
    })
    .await
}

fn ref_labels(dump: &Dump) -> Vec<(String, bool)> {
    dump.refs
        .as_ref()
        .unwrap()
        .shown
        .iter()
        .map(|line| {
            let label = match &line.row {
                RefRow::WorkingTree => "Working Tree".to_owned(),
                RefRow::Header(title) => format!("# {title}"),
                RefRow::Ref(entry) => entry.short_name.clone(),
                RefRow::Node(node) => {
                    let collapsed = !node.expanded && !matches!(node.node, RefNode::Ref(_));
                    format!(
                        "{}{}{}{}{}",
                        if node.depth == 0 { "# " } else { "" },
                        "  ".repeat(node.depth.saturating_sub(1)),
                        node.label,
                        if collapsed { " +" } else { "" },
                        if node.hidden { " (hidden)" } else { "" },
                    )
                }
                RefRow::Unreadable(broken) => broken.full_name.clone(),
            };
            (label, line.current)
        })
        .collect()
}

fn names(dump: &Dump) -> Vec<&str> {
    let tree = dump.tree.as_ref().unwrap();
    tree.shown.iter().map(|line| line.label.as_str()).collect()
}

fn rev(fixture: &Fixture, spec: &str) -> Oid {
    Oid::from_hex(&fixture.rev_parse(spec)).unwrap()
}

#[gpui::test]
async fn files_shows_the_working_tree_banner_and_the_top_level_in_tree_order(
    cx: &mut TestAppContext,
) {
    let fixture = Fixture::standard();
    fixture.write("alpha.txt", b"changed\n");
    let out = run(cx, fixture.path(), Arc::default(), DumpView::Files, 40).await;

    let banner = out.banner.as_ref().unwrap();
    assert_eq!(banner.title, "Working Tree");
    assert_eq!(banner.detail.as_deref(), Some("on main"));
    assert_eq!(
        names(&out),
        [
            "docs",
            "src",
            "alpha.txt",
            "bin.dat",
            "link",
            "README.md",
            "Zeta.txt"
        ]
    );
    let tree = out.tree.as_ref().unwrap();
    assert_eq!(
        tree.shown[0],
        TreeLine {
            label: "docs".to_owned(),
            kind: EntryKind::Tree,
            status: None,
        }
    );
    assert_eq!(tree.shown[2].status, Some(WorktreeStatus::Modified));
    assert_eq!(tree.shown[4].kind, EntryKind::Symlink);
    assert_eq!((tree.more, tree.complete), (0, true));
    assert!(out.refs.is_none() && out.history.is_none());
    assert!(out.errors.is_empty(), "{:?}", out.errors);
}

#[gpui::test]
async fn files_stops_at_the_row_limit_and_counts_the_rest(cx: &mut TestAppContext) {
    let fixture = Fixture::standard();
    let out = run(cx, fixture.path(), Arc::default(), DumpView::Files, 2).await;

    assert_eq!(names(&out), ["docs", "src"]);
    let tree = out.tree.as_ref().unwrap();
    assert_eq!((tree.more, tree.complete), (5, true));
}

#[gpui::test]
async fn hidden_files_follow_the_saved_preference(cx: &mut TestAppContext) {
    let fixture = Fixture::standard();
    fixture.write(".DS_Store", b"\0");

    let hidden = run(cx, fixture.path(), Arc::default(), DumpView::Files, 40).await;
    assert!(!names(&hidden).contains(&".DS_Store"));

    let settings = Arc::new(MemorySettings::new());
    HiddenFilesPreference::new(settings.clone())
        .set(true)
        .unwrap();
    let shown = run(cx, fixture.path(), settings, DumpView::Files, 40).await;
    assert_eq!(names(&shown)[2], ".DS_Store");
}

#[gpui::test]
async fn a_bare_repository_browses_the_head_branch(cx: &mut TestAppContext) {
    let fixture = Fixture::standard();
    let bare = Fixture::empty_dir();
    let target = bare.path().join("bare.git");
    fixture.git(&["clone", "-q", "--bare", ".", target.to_str().unwrap()]);
    let out = run(cx, &target, Arc::default(), DumpView::Files, 40).await;

    assert_eq!(out.banner.as_ref().unwrap().title, "main");
    let tree = out.tree.as_ref().unwrap();
    assert_eq!(tree.shown.len(), 7);
    assert!(tree.shown.iter().all(|line| line.status.is_none()));
}

#[gpui::test]
async fn history_shows_the_ref_list_and_the_first_commits(cx: &mut TestAppContext) {
    let fixture = Fixture::standard();
    let out = run(cx, fixture.path(), Arc::default(), DumpView::History, 40).await;

    let rows = ref_labels(&out);
    let expected = [
        ("Working Tree", true),
        ("# Branches", false),
        ("feature", false),
        ("main", false),
        ("# Remotes", false),
        ("origin", false),
        ("  main", false),
        ("# Tags", false),
        ("v0.9", false),
        ("v1.0", false),
    ];
    let expected: Vec<(String, bool)> = expected
        .iter()
        .map(|(label, current)| ((*label).to_owned(), *current))
        .collect();
    assert_eq!(rows, expected);

    let history = out.history.as_ref().unwrap();
    let commits: Vec<(Oid, &str)> = history
        .shown
        .iter()
        .map(|line| (line.oid, line.title.as_str()))
        .collect();
    assert_eq!(
        commits,
        [
            (rev(&fixture, "main"), COMMIT_2_TITLE),
            (rev(&fixture, "main~1"), COMMIT_1_TITLE)
        ]
    );
    assert_eq!((history.more, history.complete), (0, true));
    assert!(out.banner.is_none() && out.tree.is_none());
}

#[gpui::test]
async fn history_draws_the_ref_list_with_the_saved_tree_state(cx: &mut TestAppContext) {
    let fixture = Fixture::standard();
    let mut tree = RefTreeState::default();
    tree.toggle_collapsed("Remotes/origin/");
    tree.toggle_hidden("Tags/v0.9");
    let out = history_with_tree(cx, fixture.path(), tree).await;

    let labels: Vec<String> = ref_labels(&out)
        .into_iter()
        .map(|(label, _)| label)
        .collect();
    assert_eq!(
        labels,
        [
            "Working Tree",
            "# Branches",
            "feature",
            "main",
            "# Remotes",
            "origin +",
            "# Tags",
            "v0.9 (hidden)",
            "v1.0",
        ]
    );
}

#[gpui::test]
async fn history_cut_short_reports_what_it_left_out(cx: &mut TestAppContext) {
    let fixture = Fixture::standard();
    let out = run(cx, fixture.path(), Arc::default(), DumpView::History, 1).await;

    let history = out.history.as_ref().unwrap();
    assert_eq!(history.shown.len(), 1);
    assert_eq!(history.more, 1);
    let refs = out.refs.as_ref().unwrap();
    assert_eq!((refs.shown.len(), refs.more), (1, 9));
}

#[gpui::test]
async fn an_unreadable_root_is_reported_as_an_error(cx: &mut TestAppContext) {
    let fixture = Fixture::standard();
    let tree = fixture.rev_parse("main^{tree}");
    fixture.remove(&format!(".git/objects/{}/{}", &tree[..2], &tree[2..]));
    let out = run(cx, fixture.path(), Arc::default(), DumpView::Files, 40).await;

    assert!(!out.errors.is_empty());
    assert!(out.errors[0].contains(&tree[..7]), "{:?}", out.errors);
}

#[gpui::test]
async fn an_unborn_head_shows_a_complete_empty_history(cx: &mut TestAppContext) {
    let fixture = Fixture::empty_dir();
    fixture.git(&["init", "-q"]);
    let out = run(cx, fixture.path(), Arc::default(), DumpView::History, 40).await;

    let history = out.history.as_ref().unwrap();
    assert!(history.shown.is_empty());
    assert!(history.complete, "nothing is left to read");
    assert!(out.errors.is_empty(), "{:?}", out.errors);
}

#[gpui::test]
async fn an_unreadable_commit_is_reported_once(cx: &mut TestAppContext) {
    let fixture = Fixture::standard();
    let parent = fixture.rev_parse("main~1");
    fixture.remove(&format!(".git/objects/{}/{}", &parent[..2], &parent[2..]));
    let out = run(cx, fixture.path(), Arc::default(), DumpView::History, 40).await;

    assert_eq!(out.errors.len(), 1, "{:?}", out.errors);
}
