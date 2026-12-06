//! The sidebar ref list as a folder tree: nesting, collapse, hide and show only.
#![expect(clippy::unwrap_used, reason = "the fixed target id is valid hex")]

use rc_git_core::{Oid, RefEntry, RefKind, RefListing};
use rc_git_kit::ref_filter::RefList;
use rc_git_kit::ref_tree::{RefNode, RefTreeState, rows};

fn entry(short_name: &str, kind: RefKind) -> RefEntry {
    let namespace = match kind {
        RefKind::LocalBranch => "refs/heads/",
        RefKind::RemoteBranch => "refs/remotes/",
        RefKind::Tag => "refs/tags/",
        RefKind::Other => "refs/",
    };
    RefEntry {
        full_name: format!("{namespace}{short_name}"),
        short_name: short_name.to_owned(),
        kind,
        target: Oid::from_hex("1a2b3c4d5e6f708192a3b4c5d6e7f80910a1b2c3").unwrap(),
        exact_name: true,
    }
}

fn list() -> RefList {
    RefList::new(RefListing {
        refs: vec![
            entry("main", RefKind::LocalBranch),
            entry("feat/b/two", RefKind::LocalBranch),
            entry("feat/a", RefKind::LocalBranch),
            entry("feat/b/one", RefKind::LocalBranch),
            entry("origin/main", RefKind::RemoteBranch),
            entry("origin/feat/a", RefKind::RemoteBranch),
            entry("upstream/main", RefKind::RemoteBranch),
            entry("v10", RefKind::Tag),
            entry("v2", RefKind::Tag),
        ],
        broken: Vec::new(),
    })
}

fn outline(list: &RefList, filter: &str, state: &RefTreeState) -> Vec<String> {
    let filtering = !filter.trim().is_empty();
    rows(&list.sections(filter), state, filtering)
        .into_iter()
        .map(|row| {
            let collapsed = !row.expanded && !matches!(row.node, RefNode::Ref(_));
            format!(
                "{}{}{}{}",
                "  ".repeat(row.depth),
                row.label,
                if collapsed { " +" } else { "" },
                if row.hidden { " (hidden)" } else { "" },
            )
        })
        .collect()
}

#[test]
fn names_split_into_folders_with_subfolders_first_and_remotes_as_folders() {
    assert_eq!(
        outline(&list(), "", &RefTreeState::default()),
        [
            "Branches",
            "  feat",
            "    b",
            "      one",
            "      two",
            "    a",
            "  main",
            "Remotes",
            "  origin",
            "    feat",
            "      a",
            "    main",
            "  upstream",
            "    main",
            "Tags",
            "  v2",
            "  v10",
        ]
    );
}

#[test]
fn each_row_carries_the_key_of_its_node() {
    let keys: Vec<String> = rows(&list().sections(""), &RefTreeState::default(), false)
        .into_iter()
        .map(|row| row.key)
        .take(4)
        .collect();
    assert_eq!(
        keys,
        [
            "Branches/",
            "Branches/feat/",
            "Branches/feat/b/",
            "Branches/feat/b/one"
        ]
    );
}

#[test]
fn a_collapsed_folder_or_section_drops_its_children() {
    let mut state = RefTreeState::default();
    state.toggle_collapsed("Branches/feat/");
    state.toggle_collapsed("Remotes/");
    assert_eq!(
        outline(&list(), "", &state),
        [
            "Branches",
            "  feat +",
            "  main",
            "Remotes +",
            "Tags",
            "  v2",
            "  v10"
        ]
    );
    state.toggle_collapsed("Remotes/");
    assert!(outline(&list(), "", &state).contains(&"  upstream".to_owned()));
}

#[test]
fn a_filter_opens_every_folder_on_a_match_path_and_keeps_the_collapse_state() {
    let mut state = RefTreeState::default();
    state.toggle_collapsed("Branches/feat/");
    state.toggle_collapsed("Remotes/");
    assert_eq!(
        outline(&list(), "one", &state),
        ["Branches", "  feat", "    b", "      one"]
    );
    assert!(state.collapsed.contains("Branches/feat/"));
}

