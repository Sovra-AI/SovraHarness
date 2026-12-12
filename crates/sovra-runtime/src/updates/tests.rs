use std::sync::Mutex;

use sovra_core::updates::UpdateError;

use super::*;

/// A scripted installer: what each call answers, and what was asked of it.
#[derive(Debug, Default)]
struct Fake {
    unavailable: Option<String>,
    pending: Option<String>,
    check: Mutex<Vec<Result<CheckResult, UpdateError>>>,
    download_fails: bool,
    install_fails: bool,
    calls: Mutex<Vec<String>>,
}

impl Fake {
    fn calls(&self) -> Vec<String> {
        self.calls.lock().expect("calls lock").clone()
    }
    fn log(&self, call: impl Into<String>) {
        self.calls.lock().expect("calls lock").push(call.into());
    }
}

impl AppUpdater for Fake {
    fn availability(&self) -> Result<(), String> {
        self.unavailable.clone().map_or(Ok(()), Err)
    }
    fn pending(&self) -> Option<String> {
        self.pending.clone()
    }
    fn check(&self) -> Result<CheckResult, UpdateError> {
        self.log("check");
        let mut answers = self.check.lock().expect("check lock");
        if answers.is_empty() {
            Ok(CheckResult::UpToDate)
        } else {
            answers.remove(0)
        }
    }
    fn download(
        &self,
        version: &str,
        progress: &(dyn Fn(u8) + Send + Sync),
    ) -> Result<(), UpdateError> {
        self.log(format!("download {version}"));
        for percent in [0, 25, 50, 75, 100] {
            progress(percent);
        }
        if self.download_fails {
            Err(UpdateError("hash mismatch".into()))
        } else {
            Ok(())
        }
    }
    fn install_on_exit(&self, version: &str) -> Result<(), UpdateError> {
        self.log(format!("install {version}"));
        if self.install_fails {
            Err(UpdateError("updater missing".into()))
        } else {
            Ok(())
        }
    }
}

fn config(fake: Arc<Fake>, directory: &std::path::Path) -> UpdatesConfig {
    UpdatesConfig {
        updater: fake,
        directory: directory.join("updates"),
        policy: CheckPolicy::default(),
        startup_delay: Duration::ZERO,
    }
}

async fn until(events: &Receiver<Event>, done: impl Fn(&UpdateEvent) -> bool) -> UpdateEvent {
    loop {
        let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .expect("an update event arrives in time")
            .expect("events open");
        if let Event::Updates(event) = event
            && done(&event)
        {
            return event;
        }
    }
}

fn status_is(want: fn(&UpdateStatus) -> bool) -> impl Fn(&UpdateEvent) -> bool {
    move |event| matches!(event, UpdateEvent::State(state) if want(&state.status))
}

#[tokio::test]
async fn a_new_version_is_checked_downloaded_offered_and_installed_on_one_click() {
    let directory = tempfile::tempdir().expect("temp dir");
    let fake = Arc::new(Fake {
        check: Mutex::new(vec![Ok(CheckResult::Available {
            version: "0.11.0".into(),
        })]),
        ..Fake::default()
    });
    let (events, ui) = async_channel::unbounded();
    let runtime = UpdatesRuntime::start(
        Some(config(fake.clone(), directory.path())),
        "0.10.0",
        events,
        &tokio::runtime::Handle::current(),
    );
    until(
        &ui,
        status_is(|s| matches!(s, UpdateStatus::Downloading { .. })),
    )
    .await;
    let ready = until(&ui, status_is(|s| matches!(s, UpdateStatus::Ready { .. }))).await;
    let UpdateEvent::State(state) = ready else {
        unreachable!()
    };
    assert_eq!(state.ready_version(), Some("0.11.0"));
    assert!(state.last_checked.is_some());
    assert_eq!(runtime.reader().borrow().ready_version(), Some("0.11.0"));

    runtime.send(UpdateCommand::Install);
    let quit = until(&ui, |event| {
        matches!(event, UpdateEvent::QuitToInstall { .. })
    })
    .await;
    assert_eq!(
        quit,
        UpdateEvent::QuitToInstall {
            version: "0.11.0".into()
        }
    );
    assert_eq!(
        fake.calls(),
        vec!["check", "download 0.11.0", "install 0.11.0"]
    );
    // The time of the check survives a restart, so reopening does not ask again at once.
    let saved = load(&directory.path().join("updates")).await;
    assert!(saved.last_checked.is_some());
}

#[tokio::test]
async fn a_download_from_an_earlier_run_is_offered_without_asking_the_server() {
    let directory = tempfile::tempdir().expect("temp dir");
    let fake = Arc::new(Fake {
        pending: Some("0.11.0".into()),
        ..Fake::default()
    });
    let (events, ui) = async_channel::unbounded();
    let _runtime = UpdatesRuntime::start(
        Some(config(fake.clone(), directory.path())),
        "0.10.0",
        events,
        &tokio::runtime::Handle::current(),
    );
    until(&ui, status_is(|s| matches!(s, UpdateStatus::Ready { .. }))).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(fake.calls(), Vec::<String>::new(), "no check");
}

