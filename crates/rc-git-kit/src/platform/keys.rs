//! Every settings key rc-git reads or writes, in one table. Each string is the key the Swift
//! app used, so tabs, recents, approvals and preferences carry over; a test pins every one.
//! Keys a kit module already names are taken from it, so the module and the table cannot
//! drift.

/// The open tabs' paths, in tab order (`OpenTabs.swift`).
pub const OPEN_TABS: &str = crate::tabs::PATHS_KEY;
/// The selected tab's index (`OpenTabs.swift`).
pub const OPEN_TABS_SELECTED: &str = crate::tabs::SELECTED_KEY;
/// The recent repositories, newest first (`RecentRepositories.swift`).
pub const RECENT_REPOSITORIES: &str = crate::recent_repositories::KEY;
/// Whether hidden files are shown (`HiddenFiles.swift`).
pub const SHOW_HIDDEN_FILES: &str = crate::hidden_files::PREFERENCE_KEY;
/// The saved commit identity per repository (`CommitIdentity.swift`).
pub const COMMIT_IDENTITIES: &str = crate::commit_identity::SavedIdentities::KEY;
/// Approved ssh host-key fingerprints, host to `SHA256:...` (`HostKeyStore.swift`). The only
/// key spelled `rcgit.` rather than `rc-git.`; kept as the Swift app wrote it.
pub const ACCEPTED_HOST_KEYS: &str = "rcgit.acceptedHostKeys";
/// Whether the user dragged the sidebar divider (`LayoutPolicy.swift`, `SidebarWidthPin`).
pub const SIDEBAR_WIDTH_PINNED: &str = "rc-git.sidebar-width-pinned.v3";
/// The working tree's change-list grouping (`ChangeTree.swift`).
pub const CHANGES_GROUPING: &str = "rc-git.changesGrouping";
/// A History commit's changed-files grouping (`ChangeTree.swift`).
pub const COMMIT_CHANGES_GROUPING: &str = "rc-git.commitChangesGrouping";

/// Whether diff panes and the file viewer wrap long lines; rc-git's own key, which the Swift
/// app never had.
pub const WRAP_DIFF_LINES: &str = "rc-git.wrapDiffLines";
/// The text zoom level in percent, one for the whole app; rc-git's own key.
pub const TEXT_ZOOM: &str = "rc-git.textZoom";
/// Whether View ▸ Compact Layout is on; rc-git's own key.
pub const COMPACT_LAYOUT: &str = "rc-git.compactLayout";
/// The key [`COMPACT_LAYOUT`] was saved under before the layout was renamed; read, never written.
pub const COMPACT_LAYOUT_BEFORE_RENAME: &str = "rc-git.forkLayout";
/// Whether diffs draw side by side under View ▸ Compact Layout; rc-git's own key.
pub const SIDE_BY_SIDE_DIFF: &str = "rc-git.sideBySideDiff";

/// The GitHub accounts signed into: host, login, method, client id; never a token (those live
/// in the keychain). rc-git's own key.
pub const GITHUB_ACCOUNTS: &str = "rc-git.githubAccounts";
/// Repository path to the GitHub account chosen for it, as `host/login`; rc-git's own key.
pub const GITHUB_REPOSITORY_ACCOUNTS: &str = "rc-git.githubRepositoryAccounts";

/// The sidebar ref tree's collapsed, hidden and shown-only nodes, per repository common
/// directory; rc-git's own key.
pub const REF_TREE: &str = "rc-git.refTree";
/// The repository common directories whose History lists every branch at once; rc-git's own
/// key.
pub const ALL_BRANCHES_HISTORY: &str = "rc-git.allBranchesHistory";
/// What each tab remembers about its worktree (the pane it was last on), per tab path;
/// rc-git's own key.
pub const WORKTREE_STATE: &str = "rc-git.worktreeState";
/// The screen a tab opens on when it remembers none: `files` or `history`; rc-git's own key.
pub const DEFAULT_SCREEN: &str = "rc-git.defaultScreen";

/// What the app does when a new build replaces its bundle: `relaunch` or `banner`; rc-git's
/// own key.
pub const NEW_BUILD_ACTION: &str = "rc-git.newBuildAction";

/// Whether a released app checks GitHub for a newer release by itself (a bool; missing means
/// on); rc-git's own key.
pub const CHECK_FOR_UPDATES: &str = "rc-git.checkForUpdates";

