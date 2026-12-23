//! rc-git on GPUI: the app shell, one window per repository grouped as native tabs, Files and
//! History. Changes and the sync dialogs land in later phases.

mod about;
mod app;
mod blame;
mod changelog;
mod changes;
mod cut_text;
mod diff;
mod files;
mod fixed_rem;
mod github_accounts;
mod history;
mod icons;
mod inbox;
mod list_rows;
mod log;
mod menus;
mod new_build;
mod palette;
mod pull_requests;
mod release_update;
#[cfg(feature = "render")]
pub mod render;
mod search;
mod settings;
mod sheets;
mod sidebar;
mod status;
mod style;
mod theme;
mod update;
mod window;

use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext, Context, Entity};
use rc_git_kit::app_build::AppBuild;
use rc_git_kit::back_forward::Direction;
use rc_git_kit::file_url;
use rc_git_kit::launch_args::LaunchArgs;
use rc_git_kit::platform::api_tokens::ApiTokenStore;
use rc_git_kit::platform::credentials::{CachingCredentialStore, CredentialStore};
use rc_git_kit::platform::host_keys::{HostKeyStore, SettingsHostKeyStore};
use rc_git_kit::platform::stores::SharedSettings;
use rc_git_kit::pull_requests::live::LivePullRequests;
use rc_git_mac::{
    ConfigDir, FsEventsWatchers, KeychainApiTokenStore, KeychainCredentialStore, Preferences,
};

use crate::app::{Services, Shell, ShellGlobal, live_opener};
use crate::inbox::Inbox;
use crate::menus::{
    BringAllToFront, ClearRecents, CloseWindow, GoBack, GoForward, HideApp, HideOthers, NewTab,
    OpenRecent, OpenRepository, Quit, ReopenClosedTab, ShowAll, ToggleCompactLayout,
    ToggleHiddenFiles, ToggleWrapLines,
};

/// The live services: the app's own preferences domain, or the `--config-path` folder's
/// settings and token service, the core, `FSEvents`, the keychain. A pull request's head is
/// fetched with the same git credentials and host-key approvals as every other fetch, never
/// with the API token.
fn live_services(config: Option<&ConfigDir>) -> Result<Services, String> {
    let (settings, api_tokens): (SharedSettings, Arc<dyn ApiTokenStore>) = match config {
        Some(config) => (
            Arc::new(config.settings().map_err(|error| error.to_string())?),
            Arc::new(config.api_tokens().map_err(|error| error.to_string())?),
        ),
        None => (
            Arc::new(Preferences::current_application()),
            Arc::new(KeychainApiTokenStore::new()),
        ),
    };
    let credentials: Arc<dyn CredentialStore> =
        Arc::new(CachingCredentialStore::new(KeychainCredentialStore::new()));
    let host_keys: Arc<dyn HostKeyStore> =
        Arc::new(SettingsHostKeyStore::new(Arc::clone(&settings)));
    let pull_requests = LivePullRequests::new(Arc::clone(&settings), Arc::clone(&api_tokens))
        .with_git_credentials(Arc::clone(&credentials), Arc::clone(&host_keys));
    Ok(Services {
        settings,
        opener: live_opener(),
        watchers: Arc::new(FsEventsWatchers),
        credentials,
        host_keys,
        api_tokens,
        pull_requests: Arc::new(pull_requests),
        home: std::env::var("HOME").unwrap_or_default(),
        app_name: "rc-git".to_owned(),
        code_identity: Arc::new(rc_git_mac::OwnProcess),
    })
}

/// Registers `run` for `A` app-wide, deferred to the end of the current dispatch: a key
/// event dispatches inside its window, and a window being dispatched cannot be updated
/// again, so a command that reaches the front window (the recent picker, back and forward)
/// would otherwise be dropped.
fn on_shell<A: gpui::Action + Clone>(
    shell: &Entity<Shell>,
    cx: &mut App,
    run: impl Fn(&mut Shell, &A, &mut Context<Shell>) + 'static,
) {
    let shell = shell.clone();
    let run = Rc::new(run);
    cx.on_action(move |action: &A, cx| {
        let (shell, run, action) = (shell.clone(), Rc::clone(&run), action.clone());
        cx.defer(move |cx| shell.update(cx, |shell, cx| run(shell, &action, cx)));
    });
}

