//! The history pane: pages of the anchor's log, or of every branch the ref tree shows while
//! all-branches is on, the lane graph beside them, and the scope to one path's commits. Pages
//! are cached per tip set, and per tip set and path, so switching away and back does not
//! re-walk.

use std::sync::Arc;

use gpui::{Context, Task};
use rc_git_core::{CommitFilter, CommitPage, CommitSummary, Oid, SkippedTip};

use super::{
    BrowserEvent, BrowserModel, HISTORY_PAGE_SIZE, HistoryPages, PATH_HISTORY_SCAN_CHUNK,
    PathHistoryKey, PathPages, REVEAL_PAGE_LIMIT, Tips, with,
};
use crate::back_forward::HistoryScope;
use crate::blocking::blocking;
use crate::commit_graph::{GraphBuilder, GraphRow};
use crate::history_paging::{HistoryPager, LogPager, PageRequest};
use crate::history_refs::{RefBadge, SkippedBranch, history_tips, ref_badges, skipped_branches};
use crate::history_text::{reveal_loading_label, reveal_missing_label, reveal_too_far_label};
use crate::models::path_refusal;
use crate::oneshot;
use crate::ref_tree::RefTreeState;
use crate::repository::ReadResult;

/// What one round of a path walk does next.
enum PathStep {
    /// The scope moved on; touch nothing.
    Stale,
    /// The page is full or the walk ended.
    Done,
    /// Read the next chunk.
    Read(Task<ReadResult<(Arc<HistoryPager>, CommitPage)>>),
}

pub(super) struct Reveal {
    oid: Oid,
    name: String,
    pages_left: usize,
    done: oneshot::Sender<()>,
}

impl BrowserModel {
    /// Pages the plain history until the row of `oid`, the tip of the ref `name`, is loaded,
    /// then sends [`BrowserEvent::HistoryRevealed`]. Reads at most [`REVEAL_PAGE_LIMIT`] pages
    /// per call; when it stops short, [`Self::history_reveal_notice`] says why. Anything that
    /// starts the history over drops it. The task ends when the reveal does.
    pub fn reveal_in_history(&mut self, oid: Oid, name: &str, cx: &mut Context<Self>) -> Task<()> {
        self.end_reveal(None, cx);
        if self.history_scope != HistoryScope::All || self.search_filter.is_some() {
            return Task::ready(());
        }
        let (done, receiver) = oneshot::channel();
        self.history_reveal = Some(Reveal {
            oid,
            name: name.to_owned(),
            pages_left: REVEAL_PAGE_LIMIT,
            done,
        });
        self.advance_reveal(cx);
        cx.spawn(async move |_, _| {
            receiver.await;
        })
    }

    /// What the history list says about the running reveal, or why the last one stopped
    /// short of its commit.
    #[must_use]
    pub fn history_reveal_notice(&self) -> Option<String> {
        match &self.history_reveal {
            Some(reveal) => Some(reveal_loading_label(&reveal.name)),
            None => self.reveal_notice.clone(),
        }
    }

    fn advance_reveal(&mut self, cx: &mut Context<Self>) {
        let Some(reveal) = self.history_reveal.as_mut() else {
            return;
        };
        let oid = reveal.oid;
        if self.history.iter().any(|commit| commit.oid == oid) {
            self.end_reveal(None, cx);
            Self::changed(BrowserEvent::HistoryRevealed(oid), cx);
            return;
        }
        if self.is_loading_history {
            return;
        }
        if self.history_error.is_some() {
            self.end_reveal(None, cx);
        } else if self.history_complete {
            let notice = reveal_missing_label(&reveal.name);
            self.end_reveal(Some(notice), cx);
        } else if reveal.pages_left == 0 {
            let notice = reveal_too_far_label(&reveal.name, self.history.len());
            self.end_reveal(Some(notice), cx);
        } else {
            reveal.pages_left -= 1;
            self.load_more_log(cx).detach();
            if self.is_loading_history {
                Self::changed(BrowserEvent::HistoryChanged, cx);
            } else {
                self.end_reveal(None, cx);
            }
        }
    }

    pub(super) fn drop_reveal(&mut self) {
        if let Some(reveal) = self.history_reveal.take() {
            reveal.done.send(());
        }
        self.reveal_notice = None;
    }

