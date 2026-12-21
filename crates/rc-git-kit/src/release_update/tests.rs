use std::sync::Arc;

use super::*;
use crate::platform::settings::MemorySettings;

fn found(version: &str) -> FoundRelease {
    FoundRelease {
        version: ReleaseVersion::parse(version).unwrap(),
        notes: "Notes.".to_owned(),
        page: "https://github.com/holycowlabs/rc-git/releases/tag/v0.1.50".to_owned(),
    }
}

fn checked(running: &str, answer: Result<FoundRelease, String>, asked: bool) -> ReleaseUpdate {
    let mut update = ReleaseUpdate::new(running).unwrap();
    assert!(update.begin_check(asked));
    update.checked(answer);
    update
}

fn banner_text(update: &ReleaseUpdate) -> Option<String> {
    update.banner().map(|banner| banner.text)
}

#[test]
fn versions_parse_from_versions_and_tags_and_order_numerically() {
    let version = ReleaseVersion::from_tag("v0.1.912").unwrap();
    assert_eq!(version.to_string(), "0.1.912");
    assert!(ReleaseVersion::parse("0.1.100").unwrap() > ReleaseVersion::parse("0.1.99").unwrap());
    assert!(ReleaseVersion::parse("0.2.1").unwrap() > ReleaseVersion::parse("0.1.900").unwrap());
    for bad in [
        "",
        "0.1",
        "0.1.2.3",
        "0.1.x",
        "v0.1.2",
        "0.1.-2",
        "0..2",
        "0.1.99999999999",
        " 0.1.2",
    ] {
        assert_eq!(ReleaseVersion::parse(bad), None, "{bad:?}");
    }
    assert_eq!(ReleaseVersion::from_tag("0.1.2"), None);
    assert_eq!(ReleaseVersion::from_tag("v0.1.2-beta"), None);
    assert_eq!(ReleaseUpdate::new("0.1"), None);
}

#[test]
fn a_newer_release_is_offered() {
    let update = checked("0.1.40", Ok(found("0.1.50")), false);
    assert_eq!(*update.state(), ReleaseState::Available(found("0.1.50")));
    let banner = update.banner().unwrap();
    assert_eq!(banner.text, "rc-git 0.1.50 is available.");
    assert_eq!(banner.primary, Some(BannerButton::Update));
}

#[test]
fn the_same_or_an_older_release_is_up_to_date_never_a_downgrade() {
    for newest in ["0.1.40", "0.1.39", "0.0.900"] {
        let update = checked("0.1.40", Ok(found(newest)), false);
        assert_eq!(*update.state(), ReleaseState::UpToDate { asked: false });
        assert_eq!(update.banner(), None, "an automatic check says nothing");
    }
    let asked = checked("0.1.40", Ok(found("0.1.40")), true);
    assert_eq!(
        banner_text(&asked).as_deref(),
        Some("rc-git 0.1.40 is the newest version.")
    );
}

#[test]
fn an_automatic_check_is_silent_until_it_finds_something() {
    let mut update = ReleaseUpdate::new("0.1.40").unwrap();
    assert!(update.begin_check(false));
    assert_eq!(update.banner(), None);
    let mut asked = ReleaseUpdate::new("0.1.40").unwrap();
    assert!(asked.begin_check(true));
    assert_eq!(
        banner_text(&asked).as_deref(),
        Some("Checking for updates…")
    );
}

#[test]
fn a_failed_check_says_why_and_can_be_dismissed() {
    let mut update = checked("0.1.40", Err("api.github.com timed out".to_owned()), false);
    assert_eq!(
        banner_text(&update).as_deref(),
        Some("Could not check for updates: api.github.com timed out")
    );
    assert_eq!(update.banner().unwrap().primary, None);
    update.dismiss();
    assert_eq!(*update.state(), ReleaseState::Idle);
}

