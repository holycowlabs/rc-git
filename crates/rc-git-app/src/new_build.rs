//! Auto reload: watches the checkout a stamped bundle was built from, and when
//! `scripts/build-app.sh` replaces the bundle there, relaunches into it once nothing is in
//! progress, or shows a banner over every repository window, as Settings says. Kit's
//! [`NewBuild`] decides; this module only feeds it and acts on the answer.

use std::sync::Arc;
use std::time::Duration;

use gpui::{App, Context, Global, SharedString, Task};
use rc_git_kit::app_build::AppBuild;
use rc_git_kit::new_build::{NewBuild, NewBuildPreference, Next, banner_text};
use rc_git_kit::platform::watch::Watcher;
use rc_git_kit::update::UpdateModel;
use rc_git_kit::update_copy::UpdateState;

use crate::app::Shell;
use crate::inbox::Inbox;
use crate::log;

/// How often a relaunch that waits on work in progress looks again.
const IDLE_POLL: Duration = Duration::from_secs(2);

/// The banner over every repository window while a new build waits, as a global the
/// windows observe.
#[derive(Default)]
pub struct NewBuildBanner(pub Option<SharedString>);

impl Global for NewBuildBanner {}

/// The shell's watch on its own bundle.
pub struct NewBuildWatch {
    state: NewBuild,
    _watcher: Box<dyn Watcher>,
    _events: Task<()>,
    idle_check: Option<Task<()>>,
}

impl Shell {
    /// Starts watching for a new build of this bundle; nothing for an unstamped one.
    pub fn watch_new_builds(&mut self, cx: &mut Context<Self>) {
        let Some(build) = crate::update::BuildInfo::updatable(cx) else {
            return;
        };
        let (Some(root), Some(bundle)) = (build.source_root.clone(), build.relaunch_path()) else {
            return;
        };
        let inbox: Inbox<()> = Inbox::default();
        let sender = inbox.clone();
        let watcher = self
            .services()
            .watchers
            .bundle_watcher(&root, Arc::new(move || sender.push(())));
        if let Err(error) = watcher.start() {
            log::error(&format!("new build: {error}"));
            return;
        }
        let events = cx.spawn(async move |this, cx| {
            loop {
                inbox.next().await;
                let path = bundle.clone();
                let info = cx
                    .background_executor()
                    .spawn(async move { rc_git_mac::bundle::bundle_info_at(&path) })
                    .await;
                let on_disk = AppBuild::from_info(&info);
                if this
                    .update(cx, |shell, cx| shell.bundle_changed(on_disk, cx))
                    .is_err()
                {
                    return;
                }
            }
        });
        self.new_build = Some(NewBuildWatch {
            state: NewBuild::new(build),
            _watcher: watcher,
            _events: events,
            idle_check: None,
        });
    }

    /// Relaunches into the bundle on disk now: the banner's Update button.
    pub fn relaunch_new_build(&mut self, cx: &mut Context<Self>) {
        if let Some(model) = self.update_model(cx) {
            log::notice("new build: relaunching");
            model.update(cx, UpdateModel::relaunch_new_build).detach();
        }
    }

    /// The bundle on disk now reads as `on_disk`. Ignored while the app's own Rebuild and
    /// Relaunch runs: that relaunches by itself.
    fn bundle_changed(&mut self, on_disk: AppBuild, cx: &mut Context<Self>) {
        if self.updating(cx) {
            log::debug("new build: bundle changed during Rebuild and Relaunch, ignored");
            return;
        }
        let action = NewBuildPreference::new(Arc::clone(&self.services().settings)).action();
        let busy = self.is_busy(cx);
        let line = on_disk.version_line();
        let Some(watch) = self.new_build.as_mut() else {
            return;
        };
        let next = watch.state.disk_changed(on_disk, action, busy);
        log::notice(&format!(
            "new build: bundle on disk is {line}; {action:?}, busy {busy} => {next:?}"
        ));
        self.follow(next, cx);
    }

    /// Shows or clears the banner, starts or stops the idle check, and relaunches when told.
    fn follow(&mut self, next: Next, cx: &mut Context<Self>) {
        let Some(watch) = self.new_build.as_mut() else {
            return;
        };
        let banner = watch.state.waiting().map(|build| banner_text(build).into());
        if !watch.state.relaunches_when_idle() {
            watch.idle_check = None;
        } else if watch.idle_check.is_none() {
            watch.idle_check = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(IDLE_POLL).await;
                    let waiting = this.update(cx, Shell::check_idle);
                    if !waiting.unwrap_or(false) {
                        return;
                    }
                }
            }));
        }
        cx.set_global(NewBuildBanner(banner));
        if next == Next::Relaunch {
            self.relaunch_new_build(cx);
        }
    }

    /// One look while a relaunch waits on work in progress; answers whether it still waits.
    fn check_idle(&mut self, cx: &mut Context<Self>) -> bool {
        if self.is_busy(cx) || self.updating(cx) {
            return true;
        }
        if let Some(watch) = self.new_build.as_mut() {
            watch.idle_check = None;
        }
        let action = NewBuildPreference::new(Arc::clone(&self.services().settings)).action();
        let Some(watch) = self.new_build.as_mut() else {
            return false;
        };
        let next = watch.state.idle(action);
        log::notice(&format!("new build: idle => {next:?}"));
        self.follow(next, cx);
        false
    }

    /// Whether the app's own update is running or relaunching.
    fn updating(&self, cx: &App) -> bool {
        self.updater().is_some_and(|updater| {
            let model = updater.model();
            let model = model.read(cx);
            model.is_busy() || *model.state() == UpdateState::Installed
        })
    }

    /// Whether any repository window, or Settings, has work a relaunch would lose.
    pub(crate) fn is_busy(&self, cx: &App) -> bool {
        self.windows()
            .iter()
            .any(|tab| tab.view.read(cx).is_busy(cx))
            || self
                .settings_window()
                .is_some_and(|(_, view)| view.read(cx).is_busy(cx))
    }

    /// The waiting build, for tests.
    #[cfg(test)]
    pub(crate) fn waiting_build(&self) -> Option<&AppBuild> {
        self.new_build.as_ref()?.state.waiting()
    }
}
