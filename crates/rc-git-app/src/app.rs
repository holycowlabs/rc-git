//! The app shell (`AppDelegate`): every way a repository arrives goes through
//! [`Shell::open`]; it owns the windows, the saved tabs and their restore, the recents, the
//! ⇧⌘T stack, the app-wide hidden-files setting and the one back/forward [`Navigator`].

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, AppContext, Bounds, Context, Entity, Global, PathPromptOptions, PromptLevel, Size,
    Subscription, SystemWindowTabController, TitlebarOptions, WindowBounds, WindowHandle, WindowId,
    WindowOptions, point, px,
};
use gpui_component::Root;
use rc_git_kit::back_forward::{ContentMode, Direction};
use rc_git_kit::canonical_path;
use rc_git_kit::navigator::Navigator;
use rc_git_kit::platform::credentials::CredentialStore;
use rc_git_kit::platform::host_keys::HostKeyStore;
use rc_git_kit::platform::keys::MAIN_WINDOW_FRAME;
use rc_git_kit::platform::stores::{
    CompactLayoutPreference, HiddenFilesPreference, RecentRepositories, SettingsTabStore,
    SharedSettings, SideBySideDiffPreference, TextZoomPreference, WindowFrame, WrapLinesPreference,
};
use rc_git_kit::platform::watch::WatcherFactory;
use rc_git_kit::repository::{LiveRepository, RepositoryReading};
use rc_git_kit::repository_actions::{LiveActions, RepositoryActions};
use rc_git_kit::restore_notice::RestoreNotice;
use rc_git_kit::sync::SyncModel;
use rc_git_kit::tab_routing::{Route, TabIdentity, by_path, route};
use rc_git_kit::tabs::{
    ClosedTabs, OpenTabs, directory_exists, restored_paths, restored_selection,
};
use rc_git_kit::text_zoom::TextZoom;
use rc_git_kit::update::UpdateModel;
use rc_git_kit::window_geometry::{DEFAULT_HEIGHT, DEFAULT_WIDTH, restorable};
use rc_git_mac::TabSession;
use rc_git_mac::update::{LiveTabs, UpdateHooks};

use crate::diff::SideBySideDiff;
use crate::list_rows::WrapLines;
use crate::log;
use crate::menus::MenuState;
use crate::style;
use crate::window::layout::{primary_height, top_left};
use crate::window::{RepoWindow, WindowEvent};

/// Shared by every window, so macOS gathers them into one tab group.
pub const TABBING_IDENTIFIER: &str = "rc-git.browser";

/// What opening a path produced, before a window holds it.
pub struct Opened {
    /// The repository.
    pub reading: Arc<dyn RepositoryReading>,
    /// What tells it apart from every other open repository.
    pub key: String,
    /// The path the tab shows and saves: the working directory even when `.git` was named.
    pub tab_path: String,
    /// The git directory and the common directory, for the ref watcher.
    pub dirs: Option<(String, String)>,
    /// The guarded actions sync runs, `None` where there are none (tests).
    pub actions: Option<Arc<dyn RepositoryActions>>,
}

/// A repository a window shows, with its sync model.
pub struct OpenedRepository {
    /// The repository.
    pub reading: Arc<dyn RepositoryReading>,
    /// What tells it apart from every other open repository.
    pub key: String,
    /// The path the tab shows and saves.
    pub tab_path: String,
    /// The git directory and the common directory, for the ref watcher.
    pub dirs: Option<(String, String)>,
    /// The window's sync workflows.
    pub sync: Option<Entity<SyncModel>>,
    /// The guarded actions commit, stash, discard and the ref menu run, `None` where there
    /// are none (tests).
    pub actions: Option<Arc<dyn RepositoryActions>>,
}

/// Opens a canonical path as a repository.
pub type Opener = Rc<dyn Fn(&str) -> Result<Opened, String>>;

/// Everything outside the app the shell stands on, so tests swap in fakes.
#[derive(Clone)]
pub struct Services {
    /// Where tabs, recents, frames and preferences persist.
    pub settings: SharedSettings,
    /// Opens a repository.
    pub opener: Opener,
    /// Makes the ref watchers.
    pub watchers: Arc<dyn WatcherFactory>,
    /// Secrets for sync.
    pub credentials: Arc<dyn CredentialStore>,
    /// Approved ssh host keys for sync.
    pub host_keys: Arc<dyn HostKeyStore>,
    /// GitHub API tokens, per host and account.
    pub api_tokens: Arc<dyn rc_git_kit::platform::api_tokens::ApiTokenStore>,
    /// The pull request reads.
    pub pull_requests: Arc<dyn rc_git_kit::pull_requests::PullRequestService>,
    /// The home directory Open Recent abbreviates.
    pub home: String,
    /// Checked before the Open panel shows: macOS refuses the panel to a process it no longer
    /// matches to signed code.
    pub code_identity: Arc<dyn rc_git_kit::platform::code_identity::CodeIdentity>,
    /// The app's name in the menus.
    pub app_name: String,
}

