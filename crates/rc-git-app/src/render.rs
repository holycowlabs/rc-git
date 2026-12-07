//! `rc-git render`: one repository window drawn off screen through CoreText and Metal and saved
//! as a PNG, so an agent can see a UI change without a display or a person looking.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gpui::{App, AppContext, HeadlessAppContext};
use rc_git_kit::back_forward::ContentMode;
use rc_git_kit::platform::api_tokens::MemoryApiTokenStore;
use rc_git_kit::platform::credentials::MemoryCredentialStore;
use rc_git_kit::platform::host_keys::MemoryHostKeyStore;
use rc_git_kit::platform::settings::{SettingsError, SettingsStore, Value};
use rc_git_kit::platform::stores::SharedSettings;
use rc_git_kit::platform::watch::ManualWatchers;
use rc_git_kit::pull_requests::link::RepositoryLink;

use crate::app::{Services, Shell, live_opener};

/// Which view of the tab to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderView {
    /// The Files view: branch banner and file tree.
    Files,
    /// The History view: ref list and the first history page.
    History,
}

const DEADLINE: Duration = Duration::from_secs(20);
const STABLE_FRAMES: usize = 5;
// the model may never mark itself ready (unborn HEAD, a failed read): settle on pixels alone,
// over a longer run
const STABLE_FRAMES_UNREADY: usize = 50;

/// Opens `repo` in a new tab the way the app does, draws `view` once the window stops changing,
/// and writes the picture to `out` as a PNG. Settings are read from `settings`; whatever the
/// window would save (recents, tabs, frames) stays in memory, so the app's state is never
/// changed.
///
/// # Errors
/// A message naming the step and `repo` or `out` when the repository does not open, the
/// headless renderer is missing, the window does not settle within 20 s, or the PNG cannot be
/// written.
pub fn render(
    repo: &str,
    view: RenderView,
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
    let model = cx.update(|cx| tab.view.read(cx).model().clone());
    if view == RenderView::History {
        cx.update(|cx| {
            tab.view
                .update(cx, |view, cx| view.switch_mode(ContentMode::History, cx));
        });
    }
    let ready = |cx: &App| {
        let model = model.read(cx);
        match view {
            RenderView::Files => model.root_tree().is_some(),
            RenderView::History => {
                !model.is_loading_history()
                    && (!model.history().is_empty()
                        || model.history_complete()
                        || model.history_error().is_some())
            }
        }
    };
    let deadline = Instant::now() + DEADLINE;
    let mut last = None;
    let mut stable = 0;
    loop {
        cx.run_until_parked();
        let frame = cx
            .capture_screenshot(tab.handle.into())
            .map_err(|error| format!("render: capturing {repo}: {error:#}"))?;
        if last.as_ref() == Some(&frame) {
            stable += 1;
        } else {
            stable = 0;
        }
        let needed = if cx.update(|cx| ready(cx)) {
            STABLE_FRAMES
        } else {
            STABLE_FRAMES_UNREADY
        };
        if stable >= needed {
            return frame
                .save(out)
                .map_err(|error| format!("render: writing {}: {error}", out.display()));
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "render: {repo} kept changing for {} s",
                DEADLINE.as_secs()
            ));
        }
        last = Some(frame);
        std::thread::sleep(Duration::from_millis(10));
    }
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
