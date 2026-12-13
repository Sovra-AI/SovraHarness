//! The real Velopack library against a throwaway install and a local feed: what a
//! person's copy of Sovra does when a new version is published. Only the last step,
//! Velopack's own updater program swapping the app folder, is stood in for by a
//! script that records how it was asked to run (so these run on Unix only).

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use sha2::{Digest as _, Sha256};
use sovra_core::notifications::{
    Inbox, Notification, NotificationAction, NotificationEvent, UPDATE_KEY,
};
use sovra_core::updates::{
    AppUpdater, CheckPolicy, CheckResult, UpdateCommand, UpdateEvent, UpdateStatus,
};
use sovra_core::{AgentConfig, Command, Event};
use velopack::locator::VelopackLocatorConfig;

use super::VelopackUpdater;

const ID: &str = "SovraHarness";
const CHANNEL: &str = "sovra-test";

fn nuspec(version: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://schemas.microsoft.com/packaging/2010/07/nuspec.xsd">
  <metadata>
    <id>{ID}</id>
    <title>Sovra</title>
    <version>{version}</version>
    <mainExe>sovra</mainExe>
    <channel>{CHANNEL}</channel>
  </metadata>
</package>
"#
    )
}

/// A full package as `vpk pack` lays one out: the manifest and the app's files.
fn package(version: &str) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file(format!("{ID}.nuspec"), options)
        .expect("manifest entry");
    zip.write_all(nuspec(version).as_bytes()).expect("manifest");
    zip.start_file("lib/app/sovra", options).expect("app entry");
    zip.write_all(format!("sovra {version}").as_bytes())
        .expect("app bytes");
    // The real package carries Velopack's updater. This stand-in records the
    // arguments it was started with, which is how a first install is checked.
    let script = b"#!/bin/sh\nd=\"$(dirname \"$0\")\"\nprintf '%s\\n' \"$@\" > \"$d/apply-args.tmp\" && mv \"$d/apply-args.tmp\" \"$d/apply-args.txt\"\n";
    zip.start_file("lib/app/UpdateNix", options)
        .expect("linux updater entry");
    zip.write_all(script).expect("linux updater");
    zip.start_file("lib/app/UpdateMac", options)
        .expect("mac updater entry");
    zip.write_all(script).expect("mac updater");
    zip.finish().expect("package").into_inner()
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// Publishes `versions` into `feed` the way the release workflow does: the
/// packages and a `releases.<channel>.json` naming each one's size and hash.
/// `tampered` lists versions whose published hash does not match the file.
fn publish(feed: &Path, versions: &[&str], tampered: &[&str]) {
    publish_channel(feed, versions, tampered, CHANNEL);
}

fn publish_channel(feed: &Path, versions: &[&str], tampered: &[&str], channel: &str) {
    publish_built(feed, versions, tampered, channel, package);
}

fn publish_built(
    feed: &Path,
    versions: &[&str],
    tampered: &[&str],
    channel: &str,
    build: fn(&str) -> Vec<u8>,
) {
    std::fs::create_dir_all(feed).expect("feed folder");
    let assets: Vec<serde_json::Value> = versions
        .iter()
        .map(|version| {
            let bytes = build(version);
            let file = format!("{ID}-{version}-full.nupkg");
            std::fs::write(feed.join(&file), &bytes).expect("package written");
            let mut sha256 = hex(Sha256::digest(&bytes).as_slice());
            if tampered.contains(version) {
                sha256 = "0".repeat(64);
            }
            serde_json::json!({
                "PackageId": ID,
                "Version": version,
                "Type": "Full",
                "FileName": file,
                "SHA1": "",
                "SHA256": sha256,
                "Size": bytes.len(),
                "NotesMarkdown": "",
                "NotesHtml": "",
            })
        })
        .collect();
    std::fs::write(
        feed.join(format!("releases.{channel}.json")),
        serde_json::to_vec(&serde_json::json!({ "Assets": assets })).expect("feed JSON"),
    )
    .expect("feed written");
}

