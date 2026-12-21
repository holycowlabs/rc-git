//! The released app's self-update: checks GitHub releases 10 seconds after launch and daily
//! (unless Settings turned that off) and on Check for Updates…, downloads and installs a newer
//! release when the banner's Update is pressed, and relaunches into it once nothing is in
//! progress. Kit's [`ReleaseUpdate`] decides what the banner says; this module runs the steps
//! off the main thread and reports each result to it. A dev bundle never starts one.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, Context, Global, Task};
use rc_git_kit::app_build::RELEASE_BUNDLE_IDENTIFIER;
use rc_git_kit::blocking::blocking;
use rc_git_kit::guard_bridge::CancelToken;
use rc_git_kit::platform::process::{CommandSpec, ProcessRunner};
use rc_git_kit::release_install::{self, BundleVerifier, InstallPlan, Installer};
use rc_git_kit::release_update::{
    AutomaticChecks, Banner, BannerButton, CHECK_INTERVAL, FIRST_CHECK_DELAY, FoundRelease,
    ReleaseFeed, ReleaseState, ReleaseUpdate,
};
use rc_git_kit::update::UpdateEnvironment;

use crate::app::Shell;
use crate::log;

/// How often a relaunch that waits on work in progress looks again.
const IDLE_POLL: Duration = Duration::from_secs(2);

/// The banner over every repository window, as a global the windows observe.
#[derive(Default)]
pub struct ReleaseBanner(pub Option<Banner>);

impl Global for ReleaseBanner {}

/// Reads the `Info.plist` string keys of the bundle at a path.
pub type InfoReader = Arc<dyn Fn(&Path) -> HashMap<String, String> + Send + Sync>;

/// What the updater reaches the outside through.
#[derive(Clone)]
pub struct ReleaseServices {
    /// GitHub releases.
    pub feed: Arc<dyn ReleaseFeed>,
    /// The signature check.
    pub verifier: Arc<dyn BundleVerifier>,
    /// Runs `ditto`, `mv` and `rm`.
    pub runner: Arc<dyn ProcessRunner>,
    /// Reads a bundle's `Info.plist`.
    pub read_info: InfoReader,
    /// The running bundle, which an install replaces.
    pub bundle: PathBuf,
    /// The folder downloads and unpacked bundles go in, only this user's.
    pub staging: PathBuf,
    /// The running bundle's `CFBundleVersion`.
    pub running_build: u64,
}

/// The folder a release download goes in: the user's caches, under the release identifier.
#[must_use]
pub fn staging_folder(home: &str) -> PathBuf {
    Path::new(home)
        .join("Library/Caches")
        .join(RELEASE_BUNDLE_IDENTIFIER)
        .join("updates")
}

/// The shell's release updater.
pub struct ReleaseDriver {
    state: ReleaseUpdate,
    services: ReleaseServices,
    attempt: u64,
    cancel: Arc<CancelToken>,
    /// The automatic checks' timer loop; dropped with the driver.
    schedule: Option<Task<()>>,
    work: Option<Task<()>>,
    idle_check: Option<Task<()>>,
}

impl ReleaseDriver {
    /// The updater of a running release at `version`; `None` when the version does not parse.
    #[must_use]
    pub fn new(version: &str, services: ReleaseServices) -> Option<Self> {
        Some(Self {
            state: ReleaseUpdate::new(version)?,
            services,
            attempt: 0,
            cancel: Arc::new(CancelToken::new()),
            schedule: None,
            work: None,
            idle_check: None,
        })
    }

    /// What it knows now, for tests.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn state(&self) -> &ReleaseState {
        self.state.state()
    }
}

impl Drop for ReleaseDriver {
    fn drop(&mut self) {
        self.cancel.signal();
        self.schedule.take();
    }
}

