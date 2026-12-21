//! Auto reload's wiring: a bundle swap the watcher reports shows the banner in banner mode,
//! the running build back on disk clears it, and the Settings checkbox saves the choice.

use std::sync::Arc;

use gpui::{AppContext, TestAppContext, VisualTestContext};
use rc_git_kit::app_build::AppBuild;
use rc_git_kit::back_forward::ContentMode;
use rc_git_kit::canonical_path;
use rc_git_kit::new_build::{NewBuildAction, NewBuildPreference};
use rc_git_kit::platform::api_tokens::MemoryApiTokenStore;
use rc_git_kit::platform::host_keys::{HostKeyStore, MemoryHostKeyStore};
use rc_git_kit::platform::settings::MemorySettings;
use rc_git_kit::platform::stores::DefaultScreenPreference;
use rc_git_testkit::Fixture;

use crate::github_accounts::GitHubAccountsPane;
use crate::new_build::NewBuildBanner;
use crate::settings::SettingsView;
use crate::tests::support::{harness, harness_with, wait_until};
use crate::update::BuildInfo;

fn stamped(root: &str, commit: &str) -> AppBuild {
    AppBuild {
        name: "rc-git".to_owned(),
        version: "0.1.42".to_owned(),
        build: "42".to_owned(),
        source_root: Some(root.to_owned()),
        commit: Some(commit.to_owned()),
        dirty: false,
        build_date: None,
        label: None,
        channel: rc_git_kit::app_build::Channel::Dev,
    }
}

fn install(checkout: &Fixture, build: &AppBuild) {
    let root = build.source_root.as_deref().unwrap_or_default();
    let commit = build.commit.as_deref().unwrap_or_default();
    let plist = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>\
         <key>CFBundleName</key><string>{}</string>\
         <key>CFBundleShortVersionString</key><string>{}</string>\
         <key>CFBundleVersion</key><string>{}</string>\
         <key>RCGitSourceRoot</key><string>{root}</string>\
         <key>RCGitSourceCommit</key><string>{commit}</string>\
         <key>RCGitChannel</key><string>dev</string>\
         </dict></plist>\n",
        build.name, build.version, build.build
    );
    checkout.write("RCGit.app/Contents/Info.plist", plist.as_bytes());
}

fn banner(cx: &TestAppContext) -> Option<String> {
    cx.read(|cx| {
        cx.try_global::<NewBuildBanner>()
            .and_then(|banner| banner.0.as_ref().map(ToString::to_string))
    })
}

#[gpui::test]
fn a_new_build_shows_the_banner_and_the_old_one_back_clears_it(cx: &mut TestAppContext) {
    let checkout = Fixture::standard();
    let root = canonical_path::resolve(checkout.path())
        .to_string_lossy()
        .into_owned();
    let settings = Arc::new(MemorySettings::new());
    NewBuildPreference::new(settings.clone())
        .set(NewBuildAction::Banner)
        .unwrap();
    let harness = harness_with(cx, &[], &settings);
    let running = stamped(&root, "a3f91c2d4e5f");
    cx.update(|cx| {
        cx.set_global(BuildInfo {
            build: running.clone(),
            relaunch_args: Vec::new(),
        });
    });
    harness
        .shell
        .update(cx, crate::app::Shell::watch_new_builds);
    let bundle = format!("{root}/RCGit.app");

    let newer = stamped(&root, "b5106ad0c1d2");
    install(&checkout, &newer);
    assert_eq!(harness.watchers.emit(&[&bundle]), 1);
    wait_until(cx, |cx| banner(cx).is_some());
    assert_eq!(
        banner(cx).as_deref(),
        Some(
            "A new build is ready: 0.1.42 · b5106ad. Open and save panels may fail until you \
             update."
        )
    );
    let waiting = harness
        .shell
        .read_with(cx, |shell, _| shell.waiting_build().cloned());
    assert_eq!(waiting, Some(newer));
    assert!(
        harness
            .shell
            .read_with(cx, |shell, _| shell.updater().is_none()),
        "banner mode never relaunches by itself"
    );

    install(&checkout, &running);
    harness.watchers.emit(&[&bundle]);
    wait_until(cx, |cx| banner(cx).is_none());
}

#[gpui::test]
fn an_unstamped_build_watches_nothing(cx: &mut TestAppContext) {
    let harness = harness_with(cx, &[], &Arc::new(MemorySettings::new()));
    harness
        .shell
        .update(cx, crate::app::Shell::watch_new_builds);
    assert_eq!(harness.watchers.count(), 0);
}

#[gpui::test]
fn a_github_sign_in_on_screen_keeps_a_new_build_waiting(cx: &mut TestAppContext) {
    let harness = harness(cx, &[]);
    let shell = harness.shell.clone();
    let busy = |cx: &mut TestAppContext| shell.read_with(cx, crate::app::Shell::is_busy);
    harness.shell.update(cx, crate::app::Shell::show_settings);
    let (handle, view) = harness
        .shell
        .read_with(cx, |shell, _| shell.settings_window().cloned())
        .unwrap_or_else(|| panic!("Settings opens a window"));
    assert!(!busy(cx));
    let pane = cx.read(|cx| view.read(cx).github().clone());
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    pane.update_in(&mut visual, GitHubAccountsPane::add_account);
    visual.run_until_parked();
    assert!(busy(cx), "the sign-in sheet is up");
    visual.update(crate::sheets::close);
    visual.run_until_parked();
    assert!(!busy(cx), "the sheet closed");
}

#[gpui::test]
fn the_settings_checkbox_saves_what_a_new_build_does(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    let preference = NewBuildPreference::new(settings.clone());
    let host_keys: Arc<dyn HostKeyStore> = Arc::new(MemoryHostKeyStore::new());
    let accounts = rc_git_kit::github::accounts::GitHubAccounts::new(settings.clone());
    let tokens = Arc::new(MemoryApiTokenStore::new());
    let view = cx.new(|cx| SettingsView::new(settings.clone(), host_keys, accounts, tokens, cx));
    assert_eq!(preference.action(), NewBuildAction::Relaunch);
    view.update(cx, |view, cx| view.set_relaunch(false, cx));
    assert_eq!(preference.action(), NewBuildAction::Banner);
    view.update(cx, |view, cx| view.set_relaunch(true, cx));
    assert_eq!(preference.action(), NewBuildAction::Relaunch);
}

#[gpui::test]
fn the_settings_checkbox_saves_the_screen_new_tabs_open_on(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    let preference = DefaultScreenPreference::new(settings.clone());
    let host_keys: Arc<dyn HostKeyStore> = Arc::new(MemoryHostKeyStore::new());
    let accounts = rc_git_kit::github::accounts::GitHubAccounts::new(settings.clone());
    let tokens = Arc::new(MemoryApiTokenStore::new());
    let view = cx.new(|cx| SettingsView::new(settings.clone(), host_keys, accounts, tokens, cx));
    assert_eq!(preference.screen(), ContentMode::Files);
    view.update(cx, |view, cx| view.set_history_first(true, cx));
    assert_eq!(preference.screen(), ContentMode::History);
    view.update(cx, |view, cx| view.set_history_first(false, cx));
    assert_eq!(preference.screen(), ContentMode::Files);
}
