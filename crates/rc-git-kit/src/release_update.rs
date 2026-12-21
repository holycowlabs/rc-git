//! The released app's self-update: what it knows about the newest GitHub release and what it
//! is doing about it. A pure state machine: the app's driver asks GitHub, downloads, installs
//! (`crate::release_install`) and relaunches, and reports each result here; this decides what
//! the banner says and which step may start. A dev bundle never builds one; it rebuilds from
//! its checkout instead.
//!
//! A failed step keeps its banner and never retries by itself: the next scheduled check, or
//! Check for Updates…, starts over.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use rc_git_guard::actions::github::{
    LatestRelease, ReleaseRepo, download_release_asset, latest_release,
};

use crate::guard_bridge::CancelToken;
use crate::platform::keys;
use crate::platform::settings::{SettingsError, Value};
use crate::platform::stores::SharedSettings;

/// How long after launch the first automatic check waits, so it never competes with opening
/// the first repository.
pub const FIRST_CHECK_DELAY: Duration = Duration::from_secs(10);
/// How often the automatic check runs after that.
pub const CHECK_INTERVAL: Duration = Duration::from_hours(24);

/// A release version, `major.minor.patch`. The patch is the commit count, so versions of one
/// series order like the builds that made them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ReleaseVersion {
    /// Major.
    pub major: u32,
    /// Minor.
    pub minor: u32,
    /// Patch: the commit count of the tagged commit.
    pub patch: u32,
}

impl ReleaseVersion {
    /// Reads `1.2.3`; anything else, or a part past `u32`, is `None`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.');
        let mut number = || -> Option<u32> {
            let part = parts.next()?;
            if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            part.parse().ok()
        };
        let version = Self {
            major: number()?,
            minor: number()?,
            patch: number()?,
        };
        parts.next().is_none().then_some(version)
    }

    /// Reads a release tag, `v1.2.3`.
    #[must_use]
    pub fn from_tag(tag: &str) -> Option<Self> {
        Self::parse(tag.strip_prefix('v')?)
    }
}

impl std::fmt::Display for ReleaseVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// The newest release, as the check found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundRelease {
    /// Its version, read from its tag.
    pub version: ReleaseVersion,
    /// Its notes, as the guard made them safe to show.
    pub notes: String,
    /// Its page on GitHub, as the guard vetted it.
    pub page: String,
}

/// Where releases come from: GitHub, through the guard, in the app; a fake in tests.
pub trait ReleaseFeed: Send + Sync {
    /// Asks for the newest release. Blocks; bounded by the guard's timeouts and `cancel`.
    ///
    /// # Errors
    /// What failed, worded for the banner.
    fn latest(&self, cancel: &CancelToken) -> Result<FoundRelease, String>;

    /// Downloads the zip of the release the last [`Self::latest`] found, which must be
    /// `version`, into `folder`, reporting bytes received and expected. Returns the file.
    /// Blocks; bounded like [`Self::latest`].
    ///
    /// # Errors
    /// What failed, worded for the banner: also when the last answer was another version.
    fn fetch_zip(
        &self,
        version: ReleaseVersion,
        folder: &Path,
        cancel: &CancelToken,
        progress: &(dyn Fn(u64, u64) + Sync),
    ) -> Result<PathBuf, String>;
}

/// The repository every released copy updates from: upstream, whatever remote a user's own
/// clone names.
pub const RELEASE_REPOSITORY: (&str, &str) = ("holycowlabs", "rc-git");

/// Where a release page link falls back to when GitHub's answer carried none rc-git would open.
pub const RELEASES_PAGE: &str = "https://github.com/holycowlabs/rc-git/releases";

/// [`ReleaseFeed`] on GitHub, through the guard's unauthenticated release read and download.
#[derive(Debug)]
pub struct GitHubReleases {
    repo: ReleaseRepo,
    last: Mutex<Option<LatestRelease>>,
}

impl GitHubReleases {
    /// The feed of `repo`.
    #[must_use]
    pub fn new(repo: ReleaseRepo) -> Self {
        Self {
            repo,
            last: Mutex::new(None),
        }
    }