/// An installed copy of `version` under `root`, with a stand-in for Velopack's
/// updater program that writes the arguments it was started with.
fn install(root: &Path, version: &str) -> VelopackLocatorConfig {
    use std::os::unix::fs::PermissionsExt as _;
    let current = root.join("current");
    std::fs::create_dir_all(&current).expect("app folder");
    std::fs::create_dir_all(root.join("packages")).expect("packages folder");
    std::fs::write(current.join("sq.version"), nuspec(version)).expect("manifest");
    let updater = root.join("UpdateMac");
    std::fs::write(
        &updater,
        "#!/bin/sh\nd=\"$(dirname \"$0\")\"\nprintf '%s\\n' \"$@\" > \"$d/apply-args.tmp\" && mv \"$d/apply-args.tmp\" \"$d/apply-args.txt\"\n",
    )
    .expect("updater stand-in");
    std::fs::set_permissions(&updater, std::fs::Permissions::from_mode(0o755))
        .expect("updater runs");
    VelopackLocatorConfig {
        RootAppDir: root.to_path_buf(),
        UpdateExePath: updater,
        PackagesDir: root.join("packages"),
        ManifestPath: current.join("sq.version"),
        CurrentBinaryDir: current,
        IsPortable: false,
    }
}

fn updater(feed: &Path, install: &VelopackLocatorConfig) -> VelopackUpdater {
    VelopackUpdater::located(Some(feed.display().to_string()), Some(install))
}

/// A process Velopack does not treat as installed. `stage` is empty until the
/// updater itself prepares it, and it is never the data directory.
fn portable(feed: &Path, stage: &Path) -> VelopackUpdater {
    VelopackUpdater::open(
        Some(feed.display().to_string()),
        None,
        Some(stage.to_path_buf()),
    )
}

/// The arguments the updater stand-in was started with, once it has run.
fn apply_arguments(root: &Path) -> Vec<String> {
    let path = root.join("apply-args.txt");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !path.exists() {
        assert!(Instant::now() < deadline, "the updater was never started");
        std::thread::yield_now();
    }
    std::fs::read_to_string(path)
        .expect("arguments")
        .lines()
        .map(str::to_owned)
        .collect()
}

fn after(arguments: &[String], flag: &str) -> Option<PathBuf> {
    arguments
        .iter()
        .position(|argument| argument == flag)
        .and_then(|index| arguments.get(index + 1))
        .map(PathBuf::from)
}

#[test]
fn a_published_version_is_found_downloaded_checked_and_handed_to_the_updater() {
    let temp = tempfile::tempdir().expect("temp dir");
    let feed = temp.path().join("feed");
    let root = temp.path().join("install");
    publish(&feed, &["0.12.0", "0.12.1"], &[]);
    let copy = updater(&feed, &install(&root, "0.12.0"));

    assert_eq!(copy.availability(), Ok(()));
    assert_eq!(copy.pending(), None);
    assert_eq!(
        copy.check(),
        Ok(CheckResult::Available {
            version: "0.12.1".into()
        })
    );
    let progress = std::sync::Mutex::new(Vec::new());
    copy.download("0.12.1", &|percent| {
        progress.lock().expect("progress").push(percent);
    })
    .expect("downloads and the hash matches");
    assert_eq!(progress.lock().expect("progress").last(), Some(&100));

    // Quitting before clicking keeps the download: the next start offers it
    // without asking the server again.
    let next_start = updater(&feed, &install(&root, "0.12.0"));
    assert_eq!(next_start.pending().as_deref(), Some("0.12.1"));

    next_start
        .install_on_exit("0.12.1")
        .expect("the updater starts");
    let arguments = apply_arguments(&root);
    assert_eq!(arguments.first().map(String::as_str), Some("apply"));
    // It waits for this process to close, so Sovra shuts down and saves first.
    assert_eq!(
        after(&arguments, "--waitPid"),
        Some(PathBuf::from(std::process::id().to_string()))
    );
    // It opens Sovra again afterwards, and never needs the person to answer.
    assert!(!arguments.iter().any(|argument| argument == "--norestart"));
    assert!(!arguments.iter().any(|argument| argument == "--silent"));
    assert_eq!(
        after(&arguments, "--package"),
        Some(
            root.join("packages")
                .join(format!("{ID}-0.12.1-full.nupkg"))
        )
    );
    // It replaces only the install folder.
    assert_eq!(after(&arguments, "--root"), Some(root));
}

