//! Keeping Sovra up to date: what the updater is doing, when to look for a new
//! version, and the port the composition root fills with the real installer.
//!
//! The flow follows what people already know from their browser and chat apps:
//! Sovra looks for a new version quietly in the background. As soon as a newer
//! one is known, the bell says so, including while it is still downloading. One
//! click installs it (downloading and checking it first if it is not already
//! here) and restarts Sovra. Nothing pops up in the middle of work, and a person
//! who ignores it still gets an already downloaded version the next time they
//! open Sovra.
//!
//! Pure: no clock, no network. The runtime drives [`AppUpdater`] on a blocking
//! worker and asks [`CheckPolicy`] when to look again.

use serde::{Deserialize, Serialize};

use crate::Timestamp;

const MINUTE_MS: i64 = 60 * 1000;
const HOUR_MS: i64 = 60 * MINUTE_MS;

/// What the updater is doing right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum UpdateStatus {
    /// No installer is wired in, in plain words why. A source build that can
    /// still read the feed is not this: it checks, then installs on one click.
    Unavailable {
        reason: String,
    },
    /// Has not looked yet this run.
    Idle,
    Checking,
    UpToDate,
    /// Fetching `version` in the background; `percent` is 0–100.
    Downloading {
        version: String,
        percent: u8,
    },
    /// `version` is downloaded and checked; a restart installs it.
    Ready {
        version: String,
    },
    /// The installer is waiting for Sovra to close.
    Installing {
        version: String,
    },
    /// The last attempt failed, in plain words. Background checks retry on their own.
    Failed {
        message: String,
    },
}

/// Everything the UI and phones show about updates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateState {
    /// The version running now.
    pub current: String,
    pub status: UpdateStatus,
    /// When a check last reached the update server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_checked: Option<Timestamp>,
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            current: String::new(),
            status: UpdateStatus::Idle,
            last_checked: None,
        }
    }
}

impl UpdateState {
    pub fn apply(&mut self, event: &UpdateEvent) {
        match event {
            UpdateEvent::State(state) => *self = state.clone(),
            UpdateEvent::QuitToInstall { .. } => {}
        }
    }

    /// The version waiting for a restart, if any.
    pub fn ready_version(&self) -> Option<&str> {
        match &self.status {
            UpdateStatus::Ready { version } => Some(version),
            UpdateStatus::Unavailable { .. }
            | UpdateStatus::Idle
            | UpdateStatus::Checking
            | UpdateStatus::UpToDate
            | UpdateStatus::Downloading { .. }
            | UpdateStatus::Installing { .. }
            | UpdateStatus::Failed { .. } => None,
        }
    }

    /// The version one Install applies: the one downloading now, or the one
    /// already checked and waiting. Nothing when the last package failed its
    /// check, or when this copy is already current.
    pub fn installable_version(&self) -> Option<&str> {
        match &self.status {
            UpdateStatus::Downloading { version, .. } | UpdateStatus::Ready { version } => {
                Some(version)
            }
            UpdateStatus::Unavailable { .. }
            | UpdateStatus::Idle
            | UpdateStatus::Checking
            | UpdateStatus::UpToDate
            | UpdateStatus::Installing { .. }
            | UpdateStatus::Failed { .. } => None,
        }
    }

    /// Whether "Check for updates" would do anything now.
    pub fn can_check(&self) -> bool {
        match &self.status {
            UpdateStatus::Idle | UpdateStatus::UpToDate | UpdateStatus::Failed { .. } => true,
            UpdateStatus::Unavailable { .. }
            | UpdateStatus::Checking
            | UpdateStatus::Downloading { .. }
            | UpdateStatus::Ready { .. }
            | UpdateStatus::Installing { .. } => false,
        }
    }