impl Shell {
    /// Starts the updater of a released build: the first automatic check after
    /// [`FIRST_CHECK_DELAY`], then one every [`CHECK_INTERVAL`], each skipped while Settings
    /// has them off.
    pub fn start_release_updates(
        &mut self,
        version: &str,
        services: ReleaseServices,
        cx: &mut Context<Self>,
    ) {
        let Some(mut driver) = ReleaseDriver::new(version, services) else {
            log::error(&format!(
                "release update: the running version '{version}' does not parse; no update checks"
            ));
            return;
        };
        driver.schedule = Some(cx.spawn(async move |this, cx| {
            let mut wait = FIRST_CHECK_DELAY;
            loop {
                cx.background_executor().timer(wait).await;
                wait = CHECK_INTERVAL;
                let checked = this.update(cx, |shell, cx| {
                    let on = AutomaticChecks::new(Arc::clone(&shell.services().settings)).enabled();
                    if on {
                        shell.check_for_updates(false, cx);
                    }
                });
                if checked.is_err() {
                    return;
                }
            }
        }));
        self.release = Some(driver);
    }

    /// Asks GitHub for the newest release; `asked` when the user chose Check for Updates…,
    /// who then hears "newest version" too. Nothing while a step runs.
    pub fn check_for_updates(&mut self, asked: bool, cx: &mut Context<Self>) {
        let Some(driver) = self.release.as_mut() else {
            return;
        };
        if !driver.state.begin_check(asked) {
            return;
        }
        driver.attempt += 1;
        let attempt = driver.attempt;
        let feed = Arc::clone(&driver.services.feed);
        let cancel = Arc::clone(&driver.cancel);
        let answer = blocking(cx.background_executor(), move || feed.latest(&cancel));
        driver.work = Some(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |shell, cx| shell.release_checked(attempt, answer, cx));
        }));
        self.publish_release_banner(cx);
    }

    fn release_checked(
        &mut self,
        attempt: u64,
        answer: Result<FoundRelease, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(driver) = self.release.as_mut() else {
            return;
        };
        if driver.attempt != attempt {
            return;
        }
        match &answer {
            Ok(found) => log::notice(&format!(
                "release update: newest release is {}, running {}",
                found.version,
                driver.state.running()
            )),
            Err(reason) => log::error(&format!("release update: check failed: {reason}")),
        }
        driver.state.checked(answer);
        self.publish_release_banner(cx);
    }

    /// The banner's action button.
    pub fn release_banner_pressed(&mut self, button: BannerButton, cx: &mut Context<Self>) {
        match button {
            BannerButton::Update | BannerButton::TryAgain => self.download_release(cx),
            BannerButton::RelaunchNow => self.relaunch_release(cx),
        }
    }

    /// Closes an answer the user has read: "newest version", or a failed check.
    pub fn dismiss_release_banner(&mut self, cx: &mut Context<Self>) {
        if let Some(driver) = self.release.as_mut() {
            driver.state.dismiss();
        }
        self.publish_release_banner(cx);
    }

    /// The release page the banner's Release Notes opens, when a release is known.
    #[must_use]
    pub fn release_page(&self) -> Option<String> {
        match self.release.as_ref()?.state.state() {
            ReleaseState::Available(release)
            | ReleaseState::Downloading { release, .. }
            | ReleaseState::Installing(release)
            | ReleaseState::Installed(release)
            | ReleaseState::Failed {
                release: Some(release),
                ..
            } => Some(release.page.clone()),
            ReleaseState::Idle
            | ReleaseState::Checking { .. }
            | ReleaseState::UpToDate { .. }
            | ReleaseState::Failed { release: None, .. } => None,
        }
    }

    /// Downloads the release into a folder of this attempt's own, installs it, and removes the
    /// folder. Each attempt of each app process has its own folder, so a second instance
    /// cannot touch what this one checked before it moves it into place.
    fn download_release(&mut self, cx: &mut Context<Self>) {
        let Some(driver) = self.release.as_mut() else {
            return;
        };
        if let Err(error) = release_install::check_target(&driver.services.bundle) {
            // Nothing to download into a bundle that cannot be replaced: say why at once.
            if driver.state.begin_download().is_some() {
                driver.state.downloaded(Err(error.to_string()));
            }
            self.publish_release_banner(cx);
            return;
        }
        let Some(release) = driver.state.begin_download() else {
            return;
        };
        driver.attempt += 1;
        let attempt = driver.attempt;
        let services = driver.services.clone();
        let cancel = Arc::clone(&driver.cancel);
        let weak = cx.entity().downgrade();
        let progress_inbox = crate::inbox::Inbox::<(u64, u64)>::default();
        let sender = progress_inbox.clone();
        let download = blocking(cx.background_executor(), move || {
            let folder = attempt_folder(&services.staging, attempt);
            let progress = move |now: u64, of: u64| sender.push((now, of));
            match services
                .feed
                .fetch_zip(release.version, &folder, &cancel, &progress)
            {
                Ok(zip) => Ok((zip, folder, services, cancel)),
                Err(reason) => {
                    clear(&services, &folder);
                    Err(reason)
                }
            }
        });
        let progress = cx.spawn(async move |_, cx| {
            loop {
                let batch = progress_inbox.next().await;
                let Some(&(now, of)) = batch.last() else {
                    continue;
                };
                let alive = weak.update(cx, |shell, cx| {
                    if let Some(driver) = shell.release.as_mut() {
                        driver.state.progress(now, of);
                    }
                    shell.publish_release_banner(cx);
                });
                if alive.is_err() {
                    return;
                }
            }
        });
        driver.work = Some(cx.spawn(async move |this, cx| {
            let downloaded = download.await;
            drop(progress);
            let (zip, folder, services, cancel) = match downloaded {
                Ok(parts) => parts,
                Err(reason) => {
                    let _ = this.update(cx, |shell, cx| {
                        shell.release_step_done(attempt, Err(reason), false, cx);
                    });
                    return;
                }
            };
            let _ = this.update(cx, |shell, cx| {
                shell.release_step_done(attempt, Ok(()), false, cx);
            });
            let installed = cx
                .background_executor()
                .spawn(async move {
                    let installed = install(&services, &folder, &zip, &cancel);
                    clear(&services, &folder);
                    installed
                })
                .await;
            let _ = this.update(cx, |shell, cx| {
                shell.release_step_done(attempt, installed, true, cx);
            });
        }));
        self.publish_release_banner(cx);
    }

    /// A download (`installing` false) or install step ended.
    fn release_step_done(
        &mut self,
        attempt: u64,
        result: Result<(), String>,
        installing: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(driver) = self.release.as_mut() else {
            return;
        };
        if driver.attempt != attempt {
            return;
        }
        let step = if installing { "install" } else { "download" };
        match &result {
            Ok(()) => log::notice(&format!("release update: {step} done")),
            Err(reason) => log::error(&format!("release update: {step} failed: {reason}")),
        }
        if installing {
            driver.state.installed(result);
        } else {
            driver.state.downloaded(result);
        }
        let installed = matches!(driver.state.state(), ReleaseState::Installed(_));
        self.publish_release_banner(cx);
        if installed {
            self.relaunch_release_when_idle(cx);
        }
    }

    /// Relaunches now, or once nothing is in progress.
    fn relaunch_release_when_idle(&mut self, cx: &mut Context<Self>) {
        if !self.is_busy(cx) {
            self.relaunch_release(cx);
            return;
        }
        let Some(driver) = self.release.as_mut() else {
            return;
        };
        if driver.idle_check.is_some() {
            return;
        }
        log::notice("release update: installed; relaunching once nothing is in progress");
        driver.idle_check = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(IDLE_POLL).await;
                let done = this.update(cx, |shell, cx| {
                    if shell.is_busy(cx) {
                        return false;
                    }
                    shell.relaunch_release(cx);
                    true
                });
                if done.unwrap_or(true) {
                    return;
                }
            }
        }));
    }

    /// Hands the tabs over, starts the new bundle, and quits; takes the tabs back when the new
    /// bundle does not start.
    fn relaunch_release(&mut self, cx: &mut Context<Self>) {
        let hooks = self.update_hooks(cx);
        let Some(driver) = self.release.as_mut() else {
            return;
        };
        if !matches!(driver.state.state(), ReleaseState::Installed(_)) {
            return;
        }
        driver.idle_check = None;
        let bundle = driver.services.bundle.display().to_string();
        let env = rc_git_mac::LiveUpdateEnvironment::for_release(&bundle, hooks);
        log::notice(&format!("release update: relaunching {bundle}"));
        env.hand_off(cx);
        let started = env.relaunch(cx);
        driver.work = Some(cx.spawn(async move |this, cx| {
            let failure = started.await;
            cx.update(|cx| match failure {
                None => env.quit(cx),
                Some(reason) => {
                    env.reclaim(cx);
                    log::error(&format!("release update: relaunch failed: {reason}"));
                    let _ = this.update(cx, |shell, cx| {
                        if let Some(driver) = shell.release.as_mut() {
                            driver.state.relaunch_failed(reason);
                        }
                        shell.publish_release_banner(cx);
                    });
                }
            });
        }));
    }

    fn publish_release_banner(&self, cx: &mut Context<Self>) {
        let banner = self
            .release
            .as_ref()
            .and_then(|driver| driver.state.banner());
        cx.set_global(ReleaseBanner(banner));
    }
}

