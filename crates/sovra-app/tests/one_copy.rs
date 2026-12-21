//! The real `sovra` program against a running copy on a temporary data folder.
//!
//! The running copy is a real runtime inside this test, because the program itself
//! needs a desktop to run in. Everything here is decided before a window would open,
//! so a regression that starts a second copy fails without a display.

#![allow(clippy::unwrap_used, reason = "process fixtures fail loudly")]
#![cfg(debug_assertions)] // Only a debug build may be pointed at another data folder.

use std::path::Path;
use std::process::{Command as Process, Output, Stdio};
use std::time::{Duration, Instant};

use sovra_core::residency::{PresenceCommand, PresenceEvent, WindowState};
use sovra_core::{AgentConfig, Command, Event};
use sovra_runtime::{Claim, Client, Ownership, RuntimeServices};

struct RunningCopy {
    client: Client,
    ownership: Ownership,
}

fn own(data: &Path) -> Ownership {
    match sovra_runtime::claim(&data.join("running")).unwrap() {
        Claim::Owner(ownership) => ownership,
        other => panic!("the folder is free: {other:?}"),
    }
}

fn start(data: &Path, window: WindowState) -> RunningCopy {
    let ownership = own(data);
    let client = sovra_runtime::start_with_services(
        "0.0.1",
        AgentConfig::default(),
        RuntimeServices {
            presence: Some(ownership.config("0.0.1", None)),
            ..RuntimeServices::default()
        },
    )
    .unwrap();
    client
        .send(Command::Presence(PresenceCommand::Window(window)))
        .unwrap();
    RunningCopy { client, ownership }
}

/// Runs the program to its end. Without a display: one that got as far as opening a
/// window fails there.
fn sovra(data: &Path, arguments: &[&str]) -> Output {
    Process::new(env!("CARGO_BIN_EXE_sovra"))
        .args(arguments)
        .env("SOVRA_DEV", "1")
        .env("SOVRA_DATA_DIR", data)
        .env("SOVRA_SECOND_DEVELOPMENT", "0")
        // Removing DISPLAY alone cannot prevent a native macOS dialog.
        .env("SOVRA_TEST_NO_DIALOG", "1")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn said(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

/// Nothing of a started Sovra may be in the folder: it writes its log first.
fn nothing_started(data: &Path) {
    assert!(!data.join("logs").exists(), "a second copy started");
}

#[test]
fn a_second_launch_shows_the_running_window_and_exits_well() {
    let data = tempfile::tempdir().unwrap();
    let running = start(data.path(), WindowState::Closed);
    let window = {
        let client = running.client.clone();
        std::thread::spawn(move || {
            let mut asked = 0;
            while let Ok(event) = client.events().recv_blocking() {
                match event {
                    Event::Presence(PresenceEvent::Show { request_id }) => {
                        asked += 1;
                        client
                            .send(Command::Presence(PresenceCommand::Shown {
                                request_id,
                                shown: true,
                            }))
                            .unwrap();
                    }
                    Event::Stopped => break,
                    _ => {}
                }
            }
            asked
        })
    };
    let second = sovra(data.path(), &[]);
    assert_eq!(second.status.code(), Some(0), "{second:?}");
    let words = said(&second);
    assert!(
        words.contains("Sovra 0.0.1 from"),
        "a different build is named: {words}"
    );
    let shown = sovra(data.path(), &["--show"]);
    assert_eq!(shown.status.code(), Some(0), "{shown:?}");
    nothing_started(data.path());
    running.client.shutdown_blocking().unwrap();
    assert_eq!(window.join().unwrap(), 2);
}

#[test]
fn status_prints_one_line_and_stop_agents_ends_the_running_copy() {
    let data = tempfile::tempdir().unwrap();
    let missing = sovra(data.path(), &["--status"]);
    assert_eq!(missing.status.code(), Some(1));
    assert_eq!(said(&missing), "Sovra is not running.\n");
    assert!(
        !data.path().join("running").exists(),
        "asking makes nothing"
    );

    let running = start(data.path(), WindowState::Closed);
    // Window updates cross the runtime channel asynchronously.
    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        let status = sovra(data.path(), &["--status"]);
        if !said(&status).starts_with("Sovra is starting.") || Instant::now() >= deadline {
            break status;
        }
    };
    assert_eq!(status.status.code(), Some(0), "{status:?}");
    assert_eq!(
        said(&status),
        "Sovra is running with its window closed. Nothing is running.\n"
    );

    // Nobody to ask, and no --yes: nothing stops.
    let unasked = sovra(data.path(), &["--stop-agents"]);
    assert_eq!(unasked.status.code(), Some(2), "{unasked:?}");
    assert_eq!(sovra(data.path(), &["--status"]).status.code(), Some(0));
    assert_eq!(
        sovra(data.path(), &["--stop-agents", "now"]).status.code(),
        Some(2)
    );

    let RunningCopy { client, ownership } = running;
    // As the program's own main does: wait for the runtime, then let the folder go.
    let process = std::thread::spawn(move || {
        let events = client.events();
        while events.recv_blocking().unwrap() != Event::Stopped {}
        client.shutdown_blocking().unwrap();
        drop(ownership);
    });
    let stopped = sovra(data.path(), &["--stop-agents", "--yes"]);
    assert_eq!(stopped.status.code(), Some(0), "{stopped:?}");
    assert!(said(&stopped).ends_with("Sovra has quit.\n"), "{stopped:?}");
    process.join().unwrap();
    assert_eq!(sovra(data.path(), &["--status"]).status.code(), Some(1));
    nothing_started(data.path());
}

#[test]
fn a_silent_copy_is_reported_and_no_second_one_starts() {
    let data = tempfile::tempdir().unwrap();
    // It has the folder and a window that never answers.
    let running = start(data.path(), WindowState::Open);
    // `SOVRA_TEST_NO_DIALOG` makes this process exit. A native dialog would
    // block in `output()` instead. A loaded machine can take longer than a
    // fixed 15s to reach that exit, so the clock is not the check.
    let second = sovra(data.path(), &[]);
    assert_eq!(second.status.code(), Some(3), "{second:?}");
    assert!(String::from_utf8_lossy(&second.stderr).contains("does not answer"));
    nothing_started(data.path());
    running.client.shutdown_blocking().unwrap();
}
