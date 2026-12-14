//! Looks for new versions of Sovra in the background and downloads one quietly.
//! The bell says a new version is released as soon as it is known. **Restart to
//! update** installs it: if the click arrives while the download is still going,
//! it waits in this worker's queue until the package is checked, then hands off.
//!
//! One worker owns every step, so two checks, a check and an install, or two
//! downloads can never overlap. The installer itself is the composition root's
//! [`AppUpdater`]; its calls block, so they run on tokio's blocking pool. Checks
//! follow [`CheckPolicy`] on a wall-clock tick: a laptop that slept through the
//! night still checks when it wakes.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_channel::{Receiver, Sender};
use serde::{Deserialize, Serialize};
use sovra_core::updates::{
    AppUpdater, CheckPolicy, CheckResult, UpdateCommand, UpdateEvent, UpdateState, UpdateStatus,
    is_newer,
};
use sovra_core::{Event, Timestamp};
use tokio::sync::watch;

use crate::private_storage;

const FILE: &str = "state.json";
/// How often the worker asks the policy whether a check is due.
const TICK: Duration = Duration::from_mins(15);

/// The installer and where its small state file lives, from the composition root.
pub struct UpdatesConfig {
    pub updater: Arc<dyn AppUpdater>,
    /// Private folder for the time of the last successful check.
    pub directory: PathBuf,
    pub policy: CheckPolicy,
    /// Wait after startup before the first check, so it never competes with
    /// opening the window.
    pub startup_delay: Duration,
}

impl std::fmt::Debug for UpdatesConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpdatesConfig")
            .field("directory", &self.directory)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    last_checked: Option<Timestamp>,
}

pub(crate) struct UpdatesRuntime {
    commands: Sender<UpdateCommand>,
    state: watch::Receiver<UpdateState>,
}

impl UpdatesRuntime {
    pub(crate) fn start(
        config: Option<UpdatesConfig>,
        version: &str,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let (commands, inbox) = async_channel::bounded(16);
        let state = UpdateState {
            current: version.to_owned(),
            ..UpdateState::default()
        };
        let (published, reader) = watch::channel(state.clone());
        let worker = Worker {
            state,
            events,
            published,
            failures: 0,
            last_attempt: None,
            jitter: jitter(),
        };
        drop(handle.spawn(worker.run(config, inbox)));
        Self {
            commands,
            state: reader,
        }
    }

    pub(crate) fn send(&self, command: UpdateCommand) {
        if self.commands.try_send(command).is_err() {
            tracing::debug!("update request dropped: the updater is busy");
        }
    }

    /// The current state, for paired phones.
    pub(crate) fn reader(&self) -> watch::Receiver<UpdateState> {
        self.state.clone()
    }
}

struct Worker {
    state: UpdateState,
    events: Sender<Event>,
    published: watch::Sender<UpdateState>,
    failures: u32,
    last_attempt: Option<Timestamp>,
    jitter: u16,
}