    /// The feed of [`RELEASE_REPOSITORY`] on github.com.
    ///
    /// # Errors
    /// What the guard says is wrong with the repository's name.
    pub fn upstream() -> Result<Self, String> {
        let (owner, name) = RELEASE_REPOSITORY;
        ReleaseRepo::new(owner, name)
            .map(Self::new)
            .map_err(|error| error.to_string())
    }
}

impl ReleaseFeed for GitHubReleases {
    fn latest(&self, cancel: &CancelToken) -> Result<FoundRelease, String> {
        let release =
            latest_release(&self.repo, cancel.remote()).map_err(|error| error.to_string())?;
        let Some(version) = ReleaseVersion::from_tag(&release.tag) else {
            return Err(format!(
                "the newest release's tag {} is not v<major>.<minor>.<patch>",
                release.tag
            ));
        };
        let (major, minor, patch) = release.asset.version();
        if (major, minor, patch) != (version.major, version.minor, version.patch) {
            return Err(format!(
                "release {} carries {}, a zip of another version",
                release.tag,
                release.asset.name()
            ));
        }
        let found = FoundRelease {
            version,
            notes: release.notes.clone(),
            page: release
                .page
                .as_ref()
                .map_or_else(|| RELEASES_PAGE.to_owned(), |link| link.url().to_owned()),
        };
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = Some(release);
        Ok(found)
    }

    fn fetch_zip(
        &self,
        version: ReleaseVersion,
        folder: &Path,
        cancel: &CancelToken,
        progress: &(dyn Fn(u64, u64) + Sync),
    ) -> Result<PathBuf, String> {
        let asset = {
            let last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(release) = last.as_ref() else {
                return Err("check for updates first".to_owned());
            };
            if ReleaseVersion::from_tag(&release.tag) != Some(version) {
                return Err(format!(
                    "the newest release is now {}, not {version}; check again",
                    release.tag
                ));
            }
            release.asset.clone()
        };
        download_release_asset(&asset, folder, cancel.remote(), &|now, of| {
            progress(now, of);
        })
        .map_err(|error| error.to_string())
    }
}

/// The bundle an executable runs from: `…/RCGit.app` for `…/RCGit.app/Contents/MacOS/RCGit`.
/// `None` for an executable outside a bundle (`cargo run`, a test binary).
#[must_use]
pub fn bundle_of_executable(executable: &Path) -> Option<PathBuf> {
    let macos = executable.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    let named = |path: &Path, name: &str| path.file_name().is_some_and(|file| file == name);
    let is_app = bundle
        .extension()
        .is_some_and(|extension| extension == "app");
    (named(macos, "MacOS") && named(contents, "Contents") && is_app).then(|| bundle.to_path_buf())
}

/// The step a failure happened in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReleaseStep {
    /// Asking GitHub for the newest release.
    Check,
    /// Downloading its zip.
    Download,
    /// Checking and installing the download.
    Install,
    /// Starting the new bundle.
    Relaunch,
}

/// What the updater knows and does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReleaseState {
    /// Nothing checked yet.
    Idle,
    /// Asking GitHub. `asked` says whether the user asked (Check for Updates…), who then
    /// hears "up to date" too.
    Checking {
        /// Whether the user asked.
        asked: bool,
    },
    /// The running build is the newest release, or newer.
    UpToDate {
        /// Whether the user asked, so the answer is shown once.
        asked: bool,
    },
    /// A newer release is out.
    Available(FoundRelease),
    /// Downloading it.
    Downloading {
        /// The release.
        release: FoundRelease,
        /// Bytes so far.
        received: u64,
        /// Bytes in all.
        total: u64,
    },
    /// Checking its signature and swapping it in.
    Installing(FoundRelease),
    /// Installed; the app relaunches into it once nothing is in progress.
    Installed(FoundRelease),
    /// A step failed.
    Failed {
        /// The release it was about, when one was found.
        release: Option<FoundRelease>,
        /// The step.
        step: ReleaseStep,
        /// Why, as the step reported it.
        reason: String,
    },
}

/// The released app's updater state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseUpdate {
    running: ReleaseVersion,
    state: ReleaseState,
}