const README_PAGE: &str = "https://github.com/holycowlabs/rc-git#readme";

/// Registers the commands the shell answers, app-wide.
fn register_actions(shell: &Entity<Shell>, cx: &mut App) {
    on_shell(shell, cx, |shell, _: &NewTab, cx| {
        shell.new_window(cx);
    });
    on_shell(shell, cx, |shell, _: &ReopenClosedTab, cx| {
        shell.reopen_closed_tab(cx);
    });
    on_shell(shell, cx, |shell, _: &OpenRepository, cx| {
        shell.choose_repository(cx);
    });
    on_shell(shell, cx, |shell, action: &OpenRecent, cx| {
        shell.open(&action.path, cx);
    });
    on_shell(shell, cx, |shell, _: &ClearRecents, cx| {
        shell.clear_recents(cx);
    });
    on_shell(shell, cx, |shell, _: &GoBack, cx| {
        shell.go(Direction::Back, cx);
    });
    on_shell(shell, cx, |shell, _: &GoForward, cx| {
        shell.go(Direction::Forward, cx);
    });
    on_shell(shell, cx, |shell, _: &ToggleHiddenFiles, cx| {
        shell.toggle_hidden_files(cx);
    });
    on_shell(shell, cx, |shell, _: &ToggleWrapLines, cx| {
        shell.toggle_wrap_lines(cx);
    });
    on_shell(shell, cx, |shell, _: &ToggleCompactLayout, cx| {
        shell.toggle_compact_layout(cx);
    });
    on_shell(shell, cx, |shell, _: &menus::ZoomIn, cx| {
        shell.zoom_in(cx);
    });
    on_shell(shell, cx, |shell, _: &menus::ZoomOut, cx| {
        shell.zoom_out(cx);
    });
    on_shell(shell, cx, |shell, _: &menus::ActualSize, cx| {
        shell.actual_size(cx);
    });
    on_shell(shell, cx, |shell, _: &CloseWindow, cx| {
        shell.close_window_group(cx);
    });
    on_shell(shell, cx, |shell, _: &menus::OpenRecentRepository, cx| {
        shell.show_recent_picker(cx);
    });
    on_shell(shell, cx, |shell, _: &menus::Settings, cx| {
        shell.show_settings(cx);
    });
    register_update_actions(shell, cx);
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &HideApp, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &BringAllToFront, cx| cx.activate(true));
    cx.on_action(|_: &menus::ShowHelp, cx| cx.open_url(README_PAGE));
    cx.on_action(|_: &menus::ShowChangelog, cx| changelog::show(cx));
}

/// About, and the rebuild commands (`AppDelegate.showUpdate`, `rebuildNow`): none for a build
/// that cannot update itself, so GPUI shows them disabled.
fn register_update_actions(shell: &Entity<Shell>, cx: &mut App) {
    cx.on_action(|_: &menus::ShowAbout, cx| {
        let build = update::BuildInfo::build(cx).cloned();
        if let Some(build) = build {
            about::show(&build, cx);
        }
    });
    let released = update::BuildInfo::build(cx)
        .is_some_and(|build| build.channel == rc_git_kit::app_build::Channel::Release);
    if released {
        on_shell(shell, cx, |shell, _: &menus::CheckForUpdates, cx| {
            shell.check_for_updates(true, cx);
        });
    }
    if update::BuildInfo::updatable(cx).is_none() {
        return;
    }
    on_shell(shell, cx, |shell, _: &menus::ShowUpdate, cx| {
        shell.show_update(cx);
    });
    on_shell(shell, cx, |shell, _: &menus::RebuildNow, cx| {
        shell.rebuild_now(cx);
    });
}