/// Unpacks, checks and swaps in the downloaded zip.
fn install(
    services: &ReleaseServices,
    folder: &Path,
    zip: &Path,
    cancel: &CancelToken,
) -> Result<(), String> {
    let plan = InstallPlan {
        archive: zip.to_path_buf(),
        unpack_dir: folder.join("unpacked"),
        target: services.bundle.clone(),
        running_build: services.running_build,
    };
    let read_info = Arc::clone(&services.read_info);
    let read = move |path: &Path| read_info(path);
    let installer = Installer {
        runner: services.runner.as_ref(),
        verifier: services.verifier.as_ref(),
        read_info: &read,
    };
    let installed =
        release_install::install(&plan, installer, cancel).map_err(|error| error.to_string())?;
    for leftover in &installed.leftovers {
        log::error(&format!("release update: {leftover}"));
    }
    log::notice(&format!(
        "release update: installed {} (build {})",
        installed.version, installed.build
    ));
    Ok(())
}

/// The folder of one download attempt of this process: the guard makes it, mode 0700.
fn attempt_folder(staging: &Path, attempt: u64) -> PathBuf {
    staging.join(format!("attempt-{}-{attempt}", std::process::id()))
}

/// Removes an attempt's folder, the zip and anything unpacked with it.
fn clear(services: &ReleaseServices, staging: &Path) {
    if std::fs::symlink_metadata(staging).is_err() {
        return;
    }
    let shown = staging.display().to_string();
    let parent = staging
        .parent()
        .map_or_else(|| "/".to_owned(), |parent| parent.display().to_string());
    let mut spec = CommandSpec::new("/bin/rm", &["-rf", "--", &shown], &parent);
    spec.timeout = Some(Duration::from_mins(1));
    let outcome = services.runner.run(&spec, &CancelToken::new(), None);
    if !outcome.succeeded() {
        log::error(&format!(
            "release update: could not clear {shown}: rm {}",
            outcome.failure()
        ));
    }
}

