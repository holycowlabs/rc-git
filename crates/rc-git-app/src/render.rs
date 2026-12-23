//! `rc-git render`: one repository window drawn off screen through CoreText and Metal and saved
//! as a PNG, so an agent can see a UI change without a display or a person looking.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gpui::{App, AppContext, Entity, HeadlessAppContext};
use gpui_component::Theme;
pub use gpui_component::ThemeMode;
use rc_git_core::Oid;
use rc_git_kit::back_forward::ContentMode;
use rc_git_kit::browser::{BrowserModel, CommitDetailState};
use rc_git_kit::changes::{ChangesModel, ChangesState, WorktreeDiffState};
use rc_git_kit::models::FileDiffState;
use rc_git_kit::platform::api_tokens::MemoryApiTokenStore;
use rc_git_kit::platform::credentials::MemoryCredentialStore;
use rc_git_kit::platform::host_keys::MemoryHostKeyStore;
use rc_git_kit::platform::settings::{SettingsError, SettingsStore, Value};
use rc_git_kit::platform::stores::SharedSettings;
use rc_git_kit::platform::watch::ManualWatchers;
use rc_git_kit::pull_requests::link::RepositoryLink;

use crate::app::{Services, Shell, live_opener};
use crate::changes::list::ChangeListView;
use crate::history::DetailTab;
use crate::window::RepoWindow;

/// Which view of the tab to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderView {
    /// The Files view: branch banner and file tree.
    Files,
    /// The History view: ref list and the first history page.
    History,
    /// The History view with this commit open on its first changed file's diff.
    Commit(Oid),
    /// The Changes view with the first changed file's diff.
    Changes,
}

impl RenderView {
    fn mode(self) -> ContentMode {
        match self {
            Self::Files => ContentMode::Files,
            Self::History | Self::Commit(_) => ContentMode::History,
            Self::Changes => ContentMode::Changes,
        }
    }
}

const DEADLINE: Duration = Duration::from_secs(20);
const STABLE_FRAMES: usize = 5;
// Files and History may never report ready (unborn HEAD, a failed read): settle on pixels alone,
// over a longer run
const STABLE_FRAMES_UNREADY: usize = 50;