/// Reads the bundle's stamp.
fn read_build(relaunch_args: Vec<String>) -> update::BuildInfo {
    let info = rc_git_mac::bundle::main_bundle_info();
    update::BuildInfo {
        build: AppBuild::from_info(&info),
        relaunch_args,
    }
}

/// Builds the shell, opens what launched the app, restores the saved tabs, and keeps opening
/// whatever the system hands over afterwards.
fn start(services: Services, launch: &LaunchArgs, urls: Inbox<String>, cx: &mut App) {
    gpui_component::init(cx);
    theme::install(cx);
    gpui_component::Theme::sync_system_appearance(None, cx);
    gpui_component::Theme::set_scrollbar_mode(gpui_component::scroll::ScrollbarMode::Always, cx);
    match menus::key_bindings(cx) {
        Ok(bindings) => cx.bind_keys(bindings),
        Err(error) => log::error(&format!("{error:#}")),
    }
    cx.bind_keys(menus::pane_bindings());
    let build = read_build(launch.relaunch_args());
    if let Some(path) = log::debug_path() {
        log::debug(&format!(
            "debug log {} for {}",
            path.display(),
            build.build.version_line()
        ));
    }
    cx.set_global(build);
    let shell = cx.new(|cx| Shell::new(services, cx));
    cx.set_global(ShellGlobal(shell.clone()));
    register_actions(&shell, cx);
    shell.update(cx, |shell, cx| {
        shell.rebuild_menus(cx);
        for path in launch.repositories.iter().chain(&urls.take()) {
            if let Some(path) = file_url::path(path) {
                shell.open(&path, cx);
            }
        }
        shell.restore_tabs(cx);
        shell.watch_new_builds(cx);
        shell.start_release_updates_if_released(cx);
    });
    cx.activate(true);
    let weak = shell.downgrade();
    cx.spawn(async move |cx| {
        loop {
            let arrived = urls.next().await;
            let opened = weak.update(cx, |shell, cx| {
                for url in &arrived {
                    if let Some(path) = file_url::path(url) {
                        shell.open(&path, cx);
                    }
                }
            });
            if opened.is_err() {
                return;
            }
        }
    })
    .detach();
}

/// Runs the app: parses the launch arguments, opens the live services and hands control to
/// GPUI until the user quits.
#[must_use]
pub fn run() -> ExitCode {
    let launch = match LaunchArgs::parse(std::env::args().skip(1)) {
        Ok(launch) => launch,
        Err(message) => return refuse(&message),
    };
    let config = match launch
        .config_path
        .as_deref()
        .map(ConfigDir::open)
        .transpose()
    {
        Ok(config) => config,
        Err(error) => return refuse(&error.to_string()),
    };
    log::init_debug(
        std::env::var(rc_git_kit::debug_log::ENV).ok().as_deref(),
        &std::env::var("HOME").unwrap_or_default(),
        config.as_ref().map(ConfigDir::path),
    );
    let services = match live_services(config.as_ref()) {
        Ok(services) => services,
        Err(message) => return refuse(&message),
    };
    let urls: Inbox<String> = Inbox::default();
    let sender = urls.clone();
    let application = gpui_platform::application().with_assets(icons::Assets);
    application.on_open_urls(move |list| {
        for url in list {
            sender.push(url);
        }
    });
    application.on_reopen(|cx| {
        let Some(shell) = cx
            .try_global::<ShellGlobal>()
            .map(|global| global.0.clone())
        else {
            return;
        };
        shell.update(cx, |shell, cx| {
            if shell.windows().is_empty() {
                shell.new_window(cx);
            }
        });
    });
    application.run(move |cx: &mut App| start(services, &launch, urls, cx));
    ExitCode::SUCCESS
}

fn refuse(message: &str) -> ExitCode {
    log::error(message);
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests;
