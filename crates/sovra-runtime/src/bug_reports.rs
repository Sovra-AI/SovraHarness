//! A single bounded local crash record and a rate-limited GitHub outbox.

use std::fs::{File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sovra_core::bug_reports::{BugReportBanner, BugReportState, CrashReport, REPOSITORY};
use sovra_core::github::{GitHubConnector, GitHubError, GitHubRequest, RepoName, SearchKind};

const PENDING: &str = "pending.json";
const SETTINGS: &str = "settings.json";
const MAX_BYTES: u64 = 4096;
const MAX_ATTEMPTS: u8 = 3;
const HOUR: u64 = Duration::from_hours(1).as_secs();
const MANUAL_FALLBACK: &str = "Sovra couldn't report this crash automatically. You can review the details and report it on GitHub.";

#[derive(Clone, Debug)]
pub struct BugReportStorage(Arc<Storage>);

#[derive(Debug)]
struct Storage {
    directory: PathBuf,
    pending: Mutex<()>,
    _profile_lock: File,
}

impl BugReportStorage {
    fn open(directory: PathBuf) -> io::Result<Self> {
        std::fs::create_dir_all(&directory)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join("reporter.lock"))?;
        lock.try_lock()?;
        Ok(Self(Arc::new(Storage {
            directory,
            pending: Mutex::new(()),
            _profile_lock: lock,
        })))
    }

    /// Register only for the desktop process. The crash path writes one short
    /// record and leaves all network, credentials and UI to the regular runtime.
    pub fn install(directory: PathBuf, version: &'static str) -> io::Result<Self> {
        let storage = Self::open(directory)?;
        let capture = storage.clone();
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let (file, line) = info.location().map_or(("", 0), |at| (at.file(), at.line()));
            let report = CrashReport::new(
                version,
                std::env::consts::OS,
                std::env::consts::ARCH,
                file,
                line,
            );
            // If another thread was saving or acknowledging a crash, let it
            // finish without making the panicking thread wait on its lock.
            if let Ok(_guard) = capture.0.pending.try_lock() {
                let old = read::<CrashReport>(&capture.0.directory, PENDING);
                // A secondary failure without a source should not erase a useful report.
                if report.fingerprint().is_some()
                    || old
                        .ok()
                        .flatten()
                        .is_none_or(|report| report.fingerprint().is_none())
                {
                    let _ = write(&capture.0.directory, PENDING, &report);
                }
            }
            previous(info);
        }));
        Ok(storage)
    }

    async fn load(&self) -> io::Result<Saved> {
        let storage = self.clone();
        on_disk(move || Ok(read(&storage.0.directory, SETTINGS)?.unwrap_or_default())).await
    }

    async fn save(&self, saved: Saved) -> io::Result<()> {
        let storage = self.clone();
        on_disk(move || write(&storage.0.directory, SETTINGS, &saved)).await
    }

    async fn pending(&self) -> io::Result<Option<CrashReport>> {
        let storage = self.clone();
        on_disk(move || {
            Ok(
                read::<CrashReport>(&storage.0.directory, PENDING)?
                    .and_then(CrashReport::validated),
            )
        })
        .await
    }

    async fn discard(&self, expected: CrashReport) -> io::Result<()> {
        let storage = self.clone();
        on_disk(move || {
            let _guard = storage
                .0
                .pending
                .lock()
                .map_err(|_| io::Error::other("crash record lock is unavailable"))?;
            if read::<CrashReport>(&storage.0.directory, PENDING)?.as_ref() == Some(&expected) {
                std::fs::remove_file(storage.0.directory.join(PENDING))?;
            }
            Ok(())
        })
        .await
    }
}

async fn on_disk<T: Send + 'static>(
    operation: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    tokio::task::spawn_blocking(operation)
        .await
        .map_err(io::Error::other)?
}

fn read<T: serde::de::DeserializeOwned>(directory: &Path, name: &str) -> io::Result<Option<T>> {
    let file = match File::open(directory.join(name)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "crash data exceeds its size limit",
        ));
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(io::Error::from)
}

