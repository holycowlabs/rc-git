//! The sidebar ref list as a folder tree: `a/b/c` shows as folder `a` > folder `b` > `c`, and
//! a remote branch sits under its remote's folder. Sections and folders collapse; any node can
//! be hidden, or picked as one of the nodes the list shows only. Hiding is the list's own
//! state: no ref changes.
//!
//! Every node has a key: its section title, then its short name, then `/` for a section or a
//! folder (`Remotes/origin/feat/`), nothing for a ref (`Remotes/origin/feat/x`). A key holds
//! for refs added later under the same folder, and is what [`RefTreeState`] stores.

use std::collections::{BTreeMap, BTreeSet};

use rc_git_core::{RefEntry, RefKind};

use crate::natural_sort;
use crate::ref_filter::RefSection;

/// What one row of the tree stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefNode {
    /// A section heading: Branches, Remotes, Tags or Other.
    Section {
        /// What the list heads the section with.
        title: &'static str,
        /// The namespace every ref in the section comes from.
        kind: RefKind,
    },
    /// A folder: one `/`-separated part of the names below it.
    Folder {
        /// The part, without slashes.
        name: String,
    },
    /// A ref; the row shows the last part of its short name.
    Ref(RefEntry),
}

/// One row of the tree as the sidebar draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefTreeRow {
    /// What the row stands for.
    pub node: RefNode,
    /// The node's key in [`RefTreeState`].
    pub key: String,
    /// The text the row shows: a section's title, a folder's part, a ref's last part.
    pub label: String,
    /// How many folders and sections hold the row; a section is at 0.
    pub depth: usize,
    /// Whether a section or folder shows its children; always false for a ref.
    pub expanded: bool,
    /// Whether the node counts as hidden: a ref that is, or a section or folder whose every ref
    /// is.
    pub hidden: bool,
}

/// What the user chose to collapse, hide and show only, by node key. Empty until changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RefTreeState {
    /// Sections and folders that hide their children.
    pub collapsed: BTreeSet<String>,
    /// Nodes hidden, with everything under them.
    pub hidden: BTreeSet<String>,
    /// When any is set, only refs under one of these nodes are shown; the rest are hidden.
    pub shown_only: BTreeSet<String>,
}

impl RefTreeState {
    /// Collapses an expanded node or expands a collapsed one.
    pub fn toggle_collapsed(&mut self, key: &str) {
        toggle(&mut self.collapsed, key);
    }

    /// Hides a shown node or shows a hidden one.
    pub fn toggle_hidden(&mut self, key: &str) {
        toggle(&mut self.hidden, key);
    }

    /// Shows the node and everything under it: drops every hidden node at, above or below it,
    /// and while some nodes are shown only and none holds it, adds it to them.
    pub fn reveal(&mut self, key: &str) {
        self.unhide(key);
        if !self.shown_only.is_empty() && self.hides(key) {
            self.shown_only.insert(key.to_owned());
        }
    }

    /// Adds the node to the ones shown only, or takes it out. Adding it also drops every hidden
    /// node at, above or below it, so the node shows.
    pub fn toggle_shown_only(&mut self, key: &str) {
        toggle(&mut self.shown_only, key);
        if self.shown_only.contains(key) {
            self.unhide(key);
        }
    }

    fn unhide(&mut self, key: &str) {
        self.hidden
            .retain(|hidden| !contains(hidden, key) && !contains(key, hidden));
    }

    /// Shows every ref again: clears both the hidden and the shown-only nodes.
    pub fn show_all(&mut self) {
        self.hidden.clear();
        self.shown_only.clear();
    }

    /// Whether anything is hidden or shown only, so "Show All" has something to undo.
    #[must_use]
    pub fn filters_refs(&self) -> bool {
        !self.hidden.is_empty() || !self.shown_only.is_empty()
    }

    /// Whether the ref with `key` is hidden: it or a node above it is hidden, or some nodes
    /// are shown only and neither it nor a node above it is one of them.
    #[must_use]
    pub fn hides(&self, key: &str) -> bool {
        let mut hidden = false;
        let mut shown_only = self.shown_only.is_empty();
        for ancestor in ancestors(key) {
            hidden |= self.hidden.contains(ancestor);
            shown_only |= self.shown_only.contains(ancestor);
        }
        hidden || !shown_only
    }
}