#[test]
fn a_package_that_does_not_match_its_published_hash_is_never_installed() {
    let temp = tempfile::tempdir().expect("temp dir");
    let feed = temp.path().join("feed");
    let root = temp.path().join("install");
    publish(&feed, &["0.12.0", "0.12.2"], &["0.12.2"]);
    let copy = updater(&feed, &install(&root, "0.12.0"));
    assert_eq!(
        copy.check(),
        Ok(CheckResult::Available {
            version: "0.12.2".into()
        })
    );
    assert!(copy.download("0.12.2", &|_| {}).is_err());
    assert_eq!(copy.pending(), None);
    assert!(copy.install_on_exit("0.12.2").is_err());
    assert!(!root.join("apply-args.txt").exists());
}

/// The whole path: a feed whose hash does not match is not installed, and the
/// bell does not keep an install control for that package.
#[test]
fn a_tampered_release_is_refused_and_offers_no_install() {
    let temp = tempfile::tempdir().expect("temp dir");
    let feed = temp.path().join("feed");
    let root = temp.path().join("install");
    let data = temp.path().join("data");
    publish(&feed, &["0.12.0", "0.12.2"], &["0.12.2"]);
    std::fs::create_dir_all(&data).expect("data folder");
    std::fs::write(data.join("my-notes.txt"), "kept").expect("a person's file");

    let client = sovra_runtime::start_with_services(
        "0.12.0",
        AgentConfig::default(),
        sovra_runtime::RuntimeServices {
            notifications: Some(data.join("notifications")),
            updates: Some(sovra_runtime::UpdatesConfig {
                updater: Arc::new(updater(&feed, &install(&root, "0.12.0"))),
                directory: data.join("updates"),
                policy: CheckPolicy::default(),
                startup_delay: Duration::ZERO,
            }),
            ..sovra_runtime::RuntimeServices::default()
        },
    )
    .expect("runtime starts");
    let incoming = client.events();
    let (sender, events) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(event) = incoming.recv_blocking() {
            if sender.send(event).is_err() {
                break;
            }
        }
    });
    let session = Session {
        client: Some(client),
        events,
    };

    let deadline = Instant::now() + Duration::from_secs(20);
    let mut failed = false;
    let mut install_offered_after_failure = false;
    while Instant::now() < deadline && !failed {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let event = session
            .events
            .recv_timeout(remaining)
            .expect("the bad package is refused");
        match event {
            Event::Updates(UpdateEvent::QuitToInstall { .. }) => {
                panic!("a package with the wrong hash must not be handed to the updater")
            }
            Event::Updates(UpdateEvent::State(state))
                if matches!(state.status, UpdateStatus::Failed { .. }) =>
            {
                let summary = state.summary();
                assert!(summary.contains("Couldn't"), "{summary}");
                assert!(!summary.to_lowercase().contains("sha"), "{summary}");
                failed = true;
            }
            _ => {}
        }
    }
    assert!(failed, "the check says the download failed, in plain words");
    let settle = Instant::now() + Duration::from_secs(5);
    let mut cleared = false;
    while Instant::now() < settle && !cleared {
        let remaining = settle.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match session.events.recv_timeout(remaining) {
            Ok(Event::Updates(UpdateEvent::QuitToInstall { .. })) => {
                panic!("a refused package must not be installed")
            }
            Ok(Event::Notifications(NotificationEvent::Inbox(inbox))) => {
                install_offered_after_failure = single_release(&inbox).is_some_and(|item| {
                    matches!(item.action, Some(NotificationAction::InstallUpdate { .. }))
                });
                cleared = !install_offered_after_failure;
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    assert!(
        cleared && !install_offered_after_failure,
        "the bell must not offer to install a package whose hash did not match"
    );
    session
        .client
        .as_ref()
        .expect("running")
        .send(Command::Updates(UpdateCommand::Install))
        .expect("command accepted");
    let after_click = Instant::now() + Duration::from_millis(400);
    while Instant::now() < after_click {
        let remaining = after_click.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match session.events.recv_timeout(remaining) {
            Ok(Event::Updates(UpdateEvent::QuitToInstall { .. })) => {
                panic!("install after a bad hash must not hand off")
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    assert!(!root.join("apply-args.txt").exists());
    assert_eq!(
        std::fs::read_to_string(data.join("my-notes.txt")).expect("still there"),
        "kept"
    );
}

#[test]
fn the_newest_installed_copy_is_current_and_an_uninstalled_copy_still_sees_the_feed() {
    let temp = tempfile::tempdir().expect("temp dir");
    let feed = temp.path().join("feed");
    publish(&feed, &["0.12.0", "0.12.1"], &[]);
    let newest = updater(&feed, &install(&temp.path().join("install"), "0.12.1"));
    assert_eq!(newest.check(), Ok(CheckResult::UpToDate));

    // No updater program and no install root: the feed is still read.
    let mut missing = install(&temp.path().join("other"), "0.12.0");
    missing.UpdateExePath = temp.path().join("other").join("absent");
    let unpacked = updater(&feed, &missing);
    assert_eq!(unpacked.availability(), Ok(()));
    assert_eq!(unpacked.pending(), None);
    assert_eq!(
        unpacked.check(),
        Ok(CheckResult::Available {
            version: "0.12.1".into()
        })
    );
}

/// Events from a running runtime, waited on with a deadline.
struct Session {
    client: Option<sovra_runtime::Client>,
    events: mpsc::Receiver<Event>,
}

impl Session {
    fn wait_for<T>(&self, pick: impl Fn(&Event) -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "the expected event never came");
            if let Ok(event) = self.events.recv_timeout(remaining)
                && let Some(found) = pick(&event)
            {
                return found;
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(client) = self.client.take() {
            let _ = client.shutdown_blocking();
        }
    }
}

/// The whole path without the window: the runtime's own updater finds the new
/// version, the bell gets one "ready" item with one button, that button's command
/// hands over to the updater and tells the window to close the normal way, and
/// the person's data folder is nowhere near what the updater replaces.
#[test]
fn a_new_version_becomes_one_notification_and_one_click_installs_it() {
    let temp = tempfile::tempdir().expect("temp dir");
    let feed = temp.path().join("feed");
    let root = temp.path().join("install");
    let data = temp.path().join("data");
    publish(&feed, &["0.12.0", "0.12.1"], &[]);
    std::fs::create_dir_all(&data).expect("data folder");
    std::fs::write(data.join("my-notes.txt"), "kept").expect("a person's file");

    let client = sovra_runtime::start_with_services(
        "0.12.0",
        AgentConfig::default(),
        sovra_runtime::RuntimeServices {
            notifications: Some(data.join("notifications")),
            updates: Some(sovra_runtime::UpdatesConfig {
                updater: Arc::new(updater(&feed, &install(&root, "0.12.0"))),
                directory: data.join("updates"),
                policy: CheckPolicy::default(),
                startup_delay: Duration::ZERO,
            }),
            ..sovra_runtime::RuntimeServices::default()
        },
    )
    .expect("runtime starts");
    let incoming = client.events();
    let (sender, events) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(event) = incoming.recv_blocking() {
            if sender.send(event).is_err() {
                break;
            }
        }
    });
    let session = Session {
        client: Some(client),
        events,
    };

    let (item, alerts) = release_while_downloading(&session);
    assert_release(&item, "0.12.1");
    assert_eq!(
        alerts, 1,
        "the same release is not raised again when it is ready"
    );

    // The one button.
    session
        .client
        .as_ref()
        .expect("running")
        .send(Command::Updates(UpdateCommand::Install))
        .expect("command accepted");
    let version = session.wait_for(|event| match event {
        Event::Updates(UpdateEvent::QuitToInstall { version }) => Some(version.clone()),
        _ => None,
    });
    assert_eq!(version, "0.12.1");
    let arguments = apply_arguments(&root);
    assert!(after(&arguments, "--waitPid").is_some());
    let replaced = after(&arguments, "--root").expect("the install folder");
    assert!(
        !data.starts_with(&replaced) && !replaced.starts_with(&data),
        "the updater's folder {replaced:?} must not hold the data folder {data:?}"
    );
    assert_eq!(
        std::fs::read_to_string(data.join("my-notes.txt")).expect("still there"),
        "kept"
    );
    // The notification list was saved in the data folder, so it outlives the restart.
    assert!(data.join("notifications").join("inbox.json").exists());
}

/// Starts the real runtime against a local feed with no Velopack install root.
fn uninstalled_session(temp: &Path, version: &str) -> (Session, PathBuf, PathBuf) {
    let feed = temp.join("feed");
    let stage = temp.join("install");
    let data = temp.join("data");
    publish_channel(&feed, &["0.12.0", "0.12.1"], &[], super::packaged_channel());
    assert!(
        !stage.exists(),
        "the process must not already sit in an install layout"
    );
    std::fs::create_dir_all(&data).expect("data folder");
    let marker = b"kept-across-update\n";
    std::fs::write(data.join("marker.bin"), marker).expect("marker");

    let client = sovra_runtime::start_with_services(
        version,
        AgentConfig::default(),
        sovra_runtime::RuntimeServices {
            notifications: Some(data.join("notifications")),
            updates: Some(sovra_runtime::UpdatesConfig {
                updater: Arc::new(portable(&feed, &stage)),
                directory: data.join("updates"),
                policy: CheckPolicy::default(),
                startup_delay: Duration::ZERO,
            }),
            ..sovra_runtime::RuntimeServices::default()
        },
    )
    .expect("runtime starts");
    let incoming = client.events();
    let (sender, events) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(event) = incoming.recv_blocking() {
            if sender.send(event).is_err() {
                break;
            }
        }
    });
    (
        Session {
            client: Some(client),
            events,
        },
        stage,
        data,
    )
}

fn assert_release(item: &Notification, version: &str) {
    let words = format!("{} {}", item.title, item.body);
    assert!(
        words.contains("new version of Sovra is released"),
        "{words}"
    );
    assert!(words.contains(version), "{words}");
    assert_eq!(
        item.action,
        Some(NotificationAction::InstallUpdate {
            version: version.into(),
        })
    );
}

/// The inbox item posted from the downloading state, before the package is ready,
/// and how many times that release raised the computer's notification.
fn release_while_downloading(session: &Session) -> (Notification, usize) {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut saw_downloading = false;
    let mut item = None;
    let mut alerts = 0;
    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let event = session
            .events
            .recv_timeout(remaining)
            .expect("an update event arrives while the package downloads");
        match event {
            Event::Updates(UpdateEvent::State(state)) => match state.status {
                UpdateStatus::Downloading { .. } => saw_downloading = true,
                UpdateStatus::Ready { .. } => {
                    panic!("the release item must be posted before the download finishes")
                }
                _ => {}
            },
            Event::Notifications(NotificationEvent::Inbox(inbox)) => {
                if let Some(found) = single_release(&inbox) {
                    assert!(
                        saw_downloading,
                        "the item is posted because a newer version is already known"
                    );
                    item = Some(found);
                    break;
                }
            }
            Event::Notifications(NotificationEvent::Alert(alert)) if alert.key == UPDATE_KEY => {
                alerts += 1;
            }
            _ => {}
        }
    }
    let item = item.expect("one release item while the download is in progress");
    // The alert is sent just after the inbox. Count it, and keep going until the
    // package is ready without a second item or a second alert.
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut ready = false;
    while Instant::now() < deadline && !ready {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let event = session
            .events
            .recv_timeout(remaining)
            .expect("the download finishes");
        match event {
            Event::Updates(UpdateEvent::State(state))
                if matches!(state.status, UpdateStatus::Ready { .. }) =>
            {
                ready = true;
            }
            Event::Notifications(NotificationEvent::Alert(alert)) if alert.key == UPDATE_KEY => {
                alerts += 1;
            }
            Event::Notifications(NotificationEvent::Inbox(inbox)) => {
                let again = single_release(&inbox).expect("the release item stays");
                assert_eq!(again.title, item.title);
                assert_eq!(again.body, item.body);
                assert_eq!(again.key, item.key);
            }
            _ => {}
        }
    }
    assert!(ready, "the downloaded package becomes ready");
    assert_eq!(alerts, 1);
    (item, alerts)
}