    fn end_reveal(&mut self, notice: Option<String>, cx: &mut Context<Self>) {
        let ended = self.history_reveal.take();
        let changed = ended.is_some() || notice.is_some() || self.reveal_notice.is_some();
        if let Some(reveal) = ended {
            reveal.done.send(());
        }
        self.reveal_notice = notice;
        if changed {
            Self::changed(BrowserEvent::HistoryChanged, cx);
        }
    }

    /// Fetches the next page of commits for the history pane. Does nothing while a page is
    /// loading, after the last page, after a failed page until [`Self::retry_history`], or
    /// when nothing is selected.
    pub fn load_more_history(&mut self, cx: &mut Context<Self>) -> Task<()> {
        match self.history_scope.clone() {
            HistoryScope::All => self.load_more_log(cx),
            HistoryScope::Path(path) => self.load_more_path_history(path, cx),
        }
    }

    /// Clears a failed history page and asks for it again. Does nothing without a failure.
    pub fn retry_history(&mut self, cx: &mut Context<Self>) -> Task<()> {
        if self.history_error.is_none() {
            return Task::ready(());
        }
        self.history_error = None;
        Self::changed(BrowserEvent::HistoryChanged, cx);
        self.load_more_history(cx)
    }

    fn can_page(&self) -> bool {
        !self.is_loading_history && !self.history_complete && self.history_error.is_none()
    }

    fn load_more_log(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let (Some(repository), Some(tips)) = (self.repository.clone(), self.history_tips.clone())
        else {
            return Task::ready(());
        };
        if !self.can_page() {
            return Task::ready(());
        }
        self.is_loading_history = true;
        let generation = self.generations.history;
        let start = self.history.len();
        let pager = self
            .history_cache
            .value(&tips)
            .and_then(|pages| pages.pager.clone());
        let walked = Arc::clone(&tips);
        let work = blocking(cx.background_executor(), move || {
            LogPager::page(pager, &*repository, &walked, start, HISTORY_PAGE_SIZE)
        });
        Self::run(cx, (), async move |this, cx| {
            let result = work.await;
            with(&this, cx, |model, cx| {
                model.apply_log_page(generation, tips, result, cx);
            });
        })
    }

    fn apply_log_page(
        &mut self,
        generation: u64,
        tips: Tips,
        result: ReadResult<(Arc<LogPager>, Vec<CommitSummary>)>,
        cx: &mut Context<Self>,
    ) {
        if generation != self.generations.history {
            return;
        }
        self.is_loading_history = false;
        match result {
            Ok((pager, page)) => {
                self.reveal_notice = None;
                self.history_skipped = Some((Arc::clone(&tips), pager.skipped().to_vec()));
                // Released first, so the appends extend the loaded pages in place rather
                // than copying everything the cache shares with them.
                self.history_cache.remove(&tips);
                self.history_complete = page.len() < HISTORY_PAGE_SIZE;
                Arc::make_mut(&mut self.graph).append(&page);
                Arc::make_mut(&mut self.history).extend(page);
                let pages = HistoryPages {
                    commits: Arc::clone(&self.history),
                    complete: self.history_complete,
                    graph: Arc::clone(&self.graph),
                    pager: Some(pager),
                };
                self.history_cache.insert(tips, pages);
                Self::changed(BrowserEvent::HistoryChanged, cx);
            }
            Err(error) => {
                self.history_error = Some(error.message().to_owned());
                Self::changed(BrowserEvent::HistoryChanged, cx);
                Self::fail(error.message(), cx);
            }
        }
        self.advance_reveal(cx);
    }

    /// The lane graph rows aligned with the history. Empty while a path scope or search shows
    /// a filtered list, whose rows have no meaningful topology.
    #[must_use]
    pub fn graph_rows(&self) -> &[GraphRow] {
        if self.history_scope != HistoryScope::All || self.search_filter.is_some() {
            return &[];
        }
        self.graph.rows()
    }

    /// The graph behind [`Self::graph_rows`]; `None` while a path scope or search shows a
    /// filtered list.
    #[must_use]
    pub fn graph(&self) -> Option<&GraphBuilder> {
        (self.history_scope == HistoryScope::All && self.search_filter.is_none())
            .then_some(&*self.graph)
    }

    /// Gives the graph's first lane and color to `HEAD`'s line while the list walks from
    /// `HEAD`, or back to whichever branch has the newest commit.
    pub fn set_head_leads(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.head_leads != on {
            self.head_leads = on;
            self.lead_graph();
            Self::changed(BrowserEvent::HistoryChanged, cx);
        }
    }