fn write(directory: &Path, name: &str, value: &impl Serialize) -> io::Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    file.write_all(&serde_json::to_vec(value)?)?;
    file.as_file().sync_all()?;
    file.persist(directory.join(name))
        .map_err(|error| error.error)?;
    Ok(())
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Saved {
    account: Option<String>,
    last_attempt_at: u64,
    attempts: u8,
    fingerprint: Option<String>,
    issue: Option<u64>,
}

impl Saved {
    fn reserve(&mut self, fingerprint: String, now: u64) -> bool {
        let same = self.fingerprint.as_ref() == Some(&fingerprint);
        let prior_attempts = if same { self.attempts } else { 0 };
        let delay = HOUR * if prior_attempts >= 2 { 4 } else { 1 };
        if (same && self.issue.is_some())
            || prior_attempts >= MAX_ATTEMPTS
            || (self.last_attempt_at != 0 && now.saturating_sub(self.last_attempt_at) < delay)
        {
            return false;
        }
        self.fingerprint = Some(fingerprint);
        self.last_attempt_at = now;
        self.attempts = prior_attempts + 1;
        self.issue = None;
        true
    }
}

pub(crate) struct Reporter {
    storage: BugReportStorage,
    saved: Saved,
    view: BugReportState,
    show_receipt: bool,
}

impl Reporter {
    pub(crate) async fn load(storage: BugReportStorage) -> Self {
        let mut reporter = Self {
            storage,
            saved: Saved::default(),
            show_receipt: false,
            view: BugReportState {
                available: true,
                ..BugReportState::default()
            },
        };
        match reporter.storage.load().await {
            Ok(saved) => reporter.saved = saved,
            Err(_) => {
                reporter.view.notice = Some(
                    "Sovra couldn't read your bug reporting preference. Automatic reporting is off.",
                );
            }
        }
        reporter
    }

    pub(crate) async fn refresh(&mut self, login: Option<&str>, sending: bool) -> BugReportState {
        self.view.automatic = login.is_some_and(|name| self.saved.account.as_deref() == Some(name));
        match self.storage.pending().await {
            Ok(report) => self.view.pending = report,
            Err(_) => {
                self.view.notice = Some(
                    "Sovra couldn't read the saved crash details. You can still describe the problem on GitHub.",
                );
            }
        }
        self.view.banner = match &self.view.pending {
            Some(_) if sending && !self.view.automatic => BugReportBanner::Sending,
            Some(report)
                if !self.view.automatic
                    || report.fingerprint().is_none()
                    || self.view.notice == Some(MANUAL_FALLBACK) =>
            {
                BugReportBanner::Review
            }
            None if self.show_receipt => BugReportBanner::Posted,
            Some(_) | None => BugReportBanner::Hidden,
        };
        self.view.issue = self.saved.issue;
        self.view.clone()
    }

    pub(crate) async fn set_consent(&mut self, account: Option<String>) {
        let mut saved = self.saved.clone();
        saved.account = account;
        if self.storage.save(saved.clone()).await.is_ok() {
            self.saved = saved;
            self.view.notice = None;
        } else {
            // Fail closed for the rest of this run and make the disk failure visible.
            self.saved.account = None;
            self.view.notice = Some(
                "Sovra couldn't save this setting. Automatic reporting is off for this session.",
            );
        }
    }

    pub(crate) async fn discard(&mut self) {
        self.view.notice = None;
        self.show_receipt = false;
        if let Some(report) = self.view.pending.clone()
            && self.storage.discard(report).await.is_err()
        {
            self.view.notice = Some("Sovra couldn't remove the saved crash details.");
        }
    }

    pub(crate) async fn next(&mut self, requested: Option<&CrashReport>) -> Option<CrashReport> {
        let report = self.view.pending.clone()?;
        match requested {
            Some(requested) if requested == &report => {}
            None if self.view.automatic => {}
            Some(_) | None => return None,
        }
        let fingerprint = report.fingerprint()?;
        if self.saved.fingerprint.as_ref() == Some(&fingerprint) && self.saved.issue.is_some() {
            self.discard().await;
            return None;
        }
        if self.saved.fingerprint.as_ref() == Some(&fingerprint)
            && self.saved.attempts >= MAX_ATTEMPTS
        {
            self.view.notice = Some(MANUAL_FALLBACK);
            return None;
        }
        let mut saved = self.saved.clone();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        if !saved.reserve(fingerprint, now) {
            if requested.is_some() {
                self.view.notice = Some(MANUAL_FALLBACK);
            }
            return None;
        }
        // Reserve before the request, including across crashes and restarts.
        if self.storage.save(saved.clone()).await.is_err() {
            self.view.notice =
                Some("Sovra couldn't save the delivery state. Your crash details weren't sent.");
            return None;
        }
        self.saved = saved;
        self.show_receipt = false;
        self.view.notice = Some("Checking GitHub for this crash…");
        Some(report)
    }