/// only a key ending in `/` holds others: ref `feat` must not hold `feature/x`.
fn contains(outer: &str, inner: &str) -> bool {
    outer == inner || (outer.ends_with('/') && inner.starts_with(outer))
}

fn toggle(set: &mut BTreeSet<String>, key: &str) {
    if !set.remove(key) {
        set.insert(key.to_owned());
    }
}

fn ancestors(key: &str) -> impl Iterator<Item = &str> {
    key.match_indices('/')
        .map(move |(index, _)| &key[..=index])
        .chain((!key.ends_with('/')).then_some(key))
}

/// The key of `entry` in a section titled `title`.
#[must_use]
pub fn ref_key(title: &str, entry: &RefEntry) -> String {
    format!("{title}/{}", entry.short_name)
}

/// The tree rows for `sections`, which come from [`crate::ref_filter::RefList::sections`]:
/// subfolders before refs within a folder, each in natural order. While `filtering`, every
/// section and folder is expanded so no match is hidden by a collapse; the collapse state is
/// kept, not changed. Walks each listed ref once and reads no git data.
#[must_use]
pub fn rows(sections: &[RefSection], state: &RefTreeState, filtering: bool) -> Vec<RefTreeRow> {
    let mut rows = Vec::new();
    for section in sections {
        let mut root = Folder::default();
        for entry in &section.refs {
            root.insert(entry);
        }
        let key = format!("{}/", section.title);
        let node = RefNode::Section {
            title: section.title,
            kind: section.kind,
        };
        root.emit(
            node,
            section.title.to_owned(),
            &key,
            0,
            state,
            filtering,
            &mut rows,
        );
    }
    rows
}

#[derive(Default)]
struct Folder {
    folders: BTreeMap<String, Folder>,
    refs: Vec<(String, RefEntry)>,
}

impl Folder {
    fn insert(&mut self, entry: &RefEntry) {
        let mut folder = self;
        let mut parts = entry.short_name.split('/').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                folder.refs.push((part.to_owned(), entry.clone()));
            } else {
                folder = folder.folders.entry(part.to_owned()).or_default();
            }
        }
    }

    /// Returns whether every ref under the folder is hidden.
    #[expect(
        clippy::too_many_arguments,
        reason = "one recursive walk; a struct for the shared arguments would only rename them"
    )]
    fn emit(
        self,
        node: RefNode,
        label: String,
        key: &str,
        depth: usize,
        state: &RefTreeState,
        filtering: bool,
        rows: &mut Vec<RefTreeRow>,
    ) -> bool {
        let expanded = filtering || !state.collapsed.contains(key);
        let at = rows.len();
        rows.push(RefTreeRow {
            node,
            key: key.to_owned(),
            label,
            depth,
            expanded,
            hidden: false,
        });
        let mut below = Vec::new();
        let mut all_hidden = true;
        let mut folders: Vec<(String, Folder)> = self.folders.into_iter().collect();
        folders.sort_by(|a, b| natural_sort::compare(&a.0, &b.0));
        for (name, folder) in folders {
            let child_key = format!("{key}{name}/");
            let node = RefNode::Folder { name: name.clone() };
            all_hidden &= folder.emit(
                node,
                name,
                &child_key,
                depth + 1,
                state,
                filtering,
                &mut below,
            );
        }
        for (leaf, entry) in self.refs {
            let child_key = format!("{key}{leaf}");
            let hidden = state.hides(&child_key);
            all_hidden &= hidden;
            below.push(RefTreeRow {
                node: RefNode::Ref(entry),
                key: child_key,
                label: leaf,
                depth: depth + 1,
                expanded: false,
                hidden,
            });
        }
        if let Some(row) = rows.get_mut(at) {
            row.hidden = all_hidden;
        }
        if expanded {
            rows.extend(below);
        }
        all_hidden
    }
}