    /// The commit whose line leads the graph. Only a walked tip can: a line to a commit the
    /// list never reaches would have no end.
    fn graph_lead(&self) -> Option<Oid> {
        let head = self.head.as_ref()?.target?;
        let walked = self.history_tips.as_ref()?.contains(&head);
        (self.head_leads && walked).then_some(head)
    }

    /// Lays the loaded commits out again when another commit leads the graph now: two branches
    /// can swap `HEAD` without changing the walked tips. A path scope holds other commits, and
    /// leaving it comes back here.
    fn lead_graph(&mut self) {
        let lead = self.graph_lead();
        if self.graph.lead() == lead || self.history_scope != HistoryScope::All {
            return;
        }
        let mut graph = lead.map_or_else(GraphBuilder::new, GraphBuilder::led_by);
        graph.append(&self.history);
        self.graph = Arc::new(graph);
    }

    /// The widest the current graph has been, for sizing the graph column.
    #[must_use]
    pub fn graph_max_lane_count(&self) -> usize {
        self.graph.max_lane_count()
    }

    /// One page of path-scoped history, walked in scan chunks so a long stretch without a
    /// match never blocks a thread for long and a scope change between chunks drops the rest.
    fn load_more_path_history(&mut self, path: String, cx: &mut Context<Self>) -> Task<()> {
        let (Some(_), Some(tips)) = (self.repository.as_ref(), self.history_tips.clone()) else {
            return Task::ready(());
        };
        if !self.can_page() {
            return Task::ready(());
        }
        self.is_loading_history = true;
        let generation = self.generations.history;
        let key = PathHistoryKey { tips, path };
        let target = self.history.len() + HISTORY_PAGE_SIZE;
        Self::run(cx, (), async move |this, cx| {
            loop {
                let step = with(&this, cx, |model, cx| {
                    model.next_path_chunk(generation, &key, target, cx)
                });
                let work = match step {
                    None | Some(PathStep::Stale) => return,
                    Some(PathStep::Done) => break,
                    Some(PathStep::Read(work)) => work,
                };
                let result = work.await;
                let more = with(&this, cx, |model, cx| {
                    model.apply_path_chunk(generation, &key, result, cx)
                });
                if more != Some(true) {
                    return;
                }
            }
            with(&this, cx, |model, _| model.is_loading_history = false);
        })
    }

    fn next_path_chunk(
        &mut self,
        generation: u64,
        key: &PathHistoryKey,
        target: usize,
        cx: &mut Context<Self>,
    ) -> PathStep {
        if generation != self.generations.history {
            return PathStep::Stale;
        }
        let Some(repository) = self.repository.clone() else {
            return PathStep::Stale;
        };
        if self.history.len() >= target || self.history_complete {
            return PathStep::Done;
        }
        let start = self
            .path_history_cache
            .value(key)
            .map_or(0, |pages| pages.scanned);
        let remaining = target - self.history.len();
        let pager = self
            .path_pager
            .as_ref()
            .filter(|(open, open_generation, _)| open == key && *open_generation == generation)
            .map(|(_, _, pager)| Arc::clone(pager));
        let tips = Arc::clone(&key.tips);
        let filter = CommitFilter {
            path: Some(key.path.clone()),
            ..CommitFilter::default()
        };
        let request = PageRequest {
            start,
            limit: remaining,
            max_scan: PATH_HISTORY_SCAN_CHUNK,
        };
        PathStep::Read(blocking(cx.background_executor(), move || {
            HistoryPager::page(pager, &*repository, &tips, filter, request)
        }))
    }

    /// Applies one chunk; `true` while the walk goes on.
    fn apply_path_chunk(
        &mut self,
        generation: u64,
        key: &PathHistoryKey,
        result: ReadResult<(Arc<HistoryPager>, CommitPage)>,
        cx: &mut Context<Self>,
    ) -> bool {
        if generation != self.generations.history {
            return false;
        }
        match result {
            Ok((pager, page)) => {
                let start = self
                    .path_history_cache
                    .remove(key)
                    .map_or(0, |pages| pages.scanned);
                self.history_skipped = Some((Arc::clone(&key.tips), pager.skipped().to_vec()));
                self.path_pager = Some((key.clone(), generation, pager));
                Arc::make_mut(&mut self.history).extend(page.commits);
                self.history_complete = page.complete;
                let pages = PathPages {
                    commits: Arc::clone(&self.history),
                    scanned: start + page.scanned,
                    complete: page.complete,
                };
                self.path_history_cache.insert(key.clone(), pages);
                Self::changed(BrowserEvent::HistoryChanged, cx);
                true
            }
            Err(error) => {
                // Keep the commits already shown; the error stops paging. Not cached:
                // scoping again or a retry walks again.
                self.is_loading_history = false;
                self.history_error = Some(error.message().to_owned());
                Self::changed(BrowserEvent::HistoryChanged, cx);
                Self::fail(error.message(), cx);
                false
            }
        }
    }