impl Shell {
    /// Starts the release updater when this is a released bundle; nothing for a dev build,
    /// `cargo run`, or a bundle whose path or version cannot be read (logged).
    pub fn start_release_updates_if_released(&mut self, cx: &mut Context<Self>) {
        let Some(build) = crate::update::BuildInfo::build(cx).cloned() else {
            return;
        };
        if build.channel != rc_git_kit::app_build::Channel::Release {
            return;
        }
        let Some((bundle, running_build)) = running_bundle(cx) else {
            log::error("release update: cannot read this bundle's path or build; no update checks");
            return;
        };
        let feed = match rc_git_kit::release_update::GitHubReleases::upstream() {
            Ok(feed) => feed,
            Err(error) => {
                log::error(&format!("release update: {error}; no update checks"));
                return;
            }
        };
        let services = ReleaseServices {
            feed: Arc::new(feed),
            verifier: Arc::new(rc_git_mac::code_signature::RequirementVerifier::release()),
            runner: Arc::new(rc_git_mac::ShellRunner),
            read_info: Arc::new(|path: &Path| {
                rc_git_mac::bundle::bundle_info_at(&path.to_string_lossy())
            }),
            bundle,
            staging: staging_folder(&self.services().home),
            running_build,
        };
        self.start_release_updates(&build.version, services, cx);
    }
}

/// The running bundle's path and `CFBundleVersion`, for a released build.
#[must_use]
pub fn running_bundle(cx: &App) -> Option<(PathBuf, u64)> {
    let build = crate::update::BuildInfo::build(cx)?;
    let executable = std::env::current_exe().ok()?;
    let bundle = rc_git_kit::release_update::bundle_of_executable(&executable)?;
    Some((bundle, build.build.parse().ok()?))
}