fn single_release(inbox: &Inbox) -> Option<Notification> {
    let mut found = inbox
        .items()
        .iter()
        .filter(|item| item.key == UPDATE_KEY)
        .cloned();
    let item = found.next()?;
    assert!(found.next().is_none(), "exactly one update item");
    Some(item)
}

fn one_update_item(session: &Session) -> Notification {
    let inbox: Inbox = session.wait_for(|event| match event {
        Event::Notifications(NotificationEvent::Inbox(inbox))
            if inbox.get(UPDATE_KEY).is_some() =>
        {
            Some(inbox.clone())
        }
        _ => None,
    });
    let updates: Vec<_> = inbox
        .items()
        .iter()
        .filter(|item| item.key == UPDATE_KEY)
        .collect();
    assert_eq!(updates.len(), 1, "exactly one update prompt");
    updates[0].clone()
}

#[test]
fn an_uninstalled_copy_hears_about_one_newer_version() {
    let temp = tempfile::tempdir().expect("temp dir");
    let (session, _stage, _data) = uninstalled_session(temp.path(), "0.12.0");
    let item = one_update_item(&session);
    assert_release(&item, "0.12.1");
    assert!(!item.read);
    assert_eq!(
        item.action,
        Some(NotificationAction::InstallUpdate {
            version: "0.12.1".into()
        })
    );
}