/// The live opener: the core's repository, keyed and titled by its canonical paths.
#[must_use]
pub fn live_opener() -> Opener {
    Rc::new(|path: &str| {
        let repository =
            LiveRepository::discover(path).map_err(|error| error.message().to_owned())?;
        let key = canonical_path::resolve(repository.git_dir());
        let tab_path = match repository.work_dir() {
            Some(work_dir) => canonical_path::resolve(&work_dir),
            None => canonical_path::resolve(repository.git_dir()),
        };
        let tab_path = tab_path.to_string_lossy().into_owned();
        let dirs = Some((
            repository.git_dir().to_string_lossy().into_owned(),
            repository.common_dir().to_string_lossy().into_owned(),
        ));
        let actions: Arc<dyn RepositoryActions> = Arc::new(LiveActions::new(&tab_path));
        Ok(Opened {
            reading: Arc::new(repository),
            key: key.to_string_lossy().into_owned(),
            tab_path,
            dirs,
            actions: Some(actions),
        })
    })
}

/// One open window.
#[derive(Clone)]
pub struct Tab {
    /// The platform window.
    pub handle: WindowHandle<Root>,
    /// Its view.
    pub view: Entity<RepoWindow>,
}

impl Tab {
    /// The window's id, which names the tab to the navigator.
    #[must_use]
    pub fn id(&self) -> WindowId {
        self.handle.window_id()
    }
}

/// The shell, as a global.
pub struct ShellGlobal(pub Entity<Shell>);

impl Global for ShellGlobal {}

/// The open-tab session, as a global, so a window can tell it was handed to a relaunching
/// build and stop saving its frame too.
pub struct SessionGlobal(pub Rc<RefCell<TabSession>>);

impl Global for SessionGlobal {}

impl SessionGlobal {
    /// Whether the tabs went to a relaunching build, after which this process saves no state
    /// the new one reads. `false` without a shell.
    #[must_use]
    pub fn handed_off(cx: &App) -> bool {
        cx.try_global::<Self>().is_some_and(|session| {
            session
                .0
                .try_borrow()
                .is_ok_and(|session| session.is_handed_off())
        })
    }
}

/// The app shell. See the module documentation.
pub struct Shell {
    services: Services,
    tabs: Rc<RefCell<TabSession>>,
    /// The self-update, once its window was first asked for.
    updater: Option<crate::update::Updater>,
    recents: RecentRepositories,
    hidden: HiddenFilesPreference,
    /// Whether hidden files show now; a failed save leaves the preference behind it.
    shows_hidden: bool,
    wrap: WrapLinesPreference,
    compact: CompactLayoutPreference,
    side_by_side: SideBySideDiffPreference,
    zoom: TextZoomPreference,
    /// The level on screen; a failed save leaves the preference behind it.
    text_zoom: TextZoom,
    closed: ClosedTabs,
    navigator: Navigator<WindowId>,
    windows: Vec<Tab>,
    /// The tab that last became the active window: the selected tab while a window that is
    /// not a tab (update, Settings, blame) is in front.
    last_front: Option<WindowId>,
    /// Set while ⇧⌘W closes a window group and once the app is quitting: tabs closed then
    /// stay in the saved list. A tab closed on its own leaves it.
    keeping_closed_tabs: bool,
    /// True until the launch restore has run; a repository opened before then launched the
    /// app and keeps its tab selected over the saved selection.
    launching: bool,
    launch_document: Option<String>,
    subscriptions: Vec<Subscription>,
    /// The Settings window and its view, once opened.
    settings_window: Option<(WindowHandle<Root>, Entity<crate::settings::SettingsView>)>,
    pub(crate) new_build: Option<crate::new_build::NewBuildWatch>,
    /// A released build's updater; `None` for a dev build.
    pub(crate) release: Option<crate::release_update::ReleaseDriver>,
}

impl Shell {
    /// A shell with no window.
    pub fn new(services: Services, cx: &mut Context<Self>) -> Self {
        let settings = Arc::clone(&services.settings);
        let quit = cx.on_app_quit(|this, cx| {
            this.keeping_closed_tabs = true;
            this.save_tabs(None, cx);
            async {}
        });
        let shell = cx.weak_entity();
        let closed = cx.on_window_closed(move |cx, id| {
            // The shell outlives every tab, so a failed update means the app is tearing down.
            shell.update(cx, |this, cx| this.window_closed(id, cx)).ok();
        });
        let tabs = Rc::new(RefCell::new(TabSession::new(Arc::clone(&settings))));
        cx.set_global(SessionGlobal(Rc::clone(&tabs)));
        let wrap = WrapLinesPreference::new(Arc::clone(&settings));
        cx.set_global(WrapLines(wrap.wraps()));
        let hidden = HiddenFilesPreference::new(Arc::clone(&settings));
        let compact = CompactLayoutPreference::new(Arc::clone(&settings));
        cx.set_global(style::CompactLayout(compact.on()));
        let side_by_side = SideBySideDiffPreference::new(Arc::clone(&settings));
        cx.set_global(SideBySideDiff(side_by_side.on()));
        let zoom = TextZoomPreference::new(Arc::clone(&settings));
        let text_zoom = zoom.zoom();
        style::apply_text_zoom(text_zoom, cx);
        Self {
            tabs,
            updater: None,
            recents: RecentRepositories::new(Arc::clone(&settings)),
            shows_hidden: hidden.shows(),
            hidden,
            wrap,
            compact,
            side_by_side,
            zoom,
            text_zoom,
            closed: ClosedTabs::new(),
            navigator: Navigator::new(),
            windows: Vec::new(),
            last_front: None,
            keeping_closed_tabs: false,
            launching: true,
            launch_document: None,
            services,
            subscriptions: vec![quit, closed],
            settings_window: None,
            new_build: None,
            release: None,
        }
    }