impl ReleaseUpdate {
    /// The updater of a running release whose `CFBundleShortVersionString` is `running`.
    /// `None` when it does not parse: such a bundle cannot tell newer from older.
    #[must_use]
    pub fn new(running: &str) -> Option<Self> {
        Some(Self {
            running: ReleaseVersion::parse(running)?,
            state: ReleaseState::Idle,
        })
    }

    /// The running version.
    #[must_use]
    pub fn running(&self) -> ReleaseVersion {
        self.running
    }

    /// What it knows and does now.
    #[must_use]
    pub fn state(&self) -> &ReleaseState {
        &self.state
    }

    /// Whether a step is running, so no other may start.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        matches!(
            self.state,
            ReleaseState::Checking { .. }
                | ReleaseState::Downloading { .. }
                | ReleaseState::Installing(_)
        )
    }

    /// Starts a check, unless a step is running or an install waits to relaunch. Returns
    /// whether the driver should ask GitHub.
    pub fn begin_check(&mut self, asked: bool) -> bool {
        if self.is_busy() || matches!(self.state, ReleaseState::Installed(_)) {
            return false;
        }
        self.state = ReleaseState::Checking { asked };
        true
    }

    /// The check's answer. A release that is not newer than the running build is "up to
    /// date", never an offer to downgrade.
    pub fn checked(&mut self, answer: Result<FoundRelease, String>) {
        let ReleaseState::Checking { asked } = self.state else {
            return;
        };
        self.state = match answer {
            Ok(release) if release.version > self.running => ReleaseState::Available(release),
            Ok(_) => ReleaseState::UpToDate { asked },
            Err(reason) => ReleaseState::Failed {
                release: None,
                step: ReleaseStep::Check,
                reason,
            },
        };
    }

    /// Starts downloading the available release, or retries one whose download or install
    /// failed. Returns the release to download, or `None` when there is none.
    pub fn begin_download(&mut self) -> Option<FoundRelease> {
        let release = match &self.state {
            ReleaseState::Available(release)
            | ReleaseState::Failed {
                release: Some(release),
                step: ReleaseStep::Download | ReleaseStep::Install,
                ..
            } => release.clone(),
            _ => return None,
        };
        self.state = ReleaseState::Downloading {
            release: release.clone(),
            received: 0,
            total: 0,
        };
        Some(release)
    }

    /// The download's progress.
    pub fn progress(&mut self, now: u64, of: u64) {
        if let ReleaseState::Downloading {
            received, total, ..
        } = &mut self.state
        {
            *received = now;
            *total = of;
        }
    }

    /// The download's end: on success the install starts.
    pub fn downloaded(&mut self, result: Result<(), String>) {
        let ReleaseState::Downloading { release, .. } = &self.state else {
            return;
        };
        let release = release.clone();
        self.state = match result {
            Ok(()) => ReleaseState::Installing(release),
            Err(reason) => ReleaseState::Failed {
                release: Some(release),
                step: ReleaseStep::Download,
                reason,
            },
        };
    }

    /// The install's end: on success the app relaunches once idle.
    pub fn installed(&mut self, result: Result<(), String>) {
        let ReleaseState::Installing(release) = &self.state else {
            return;
        };
        let release = release.clone();
        self.state = match result {
            Ok(()) => ReleaseState::Installed(release),
            Err(reason) => ReleaseState::Failed {
                release: Some(release),
                step: ReleaseStep::Install,
                reason,
            },
        };
    }

    /// The relaunch could not start the new bundle. The new bundle is in place, so the banner
    /// tells the user to quit and open it.
    pub fn relaunch_failed(&mut self, reason: String) {
        if let ReleaseState::Installed(release) = &self.state {
            self.state = ReleaseState::Failed {
                release: Some(release.clone()),
                step: ReleaseStep::Relaunch,
                reason,
            };
        }
    }

    /// Clears an "up to date" answer or a failed check the user has seen.
    pub fn dismiss(&mut self) {
        if matches!(
            self.state,
            ReleaseState::UpToDate { .. }
                | ReleaseState::Failed {
                    step: ReleaseStep::Check,
                    ..
                }
        ) {
            self.state = ReleaseState::Idle;
        }
    }

    /// What the banner over every repository window shows, if anything.
    #[must_use]
    pub fn banner(&self) -> Option<Banner> {
        let (text, primary) = match &self.state {
            ReleaseState::Idle | ReleaseState::UpToDate { asked: false } => return None,
            ReleaseState::Checking { asked } => {
                if !asked {
                    return None;
                }
                ("Checking for updates…".to_owned(), None)
            }
            ReleaseState::UpToDate { asked: true } => (
                format!("rc-git {} is the newest version.", self.running),
                None,
            ),
            ReleaseState::Available(release) => (
                format!("rc-git {} is available.", release.version),
                Some(BannerButton::Update),
            ),
            ReleaseState::Downloading {
                release,
                received,
                total,
            } => (downloading(release.version, *received, *total), None),
            ReleaseState::Installing(release) => (
                format!("Checking and installing rc-git {}…", release.version),
                None,
            ),
            ReleaseState::Installed(release) => (
                format!(
                    "rc-git {} is installed and opens as soon as nothing is in progress.",
                    release.version
                ),
                Some(BannerButton::RelaunchNow),
            ),
            ReleaseState::Failed {
                release,
                step,
                reason,
            } => failed(release.as_ref(), *step, reason),
        };
        Some(Banner { text, primary })
    }
}