#[test]
fn an_uninstalled_copy_installs_with_one_click_and_keeps_data() {
    let temp = tempfile::tempdir().expect("temp dir");
    let (session, stage, data) = uninstalled_session(temp.path(), "0.12.0");
    let before = std::fs::read(data.join("marker.bin")).expect("marker");
    let _item = one_update_item(&session);

    session
        .client
        .as_ref()
        .expect("running")
        .send(Command::Updates(UpdateCommand::Install))
        .expect("command accepted");
    let version = session.wait_for(|event| match event {
        Event::Updates(UpdateEvent::QuitToInstall { version }) => Some(version.clone()),
        _ => None,
    });
    assert_eq!(version, "0.12.1");
    let arguments = apply_arguments(&stage);
    assert_eq!(arguments.first().map(String::as_str), Some("apply"));
    assert_eq!(
        after(&arguments, "--waitPid"),
        Some(PathBuf::from(std::process::id().to_string()))
    );
    let package = after(&arguments, "--package").expect("the package");
    assert!(
        package
            .file_name()
            .is_some_and(|name| name.to_string_lossy().contains("0.12.1")),
        "the updater applies 0.12.1, not another package ({package:?})"
    );
    let replaced = after(&arguments, "--root").expect("the install folder");
    assert_eq!(replaced, stage);
    assert!(
        !data.starts_with(&replaced) && !replaced.starts_with(&data),
        "the updater's folder {replaced:?} must not hold the data folder {data:?}"
    );
    assert_eq!(
        std::fs::read(data.join("marker.bin")).expect("marker still there"),
        before
    );
    assert!(data.join("notifications").join("inbox.json").exists());
}