    /// One plain sentence for Settings, the notification panel and phones.
    pub fn summary(&self) -> String {
        match &self.status {
            UpdateStatus::Unavailable { reason } => reason.clone(),
            UpdateStatus::Idle => format!("You have Sovra {}.", self.current),
            UpdateStatus::Checking => "Looking for a new version…".to_owned(),
            UpdateStatus::UpToDate => {
                format!("You have the newest version, Sovra {}.", self.current)
            }
            UpdateStatus::Downloading { version, percent } => {
                format!("Getting Sovra {version} ready… {percent}%")
            }
            UpdateStatus::Ready { version } => {
                format!("Sovra {version} is ready. Restart Sovra to start using it.")
            }
            UpdateStatus::Installing { version } => {
                format!("Installing Sovra {version}. Sovra will open again by itself.")
            }
            UpdateStatus::Failed { message } => message.clone(),
        }
    }
}

/// Requests from the UI (and the `/update` skill).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCommand {
    /// Look now instead of waiting for the next background check.
    CheckNow,
    /// Close Sovra and install the downloaded version, then open it again.
    Install,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateEvent {
    State(UpdateState),
    /// The installer is waiting for Sovra to close. The UI closes the app the
    /// normal way, so everything is saved, and the installer takes over.
    QuitToInstall {
        version: String,
    },
}

/// Why a check, download or install did not work, in plain words.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct UpdateError(pub String);

/// What a check found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckResult {
    UpToDate,
    Available { version: String },
}

/// The installer behind updates, filled by the composition root. Calls block;
/// the runtime runs them on a blocking worker, one at a time.
pub trait AppUpdater: Send + Sync + std::fmt::Debug {
    /// `Err` in plain words when this copy cannot look for a new version at all.
    /// A missing Velopack install layout is not that: the feed is still read.
    fn availability(&self) -> Result<(), String>;
    /// A version that was downloaded earlier and still waits for a restart.
    fn pending(&self) -> Option<String>;
    fn check(&self) -> Result<CheckResult, UpdateError>;
    /// Downloads and verifies the version the last [`check`](Self::check) found.
    fn download(
        &self,
        version: &str,
        progress: &(dyn Fn(u8) + Send + Sync),
    ) -> Result<(), UpdateError>;
    /// Starts the installer, which waits for Sovra to close, installs `version`
    /// and opens Sovra again. Sovra must then close by itself.
    fn install_on_exit(&self, version: &str) -> Result<(), UpdateError>;
}

/// When to look for a new version. Wall-clock based on purpose: a laptop that
/// sleeps through the night must still check when it wakes, and a monotonic
/// timer does not count time spent asleep on every system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckPolicy {
    /// Normal gap between checks.
    pub every_ms: i64,
    /// First retry after a failure; doubles each time up to `every_ms`.
    pub retry_ms: i64,
    /// Opening Sovra checks at once unless the last check is newer than this,
    /// so someone who restarts often does not ask the server each time.
    pub startup_grace_ms: i64,
}

impl Default for CheckPolicy {
    fn default() -> Self {
        Self {
            every_ms: 6 * HOUR_MS,
            retry_ms: 5 * MINUTE_MS,
            startup_grace_ms: HOUR_MS,
        }
    }
}

impl CheckPolicy {
    /// Whether a background check is due at `now`. `jitter` (0–1000 per mille, chosen
    /// once per run) spreads many copies of Sovra over the first tenth of the
    /// gap, so they do not all ask the server in the same minute.
    pub fn due(
        &self,
        now: Timestamp,
        last_attempt: Option<Timestamp>,
        failures: u32,
        jitter: u16,
    ) -> bool {
        let Some(last) = last_attempt else {
            return true;
        };
        let gap = if failures == 0 {
            let spread = self.every_ms / 10 * i64::from(jitter.min(1000)) / 1000;
            self.every_ms + spread
        } else {
            let doublings = (failures - 1).min(16);
            self.retry_ms
                .saturating_mul(1_i64 << doublings)
                .min(self.every_ms)
        };
        now.0.saturating_sub(last.0) >= gap || now.0 < last.0
    }