#[test]
fn hiding_a_folder_hides_every_ref_under_it_and_only_there() {
    let mut state = RefTreeState::default();
    state.toggle_hidden("Branches/feat/");
    let lines = outline(&list(), "", &state);
    assert_eq!(
        lines[..7],
        [
            "Branches",
            "  feat (hidden)",
            "    b (hidden)",
            "      one (hidden)",
            "      two (hidden)",
            "    a (hidden)",
            "  main",
        ]
    );
    assert!(
        lines.contains(&"      a".to_owned()),
        "origin/feat/a stays shown"
    );
    assert!(state.hides("Branches/feat/later"));
    assert!(!state.hides("Remotes/origin/feat/a"));
    state.toggle_hidden("Branches/feat/");
    assert!(!state.filters_refs());
}

#[test]
fn a_section_is_hidden_only_when_all_its_refs_are() {
    let mut state = RefTreeState::default();
    state.toggle_hidden("Tags/v2");
    assert!(outline(&list(), "", &state).contains(&"Tags".to_owned()));
    state.toggle_hidden("Tags/v10");
    assert!(outline(&list(), "", &state).contains(&"Tags (hidden)".to_owned()));
}

#[test]
fn show_only_hides_every_ref_outside_the_chosen_nodes() {
    let mut state = RefTreeState::default();
    state.toggle_shown_only("Branches/feat/");
    state.toggle_shown_only("Remotes/upstream/main");
    assert!(!state.hides("Branches/feat/b/one"));
    assert!(!state.hides("Remotes/upstream/main"));
    assert!(state.hides("Branches/main"));
    assert!(
        state.hides("Remotes/origin/feat/a"),
        "per node: origin is not local"
    );
    assert!(state.hides("Tags/v2"));
}

#[test]
fn hide_wins_inside_a_shown_only_folder_and_show_all_clears_both() {
    let mut state = RefTreeState::default();
    state.toggle_shown_only("Branches/feat/");
    state.toggle_hidden("Branches/feat/b/");
    assert!(state.hides("Branches/feat/b/one"));
    assert!(!state.hides("Branches/feat/a"));
    state.show_all();
    assert!(!state.filters_refs());
    assert!(!state.hides("Tags/v2"));
}

#[test]
fn a_ref_and_a_folder_of_the_same_name_keep_apart() {
    let list = RefList::new(RefListing {
        refs: vec![
            entry("feat", RefKind::LocalBranch),
            entry("feat/x", RefKind::LocalBranch),
        ],
        broken: Vec::new(),
    });
    let mut state = RefTreeState::default();
    state.toggle_hidden("Branches/feat");
    assert_eq!(
        outline(&list, "", &state),
        ["Branches", "  feat", "    x", "  feat (hidden)"]
    );
}

#[test]
fn revealing_a_node_undoes_whatever_hid_it() {
    let mut state = RefTreeState::default();
    state.toggle_hidden("Remotes/origin/");
    state.toggle_hidden("Remotes/origin/feat/a");
    state.toggle_hidden("Tags/v2");
    state.reveal("Remotes/origin/feat/");
    assert!(!state.hides("Remotes/origin/feat/a"));
    assert!(state.hides("Tags/v2"), "a node elsewhere stays hidden");

    let mut state = RefTreeState::default();
    state.toggle_hidden("Branches/feat");
    state.toggle_hidden("Branches/feature/");
    state.reveal("Branches/feature/x");
    assert!(
        state.hides("Branches/feat"),
        "a ref is no folder of a longer name"
    );

    let mut state = RefTreeState::default();
    state.toggle_shown_only("Branches/feat/");
    state.reveal("Tags/v2");
    assert!(!state.hides("Tags/v2"));
    assert!(state.hides("Tags/v10"));
}

#[test]
fn show_only_on_a_hidden_node_shows_it() {
    let mut state = RefTreeState::default();
    state.toggle_hidden("Branches/feat/");
    state.toggle_hidden("Branches/feat/a");
    state.toggle_hidden("Tags/v2");
    state.toggle_shown_only("Branches/feat/");
    assert!(!state.hides("Branches/feat/a"));
    assert!(state.hides("Tags/v2"));
}