/// The published Linux full package: `SovraHarness.nuspec` and
/// `lib/app/SovraHarness.AppImage`, and no updater binary. The `AppImage` is
/// larger than the cap that applies to `UpdateNix`, matching the real feed
/// (the 0.14.0 entry is about 150MB).
fn published_linux_package(version: &str) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file(format!("{ID}.nuspec"), options)
        .expect("manifest entry");
    zip.write_all(nuspec(version).as_bytes()).expect("manifest");
    zip.start_file(format!("lib/app/{ID}.AppImage"), options)
        .expect("appimage entry");
    // A real AppImage is the program. This stand-in is executable and, once
    // started, exits. The bytes after `exit` make it larger than UpdateNix's cap.
    let script = b"#!/bin/sh\nexit 0\n";
    zip.write_all(script).expect("appimage script");
    let chunk = vec![0_u8; 1024 * 1024];
    let chunk_len = u64::try_from(chunk.len()).expect("chunk");
    let mut left = super::MAX_UPDATER_BYTES + 1 - u64::try_from(script.len()).expect("script len");
    while left > 0 {
        let n = usize::try_from(std::cmp::min(left, chunk_len)).expect("chunk fits");
        zip.write_all(&chunk[..n]).expect("appimage bytes");
        left -= u64::try_from(n).expect("written");
    }
    zip.finish().expect("package").into_inner()
}

