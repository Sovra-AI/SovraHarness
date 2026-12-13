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
use sovra_core::notifications::{NotificationAction, NotificationEvent, UPDATE_KEY};
use sovra_core::updates::{AppUpdater, CheckPolicy, CheckResult, UpdateCommand, UpdateEvent};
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
    std::fs::create_dir_all(feed).expect("feed folder");
    let assets: Vec<serde_json::Value> = versions
        .iter()
        .map(|version| {
            let bytes = package(version);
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
        feed.join(format!("releases.{CHANNEL}.json")),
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

fn updater(feed: &Path, install: VelopackLocatorConfig) -> VelopackUpdater {
    VelopackUpdater::located(Some(feed.display().to_string()), Some(install))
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
    let copy = updater(&feed, install(&root, "0.12.0"));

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
    let next_start = updater(&feed, install(&root, "0.12.0"));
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
    let copy = updater(&feed, install(&root, "0.12.0"));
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

#[test]
fn the_newest_copy_and_a_copy_that_was_never_installed_ask_nothing() {
    let temp = tempfile::tempdir().expect("temp dir");
    let feed = temp.path().join("feed");
    publish(&feed, &["0.12.0", "0.12.1"], &[]);
    let newest = updater(&feed, install(&temp.path().join("install"), "0.12.1"));
    assert_eq!(newest.check(), Ok(CheckResult::UpToDate));

    // A copy built from source has no install: it says why instead of failing later.
    let mut missing = install(&temp.path().join("other"), "0.12.0");
    missing.UpdateExePath = temp.path().join("other").join("absent");
    let unpacked = updater(&feed, missing);
    assert!(unpacked.availability().is_err());
    assert_eq!(unpacked.pending(), None);
    assert!(unpacked.check().is_err());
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
                updater: Arc::new(updater(&feed, install(&root, "0.12.0"))),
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

    let item = session.wait_for(|event| match event {
        Event::Notifications(NotificationEvent::Inbox(inbox)) => inbox.get(UPDATE_KEY).cloned(),
        _ => None,
    });
    assert_eq!(item.title, "Sovra 0.12.1 is ready");
    assert!(!item.read);
    assert_eq!(
        item.action,
        Some(NotificationAction::InstallUpdate {
            version: "0.12.1".into()
        })
    );
    // The computer's own notification goes out once with it.
    session.wait_for(|event| match event {
        Event::Notifications(NotificationEvent::Alert(alert)) if alert.key == UPDATE_KEY => {
            Some(())
        }
        _ => None,
    });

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