/// Opens `repo` in a new tab the way the app does, draws `view` in the light or dark `theme`
/// once the window stops changing, and writes the picture to `out` as a PNG. Settings are read
/// from `settings`; whatever the window would save (recents, tabs, frames) stays in memory, so
/// the app's state is never changed.
///
/// # Errors
/// A message naming the step and `repo` or `out` when the repository does not open, the
/// headless renderer is missing, the window does not settle within 20 s, or the PNG cannot be
/// written.
pub fn render(
    repo: &str,
    view: RenderView,
    theme: ThemeMode,
    settings: SharedSettings,
    out: &Path,
) -> Result<(), String> {
    let text_system = Arc::new(gpui_apple::AppleTextSystem::new());
    let mut cx =
        HeadlessAppContext::with_platform(text_system, Arc::new(crate::icons::Assets), || {
            gpui_platform::current_headless_renderer()
        });
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::theme::install(cx);
    });
    let services = Services {
        settings: Arc::new(ReadThrough::new(settings)),
        opener: live_opener(),
        watchers: Arc::new(ManualWatchers::new()),
        credentials: Arc::new(MemoryCredentialStore::new()),
        host_keys: Arc::new(MemoryHostKeyStore::new()),
        api_tokens: Arc::new(MemoryApiTokenStore::new()),
        pull_requests: Arc::new(rc_git_kit::fake::FakePullRequests::with_link(
            RepositoryLink::Hidden,
        )),
        home: String::new(),
        app_name: "rc-git".to_owned(),
        code_identity: Arc::new(rc_git_kit::platform::code_identity::Recognized),
    };
    let shell = cx.update(|cx| {
        let shell = cx.new(|cx| Shell::new(services, cx));
        shell.update(cx, |shell, cx| shell.open(repo, cx));
        shell
    });
    let tab = cx
        .update(|cx| shell.read(cx).windows().first().cloned())
        .ok_or_else(|| format!("render: no window opened for {repo}"))?;
    // GPUI reports the window's own appearance once on open, which sets the light theme
    cx.update(|cx| Theme::change(theme, None, cx));
    let model = cx.update(|cx| tab.view.read(cx).model().clone());
    if view != RenderView::Files {
        cx.update(|cx| {
            tab.view
                .update(cx, |window, cx| window.switch_mode(view.mode(), cx));
        });
    }
    let mut picked = false;
    let deadline = Instant::now() + DEADLINE;
    let mut last = None;
    let mut stable = 0;
    loop {
        cx.run_until_parked();
        if !picked {
            picked = cx.update(|cx| try_pick(view, &tab.view, &model, cx));
            cx.run_until_parked();
        }
        let frame = cx
            .capture_screenshot(tab.handle.into())
            .map_err(|error| format!("render: capturing {repo}: {error:#}"))?;
        if last.as_ref() == Some(&frame) {
            stable += 1;
        } else {
            stable = 0;
        }
        let ready = picked && cx.update(|cx| ready(view, &tab.view, &model, cx));
        if frames_to_settle(view, ready).is_some_and(|needed| stable >= needed) {
            return frame
                .save(out)
                .map_err(|error| format!("render: writing {}: {error}", out.display()));
        }
        if Instant::now() >= deadline {
            let problem = if ready {
                "kept changing for"
            } else {
                "did not finish loading in"
            };
            return Err(format!("render: {repo} {problem} {} s", DEADLINE.as_secs()));
        }
        last = Some(frame);
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// `None`: an unready view is still loading, and its placeholder can stand still for longer than
/// any run of frames.
fn frames_to_settle(view: RenderView, ready: bool) -> Option<usize> {
    match view {
        _ if ready => Some(STABLE_FRAMES),
        RenderView::Files | RenderView::History => Some(STABLE_FRAMES_UNREADY),
        RenderView::Commit(_) | RenderView::Changes => None,
    }
}

fn try_pick(
    view: RenderView,
    window: &Entity<RepoWindow>,
    model: &Entity<BrowserModel>,
    cx: &mut App,
) -> bool {
    match view {
        RenderView::Files | RenderView::History => true,
        RenderView::Commit(oid) => {
            // the first history load would close a commit opened before it
            let listed = history_listed(model.read(cx));
            if listed {
                let history = window.read(cx).history().clone();
                history.update(cx, |history, cx| {
                    history.set_detail_tab(DetailTab::Changes, cx);
                });
                model
                    .update(cx, |model, cx| model.jump_to_commit(oid, cx))
                    .detach();
            }
            listed
        }
        RenderView::Changes => {
            let Some((changes, list)) = window
                .read(cx)
                .changes()
                .map(|parts| (parts.model.clone(), parts.list.clone()))
            else {
                return false;
            };
            let scanned = scan_landed(changes.read(cx));
            if scanned {
                list.update(cx, ChangeListView::select_first_file);
            }
            scanned
        }
    }
}

fn ready(
    view: RenderView,
    window: &Entity<RepoWindow>,
    model: &Entity<BrowserModel>,
    cx: &App,
) -> bool {
    let model = model.read(cx);
    match view {
        RenderView::Files => model.root_tree().is_some(),
        RenderView::History => history_listed(model),
        RenderView::Commit(_) => match model.commit_detail() {
            CommitDetailState::Empty | CommitDetailState::Loading(_) => false,
            CommitDetailState::Failed(..) => true,
            CommitDetailState::Loaded { .. } => match model.file_diff() {
                FileDiffState::Empty => model.commit_changes().is_empty(),
                FileDiffState::Loading(_) => false,
                FileDiffState::Loaded(..)
                | FileDiffState::Submodule(_)
                | FileDiffState::Failed(..) => true,
            },
        },
        RenderView::Changes => window.read(cx).changes().is_some_and(|parts| {
            let changes = parts.model.read(cx);
            scan_landed(changes) && !matches!(changes.diff_state(), WorktreeDiffState::Loading(_))
        }),
    }
}

fn history_listed(model: &BrowserModel) -> bool {
    !model.is_loading_history()
        && (!model.history().is_empty()
            || model.history_complete()
            || model.history_error().is_some())
}

fn scan_landed(changes: &ChangesModel) -> bool {
    !changes.is_scanning()
        && matches!(
            changes.status_state(),
            ChangesState::Loaded(_) | ChangesState::Failed(_)
        )
}

/// Reads fall through to the real store; writes stay here.
struct ReadThrough {
    base: SharedSettings,
    written: Mutex<HashMap<String, Option<Value>>>,
}

impl ReadThrough {
    fn new(base: SharedSettings) -> Self {
        Self {
            base,
            written: Mutex::default(),
        }
    }
}

impl SettingsStore for ReadThrough {
    fn value(&self, key: &str) -> Option<Value> {
        let written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
        match written.get(key) {
            Some(value) => value.clone(),
            None => self.base.value(key),
        }
    }

    fn set_value(&self, key: &str, value: Option<Value>) -> Result<(), SettingsError> {
        self.written
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key.to_owned(), value);
        Ok(())
    }

    fn synchronize(&self) -> Result<(), SettingsError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_with_a_diff_is_never_saved_while_it_loads() {
        for view in [
            RenderView::Changes,
            RenderView::Commit(Oid::from_bytes(&[0; 20]).unwrap()),
        ] {
            assert_eq!(frames_to_settle(view, false), None);
            assert_eq!(frames_to_settle(view, true), Some(STABLE_FRAMES));
        }
        assert_eq!(
            frames_to_settle(RenderView::Files, false),
            Some(STABLE_FRAMES_UNREADY)
        );
    }
}
