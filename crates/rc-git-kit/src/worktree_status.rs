//! The worktree status block at the top of the sidebar in the Fork layout: which folder,
//! which branch, how far the branch is from its upstream and from the remote's mainline, and
//! how many files changed on disk.

/// Commits one ahead/behind count reads at most. Past it the count shows as a floor (`999+`)
/// rather than walking a long history for a number nobody reads exactly.
pub const AHEAD_BEHIND_SCAN: usize = 10_000;
