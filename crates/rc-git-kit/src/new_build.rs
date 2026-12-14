//! Auto reload: what the app does when `scripts/build-app.sh` replaces the running bundle on
//! disk. A replaced bundle leaves the old process half-broken (the system's open and save
//! panels refuse a caller whose code no longer matches its bundle), so by default the app
//! relaunches into the new build as soon as it is idle. The user may pick a banner instead.

use crate::app_build::AppBuild;
use crate::platform::keys;
use crate::platform::settings::{SettingsError, Value};
use crate::platform::stores::SharedSettings;

/// What to do once a new build is on disk.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum NewBuildAction {
    /// Relaunch into it as soon as nothing is in progress.
    #[default]
    Relaunch,
    /// Show a banner with an Update button and wait for it.
    Banner,
}

impl NewBuildAction {
    fn as_str(self) -> &'static str {
        match self {
            Self::Relaunch => "relaunch",
            Self::Banner => "banner",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "relaunch" => Some(Self::Relaunch),
            "banner" => Some(Self::Banner),
            _ => None,
        }
    }
}

/// The chosen [`NewBuildAction`], remembered between launches.
pub struct NewBuildPreference {
    settings: SharedSettings,
}

impl NewBuildPreference {
    /// The preference kept in `settings`.
    #[must_use]
    pub fn new(settings: SharedSettings) -> Self {
        Self { settings }
    }

    /// The saved action; [`NewBuildAction::Relaunch`] until set or when unreadable.
    #[must_use]
    pub fn action(&self) -> NewBuildAction {
        self.settings
            .string(keys::NEW_BUILD_ACTION)
            .and_then(|text| NewBuildAction::parse(&text))
            .unwrap_or_default()
    }

    /// Saves `action`.
    ///
    /// # Errors
    /// [`SettingsError`] naming [`keys::NEW_BUILD_ACTION`] when it could not be saved.
    pub fn set(&self, action: NewBuildAction) -> Result<(), SettingsError> {
        self.settings.set_value(
            keys::NEW_BUILD_ACTION,
            Some(Value::String(action.as_str().to_owned())),
        )
    }
}

/// Whether `on_disk` is a finished build other than `running`. A bundle with no source root
/// is not finished: `scripts/build-app.sh` is between its two renames, or the plist did not
/// read.
#[must_use]
pub fn is_new_build(running: &AppBuild, on_disk: &AppBuild) -> bool {
    on_disk.can_update() && on_disk != running
}

/// What the app does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Next {
    /// Nothing now; show the banner when [`NewBuild::waiting`] is `Some`.
    Nothing,
    /// Relaunch into the bundle on disk.
    Relaunch,
}

/// The running build and the newer one waiting on disk, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBuild {
    running: AppBuild,
    waiting: Option<AppBuild>,
    relaunch_when_idle: bool,
}

impl NewBuild {
    /// Nothing waiting yet.
    #[must_use]
    pub fn new(running: AppBuild) -> Self {
        Self {
            running,
            waiting: None,
            relaunch_when_idle: false,
        }
    }

    /// The newer build on disk the banner names, if any.
    #[must_use]
    pub fn waiting(&self) -> Option<&AppBuild> {
        self.waiting.as_ref()
    }

    /// Whether the app should ask [`Self::idle`] again once its work settles.
    #[must_use]
    pub fn relaunches_when_idle(&self) -> bool {
        self.relaunch_when_idle
    }

    /// The bundle on disk now reads as `on_disk`. A half-written bundle changes nothing; the
    /// running build back on disk clears the wait.
    pub fn disk_changed(&mut self, on_disk: AppBuild, action: NewBuildAction, busy: bool) -> Next {
        if !on_disk.can_update() {
            return Next::Nothing;
        }
        if !is_new_build(&self.running, &on_disk) {
            self.waiting = None;
            self.relaunch_when_idle = false;
            return Next::Nothing;
        }
        self.waiting = Some(on_disk);
        self.relaunch_when_idle = action == NewBuildAction::Relaunch && busy;
        if action == NewBuildAction::Relaunch && !busy {
            Next::Relaunch
        } else {
            Next::Nothing
        }
    }

    /// The app's work settled. Relaunches once for a build that waited only because the app
    /// was busy, unless `action` switched to the banner meanwhile; a failed relaunch leaves
    /// the banner, not a retry loop.
    pub fn idle(&mut self, action: NewBuildAction) -> Next {
        if std::mem::take(&mut self.relaunch_when_idle)
            && action == NewBuildAction::Relaunch
            && self.waiting.is_some()
        {
            Next::Relaunch
        } else {
            Next::Nothing
        }
    }
}

/// The banner over every repository window while a new build waits.
#[must_use]
pub fn banner_text(waiting: &AppBuild) -> String {
    format!(
        "A new build is ready: {}. Open and save panels may fail until you update.",
        waiting.version_line()
    )
}

/// The banner's button.
pub const UPDATE_BUTTON: &str = "Update";

#[cfg(test)]
mod tests;