/// The main window's frame autosave name (`MainWindowController.swift`).
pub const MAIN_WINDOW_FRAME: &str = "rc-git.window";
/// The update window's frame autosave name (`UpdateWindowController.swift`).
pub const UPDATE_WINDOW_FRAME: &str = "rc-git.update.v1";
/// The Settings window's frame autosave name (`SettingsWindowController.swift`).
pub const SETTINGS_WINDOW_FRAME: &str = "rc-git.settings.v1";
/// The sidebar | content split's autosave name (`MainWindowController.swift`).
pub const MAIN_SPLIT: &str = "rc-git.main.v3";
/// History's Changes tab file list | diff split's autosave name; rc-git's own key.
pub const HISTORY_SPLIT: &str = "rc-git.history.v6";
/// History's Commit tab header | file list split's autosave name; rc-git's own key.
pub const HISTORY_COMMIT_SPLIT: &str = "rc-git.history-commit.v1";
/// History's commit list over commit detail split's autosave name; rc-git's own key.
pub const HISTORY_COLUMN_SPLIT: &str = "rc-git.history-column.v2";
/// The History commit list's dragged author column width; rc-git's own key.
pub const HISTORY_AUTHOR_COLUMN: &str = "rc-git.history-author-width.v1";
/// The History commit list's dragged date column width; rc-git's own key.
pub const HISTORY_DATE_COLUMN: &str = "rc-git.history-date-width.v1";

/// The defaults key `AppKit` stores a window frame under for `name`.
#[must_use]
pub fn window_frame_key(name: &str) -> String {
    format!("NSWindow Frame {name}")
}

/// The defaults key `AppKit` stores a split view's subview frames under for `name`.
#[must_use]
pub fn split_view_key(name: &str) -> String {
    format!("NSSplitView Subview Frames {name}")
}

/// Every plain key, for a test or a migration that walks them all.
pub const ALL: [&str; 24] = [
    OPEN_TABS,
    OPEN_TABS_SELECTED,
    RECENT_REPOSITORIES,
    SHOW_HIDDEN_FILES,
    COMMIT_IDENTITIES,
    ACCEPTED_HOST_KEYS,
    SIDEBAR_WIDTH_PINNED,
    CHANGES_GROUPING,
    COMMIT_CHANGES_GROUPING,
    WRAP_DIFF_LINES,
    TEXT_ZOOM,
    HISTORY_AUTHOR_COLUMN,
    HISTORY_DATE_COLUMN,
    GITHUB_ACCOUNTS,
    GITHUB_REPOSITORY_ACCOUNTS,
    REF_TREE,
    ALL_BRANCHES_HISTORY,
    WORKTREE_STATE,
    DEFAULT_SCREEN,
    NEW_BUILD_ACTION,
    CHECK_FOR_UPDATES,
    COMPACT_LAYOUT,
    COMPACT_LAYOUT_BEFORE_RENAME,
    SIDE_BY_SIDE_DIFF,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_is_the_string_the_swift_app_wrote() {
        assert_eq!(
            ALL,
            [
                "rc-git.openTabs",
                "rc-git.openTabs.selected",
                "rc-git.recentRepositories",
                "rc-git.showHiddenFiles",
                "rc-git.commitIdentities",
                "rcgit.acceptedHostKeys",
                "rc-git.sidebar-width-pinned.v3",
                "rc-git.changesGrouping",
                "rc-git.commitChangesGrouping",
                "rc-git.wrapDiffLines",
                "rc-git.textZoom",
                "rc-git.history-author-width.v1",
                "rc-git.history-date-width.v1",
                "rc-git.githubAccounts",
                "rc-git.githubRepositoryAccounts",
                "rc-git.refTree",
                "rc-git.allBranchesHistory",
                "rc-git.worktreeState",
                "rc-git.defaultScreen",
                "rc-git.newBuildAction",
                "rc-git.checkForUpdates",
                "rc-git.compactLayout",
                "rc-git.forkLayout",
                "rc-git.sideBySideDiff",
            ]
        );
    }

    #[test]
    fn appkit_autosave_keys_are_the_ones_appkit_wrote() {
        assert_eq!(
            window_frame_key(MAIN_WINDOW_FRAME),
            "NSWindow Frame rc-git.window"
        );
        assert_eq!(
            window_frame_key(UPDATE_WINDOW_FRAME),
            "NSWindow Frame rc-git.update.v1"
        );
        assert_eq!(
            window_frame_key(SETTINGS_WINDOW_FRAME),
            "NSWindow Frame rc-git.settings.v1"
        );
        assert_eq!(
            split_view_key(MAIN_SPLIT),
            "NSSplitView Subview Frames rc-git.main.v3"
        );
        assert_eq!(
            split_view_key(HISTORY_SPLIT),
            "NSSplitView Subview Frames rc-git.history.v6"
        );
        assert_eq!(
            split_view_key(HISTORY_COLUMN_SPLIT),
            "NSSplitView Subview Frames rc-git.history-column.v2"
        );
        assert_eq!(
            split_view_key(HISTORY_COMMIT_SPLIT),
            "NSSplitView Subview Frames rc-git.history-commit.v1"
        );
    }
}