    /// What the shell stands on.
    pub(crate) fn services(&self) -> &Services {
        &self.services
    }

    /// The open windows, in the order they were created.
    #[must_use]
    pub fn windows(&self) -> &[Tab] {
        &self.windows
    }

    /// The back/forward list and what it records.
    #[cfg(test)]
    pub(crate) fn navigator(&self) -> &Navigator<WindowId> {
        &self.navigator
    }

    /// The menu bar's state now.
    #[must_use]
    pub fn menu_state(&self, cx: &App) -> MenuState {
        let front = self.front(cx);
        MenuState {
            app_name: self.services.app_name.clone(),
            recents: self.recents.paths(),
            home: self.services.home.clone(),
            shows_hidden_files: self.shows_hidden,
            wraps_lines: WrapLines::on(cx),
            compact_layout: style::CompactLayout::on(cx),
            side_by_side_diff: SideBySideDiff::chosen(cx),
            diff_expanded: front.is_some_and(|tab| tab.view.read(cx).diff_expanded(cx)),
            all_branches: front.is_some_and(|tab| tab.view.read(cx).shows_all_branches(cx)),
            sidebar_open: front.is_none_or(|tab| !tab.view.read(cx).layout().collapsed()),
            full_screen: front.is_some_and(|tab| tab.view.read(cx).full_screen()),
            mode: front.map_or(ContentMode::Files, |tab| tab.view.read(cx).mode()),
            default_branch: front.and_then(|tab| tab.view.read(cx).default_branch(cx)),
            sync_titles: front.map(|tab| tab.view.read(cx).sync_titles(cx)),
            release: crate::update::BuildInfo::build(cx)
                .is_some_and(|build| build.channel == rc_git_kit::app_build::Channel::Release),
        }
    }

    /// Rebuilds the menu bar from [`Self::menu_state`].
    pub fn rebuild_menus(&self, cx: &mut App) {
        let state = self.menu_state(cx);
        cx.set_menus(crate::menus::menus(&state));
    }

    fn front(&self, cx: &App) -> Option<&Tab> {
        let active = cx.active_window().map(|window| window.window_id());
        self.windows
            .iter()
            .find(|tab| Some(tab.id()) == active)
            .or_else(|| self.windows.last())
    }

    fn identities(&self, cx: &App) -> Vec<(Option<String>, Option<String>)> {
        self.windows
            .iter()
            .map(|tab| {
                let shown = tab.view.read(cx).shown();
                (
                    shown.map(|shown| shown.path.clone()),
                    shown.map(|shown| shown.key.clone()),
                )
            })
            .collect()
    }

    /// Opens a repository from any arrival — argv, the system's open callback, the Open
    /// panel, a folder drop, Open Recent — and alerts in the front window when it does not
    /// open. A repository already open gets its tab brought forward. A new tab is noted in
    /// the recents and the saved tabs; one opened before the launch restore is the launch
    /// document, whose tab stays selected.
    pub fn open(&mut self, path: &str, cx: &mut Context<Self>) -> Option<WindowId> {
        let (id, is_new) = match self.open_tab(path, cx) {
            Ok(opened) => opened,
            Err(error) => {
                log::error(&format!("open: could not open {path}: {error}"));
                self.alert("Could not open repository", &error, cx);
                return None;
            }
        };
        let shown = self
            .windows
            .iter()
            .find(|tab| tab.id() == id)
            .and_then(|tab| tab.view.read(cx).shown().map(|shown| shown.path.clone()));
        if self.launching {
            self.launch_document.clone_from(&shown);
        }
        if is_new && let Some(shown) = shown {
            log::notice(&format!("opened {shown}"));
            if let Err(error) = self.recents.note(&shown) {
                log::error(&error.to_string());
            }
            self.save_tabs(None, cx);
            self.rebuild_menus(cx);
        }
        Some(id)
    }