    /// Scopes the history pane to the commits that changed `path`, keeping the anchor. Cached
    /// pages for the same tip and path come back without a walk. A path whose `path_is_exact`
    /// is false is refused through [`BrowserEvent::Error`]: the walk matches by path, so it
    /// would show another file's history.
    pub fn show_path_history(
        &mut self,
        path: &str,
        path_is_exact: bool,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        if !path_is_exact {
            Self::fail(path_refusal("show the history of", path), cx);
            return Task::ready(());
        }
        if !self.scope_history(path, cx) || self.history_complete {
            return Task::ready(());
        }
        self.load_more_history(cx)
    }

    /// The half of [`Self::show_path_history`] that reads nothing: the scope changes and the
    /// cached pages show. `false` when there is no history to scope.
    pub(super) fn scope_history(&mut self, path: &str, cx: &mut Context<Self>) -> bool {
        if !self.set_path_scope(path, cx) {
            return false;
        }
        self.note_location(cx);
        true
    }

    fn set_path_scope(&mut self, path: &str, cx: &mut Context<Self>) -> bool {
        let (Some(_), Some(tips)) = (self.repository.as_ref(), self.history_tips.clone()) else {
            return false;
        };
        self.generations.history += 1;
        self.drop_reveal();
        self.path_pager = None;
        self.is_loading_history = false;
        self.history_error = None;
        self.history_scope = HistoryScope::Path(path.to_owned());
        self.clear_search(cx);
        self.clear_commit_detail(cx);
        let key = PathHistoryKey {
            tips,
            path: path.to_owned(),
        };
        if let Some(cached) = self.path_history_cache.value(&key) {
            self.history = Arc::clone(&cached.commits);
            self.history_complete = cached.complete;
        } else {
            self.history = Arc::default();
            self.history_complete = false;
        }
        Self::changed(BrowserEvent::HistoryChanged, cx);
        true
    }

    /// The text Copy Path puts on the pasteboard, or `None` after refusing an inexact path
    /// through [`BrowserEvent::Error`]: its U+FFFD spelling names a different file, or none.
    pub fn copyable_path(
        &mut self,
        path: &str,
        path_is_exact: bool,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if !path_is_exact {
            Self::fail(path_refusal("copy the path of", path), cx);
            return None;
        }
        Some(path.to_owned())
    }

    /// Returns the history pane to the unfiltered list of the current anchor.
    pub fn clear_history_scope(&mut self, cx: &mut Context<Self>) {
        if self.history_scope == HistoryScope::All {
            return;
        }
        self.reset_history(self.history_anchor, cx);
        self.note_location(cx);
    }

    /// Starts the history over at `anchor`, or at every shown branch while all-branches is
    /// on: the plain list, from the cache when the tip set was walked before. A search waiting
    /// for an anchor keeps waiting.
    pub(super) fn reset_history(&mut self, anchor: Option<Oid>, cx: &mut Context<Self>) {
        self.generations.history += 1;
        self.drop_reveal();
        self.path_pager = None;
        self.is_loading_history = false;
        self.history_error = None;
        self.history_anchor = anchor;
        self.history_tips = self.walk_tips(anchor);
        self.history_scope = HistoryScope::All;
        let waiting = self.pending_search.take();
        self.clear_search(cx);
        self.pending_search = waiting;
        self.clear_commit_detail(cx);
        let cached = self
            .history_tips
            .as_ref()
            .and_then(|tips| self.history_cache.value(tips).cloned());
        if let Some(cached) = cached {
            if let (Some(tips), Some(pager)) = (&self.history_tips, &cached.pager) {
                self.history_skipped = Some((Arc::clone(tips), pager.skipped().to_vec()));
            }
            self.history = cached.commits;
            self.history_complete = cached.complete;
            self.graph = cached.graph;
        } else {
            self.history = Arc::default();
            self.history_complete = false;
            self.graph = Arc::new(GraphBuilder::new());
        }
        self.lead_graph();
        Self::changed(BrowserEvent::HistoryChanged, cx);
    }