    pub(crate) async fn finished(&mut self, report: CrashReport, result: Result<u64, GitHubError>) {
        match result {
            Ok(number) => {
                self.saved.issue = Some(number);
                self.view.notice = None;
                self.show_receipt = !self.view.automatic;
                if self.storage.save(self.saved.clone()).await.is_ok() {
                    let _ = self.storage.discard(report).await;
                }
            }
            Err(_) if !self.view.automatic || self.saved.attempts >= MAX_ATTEMPTS => {
                self.view.notice = Some(MANUAL_FALLBACK);
            }
            Err(_) => {
                self.view.notice = Some(
                    "GitHub couldn't accept this report yet. The details are saved for a later attempt.",
                );
            }
        }
    }
}

pub(crate) async fn deliver(
    connector: &dyn GitHubConnector,
    report: &CrashReport,
) -> Result<u64, GitHubError> {
    let unavailable = || GitHubError::Failed("GitHub did not confirm the crash report.".into());
    let fingerprint = report.fingerprint().ok_or_else(unavailable)?;
    let repo = RepoName::parse(REPOSITORY).map_err(GitHubError::Failed)?;
    let title = format!("Sovra internal error [{fingerprint}]");
    let found = connector
        .call(GitHubRequest::Search {
            query: format!("repo:{REPOSITORY} in:title {fingerprint}"),
            kind: SearchKind::Issues,
            limit: 10,
        })
        .await?;
    let results = found["results"].as_array().ok_or_else(unavailable)?;
    if let Some(number) = results.iter().find_map(|issue| {
        (issue["title"].as_str() == Some(title.as_str())
            && issue["repo"]
                .as_str()
                .is_some_and(|name| name.eq_ignore_ascii_case(REPOSITORY))
            && issue["pull_request"].as_bool() == Some(false))
        .then(|| issue["number"].as_u64().filter(|number| *number != 0))
        .flatten()
    }) {
        return Ok(number);
    }
    if found["incomplete"].as_bool() != Some(false) || found["total"].as_u64() != Some(0) {
        return Err(unavailable());
    }
    let issue = connector
        .call(GitHubRequest::CreateIssue {
            repo,
            title,
            body: report.issue_body(),
        })
        .await?;
    issue["number"]
        .as_u64()
        .filter(|number| *number != 0)
        .ok_or_else(unavailable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivery_stays_bounded_after_restarts_and_for_different_crashes() {
        let mut saved = Saved::default();
        assert!(saved.reserve("a".into(), 1));
        assert!(!saved.reserve("b".into(), HOUR));
        assert!(saved.reserve("a".into(), HOUR + 1));
        assert!(!saved.reserve("a".into(), 5 * HOUR));
        assert!(saved.reserve("a".into(), 5 * HOUR + 1));
        assert!(!saved.reserve("a".into(), 24 * HOUR));
        saved.issue = Some(2);
        assert!(!saved.reserve("a".into(), 48 * HOUR));
        assert!(saved.reserve("b".into(), 48 * HOUR));
    }

    #[tokio::test]
    async fn acknowledging_a_report_preserves_a_newer_crash() {
        let temp = tempfile::tempdir().unwrap();
        let storage = BugReportStorage::open(temp.path().to_owned()).unwrap();
        let report = |line| {
            CrashReport::new(
                "0.32.0",
                "linux",
                "x86_64",
                "crates/sovra-ui/src/shell.rs",
                line,
            )
        };
        write(temp.path(), PENDING, &report(2)).unwrap();
        storage.discard(report(1)).await.unwrap();
        assert_eq!(storage.pending().await.unwrap(), Some(report(2)));
        storage.discard(report(2)).await.unwrap();
        assert_eq!(storage.pending().await.unwrap(), None);
    }
}
