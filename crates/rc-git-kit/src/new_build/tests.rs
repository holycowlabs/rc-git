use std::sync::Arc;

use crate::platform::settings::{MemorySettings, SettingsStore};

use super::*;

fn build(commit: &str) -> AppBuild {
    AppBuild {
        name: "rc-git".to_owned(),
        version: "0.1.42".to_owned(),
        build: "42".to_owned(),
        source_root: Some("/src/rc-git".to_owned()),
        commit: Some(commit.to_owned()),
        dirty: false,
        build_date: None,
        label: None,
        channel: crate::app_build::Channel::Dev,
    }
}

fn half_written() -> AppBuild {
    AppBuild {
        source_root: None,
        ..build("b")
    }
}

#[test]
fn only_a_finished_different_build_is_new() {
    let running = build("a");
    assert!(!is_new_build(&running, &running.clone()));
    assert!(is_new_build(&running, &build("b")));
    assert!(!is_new_build(&running, &half_written()));
    let dirty = AppBuild {
        dirty: true,
        ..build("a")
    };
    assert!(is_new_build(&running, &dirty));
}

#[test]
fn an_idle_app_relaunches_at_once() {
    let mut state = NewBuild::new(build("a"));
    let next = state.disk_changed(build("b"), NewBuildAction::Relaunch, false);
    assert_eq!(next, Next::Relaunch);
    assert_eq!(state.waiting(), Some(&build("b")));
    assert!(!state.relaunches_when_idle());
}

#[test]
fn a_busy_app_shows_the_banner_and_relaunches_once_idle() {
    let mut state = NewBuild::new(build("a"));
    let next = state.disk_changed(build("b"), NewBuildAction::Relaunch, true);
    assert_eq!(next, Next::Nothing);
    assert_eq!(state.waiting(), Some(&build("b")));
    assert!(state.relaunches_when_idle());
    assert_eq!(state.idle(NewBuildAction::Relaunch), Next::Relaunch);
    assert_eq!(
        state.idle(NewBuildAction::Relaunch),
        Next::Nothing,
        "a failed relaunch is not retried"
    );
    assert_eq!(state.waiting(), Some(&build("b")), "the banner stays");
}

#[test]
fn switching_to_the_banner_while_waiting_stops_the_relaunch() {
    let mut state = NewBuild::new(build("a"));
    state.disk_changed(build("b"), NewBuildAction::Relaunch, true);
    assert_eq!(state.idle(NewBuildAction::Banner), Next::Nothing);
    assert_eq!(state.waiting(), Some(&build("b")));
    assert!(!state.relaunches_when_idle());
}

#[test]
fn banner_mode_only_shows_the_banner() {
    let mut state = NewBuild::new(build("a"));
    let next = state.disk_changed(build("b"), NewBuildAction::Banner, false);
    assert_eq!(next, Next::Nothing);
    assert_eq!(state.waiting(), Some(&build("b")));
    assert_eq!(state.idle(NewBuildAction::Relaunch), Next::Nothing);
}

#[test]
fn a_half_written_bundle_changes_nothing() {
    let mut state = NewBuild::new(build("a"));
    state.disk_changed(build("b"), NewBuildAction::Relaunch, true);
    let next = state.disk_changed(half_written(), NewBuildAction::Relaunch, false);
    assert_eq!(next, Next::Nothing);
    assert_eq!(state.waiting(), Some(&build("b")));
    assert!(state.relaunches_when_idle());
}

#[test]
fn the_running_build_back_on_disk_clears_the_wait() {
    let mut state = NewBuild::new(build("a"));
    state.disk_changed(build("b"), NewBuildAction::Relaunch, true);
    let next = state.disk_changed(build("a"), NewBuildAction::Relaunch, false);
    assert_eq!(next, Next::Nothing);
    assert_eq!(state.waiting(), None);
    assert_eq!(state.idle(NewBuildAction::Relaunch), Next::Nothing);
}

#[test]
fn the_preference_defaults_to_relaunch_and_round_trips() {
    let settings = Arc::new(MemorySettings::new());
    let preference = NewBuildPreference::new(Arc::clone(&settings) as SharedSettings);
    assert_eq!(preference.action(), NewBuildAction::Relaunch);
    preference.set(NewBuildAction::Banner).unwrap();
    assert_eq!(preference.action(), NewBuildAction::Banner);
    assert_eq!(
        settings.string(keys::NEW_BUILD_ACTION).as_deref(),
        Some("banner")
    );
    settings
        .set_value(
            keys::NEW_BUILD_ACTION,
            Some(Value::String("later".to_owned())),
        )
        .unwrap();
    assert_eq!(preference.action(), NewBuildAction::Relaunch);
}

#[test]
fn the_banner_names_the_waiting_build() {
    let text = banner_text(&build("b5106ad0"));
    assert_eq!(
        text,
        "A new build is ready: 0.1.42 · b5106ad. Open and save panels may fail until you update."
    );
}
