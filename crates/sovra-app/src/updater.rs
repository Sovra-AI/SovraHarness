//! The installer behind in-app updates: Velopack reading the GitHub Release feed
//! the release workflow publishes (`releases.<channel>.json`). Velopack checks each
//! package's hash before it is used, and applies it after Sovra has closed.
//! Wiring only; when and how to check is decided in `sovra-core::updates`.

use std::sync::Mutex;

use sovra_core::updates::{AppUpdater, CheckResult, UpdateError};
use velopack::{UpdateCheck, UpdateInfo, UpdateManager, VelopackAsset, sources::AutoSource};

/// Where published versions live.
const FEED: &str = "https://github.com/Sovra-AI/SovraHarness";

pub(crate) struct VelopackUpdater {
    manager: Result<UpdateManager, String>,
    /// What the last check found, so download and install use the same release.
    found: Mutex<Option<UpdateInfo>>,
}

impl std::fmt::Debug for VelopackUpdater {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VelopackUpdater")
            .field("available", &self.manager.is_ok())
            .finish_non_exhaustive()
    }
}

impl VelopackUpdater {
    /// `feed` overrides the published feed (a URL or a local folder), for trying
    /// a release before it is published.
    pub(crate) fn new(feed: Option<String>) -> Self {
        Self::located(feed, None)
    }

    /// `install` names the installed copy's folders instead of finding them from
    /// the running executable; tests use it for a throwaway install.
    fn located(
        feed: Option<String>,
        install: Option<velopack::locator::VelopackLocatorConfig>,
    ) -> Self {
        let feed = feed.unwrap_or_else(|| FEED.to_owned());
        if feed != FEED {
            tracing::warn!(%feed, "updates come from a feed other than the published one");
        }
        let manager = UpdateManager::new(AutoSource::new(&feed), None, install).map_err(|error| {
            tracing::info!(%error, "not an installed copy; in-app updates off");
            "Sovra updates itself when it was installed from the download. \
             This copy was not, so get new versions from the Sovra website."
                .to_owned()
        });
        Self {
            manager,
            found: Mutex::new(None),
        }
    }

    fn manager(&self) -> Result<&UpdateManager, UpdateError> {
        self.manager
            .as_ref()
            .map_err(|reason| UpdateError(reason.clone()))
    }

    fn found(&self, version: &str) -> Option<UpdateInfo> {
        self.found
            .lock()
            .ok()
            .and_then(|found| found.clone())
            .filter(|info| info.TargetFullRelease.Version == version)
    }
}

impl AppUpdater for VelopackUpdater {
    fn availability(&self) -> Result<(), String> {
        self.manager.as_ref().map(|_| ()).map_err(Clone::clone)
    }

    fn pending(&self) -> Option<String> {
        let manager = self.manager.as_ref().ok()?;
        manager
            .get_update_pending_restart()
            .map(|asset| asset.Version)
    }

    fn check(&self) -> Result<CheckResult, UpdateError> {
        let check = self
            .manager()?
            .check_for_updates()
            .map_err(|error| UpdateError(error.to_string()))?;
        let result = match check {
            UpdateCheck::UpdateAvailable(info) => {
                let version = info.TargetFullRelease.Version.clone();
                if let Ok(mut found) = self.found.lock() {
                    *found = Some(*info);
                }
                CheckResult::Available { version }
            }
            UpdateCheck::NoUpdateAvailable | UpdateCheck::RemoteIsEmpty => CheckResult::UpToDate,
        };
        Ok(result)
    }

    fn download(
        &self,
        version: &str,
        progress: &(dyn Fn(u8) + Send + Sync),
    ) -> Result<(), UpdateError> {
        let manager = self.manager()?;
        let info = self.found(version).ok_or_else(|| {
            UpdateError(format!("Sovra {version} was not found in the last check."))
        })?;
        let (sender, percents) = std::sync::mpsc::channel::<i16>();
        // Velopack reports progress on a channel while the download blocks this
        // thread; a scoped thread forwards it and ends when the download does.
        std::thread::scope(|scope| {
            scope.spawn(move || {
                for percent in percents {
                    progress(u8::try_from(percent.clamp(0, 100)).unwrap_or(0));
                }
            });
            manager
                .download_updates(&info, Some(sender))
                .map_err(|error| UpdateError(error.to_string()))
        })
    }

    fn install_on_exit(&self, version: &str) -> Result<(), UpdateError> {
        let manager = self.manager()?;
        let asset: VelopackAsset = match self.found(version) {
            Some(info) => info.TargetFullRelease,
            None => manager
                .get_update_pending_restart()
                .filter(|asset| asset.Version == version)
                .ok_or_else(|| UpdateError(format!("Sovra {version} is not downloaded.")))?,
        };
        // Not `apply_updates_and_restart`: that ends the process at once, before
        // the window and the stores close. This one waits for Sovra to quit
        // normally (up to a minute), installs, and opens it again.
        manager
            .wait_exit_then_apply_updates(&asset, false, true, Vec::<String>::new())
            .map_err(|error| UpdateError(error.to_string()))
    }
}

#[cfg(all(test, unix))]
mod tests;