#[tokio::test]
async fn failures_say_so_plainly_and_a_manual_check_tries_again() {
    let directory = tempfile::tempdir().expect("temp dir");
    let fake = Arc::new(Fake {
        check: Mutex::new(vec![
            Err(UpdateError("dns failure".into())),
            Ok(CheckResult::UpToDate),
        ]),
        ..Fake::default()
    });
    let (events, ui) = async_channel::unbounded();
    let runtime = UpdatesRuntime::start(
        Some(config(fake.clone(), directory.path())),
        "0.10.0",
        events,
        &tokio::runtime::Handle::current(),
    );
    let failed = until(&ui, status_is(|s| matches!(s, UpdateStatus::Failed { .. }))).await;
    let UpdateEvent::State(state) = failed else {
        unreachable!()
    };
    assert!(state.summary().contains("internet"));
    assert!(!state.summary().contains("dns"), "no technical detail");
    runtime.send(UpdateCommand::CheckNow);
    until(&ui, status_is(|s| matches!(s, UpdateStatus::UpToDate))).await;
}

#[tokio::test]
async fn a_bad_download_or_installer_never_leaves_a_dead_button() {
    let directory = tempfile::tempdir().expect("temp dir");
    let fake = Arc::new(Fake {
        check: Mutex::new(vec![Ok(CheckResult::Available {
            version: "0.11.0".into(),
        })]),
        download_fails: true,
        ..Fake::default()
    });
    let (events, ui) = async_channel::unbounded();
    let runtime = UpdatesRuntime::start(
        Some(config(fake, directory.path())),
        "0.10.0",
        events,
        &tokio::runtime::Handle::current(),
    );
    until(&ui, status_is(|s| matches!(s, UpdateStatus::Failed { .. }))).await;
    // Install without a ready version does nothing but answer.
    runtime.send(UpdateCommand::Install);
    until(&ui, status_is(|s| matches!(s, UpdateStatus::Failed { .. }))).await;

    let fake = Arc::new(Fake {
        pending: Some("0.11.0".into()),
        install_fails: true,
        ..Fake::default()
    });
    let (events, ui) = async_channel::unbounded();
    let runtime = UpdatesRuntime::start(
        Some(config(fake, directory.path())),
        "0.10.0",
        events,
        &tokio::runtime::Handle::current(),
    );
    until(&ui, status_is(|s| matches!(s, UpdateStatus::Ready { .. }))).await;
    runtime.send(UpdateCommand::Install);
    until(
        &ui,
        status_is(|s| matches!(s, UpdateStatus::Installing { .. })),
    )
    .await;
    until(&ui, status_is(|s| matches!(s, UpdateStatus::Ready { .. }))).await;
}

#[tokio::test]
async fn an_older_or_same_version_on_the_feed_is_never_offered() {
    let directory = tempfile::tempdir().expect("temp dir");
    let fake = Arc::new(Fake {
        check: Mutex::new(vec![Ok(CheckResult::Available {
            version: "0.9.0".into(),
        })]),
        ..Fake::default()
    });
    let (events, ui) = async_channel::unbounded();
    let _runtime = UpdatesRuntime::start(
        Some(config(fake.clone(), directory.path())),
        "0.10.0",
        events,
        &tokio::runtime::Handle::current(),
    );
    until(&ui, status_is(|s| matches!(s, UpdateStatus::UpToDate))).await;
    assert_eq!(fake.calls(), vec!["check"]);
}

#[tokio::test]
async fn a_copy_that_cannot_update_says_why() {
    let directory = tempfile::tempdir().expect("temp dir");
    let fake = Arc::new(Fake {
        unavailable: Some("Built from source.".into()),
        ..Fake::default()
    });
    let (events, ui) = async_channel::unbounded();
    let runtime = UpdatesRuntime::start(
        Some(config(fake.clone(), directory.path())),
        "0.10.0",
        events,
        &tokio::runtime::Handle::current(),
    );
    until(
        &ui,
        status_is(|s| matches!(s, UpdateStatus::Unavailable { .. })),
    )
    .await;
    runtime.send(UpdateCommand::CheckNow);
    until(
        &ui,
        status_is(|s| matches!(s, UpdateStatus::Unavailable { .. })),
    )
    .await;
    assert_eq!(fake.calls(), Vec::<String>::new());

    let (events, ui) = async_channel::unbounded();
    let none = UpdatesRuntime::start(None, "0.10.0", events, &tokio::runtime::Handle::current());
    // Nothing to announce without an updater, but asking gets the reason.
    none.send(UpdateCommand::CheckNow);
    until(
        &ui,
        status_is(|s| matches!(s, UpdateStatus::Unavailable { .. })),
    )
    .await;
}
