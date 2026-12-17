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
    /// When set, `download` waits until the other party arrives, so a test can
    /// see the in-progress state and send Install before the package is local.
    download_gate: Option<Arc<std::sync::Barrier>>,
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
        if let Some(gate) = &self.download_gate {
            gate.wait();
        }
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

/// One click while the package is still downloading: the command waits until
/// the download is checked, then there is exactly one handoff. The bell has
/// one release item the whole way, and the same words do not raise a second alert.
#[tokio::test]
async fn one_click_during_download_installs_that_one_release() {
    use sovra_core::notifications::{
        Derived, Deriver, Inbox, NotificationAction, NotificationCommand, Posted, UPDATE_KEY,
    };

    let directory = tempfile::tempdir().expect("temp dir");
    let gate = Arc::new(std::sync::Barrier::new(2));
    let fake = Arc::new(Fake {
        check: Mutex::new(vec![Ok(CheckResult::Available {
            version: "0.11.0".into(),
        })]),
        download_gate: Some(gate.clone()),
        ..Fake::default()
    });
    let (events, ui) = async_channel::unbounded();
    let runtime = UpdatesRuntime::start(
        Some(config(fake.clone(), directory.path())),
        "0.10.0",
        events,
        &tokio::runtime::Handle::current(),
    );
    let downloading = until(
        &ui,
        status_is(|s| matches!(s, UpdateStatus::Downloading { percent: 0, .. })),
    )
    .await;
    let mut deriver = Deriver::default();
    let mut inbox = Inbox::default();
    let derived = deriver.observe(&Event::Updates(downloading), Timestamp(1));
    let [Derived::Post(posted)] = derived.as_slice() else {
        panic!("one release item while downloading, got {derived:?}");
    };
    let words = format!("{} {}", posted.title, posted.body);
    assert!(
        words.contains("new version of Sovra is released"),
        "{words}"
    );
    assert!(words.contains("0.11.0"), "{words}");
    assert!(matches!(
        posted.action,
        Some(NotificationAction::InstallUpdate { .. })
    ));
    assert_eq!(inbox.post(posted.clone(), Timestamp(1)), Posted::Fresh);
    assert_eq!(
        inbox
            .items()
            .iter()
            .filter(|item| item.key == UPDATE_KEY)
            .count(),
        1
    );

    runtime.send(UpdateCommand::Install);
    tokio::task::spawn_blocking(move || gate.wait())
        .await
        .expect("download gate");

    let ready = until(&ui, status_is(|s| matches!(s, UpdateStatus::Ready { .. }))).await;
    let again = deriver.observe(&Event::Updates(ready), Timestamp(2));
    let [Derived::Post(again)] = again.as_slice() else {
        panic!("the same item once it is ready, got {again:?}");
    };
    assert_eq!(inbox.post(again.clone(), Timestamp(2)), Posted::Unchanged);
    assert_eq!(inbox.get(UPDATE_KEY).map(|item| item.count), Some(1));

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

    assert!(inbox.apply(
        &NotificationCommand::Dismiss {
            key: UPDATE_KEY.into(),
        },
        Timestamp(3),
    ));
    assert_eq!(inbox.post(again.clone(), Timestamp(4)), Posted::Unchanged);
    assert!(inbox.get(UPDATE_KEY).is_none());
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
    let failed = until(&ui, status_is(|s| matches!(s, UpdateStatus::Failed { .. }))).await;
    let derived = sovra_core::notifications::Deriver::default()
        .observe(&Event::Updates(failed), Timestamp(1));
    assert!(
        !offers_install(&derived),
        "a package that failed its check offers no install control"
    );
    assert!(derived.iter().any(|item| {
        matches!(item, sovra_core::notifications::Derived::Retract(key) if key == sovra_core::notifications::UPDATE_KEY)
    }));
    // Install without a checked package does nothing but answer.
    runtime.send(UpdateCommand::Install);
    let answered = until(&ui, status_is(|s| matches!(s, UpdateStatus::Failed { .. }))).await;
    let UpdateEvent::State(state) = &answered else {
        unreachable!()
    };
    assert!(state.summary().contains("Couldn't"));
    assert!(state.installable_version().is_none());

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

/// The shipped check and the inbox: a version that is not a newer `X.Y.Z`, a
/// dismissed prompt, and a failed check never leave an install action.
#[tokio::test]
async fn versions_that_are_not_newer_or_a_failed_check_offer_no_install() {
    use sovra_core::notifications::{
        Derived, Deriver, Inbox, NotificationAction, NotificationCommand, Posted, UPDATE_KEY,
    };

    for version in ["0.10.0", "0.9.9", "0.11.0-beta", "0.11"] {
        let directory = tempfile::tempdir().expect("temp dir");
        let fake = Arc::new(Fake {
            check: Mutex::new(vec![Ok(CheckResult::Available {
                version: version.into(),
            })]),
            ..Fake::default()
        });
        let (events, ui) = async_channel::unbounded();
        let _runtime = UpdatesRuntime::start(
            Some(config(fake, directory.path())),
            "0.10.0",
            events,
            &tokio::runtime::Handle::current(),
        );
        let event = until(&ui, status_is(|s| matches!(s, UpdateStatus::UpToDate))).await;
        let UpdateEvent::State(state) = &event else {
            unreachable!()
        };
        assert!(state.ready_version().is_none(), "{version}");
        let derived = Deriver::default().observe(&Event::Updates(event), Timestamp(1));
        assert!(
            !offers_install(&derived),
            "{version} must not offer an install"
        );
        let mut inbox = Inbox::default();
        apply_derived(&mut inbox, derived, Timestamp(1));
        assert!(inbox.get(UPDATE_KEY).is_none(), "{version}");
    }

    let directory = tempfile::tempdir().expect("temp dir");
    let fake = Arc::new(Fake {
        check: Mutex::new(vec![Err(UpdateError("dns failure".into()))]),
        ..Fake::default()
    });
    let (events, ui) = async_channel::unbounded();
    let _runtime = UpdatesRuntime::start(
        Some(config(fake, directory.path())),
        "0.10.0",
        events,
        &tokio::runtime::Handle::current(),
    );
    let event = until(&ui, status_is(|s| matches!(s, UpdateStatus::Failed { .. }))).await;
    let UpdateEvent::State(state) = &event else {
        unreachable!()
    };
    assert!(state.ready_version().is_none());
    let summary = state.summary();
    assert!(
        summary.contains("Couldn't") && summary.contains("internet"),
        "plain language, got {summary}"
    );
    assert!(!summary.contains("dns"), "no technical detail: {summary}");
    let derived = Deriver::default().observe(&Event::Updates(event.clone()), Timestamp(2));
    assert!(!offers_install(&derived));
    let mut inbox = Inbox::default();
    apply_derived(&mut inbox, derived, Timestamp(2));
    assert!(inbox.get(UPDATE_KEY).is_none());

    // The same ready words, once dismissed, do not come back.
    let mut deriver = Deriver::default();
    let ready = Event::Updates(UpdateEvent::State(UpdateState {
        current: "0.10.0".into(),
        status: UpdateStatus::Ready {
            version: "0.11.0".into(),
        },
        last_checked: None,
    }));
    let derived = deriver.observe(&ready, Timestamp(3));
    let Derived::Post(posted) = derived
        .first()
        .cloned()
        .expect("the ready version is one prompt")
    else {
        panic!("expected a post");
    };
    assert!(matches!(
        posted.action,
        Some(NotificationAction::InstallUpdate { .. })
    ));
    let words = format!("{} {}", posted.title, posted.body);
    assert!(
        words.contains("new version of Sovra is released"),
        "{words}"
    );
    assert!(words.contains("0.11.0"), "{words}");
    let mut inbox = Inbox::default();
    assert_eq!(inbox.post(posted.clone(), Timestamp(3)), Posted::Fresh);
    assert!(inbox.apply(
        &NotificationCommand::Dismiss {
            key: UPDATE_KEY.into(),
        },
        Timestamp(4),
    ));
    assert_eq!(inbox.post(posted, Timestamp(5)), Posted::Unchanged);
    assert!(inbox.get(UPDATE_KEY).is_none());
}

fn offers_install(derived: &[sovra_core::notifications::Derived]) -> bool {
    use sovra_core::notifications::{Derived, NotificationAction};
    derived.iter().any(|item| {
        matches!(
            item,
            Derived::Post(note)
                if matches!(note.action, Some(NotificationAction::InstallUpdate { .. }))
        )
    })
}

fn apply_derived(
    inbox: &mut sovra_core::notifications::Inbox,
    derived: Vec<sovra_core::notifications::Derived>,
    now: Timestamp,
) {
    use sovra_core::notifications::Derived;
    for item in derived {
        match item {
            Derived::Post(note) => {
                inbox.post(note, now);
            }
            Derived::Read(_) => {}
            Derived::Retract(key) => {
                inbox.retract(&key);
            }
        }
    }
}
