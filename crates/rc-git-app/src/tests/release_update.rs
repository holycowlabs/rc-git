//! The released app's updater wiring: a check the user asked for answers "newest version",
//! a newer release shows Update, a failed download offers Try Again, automatic checks wait
//! for their delay and honor the Settings switch, and nothing starts while a step runs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gpui::TestAppContext;
use rc_git_kit::guard_bridge::CancelToken;
use rc_git_kit::platform::process::ScriptedRunner;
use rc_git_kit::platform::settings::MemorySettings;
use rc_git_kit::release_install::BundleVerifier;
use rc_git_kit::release_update::{
    AutomaticChecks, BannerButton, FIRST_CHECK_DELAY, FoundRelease, ReleaseFeed, ReleaseState,
    ReleaseVersion,
};

use crate::release_update::{ReleaseBanner, ReleaseServices};
use crate::tests::support::{harness_with, wait_until};

/// Answers each check with the next scripted answer and counts the calls.
#[derive(Default)]
struct Feed {
    answers: Mutex<Vec<Result<FoundRelease, String>>>,
    checks: Mutex<usize>,
    downloads: Mutex<usize>,
}

impl ReleaseFeed for Feed {
    fn latest(&self, _cancel: &CancelToken) -> Result<FoundRelease, String> {
        *self.checks.lock().unwrap() += 1;
        self.answers.lock().unwrap().remove(0)
    }

    fn fetch_zip(
        &self,
        _version: ReleaseVersion,
        _folder: &Path,
        _cancel: &CancelToken,
        _progress: &(dyn Fn(u64, u64) + Sync),
    ) -> Result<PathBuf, String> {
        *self.downloads.lock().unwrap() += 1;
        Err("connection reset".to_owned())
    }
}

struct Refuses;

impl BundleVerifier for Refuses {
    fn verify(&self, _bundle: &Path) -> Result<(), String> {
        Err("not ours".to_owned())
    }
}

fn found(version: &str) -> FoundRelease {
    FoundRelease {
        version: ReleaseVersion::parse(version).unwrap(),
        notes: String::new(),
        page: "https://github.com/holycowlabs/rc-git/releases/tag/v0.1.50".to_owned(),
    }
}

fn banner(cx: &TestAppContext) -> Option<(String, Option<BannerButton>)> {
    cx.read(|cx| {
        cx.try_global::<ReleaseBanner>()
            .and_then(|banner| banner.0.clone())
            .map(|banner| (banner.text, banner.primary))
    })
}

fn start(
    cx: &mut TestAppContext,
    settings: &Arc<MemorySettings>,
    answers: Vec<Result<FoundRelease, String>>,
) -> (crate::tests::support::Harness, Arc<Feed>) {
    let harness = harness_with(cx, &[], settings);
    let feed = Arc::new(Feed {
        answers: Mutex::new(answers),
        ..Feed::default()
    });
    let bundle = std::env::temp_dir().join("rc-git-release-test/RCGit.app");
    let services = ReleaseServices {
        feed: feed.clone(),
        verifier: Arc::new(Refuses),
        runner: Arc::new(ScriptedRunner::new()),
        read_info: Arc::new(|_: &Path| HashMap::new()),
        bundle,
        staging: std::env::temp_dir().join("rc-git-release-test/staging"),
        running_build: 40,
    };
    harness.shell.update(cx, |shell, cx| {
        shell.start_release_updates("0.1.40", services, cx);
    });
    (harness, feed)
}

#[gpui::test]
fn a_check_the_user_asked_for_answers_even_when_up_to_date(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    let (harness, feed) = start(cx, &settings, vec![Ok(found("0.1.40"))]);
    harness
        .shell
        .update(cx, |shell, cx| shell.check_for_updates(true, cx));
    wait_until(cx, |cx| {
        banner(cx).is_some_and(|(text, _)| text.contains("newest version"))
    });
    assert_eq!(*feed.checks.lock().unwrap(), 1);
    harness
        .shell
        .update(cx, crate::app::Shell::dismiss_release_banner);
    assert_eq!(banner(cx), None);
}

#[gpui::test]
fn a_newer_release_offers_update_and_a_failed_download_offers_try_again(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    let (harness, feed) = start(cx, &settings, vec![Ok(found("0.1.50"))]);
    harness
        .shell
        .update(cx, |shell, cx| shell.check_for_updates(false, cx));
    wait_until(cx, |cx| banner(cx).is_some());
    assert_eq!(
        banner(cx),
        Some((
            "rc-git 0.1.50 is available.".to_owned(),
            Some(BannerButton::Update)
        ))
    );
    let page = harness.shell.read_with(cx, |shell, _| shell.release_page());
    assert_eq!(
        page.as_deref(),
        Some("https://github.com/holycowlabs/rc-git/releases/tag/v0.1.50")
    );

    // The bundle under the temp folder does not exist, so the install is refused before any
    // download: it cannot replace a bundle that is not there.
    harness.shell.update(cx, |shell, cx| {
        shell.release_banner_pressed(BannerButton::Update, cx);
    });
    wait_until(cx, |cx| {
        banner(cx).is_some_and(|(_, button)| button == Some(BannerButton::TryAgain))
    });
    let (text, _) = banner(cx).unwrap();
    assert!(text.contains("it is not an app bundle"), "{text}");
    assert_eq!(*feed.downloads.lock().unwrap(), 0);
}

#[gpui::test]
fn automatic_checks_wait_for_the_delay_and_honor_settings(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    let (harness, feed) = start(cx, &settings, vec![Ok(found("0.1.40"))]);
    cx.run_until_parked();
    assert_eq!(*feed.checks.lock().unwrap(), 0, "nothing before the delay");
    cx.executor().advance_clock(FIRST_CHECK_DELAY);
    let state = |cx: &mut TestAppContext| {
        harness.shell.read_with(cx, |shell, _| {
            shell.release.as_ref().map(|d| d.state().clone())
        })
    };
    // the feed counts the check before its answer reaches the shell => wait for the answer
    wait_until(cx, |cx| {
        !matches!(state(cx), Some(ReleaseState::Checking { .. }))
    });
    assert_eq!(*feed.checks.lock().unwrap(), 1);
    assert_eq!(banner(cx), None, "an automatic up-to-date answer is silent");
    assert_eq!(state(cx), Some(ReleaseState::UpToDate { asked: false }));

    AutomaticChecks::new(settings.clone()).set(false).unwrap();
    cx.executor()
        .advance_clock(rc_git_kit::release_update::CHECK_INTERVAL);
    cx.run_until_parked();
    assert_eq!(
        *feed.checks.lock().unwrap(),
        1,
        "switched off: no second check"
    );
}

#[gpui::test]
fn a_dev_build_starts_no_updater(cx: &mut TestAppContext) {
    let settings = Arc::new(MemorySettings::new());
    let harness = harness_with(cx, &[], &settings);
    harness.shell.update(cx, |shell, cx| {
        shell.start_release_updates_if_released(cx);
        shell.check_for_updates(true, cx);
    });
    cx.run_until_parked();
    assert!(
        harness
            .shell
            .read_with(cx, |shell, _| shell.release.is_none())
    );
    assert_eq!(banner(cx), None);
}