fn assert_published_linux_layout(bytes: &[u8]) {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("zip");
    let mut names = Vec::new();
    let mut appimage_size = 0_u64;
    for index in 0..archive.len() {
        let entry = archive.by_index(index).expect("entry");
        let name = entry.name().expect("entry name").as_ref().to_owned();
        if name.ends_with(".AppImage") {
            appimage_size = entry.size();
        }
        names.push(name);
    }
    assert!(
        !names.iter().any(|name| {
            name.contains("UpdateNix") || name.contains("UpdateMac") || name.contains("Update.exe")
        }),
        "the published Linux package has no updater binary: {names:?}"
    );
    assert_eq!(
        names,
        vec![format!("{ID}.nuspec"), format!("lib/app/{ID}.AppImage"),]
    );
    assert!(
        appimage_size > super::MAX_UPDATER_BYTES,
        "the AppImage is larger than the updater-binary cap ({appimage_size})"
    );
}

/// One Install of a source build against the published Linux layout places the
/// `AppImage` beside the data folder and launches it after this process quits.
#[test]
fn a_source_build_installs_the_published_linux_appimage_and_keeps_data() {
    let temp = tempfile::tempdir().expect("temp dir");
    let feed = temp.path().join("feed");
    let stage = temp.path().join("install");
    let data = temp.path().join("data");
    publish_built(
        &feed,
        &["0.12.0", "0.12.1"],
        &[],
        super::packaged_channel(),
        published_linux_package,
    );
    let packed = std::fs::read(feed.join(format!("{ID}-0.12.1-full.nupkg"))).expect("nupkg");
    assert_published_linux_layout(&packed);
    std::fs::create_dir_all(&data).expect("data folder");
    let marker = b"kept-across-update\n";
    std::fs::write(data.join("marker.bin"), marker).expect("marker");

    let client = sovra_runtime::start_with_services(
        "0.12.0",
        AgentConfig::default(),
        sovra_runtime::RuntimeServices {
            notifications: Some(data.join("notifications")),
            updates: Some(sovra_runtime::UpdatesConfig {
                updater: Arc::new(portable(&feed, &stage)),
                directory: data.join("updates"),
                policy: CheckPolicy::default(),
                startup_delay: Duration::ZERO,
            }),
            ..sovra_runtime::RuntimeServices::default()
        },
    )
    .expect("runtime starts");
    let incoming = client.events();
    let (sender, events) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(event) = incoming.recv_blocking() {
            if sender.send(event).is_err() {
                break;
            }
        }
    });
    let session = Session {
        client: Some(client),
        events,
    };
    let item = one_update_item(&session);
    assert_release(&item, "0.12.1");
    let before = std::fs::read(data.join("marker.bin")).expect("marker");

    session
        .client
        .as_ref()
        .expect("running")
        .send(Command::Updates(UpdateCommand::Install))
        .expect("command accepted");
    let version = session.wait_for(|event| match event {
        Event::Updates(UpdateEvent::QuitToInstall { version }) => Some(version.clone()),
        _ => None,
    });
    assert_eq!(version, "0.12.1");

    let placed = stage.join(format!("{ID}.AppImage"));
    assert!(
        placed.is_file(),
        "the AppImage is placed in the app folder beside the data folder"
    );
    assert!(
        std::fs::metadata(&placed).expect("placed").len() > super::MAX_UPDATER_BYTES,
        "a large AppImage is not skipped"
    );
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&placed)
            .expect("placed")
            .permissions()
            .mode();
        assert_ne!(mode & 0o111, 0, "the AppImage can be launched");
    }
    let mut header = [0_u8; 10];
    std::io::Read::read_exact(
        &mut std::fs::File::open(&placed).expect("open"),
        &mut header,
    )
    .expect("header");
    assert_eq!(&header, b"#!/bin/sh\n");
    assert!(!data.join(format!("{ID}.AppImage")).exists());
    assert!(!stage.join("UpdateNix").exists());
    assert!(
        !data.starts_with(&stage) && !stage.starts_with(&data),
        "the app folder {stage:?} must not hold the data folder {data:?}"
    );
    assert_eq!(
        std::fs::read(data.join("marker.bin")).expect("marker still there"),
        before
    );
    assert!(data.join("notifications").join("inbox.json").exists());
    let launcher = appimage_launcher_pid(&placed);
    let _ = std::process::Command::new("kill")
        .arg(launcher.to_string())
        .status();
}