#[test]
fn download_and_install_run_in_order_and_report_progress() {
    let mut update = checked("0.1.40", Ok(found("0.1.50")), false);
    assert_eq!(update.begin_download(), Some(found("0.1.50")));
    assert!(update.is_busy());
    assert!(!update.begin_check(true), "no check while downloading");
    assert_eq!(update.begin_download(), None, "no second download");
    assert_eq!(
        banner_text(&update).as_deref(),
        Some("Downloading rc-git 0.1.50…")
    );
    update.progress(25, 100);
    assert_eq!(
        banner_text(&update).as_deref(),
        Some("Downloading rc-git 0.1.50… 25%")
    );
    update.downloaded(Ok(()));
    assert_eq!(*update.state(), ReleaseState::Installing(found("0.1.50")));
    update.installed(Ok(()));
    assert_eq!(*update.state(), ReleaseState::Installed(found("0.1.50")));
    assert!(!update.begin_check(true), "no check once installed");
    assert_eq!(
        update.banner().unwrap().primary,
        Some(BannerButton::RelaunchNow)
    );
}

#[test]
fn a_failed_download_or_install_offers_to_try_again_without_looping() {
    let mut update = checked("0.1.40", Ok(found("0.1.50")), false);
    update.begin_download();
    update.downloaded(Err("connection reset".to_owned()));
    let banner = update.banner().unwrap();
    assert_eq!(
        banner.text,
        "Could not download rc-git 0.1.50: connection reset"
    );
    assert_eq!(banner.primary, Some(BannerButton::TryAgain));
    assert!(!update.is_busy());

    assert_eq!(update.begin_download(), Some(found("0.1.50")));
    update.downloaded(Ok(()));
    update.installed(Err(
        "refused the downloaded bundle: not notarized".to_owned()
    ));
    assert_eq!(
        banner_text(&update).as_deref(),
        Some("Did not install rc-git 0.1.50: refused the downloaded bundle: not notarized")
    );
    assert_eq!(update.begin_download(), Some(found("0.1.50")));
}

#[test]
fn a_failed_relaunch_says_to_reopen() {
    let mut update = checked("0.1.40", Ok(found("0.1.50")), false);
    update.begin_download();
    update.downloaded(Ok(()));
    update.installed(Ok(()));
    update.relaunch_failed("open failed (status 1)".to_owned());
    let banner = update.banner().unwrap();
    assert!(
        banner.text.contains("Quit rc-git and open it again"),
        "{}",
        banner.text
    );
    assert_eq!(banner.primary, None);
    assert_eq!(update.begin_download(), None, "nothing to download again");
}

#[test]
fn answers_that_arrive_in_the_wrong_state_are_ignored() {
    let mut update = ReleaseUpdate::new("0.1.40").unwrap();
    update.checked(Ok(found("0.1.50")));
    update.downloaded(Ok(()));
    update.installed(Ok(()));
    update.progress(1, 2);
    assert_eq!(*update.state(), ReleaseState::Idle);
}

#[test]
fn automatic_checks_are_on_unless_turned_off() {
    let settings: SharedSettings = Arc::new(MemorySettings::new());
    let checks = AutomaticChecks::new(Arc::clone(&settings));
    assert!(checks.enabled());
    checks.set(false).unwrap();
    assert!(!checks.enabled());
    assert_eq!(
        settings.value(keys::CHECK_FOR_UPDATES),
        Some(Value::Bool(false))
    );
    checks.set(true).unwrap();
    assert!(checks.enabled());
    settings
        .set_value(
            keys::CHECK_FOR_UPDATES,
            Some(Value::String("no".to_owned())),
        )
        .unwrap();
    assert!(checks.enabled(), "only a stored false turns checks off");
}

#[test]
fn the_bundle_is_found_from_its_executable() {
    assert_eq!(
        bundle_of_executable(Path::new("/Applications/RCGit.app/Contents/MacOS/RCGit")),
        Some(PathBuf::from("/Applications/RCGit.app"))
    );
    for outside in [
        "/Users/a/rc-git/target/release/RCGit",
        "/Applications/RCGit/Contents/MacOS/RCGit",
        "/Applications/RCGit.app/Contents/Resources/RCGit",
        "/RCGit",
    ] {
        assert_eq!(bundle_of_executable(Path::new(outside)), None, "{outside}");
    }
}