    /// Routes `path` to a tab: dedupes by canonical path, then by tab key, and fills an empty
    /// tab before opening a new one. Answers the tab and whether it newly shows the
    /// repository.
    ///
    /// # Errors
    /// The opener's message when `path` is not a repository.
    pub fn open_tab(
        &mut self,
        path: &str,
        cx: &mut Context<Self>,
    ) -> Result<(WindowId, bool), String> {
        let canonical = canonical_path::resolve(Path::new(path))
            .to_string_lossy()
            .into_owned();
        let identities = self.identities(cx);
        let tabs: Vec<TabIdentity<'_>> = identities
            .iter()
            .map(|(path, key)| TabIdentity {
                path: path.as_deref(),
                key: key.as_deref(),
            })
            .collect();
        if let Some(index) = by_path(&tabs, &canonical) {
            return Ok((self.bring_forward(index, cx), false));
        }
        let opened = (self.services.opener)(&canonical)?;
        let target = match route(&tabs, &opened.key) {
            Route::Existing(index) => return Ok((self.bring_forward(index, cx), false)),
            Route::Reuse(index) => self.windows.get(index).cloned(),
            Route::New => self.new_window(cx),
        };
        let Some(tab) = target else {
            return Err("no window could be opened".to_owned());
        };
        self.show_in(&tab, opened, cx);
        Ok((tab.id(), true))
    }

    fn alert(&self, title: &str, detail: &str, cx: &mut Context<Self>) {
        let Some(front) = self.front(cx).cloned() else {
            return;
        };
        let (title, detail) = (title.to_owned(), detail.to_owned());
        front
            .handle
            .update(cx, |_, window, cx| {
                drop(window.prompt(PromptLevel::Warning, &title, Some(&detail), &["OK"], cx));
            })
            .ok();
    }

    fn bring_forward(&mut self, index: usize, cx: &mut Context<Self>) -> WindowId {
        let tab = self.windows[index].clone();
        tab.handle
            .update(cx, |_, window, _| window.activate_window())
            .ok();
        tab.id()
    }

    fn show_in(&mut self, tab: &Tab, opened: Opened, cx: &mut Context<Self>) {
        let actions = opened.actions.clone();
        let sync = opened.actions.map(|actions| {
            let credentials = Arc::clone(&self.services.credentials);
            let host_keys = Arc::clone(&self.services.host_keys);
            cx.new(|_| SyncModel::new(actions, credentials, host_keys))
        });
        let repository = OpenedRepository {
            reading: opened.reading,
            key: opened.key,
            tab_path: opened.tab_path,
            dirs: opened.dirs,
            sync,
            actions,
        };
        let watchers = Arc::clone(&self.services.watchers);
        let view = tab.view.clone();
        tab.handle
            .update(cx, |_, window, cx| {
                view.update(cx, |view, cx| {
                    view.show(repository, &*watchers, window, cx).detach();
                });
                window.activate_window();
            })
            .ok();
    }