    /// Whether opening Sovra should check straight away.
    pub fn due_at_startup(&self, now: Timestamp, last_checked: Option<Timestamp>) -> bool {
        last_checked.is_none_or(|last| {
            now.0.saturating_sub(last.0) >= self.startup_grace_ms || now.0 < last.0
        })
    }
}

/// `true` when `candidate` is a newer `X.Y.Z` than `current`. Anything that is not
/// a plain version is never newer, so a bad feed cannot loop or downgrade.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(candidate), Some(current)) => candidate > current,
        _ => false,
    }
}

fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.trim().trim_start_matches('v').split('.');
    let version = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    parts.next().is_none().then_some(version)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `minutes` after the epoch.
    fn at(minutes: i64) -> Timestamp {
        Timestamp(minutes * MINUTE_MS)
    }

    const HOUR: i64 = 60;

    #[test]
    fn checks_every_six_hours_with_a_small_spread() {
        let policy = CheckPolicy::default();
        assert!(policy.due(at(10 * HOUR), None, 0, 500));
        assert!(!policy.due(at(6 * HOUR - 6), Some(at(0)), 0, 0));
        assert!(policy.due(at(6 * HOUR), Some(at(0)), 0, 0));
        // The spread delays by at most a tenth of the gap (36 minutes).
        assert!(!policy.due(at(6 * HOUR + 30), Some(at(0)), 0, 1000));
        assert!(policy.due(at(6 * HOUR + 36), Some(at(0)), 0, 1000));
    }

    #[test]
    fn failures_retry_sooner_and_back_off_to_the_normal_gap() {
        let policy = CheckPolicy::default();
        assert!(!policy.due(at(4), Some(at(0)), 1, 0));
        assert!(policy.due(at(5), Some(at(0)), 1, 0));
        assert!(!policy.due(at(9), Some(at(0)), 2, 0));
        assert!(policy.due(at(10), Some(at(0)), 2, 0));
        // Never waits longer than the normal gap, however many failures.
        assert!(policy.due(at(6 * HOUR), Some(at(0)), 60, 0));
    }

    #[test]
    fn a_clock_set_backwards_checks_instead_of_waiting_forever() {
        let policy = CheckPolicy::default();
        assert!(policy.due(at(HOUR), Some(at(100 * HOUR)), 0, 0));
        assert!(policy.due_at_startup(at(HOUR), Some(at(100 * HOUR))));
    }

    #[test]
    fn startup_skips_the_check_only_right_after_another() {
        let policy = CheckPolicy::default();
        assert!(policy.due_at_startup(at(5 * HOUR), None));
        assert!(!policy.due_at_startup(at(5 * HOUR + 30), Some(at(5 * HOUR))));
        assert!(policy.due_at_startup(at(6 * HOUR), Some(at(5 * HOUR))));
    }

    #[test]
    fn only_plain_higher_versions_are_newer() {
        assert!(is_newer("0.11.0", "0.10.0"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(is_newer("v0.10.1", "0.10.0"));
        assert!(!is_newer("0.10.0", "0.10.0"));
        assert!(!is_newer("0.9.9", "0.10.0"));
        assert!(!is_newer("0.11.0-beta", "0.10.0"));
        assert!(!is_newer("0.11", "0.10.0"));
        assert!(!is_newer("", "0.10.0"));
    }

    #[test]
    fn summary_says_what_to_do_in_plain_words() {
        let mut state = UpdateState {
            current: "0.10.0".into(),
            ..UpdateState::default()
        };
        assert_eq!(state.summary(), "You have Sovra 0.10.0.");
        assert!(state.can_check());
        state.apply(&UpdateEvent::State(UpdateState {
            current: "0.10.0".into(),
            status: UpdateStatus::Ready {
                version: "0.11.0".into(),
            },
            last_checked: None,
        }));
        assert_eq!(state.ready_version(), Some("0.11.0"));
        assert!(!state.can_check());
        assert!(state.summary().contains("Restart Sovra"));
        state.apply(&UpdateEvent::QuitToInstall {
            version: "0.11.0".into(),
        });
        assert_eq!(state.ready_version(), Some("0.11.0"));
    }
}