fn downloading(version: ReleaseVersion, received: u64, total: u64) -> String {
    if total == 0 {
        return format!("Downloading rc-git {version}…");
    }
    let percent = received.saturating_mul(100) / total;
    format!("Downloading rc-git {version}… {}%", percent.min(100))
}

fn failed(
    release: Option<&FoundRelease>,
    step: ReleaseStep,
    reason: &str,
) -> (String, Option<BannerButton>) {
    match (step, release) {
        (ReleaseStep::Check, _) | (_, None) => {
            (format!("Could not check for updates: {reason}"), None)
        }
        (ReleaseStep::Download, Some(release)) => (
            format!("Could not download rc-git {}: {reason}", release.version),
            Some(BannerButton::TryAgain),
        ),
        (ReleaseStep::Install, Some(release)) => (
            format!("Did not install rc-git {}: {reason}", release.version),
            Some(BannerButton::TryAgain),
        ),
        (ReleaseStep::Relaunch, Some(release)) => (
            format!(
                "rc-git {} is installed but did not open ({reason}). Quit rc-git and open it again.",
                release.version
            ),
            None,
        ),
    }
}

/// The banner's text and its one action button. Release Notes is offered whenever a release
/// is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Banner {
    /// What it says.
    pub text: String,
    /// Its action, if one applies now.
    pub primary: Option<BannerButton>,
}

/// The banner's action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BannerButton {
    /// Download and install the available release.
    Update,
    /// Download and install again after a failure.
    TryAgain,
    /// Relaunch into the installed release now, even with work in progress.
    RelaunchNow,
}

impl BannerButton {
    /// The button's title.
    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Self::Update => "Update",
            Self::TryAgain => "Try Again",
            Self::RelaunchNow => "Relaunch Now",
        }
    }
}

/// Whether the released app checks for updates by itself, remembered between launches. On
/// unless the user turned it off.
pub struct AutomaticChecks {
    settings: SharedSettings,
}

impl AutomaticChecks {
    /// The preference kept in `settings`.
    #[must_use]
    pub fn new(settings: SharedSettings) -> Self {
        Self { settings }
    }

    /// Whether automatic checks are on: everything but a stored `false` is on.
    #[must_use]
    pub fn enabled(&self) -> bool {
        !matches!(
            self.settings.value(keys::CHECK_FOR_UPDATES),
            Some(Value::Bool(false))
        )
    }

    /// Saves the choice.
    ///
    /// # Errors
    /// [`SettingsError`] naming [`keys::CHECK_FOR_UPDATES`] when it could not be saved.
    pub fn set(&self, on: bool) -> Result<(), SettingsError> {
        self.settings
            .set_value(keys::CHECK_FOR_UPDATES, Some(Value::Bool(on)))
    }
}

#[cfg(test)]
mod tests;