    /// Opens an empty window in the tab group, at the saved frame when it meets a screen.
    pub fn new_window(&mut self, cx: &mut Context<Self>) -> Option<Tab> {
        let options = self.window_options(cx);
        let settings = Arc::clone(&self.services.settings);
        let pull_requests = Arc::clone(&self.services.pull_requests);
        let shows_hidden = self.shows_hidden;
        let made: Rc<Cell<Option<Entity<RepoWindow>>>> = Rc::default();
        let slot = Rc::clone(&made);
        let group = rc_git_mac::window_tabs::TabHost::before_open(TABBING_IDENTIFIER);
        let handle = cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| RepoWindow::new(settings, pull_requests, window, cx));
            view.update(cx, |view, cx| view.set_shows_hidden_files(shows_hidden, cx));
            slot.set(Some(view.clone()));
            cx.new(|cx| Root::new(view, window, cx))
        });
        let handle = match handle {
            Ok(handle) => handle,
            Err(error) => {
                log::error(&format!("open window: {error:#}"));
                return None;
            }
        };
        group.join(TABBING_IDENTIFIER);
        sync_front_scale(cx);
        if let Err(error) = handle.update(cx, |_, window, cx| register_tab_group(window, cx)) {
            log::error(&format!(
                "open window: could not list its tab group: {error:#}"
            ));
        }
        let view = made.take()?;
        let tab = Tab { handle, view };
        self.watch(&tab, cx);
        self.windows.push(tab.clone());
        let (can_back, can_forward) = self.can_go();
        tab.view.update(cx, |view, cx| {
            view.render_navigation(can_back, can_forward, cx);
        });
        Some(tab)
    }

    fn window_options(&self, cx: &App) -> WindowOptions {
        let saved = WindowFrame::load(&*self.services.settings, MAIN_WINDOW_FRAME);
        let screens: Vec<_> = cx
            .displays()
            .iter()
            .map(|display| top_left(display.visible_bounds()))
            .collect();
        let restored = saved
            .zip(primary_height(cx))
            .and_then(|(saved, primary)| restorable(&saved, primary, &screens));
        let bounds = match restored {
            Some(rect) => Bounds::new(
                point(px_of(rect.x), px_of(rect.y)),
                Size::new(px_of(rect.width), px_of(rect.height)),
            ),
            None => Bounds::centered(
                None,
                Size::new(px_of(DEFAULT_WIDTH), px_of(DEFAULT_HEIGHT)),
                cx,
            ),
        };
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("rc-git".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(style::TRAFFIC_LIGHT_X, style::TRAFFIC_LIGHT_Y)),
            }),
            window_min_size: Some(Size::new(
                px_of(rc_git_kit::layout_policy::WINDOW_MINIMUM_WIDTH),
                px_of(rc_git_kit::layout_policy::WINDOW_MINIMUM_HEIGHT),
            )),
            tabbing_identifier: Some(TABBING_IDENTIFIER.to_owned()),
            ..WindowOptions::default()
        }
    }

    fn watch(&mut self, tab: &Tab, cx: &mut Context<Self>) {
        let id = tab.id();
        self.subscriptions.push(cx.subscribe(
            &tab.view,
            move |this, view, event: &WindowEvent, cx| match event {
                WindowEvent::Stop(stop) => {
                    if this.navigator.report(stop.clone(), &id) {
                        this.render_navigation(cx);
                    }
                }
                WindowEvent::Navigate(direction) => this.go(*direction, cx),
                WindowEvent::OpenPaths(paths) => {
                    for path in paths {
                        this.open(&path.to_string_lossy(), cx);
                    }
                }
                WindowEvent::MenusStale => this.rebuild_menus(cx),
                WindowEvent::ToggleSideBySideDiff => this.toggle_side_by_side_diff(cx),
                WindowEvent::AllBranchesChanged => {
                    for tab in this.windows.iter().filter(|tab| tab.view != view) {
                        tab.view.update(cx, RepoWindow::reload_all_branches);
                    }
                }
                WindowEvent::BecameFront => {
                    if this.last_front != Some(id) {
                        sync_front_scale(cx);
                    }
                    this.last_front = Some(id);
                    let stop = view.read(cx).current_stop(cx);
                    if this.navigator.tab_came_to_front(&id, stop) {
                        this.render_navigation(cx);
                    }
                    this.rebuild_menus(cx);
                }
            },
        ));
    }

    /// Drops the tab whose window closed. The shell holds every tab's view, so the view is
    /// not released while it is listed: the window's own closing is the signal. A window that
    /// is not a tab (Settings, update, blame) is ignored.
    fn window_closed(&mut self, id: WindowId, cx: &mut Context<Self>) {
        let Some(index) = self.windows.iter().position(|tab| tab.id() == id) else {
            return;
        };
        let tab = self.windows.remove(index);
        let shown = tab.view.read(cx).shown().map(|shown| shown.path.clone());
        let path = shown.as_deref();
        if let Some(path) = path {
            self.closed.push(path);
        }
        let dropping = if self.keeping_closed_tabs { None } else { path };
        self.save_tabs(dropping, cx);
        self.navigator.tab_closed(&id, path);
        self.render_navigation(cx);
    }

    fn can_go(&self) -> (bool, bool) {
        (
            self.navigator.can_go(Direction::Back),
            self.navigator.can_go(Direction::Forward),
        )
    }

    fn render_navigation(&self, cx: &mut Context<Self>) {
        let (can_back, can_forward) = self.can_go();
        for tab in &self.windows {
            tab.view.update(cx, |view, cx| {
                view.render_navigation(can_back, can_forward, cx);
                let path = view.shown().map(|shown| shown.path.clone());
                let to_commit =
                    path.is_some_and(|path| self.navigator.list().back_returns_to_commit(&path));
                view.set_detail_can_go_back(to_commit, cx);
            });
        }
    }

    /// Steps to the stop before or after the current one: brings its tab to the front and has
    /// it show the stop.
    pub fn go(&mut self, direction: Direction, cx: &mut Context<Self>) {
        let Some(stop) = self.navigator.go(direction) else {
            return;
        };
        self.render_navigation(cx);
        let Some(tab) = self
            .windows
            .iter()
            .find(|tab| {
                tab.view.read(cx).shown().map(|shown| shown.path.as_str())
                    == Some(stop.repository_path.as_str())
            })
            .cloned()
        else {
            return;
        };
        self.navigator.begin_restore(&tab.id());
        tab.handle
            .update(cx, |_, window, _| window.activate_window())
            .ok();
        let restore = tab.view.update(cx, |view, cx| view.restore(stop, cx));
        cx.spawn(async move |this, cx| {
            restore.await;
            this.update(cx, |this, _| this.navigator.end_restore()).ok();
        })
        .detach();
    }

    /// Shows or hides hidden files in every tab, and remembers the choice for next launch.
    pub fn toggle_hidden_files(&mut self, cx: &mut Context<Self>) {
        let shows = !self.shows_hidden;
        if let Err(error) = self.hidden.set(shows) {
            log::error(&error.to_string());
        }
        self.shows_hidden = shows;
        for tab in &self.windows {
            tab.view
                .update(cx, |view, cx| view.set_shows_hidden_files(shows, cx));
        }
        self.rebuild_menus(cx);
    }

    /// Wraps long diff and file lines in every tab, or lets them scroll sideways again, and
    /// remembers the choice for next launch.
    pub fn toggle_wrap_lines(&mut self, cx: &mut Context<Self>) {
        let wraps = !WrapLines::on(cx);
        if let Err(error) = self.wrap.set(wraps) {
            log::error(&error.to_string());
        }
        cx.set_global(WrapLines(wraps));
        cx.refresh_windows();
        self.rebuild_menus(cx);
    }

    /// Turns the compact layout on or off in every tab, and remembers the choice for next launch.
    pub fn toggle_compact_layout(&mut self, cx: &mut Context<Self>) {
        let on = !style::CompactLayout::on(cx);
        if let Err(error) = self.compact.set(on) {
            log::error(&error.to_string());
        }
        cx.set_global(style::CompactLayout(on));
        for tab in &self.windows {
            tab.view
                .update(cx, |view, cx| view.set_compact_layout(on, cx));
        }
        cx.refresh_windows();
        self.rebuild_menus(cx);
    }

    /// Draws diffs side by side or unified in every tab, and remembers the choice for next
    /// launch. Nothing happens while Compact Layout is off, as only it draws side by side.
    pub fn toggle_side_by_side_diff(&mut self, cx: &mut Context<Self>) {
        if !style::CompactLayout::on(cx) {
            return;
        }
        let on = !SideBySideDiff::chosen(cx);
        if let Err(error) = self.side_by_side.set(on) {
            log::error(&error.to_string());
        }
        cx.set_global(SideBySideDiff(on));
        cx.refresh_windows();
        self.rebuild_menus(cx);
    }

    /// Makes the text in every window one step larger, and remembers the level.
    pub fn zoom_in(&mut self, cx: &mut Context<Self>) {
        self.set_text_zoom(self.text_zoom.zoomed_in(), cx);
    }

    /// Makes the text in every window one step smaller, and remembers the level.
    pub fn zoom_out(&mut self, cx: &mut Context<Self>) {
        self.set_text_zoom(self.text_zoom.zoomed_out(), cx);
    }

    /// Puts the text in every window back to its normal size, and remembers that.
    pub fn actual_size(&mut self, cx: &mut Context<Self>) {
        self.set_text_zoom(TextZoom::ACTUAL_SIZE, cx);
    }

    fn set_text_zoom(&mut self, zoom: TextZoom, cx: &mut Context<Self>) {
        if let Err(error) = self.zoom.set(zoom) {
            log::error(&error.to_string());
        }
        self.text_zoom = zoom;
        style::apply_text_zoom(zoom, cx);
    }

    /// Reopens the repository of the most recently closed tab.
    pub fn reopen_closed_tab(&mut self, cx: &mut Context<Self>) {
        let open = self.open_paths(cx);
        if let Some(path) = self.closed.pop(&open) {
            self.open(&path, cx);
        }
    }

    fn open_paths(&self, cx: &App) -> HashSet<String> {
        self.identities(cx)
            .into_iter()
            .filter_map(|(path, _)| path)
            .collect()
    }

    /// Closes every tab of the front window group and keeps their repositories in the saved
    /// list; ⌘W closes only the tab on screen and drops it.
    pub fn close_window_group(&mut self, cx: &mut Context<Self>) {
        self.keeping_closed_tabs = true;
        for tab in self.windows.clone() {
            tab.handle
                .update(cx, |_, window, _| window.remove_window())
                .ok();
        }
        cx.spawn(async move |this, cx| {
            this.update(cx, |this, _| this.keeping_closed_tabs = false)
                .ok();
        })
        .detach();
    }

    /// Asks for a repository with the Open panel, or says why the panel cannot show.
    pub fn choose_repository(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.services.code_identity.check() {
            self.open_panel_failed(&error, cx);
            return;
        }
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn(async move |this, cx| {
            let error = match picked.await {
                Ok(Ok(Some(paths))) => {
                    this.update(cx, |this, cx| {
                        for path in paths {
                            this.open(&path.to_string_lossy(), cx);
                        }
                    })
                    .ok();
                    return;
                }
                Ok(Ok(None)) => return,
                Ok(Err(error)) => format!("{error:#}"),
                Err(_) => "the Open panel closed without an answer".to_owned(),
            };
            this.update(cx, |this, cx| this.open_panel_failed(&error, cx))
                .ok();
        })
        .detach();
    }

    fn open_panel_failed(&mut self, error: &str, cx: &mut Context<Self>) {
        log::error(&format!("open panel: {error}"));
        if self.front(cx).is_none() {
            self.new_window(cx);
        }
        self.alert(
            "The Open panel could not be shown",
            &format!(
                "{error}. This happens when rc-git is rebuilt or replaced while it runs. \
                 Quit rc-git and open it again."
            ),
            cx,
        );
    }

    /// Open Recent Repository (⌃R): the picker over the front window, or over a new empty one
    /// when none is open.
    pub fn show_recent_picker(&mut self, cx: &mut Context<Self>) {
        let front = self.front(cx).cloned();
        let Some(tab) = front.or_else(|| self.new_window(cx)) else {
            return;
        };
        let (recents, home) = (self.recents.paths(), self.services.home.clone());
        let view = tab.view.clone();
        tab.handle
            .update(cx, |_, window, cx| {
                view.update(cx, |view, cx| {
                    view.show_recent_picker(recents, home, window, cx);
                });
                window.activate_window();
            })
            .ok();
    }

    /// The Settings window and its view, once opened.
    pub(crate) fn settings_window(
        &self,
    ) -> Option<&(WindowHandle<Root>, Entity<crate::settings::SettingsView>)> {
        self.settings_window.as_ref()
    }

    /// Settings (⌘,): brings the window forward with the approvals as they stand now, or opens
    /// it. One Settings window serves every tab, and it never joins the tab group.
    pub fn show_settings(&mut self, cx: &mut Context<Self>) {
        if let Some((handle, view)) = self.settings_window.clone() {
            let shown = handle.update(cx, |_, window, cx| {
                view.update(cx, crate::settings::SettingsView::reload);
                window.activate_window();
            });
            if shown.is_ok() {
                return;
            }
        }
        let store = Arc::clone(&self.services.host_keys);
        let accounts =
            rc_git_kit::github::accounts::GitHubAccounts::new(Arc::clone(&self.services.settings));
        let tokens = Arc::clone(&self.services.api_tokens);
        let settings = Arc::clone(&self.services.settings);
        let made: Rc<Cell<Option<Entity<crate::settings::SettingsView>>>> = Rc::default();
        let slot = Rc::clone(&made);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                Size::new(style::SETTINGS_WIDTH, style::SETTINGS_HEIGHT),
                cx,
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some("Settings".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(style::TRAFFIC_LIGHT_X, style::TRAFFIC_LIGHT_Y)),
            }),
            ..WindowOptions::default()
        };
        let opened = cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| {
                crate::settings::SettingsView::new(settings, store, accounts, tokens, cx)
            });
            slot.set(Some(view.clone()));
            cx.new(|cx| Root::new(view, window, cx))
        });
        match (opened, made.take()) {
            (Ok(handle), Some(view)) => self.settings_window = Some((handle, view)),
            (Err(error), _) => log::error(&format!("open settings: {error:#}")),
            (Ok(_), None) => {}
        }
    }

    /// Rebuild and Relaunch…: brings the update window forward, opening it
    /// (and the update model, on first use) when needed. Answers the model, or `None` for a
    /// build that cannot update itself, which has no handler to reach this.
    pub fn show_update(&mut self, cx: &mut Context<Self>) -> Option<Entity<UpdateModel>> {
        let model = self.update_model(cx)?;
        self.updater.as_ref()?.show(cx);
        Some(model)
    }

    /// The update model, made on first use without opening its window; `None` for a build
    /// that cannot update itself.
    pub(crate) fn update_model(&mut self, cx: &mut Context<Self>) -> Option<Entity<UpdateModel>> {
        let build = crate::update::BuildInfo::updatable(cx)?;
        if self.updater.is_none() {
            let window = crate::update::WindowSlot::default();
            let hooks = self.update_hooks(cx);
            self.updater = crate::update::Updater::new(build, hooks, window, cx);
        }
        Some(self.updater.as_ref()?.model())
    }

    /// Stops the rebuild under way, from its Background Tasks row. A no-op when none runs.
    pub fn cancel_update(&self, cx: &App) {
        if let Some(updater) = &self.updater {
            updater.model().read(cx).cancel();
        }
    }

    /// Rebuild Now (⌥⌘R): opens the update window and starts without waiting for its button,
    /// as its shortcut does. A failure stops in the window, with the log.
    pub fn rebuild_now(&mut self, cx: &mut Context<Self>) {
        if let Some(model) = self.show_update(cx) {
            model.update(cx, UpdateModel::proceed).detach();
        }
    }

    /// The self-update, once first asked for.
    pub(crate) fn updater(&self) -> Option<&crate::update::Updater> {
        self.updater.as_ref()
    }

    pub(crate) fn update_hooks(&self, cx: &mut Context<Self>) -> UpdateHooks {
        let shell = cx.entity().downgrade();
        let live_tabs: LiveTabs = Rc::new(move |cx: &App| {
            shell
                .upgrade()
                .map(|shell| shell.read(cx).tab_state(cx))
                .unwrap_or_default()
        });
        UpdateHooks {
            tabs: self.tab_session(),
            live_tabs,
        }
    }

    /// Empties Open Recent.
    pub fn clear_recents(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.recents.clear() {
            log::error(&error.to_string());
        }
        self.rebuild_menus(cx);
    }

    /// Reopens the tabs of the previous run and selects the tab that was selected then, or
    /// the launch document's. Falls back to one empty tab. A repository that no longer opens
    /// is logged, dropped or kept by [`restored_paths`], and named in a notice.
    pub fn restore_tabs(&mut self, cx: &mut Context<Self>) {
        let (saved, saved_selection) = {
            let session = self.tabs.borrow();
            let tabs = session.tabs();
            (
                tabs.paths(),
                i64::try_from(tabs.selected_index()).unwrap_or(0),
            )
        };
        let mut failed = Vec::new();
        for path in &saved {
            if let Err(error) = self.open_tab(path, cx) {
                log::error(&format!("restore tab: could not open {path}: {error}"));
                failed.push(path.clone());
            }
        }
        self.launching = false;
        let (live, _) = self.tab_state(cx);
        log::notice(&format!(
            "restore tabs: {} saved, {} open, {} failed",
            saved.len(),
            live.len(),
            failed.len()
        ));
        let kept = restored_paths(&live, &failed, directory_exists);
        let notice = RestoreNotice::make(&failed, &kept);
        let front = if live.is_empty() {
            self.windows.last().cloned().or_else(|| self.new_window(cx))
        } else {
            let selected = restored_selection(
                &saved,
                saved_selection,
                &live,
                self.launch_document.as_deref(),
            );
            self.save_selected(&kept, selected);
            let wanted = live.get(selected).cloned();
            self.windows
                .iter()
                .find(|tab| tab.view.read(cx).shown().map(|shown| &shown.path) == wanted.as_ref())
                .cloned()
        };
        if live.is_empty() {
            self.save_selected(&kept, 0);
        }
        if let Some(front) = front {
            front
                .handle
                .update(cx, |_, window, _| window.activate_window())
                .ok();
            if let Some(notice) = notice {
                front
                    .view
                    .update(cx, |view, cx| view.show_restore_notice(notice, cx));
            }
        }
    }

    /// Replaces the saved list: only the launch restore writes this way, to drop a
    /// repository that no longer opens.
    fn save_selected(&self, kept: &[String], selected: usize) {
        if self.tabs.borrow().is_handed_off() {
            return;
        }
        let store = SettingsTabStore::new(Arc::clone(&self.services.settings));
        OpenTabs::new(store).save(kept, selected);
    }

    /// Records the open repositories in on-screen tab order plus the selected tab. `dropping`
    /// names the repository of a tab closed with ⌘W, the one close that removes it. Writes
    /// nothing once the tabs went to a relaunching build ([`TabSession::record`]).
    pub fn save_tabs(&mut self, dropping: Option<&str>, cx: &App) {
        let (live, selected) = self.tab_state(cx);
        self.tabs.borrow_mut().record(&live, selected, dropping);
    }

    /// The open-tab session the updater hands off and reclaims, shared with this shell.
    #[must_use]
    pub fn tab_session(&self) -> Rc<RefCell<TabSession>> {
        Rc::clone(&self.tabs)
    }

    /// The repositories in tab order and the selected tab's index among them.
    #[must_use]
    pub fn tab_state(&self, cx: &App) -> (Vec<String>, usize) {
        let mut ordered: Vec<&Tab> = Vec::new();
        let group = self
            .windows
            .first()
            .zip(cx.try_global::<SystemWindowTabController>())
            .and_then(|(tab, tabs)| tabs.tabs(tab.id()).cloned())
            .unwrap_or_default();
        for system_tab in &group {
            if let Some(tab) = self.windows.iter().find(|tab| tab.id() == system_tab.id) {
                ordered.push(tab);
            }
        }
        for tab in &self.windows {
            if !ordered.iter().any(|seen| seen.id() == tab.id()) {
                ordered.push(tab);
            }
        }
        let active = self.front_tab_id(cx);
        let mut paths = Vec::new();
        let mut selected = 0;
        for tab in ordered {
            let Some(shown) = tab.view.read(cx).shown() else {
                continue;
            };
            if Some(tab.id()) == active {
                selected = paths.len();
            }
            paths.push(shown.path.clone());
        }
        (paths, selected)
    }

    /// The tab in front: the active window when it is a tab, otherwise the tab that was last
    /// active, so the update or Settings window being key does not move the saved selection.
    fn front_tab_id(&self, cx: &App) -> Option<WindowId> {
        let is_tab = |id: &WindowId| self.windows.iter().any(|tab| tab.id() == *id);
        let active = cx.active_window().map(|window| window.window_id());
        active.filter(is_tab).or(self.last_front.filter(is_tab))
    }
}

/// Records `window`'s native tab group in `SystemWindowTabController`, which the tab bar
/// draws from. GPUI reads the group only while the window opens, before
/// `TabHost::join` adds it to one, so without this the group would list the window alone.
fn register_tab_group(window: &gpui::Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    SystemWindowTabController::remove_tab(cx, id);
    if let Some(tabs) = window.tabbed_windows() {
        SystemWindowTabController::add_tab(cx, id, tabs);
    }
}

/// Makes GPUI re-read the front tab's backing scale, which it loses while the tab sits in the
/// background (`rc_git_mac::window_tabs::sync_key_window_scale`). Runs in a task, because GPUI
/// drops the new scale when the app is borrowed, as it is during this update.
fn sync_front_scale(cx: &App) {
    cx.spawn(async |_| rc_git_mac::window_tabs::sync_key_window_scale(TABBING_IDENTIFIER))
        .detach();
}

fn px_of(value: f64) -> gpui::Pixels {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "window geometry in points, far inside f32's range"
    )]
    let value = value as f32;
    px(value)
}