impl Worker {
    async fn run(mut self, config: Option<UpdatesConfig>, commands: Receiver<UpdateCommand>) {
        let Some(config) = config else {
            // Said only when asked: without an updater there is nothing to announce.
            self.state.status = UpdateStatus::Unavailable {
                reason: "This copy of Sovra can't update itself. Download the newest version \
                         from the Sovra website."
                    .into(),
            };
            self.published.send_replace(self.state.clone());
            return self.idle(commands).await;
        };
        let updater = config.updater.clone();
        let reason = blocking(updater.clone(), |updater| updater.availability())
            .await
            .unwrap_or_else(Err);
        if let Err(reason) = reason {
            tracing::info!(%reason, "in-app updates unavailable");
            self.status(UpdateStatus::Unavailable { reason }).await;
            return self.idle(commands).await;
        }
        let saved = load(&config.directory).await;
        self.state.last_checked = saved.last_checked;
        if !self.adopt_pending(&updater).await {
            self.status(UpdateStatus::Idle).await;
        }
        let startup_check = config
            .policy
            .due_at_startup(crate::now(), self.state.last_checked);
        if !startup_check {
            // Treat the recent check as this run's attempt, so the tick waits its turn.
            self.last_attempt = self.state.last_checked;
        }
        let startup = tokio::time::sleep(config.startup_delay);
        tokio::pin!(startup);
        let mut started = !startup_check;
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = &mut startup, if !started => {
                    started = true;
                    self.check(&config, false).await;
                }
                _ = tick.tick(), if started => {
                    let due = config.policy.due(
                        crate::now(),
                        self.last_attempt,
                        self.failures,
                        self.jitter,
                    );
                    if due && self.state.can_check() {
                        self.check(&config, false).await;
                    }
                }
                command = commands.recv() => {
                    let Ok(command) = command else { break };
                    match command {
                        UpdateCommand::CheckNow => {
                            started = true;
                            if self.state.can_check() {
                                self.check(&config, true).await;
                            } else {
                                // Nothing to do, but answer so the button never looks stuck.
                                self.publish().await;
                            }
                        }
                        UpdateCommand::Install => self.install(&updater).await,
                    }
                }
            }
        }
    }

    /// Without an updater, still answers so the window shows why.
    async fn idle(self, commands: Receiver<UpdateCommand>) {
        while commands.recv().await.is_ok() {
            self.publish().await;
        }
    }

    /// A version downloaded in an earlier run, waiting for a restart.
    async fn adopt_pending(&mut self, updater: &Arc<dyn AppUpdater>) -> bool {
        let pending = blocking(updater.clone(), |updater| updater.pending())
            .await
            .ok()
            .flatten();
        match pending {
            Some(version) if is_newer(&version, &self.state.current) => {
                self.status(UpdateStatus::Ready { version }).await;
                true
            }
            Some(_) | None => false,
        }
    }

    async fn check(&mut self, config: &UpdatesConfig, asked: bool) {
        let updater = &config.updater;
        if self.adopt_pending(updater).await {
            return;
        }
        self.last_attempt = Some(crate::now());
        self.status(UpdateStatus::Checking).await;
        let found = blocking(updater.clone(), |updater| {
            updater.check().map_err(|error| error.0)
        })
        .await
        .and_then(|result| result);
        match found {
            Ok(CheckResult::Available { version }) if is_newer(&version, &self.state.current) => {
                self.checked(config).await;
                self.download(updater, version).await;
            }
            Ok(CheckResult::Available { .. } | CheckResult::UpToDate) => {
                self.checked(config).await;
                self.status(UpdateStatus::UpToDate).await;
            }
            Err(error) => {
                self.failures = self.failures.saturating_add(1);
                tracing::warn!(%error, failures = self.failures, asked, "update check failed");
                self.status(UpdateStatus::Failed {
                    message: "Couldn't reach the update server. Check your internet \
                              connection; Sovra will try again by itself."
                        .into(),
                })
                .await;
            }
        }
    }

    async fn checked(&mut self, config: &UpdatesConfig) {
        self.failures = 0;
        let now = crate::now();
        self.state.last_checked = Some(now);
        save(
            &config.directory,
            &Saved {
                last_checked: Some(now),
            },
        )
        .await;
    }

    async fn download(&mut self, updater: &Arc<dyn AppUpdater>, version: String) {
        self.status(UpdateStatus::Downloading {
            version: version.clone(),
            percent: 0,
        })
        .await;
        let (progress_tx, progress) = watch::channel(0_u8);
        let wanted = version.clone();
        let job = blocking(updater.clone(), move |updater| {
            updater
                .download(&wanted, &move |percent| {
                    let _previous = progress_tx.send_replace(percent.min(100));
                })
                .map_err(|error| error.0)
        });
        tokio::pin!(job);
        let mut progress = progress;
        let mut shown = 0_u8;
        // The sender goes with the download; stop listening then, or `changed`
        // would return at once on every turn until the join completes.
        let mut listening = true;
        let result = loop {
            tokio::select! {
                result = &mut job => break result.and_then(|result| result),
                changed = progress.changed(), if listening => {
                    if changed.is_err() {
                        listening = false;
                        continue;
                    }
                    let percent = *progress.borrow_and_update();
                    // Every tenth is plenty for a progress line and keeps events few.
                    if percent / 10 > shown / 10 {
                        shown = percent;
                        self.status(UpdateStatus::Downloading {
                            version: version.clone(),
                            percent,
                        })
                        .await;
                    }
                }
            }
        };
        match result {
            Ok(()) => {
                tracing::info!(%version, "update downloaded and verified");
                self.status(UpdateStatus::Ready { version }).await;
            }
            Err(error) => {
                self.failures = self.failures.saturating_add(1);
                tracing::warn!(%error, %version, "update download failed");
                self.status(UpdateStatus::Failed {
                    message: format!(
                        "Couldn't download Sovra {version}. Sovra will try again by itself."
                    ),
                })
                .await;
            }
        }
    }

    async fn install(&mut self, updater: &Arc<dyn AppUpdater>) {
        let Some(version) = self.state.ready_version().map(str::to_owned) else {
            self.publish().await;
            return;
        };
        self.status(UpdateStatus::Installing {
            version: version.clone(),
        })
        .await;
        let wanted = version.clone();
        let started = blocking(updater.clone(), move |updater| {
            updater.install_on_exit(&wanted).map_err(|error| error.0)
        })
        .await
        .and_then(|result| result);
        match started {
            Ok(()) => {
                tracing::info!(%version, "installer waiting for Sovra to close");
                let _ = self
                    .events
                    .send(Event::Updates(UpdateEvent::QuitToInstall { version }))
                    .await;
            }
            Err(error) => {
                tracing::warn!(%error, %version, "could not start the installer");
                // The download is still there: offer the button again.
                self.status(UpdateStatus::Ready { version }).await;
            }
        }
    }

    async fn status(&mut self, status: UpdateStatus) {
        self.state.status = status;
        self.publish().await;
    }

    async fn publish(&self) {
        self.published.send_replace(self.state.clone());
        let _ = self
            .events
            .send(Event::Updates(UpdateEvent::State(self.state.clone())))
            .await;
    }
}

/// Runs a blocking updater call off the async workers. A panic inside the
/// installer becomes an ordinary failure instead of taking the runtime down.
async fn blocking<T, F>(updater: Arc<dyn AppUpdater>, call: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&dyn AppUpdater) -> T + Send + 'static,
{
    tokio::task::spawn_blocking(move || call(updater.as_ref()))
        .await
        .map_err(|_| "The updater stopped unexpectedly.".to_owned())
}

/// A per-run spread for the check schedule, 0–1000 per mille.
fn jitter() -> u16 {
    let mut bytes = [0_u8; 2];
    if getrandom::fill(&mut bytes).is_err() {
        return 500;
    }
    u16::from_le_bytes(bytes) % 1001
}

async fn load(directory: &std::path::Path) -> Saved {
    if !directory.join(FILE).exists() {
        return Saved::default();
    }
    match private_storage::read_private(directory, FILE).await {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(error) => {
            tracing::warn!(%error, "saved update state unreadable");
            Saved::default()
        }
    }
}

async fn save(directory: &std::path::Path, saved: &Saved) {
    if let Err(error) = private_storage::private_directory(directory) {
        tracing::warn!(%error, "update folder unavailable");
        return;
    }
    if let Err(error) = private_storage::write_private(directory, FILE, saved).await {
        tracing::warn!(%error, "could not save update state");
    }
}

#[cfg(test)]
mod tests;