    /// Whether History lists every branch the ref tree shows instead of the anchor's log.
    #[must_use]
    pub fn shows_all_branches(&self) -> bool {
        self.all_branches
    }

    /// Turns the all-branches History on or off. The list starts over when that changes what
    /// it walks; a tip set walked before comes back from the cache.
    pub fn set_all_branches(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.all_branches == on {
            return;
        }
        self.all_branches = on;
        self.refs_shown_changed(cx);
    }

    /// [`Self::set_all_branches`] for a switch made in another tab of this repository: the
    /// list starts over as after a ref reload, so the path scope, the search and the open
    /// commit stay.
    pub fn follow_all_branches(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.all_branches == on {
            return;
        }
        self.all_branches = on;
        self.refs_reloaded(cx);
    }

    /// Takes the sidebar ref tree's hide and show-only choices, which decide the branches the
    /// all-branches History walks and the badges it shows.
    pub fn set_ref_tree_state(&mut self, state: RefTreeState, cx: &mut Context<Self>) {
        let same_refs =
            self.ref_tree.hidden == state.hidden && self.ref_tree.shown_only == state.shown_only;
        self.ref_tree = state;
        if !same_refs {
            self.refs_shown_changed(cx);
        }
    }

    /// The branches the all-branches History leaves out because they are not readable
    /// commits, with why. Empty while all-branches is off.
    #[must_use]
    pub fn skipped_branches(&self) -> Vec<SkippedBranch> {
        let (true, Some(head)) = (self.all_branches, &self.head) else {
            return Vec::new();
        };
        let skipped: &[SkippedTip] = match (&self.history_skipped, &self.history_tips) {
            (Some((walked, skipped)), Some(tips)) if walked == tips => skipped,
            _ => &[],
        };
        skipped_branches(&self.refs, head, &self.ref_tree, skipped)
    }

    /// The badges before the subject of the History row for `oid`: `HEAD` and the refs that
    /// point at it, without the ones the ref tree hides while all-branches is on.
    #[must_use]
    pub fn row_badges(&self, oid: Oid) -> &[RefBadge] {
        self.badges.get(&oid).map_or(&[], Vec::as_slice)
    }

    /// Rebuilds the badges and, when the walked tips changed, starts the list over; call after
    /// the refs, the ref tree state or the all-branches switch changed.
    pub(super) fn refs_shown_changed(&mut self, cx: &mut Context<Self>) {
        let head = self.head.clone().unwrap_or(rc_git_core::Head {
            ref_name: None,
            target: None,
            exact_ref_name: true,
        });
        let hiding = self.all_branches.then_some(&self.ref_tree);
        self.badges = ref_badges(&self.refs, &head, hiding);
        if self.walk_tips(self.history_anchor) == self.history_tips {
            self.lead_graph();
            Self::changed(BrowserEvent::HistoryChanged, cx);
        } else {
            self.reset_history(self.history_anchor, cx);
        }
    }

    /// [`Self::refs_shown_changed`] after the refs were read again: when a moved branch
    /// restarts the list, the path scope, the search and the open commit stay.
    pub(super) fn refs_reloaded(&mut self, cx: &mut Context<Self>) {
        let tips = self.history_tips.clone();
        let scope = self.history_scope.clone();
        let search = self.search_filter.clone();
        let detail = self.diff_commit.clone();
        self.refs_shown_changed(cx);
        if self.history_tips == tips {
            return;
        }
        if let HistoryScope::Path(path) = scope
            && self.set_path_scope(&path, cx)
            && !self.history_complete
        {
            self.load_more_history(cx).detach();
        }
        if let Some(filter) = search {
            self.search(filter, cx).detach();
        }
        if let Some(commit) = detail {
            self.load_commit_changes(commit, cx).detach();
        }
    }

    fn walk_tips(&self, anchor: Option<Oid>) -> Option<Tips> {
        let anchor = anchor?;
        if self.all_branches
            && let Some(head) = &self.head
        {
            let tips = history_tips(&self.refs, head, &self.ref_tree);
            if !tips.is_empty() {
                return Some(tips.into());
            }
        }
        Some(Arc::from([anchor]))
    }
}