/// The process that waits for this one to exit and then execs `appimage`.
/// Linux lists it under `/proc`. The macOS test runner has no `/proc`, so the
/// same command line is read from `ps` there.
fn appimage_launcher_pid(appimage: &Path) -> u32 {
    use std::os::unix::ffi::OsStrExt as _;
    let needle = appimage.as_os_str().as_bytes();
    let pid = std::process::id().to_string();
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(id) = launcher_pid_in_proc(needle, pid.as_bytes())
            .or_else(|| launcher_pid_in_ps(needle, pid.as_bytes()))
        {
            return id;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("one Install did not launch {}", appimage.display());
}

fn command_is_launcher(command: &[u8], needle: &[u8], pid: &[u8]) -> bool {
    !needle.is_empty()
        && !pid.is_empty()
        && command.windows(needle.len()).any(|window| window == needle)
        && command.windows(pid.len()).any(|window| window == pid)
        && command.windows(4).any(|window| window == b"exec")
}

fn launcher_pid_in_proc(needle: &[u8], pid: &[u8]) -> Option<u32> {
    let entries = std::fs::read_dir("/proc").ok()?;
    for entry in entries.flatten() {
        let Ok(id) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(cmdline) = std::fs::read(entry.path().join("cmdline")) else {
            continue;
        };
        if command_is_launcher(&cmdline, needle, pid) {
            return Some(id);
        }
    }
    None
}

fn launcher_pid_in_ps(needle: &[u8], pid: &[u8]) -> Option<u32> {
    // `-ww` keeps the whole command. A narrow `ps` column hides the AppImage path.
    let output = std::process::Command::new("ps")
        .args(["-axww", "-o", "pid=,command="])
        .output()
        .ok()?;
    for line in output.stdout.split(|byte| *byte == b'\n') {
        if let Some(id) = launcher_pid_from_ps_line(line, needle, pid) {
            return Some(id);
        }
    }
    None
}

fn launcher_pid_from_ps_line(line: &[u8], needle: &[u8], pid: &[u8]) -> Option<u32> {
    let line = line.trim_ascii_start();
    let split = line.iter().position(|byte| byte.is_ascii_whitespace())?;
    let (id, command) = line.split_at(split);
    let id = std::str::from_utf8(id).ok()?.parse().ok()?;
    command_is_launcher(command, needle, pid).then_some(id)
}

#[test]
fn ps_line_identifies_the_appimage_launcher() {
    let line = b" 4242 sh -c while kill -0 \"$1\"; do sleep 0.2; done; exec \"$2\" sovra-appimage 99 /tmp/SovraHarness.AppImage";
    assert_eq!(
        launcher_pid_from_ps_line(line, b"/tmp/SovraHarness.AppImage", b"99"),
        Some(4242)
    );
    assert_eq!(
        launcher_pid_from_ps_line(line, b"/tmp/other.AppImage", b"99"),
        None
    );
}
