//! Real programs in sessions of their own, as a dead run leaves them.

use std::time::Duration;

use sovra_core::code::unfinished::{
    History, Interrupted, Leftovers, RUN_MARK, RunId, Unfinished, run_mark,
};

use super::{look, stop};

const SESSION: &str = "s1";

/// Starts `sleep` in a session of its own, as an orphan, with `mark` in its
/// environment, and returns its process number.
async fn orphan(mark: Option<&str>, tag: &str) -> u32 {
    let mut command = std::process::Command::new("setsid");
    command.args(["-f", "sleep", &format!("600.{tag}")]);
    command.env_remove(RUN_MARK);
    if let Some(mark) = mark {
        command.env(RUN_MARK, mark);
    }
    assert!(command.status().expect("setsid").success());
    for _ in 0..200 {
        if let Some(pid) = by_arguments(&format!("600.{tag}")) {
            return pid;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the program did not start");
}

fn by_arguments(wanted: &str) -> Option<u32> {
    std::fs::read_dir("/proc")
        .ok()?
        .flatten()
        .find_map(|entry| {
            let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
            let line = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
            (line.split(|byte| *byte == 0).nth(1) == Some(wanted.as_bytes())).then_some(pid)
        })
}

fn alive(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        !stat
            .rsplit(')')
            .next()
            .unwrap_or("")
            .trim_start()
            .starts_with('Z')
    })
}

fn end(pid: u32) {
    if let Ok(raw) = i32::try_from(pid) {
        let _ = nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(raw),
            nix::sys::signal::Signal::SIGKILL,
        );
    }
}

fn run(letter: &str) -> RunId {
    RunId::new(&letter.repeat(64)).expect("a run id")
}

#[tokio::test]
async fn a_program_of_the_dead_run_is_found_named_and_stopped_only_when_asked() {
    if std::process::Command::new("setsid")
        .arg("--version")
        .output()
        .is_err()
    {
        return;
    }
    let tag = std::process::id().to_string();
    let (dead, live) = (run("d"), run("e"));
    let left = orphan(Some(&run_mark(&dead, SESSION)), &format!("{tag}1")).await;
    let unmarked = orphan(None, &format!("{tag}2")).await;
    let of_live_run = orphan(Some(&run_mark(&live, SESSION)), &format!("{tag}3")).await;
    let of_other_agent = orphan(Some(&run_mark(&dead, "s2")), &format!("{tag}4")).await;

    let record = Unfinished::new(
        "a".repeat(64),
        1,
        "Run the server",
        None,
        History::WithEngine,
        dead.clone(),
    );
    let interrupted = Interrupted::Known(Box::new(record));
    let found = look(&interrupted, SESSION, Some(&live));
    let Leftovers::Found(programs) = &found else {
        panic!("{found:?}");
    };
    assert_eq!(programs.len(), 1);
    assert_eq!(programs[0].pid, left);
    assert_eq!(programs[0].name, format!("sleep 600.{tag}1"));
    // Looking stopped nothing.
    assert!(alive(left));

    // A program shown with another start time is not the one shown: left alone.
    let mut stale = programs.clone();
    stale[0].started += 1;
    stop(&interrupted, SESSION, Some(&live), stale)
        .await
        .unwrap();
    assert!(alive(left));

    stop(&interrupted, SESSION, Some(&live), programs.clone())
        .await
        .unwrap();
    for _ in 0..100 {
        if !alive(left) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!alive(left), "the leftover was stopped");
    for untouched in [unmarked, of_live_run, of_other_agent] {
        assert!(alive(untouched));
        end(untouched);
    }
    // This run's own programs are never leftovers.
    assert_eq!(
        look(&interrupted, SESSION, Some(&dead)),
        Leftovers::NoneFound
    );
    // Without its note Sovra can't tell which run to look for, and says so.
    assert_eq!(
        look(&Interrupted::Unreadable("x".into()), SESSION, None),
        Leftovers::NoNote
    );
}

/// A program the leftover started in a session of its own (a server that detached,
/// such as tmux's) is not the leftover's work: stopping the leftover leaves it.
#[tokio::test]
async fn a_program_that_left_the_leftovers_session_is_not_stopped_with_it() {
    if std::process::Command::new("setsid")
        .arg("--version")
        .output()
        .is_err()
    {
        return;
    }
    let tag = std::process::id().to_string();
    let dead = run("f");
    let mark = run_mark(&dead, SESSION);
    let mut command = std::process::Command::new("setsid");
    command.args([
        "-f",
        "sh",
        "-c",
        &format!("setsid sleep 600.{tag}8 & exec sleep 600.{tag}7"),
    ]);
    command.env(RUN_MARK, &mark);
    assert!(command.status().expect("setsid").success());
    let mut started = None;
    for _ in 0..200 {
        if let (Some(root), Some(detached)) = (
            by_arguments(&format!("600.{tag}7")),
            by_arguments(&format!("600.{tag}8")),
        ) {
            started = Some((root, detached));
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let (root, detached) = started.expect("both started");
    let record = Unfinished::new(
        "a".repeat(64),
        1,
        "Start the server",
        None,
        History::WithEngine,
        dead.clone(),
    );
    let interrupted = Interrupted::Known(Box::new(record));
    let found = look(&interrupted, SESSION, None);
    let Leftovers::Found(programs) = &found else {
        panic!("{found:?}");
    };
    let shown: Vec<u32> = programs.iter().map(|program| program.pid).collect();
    assert!(shown.contains(&root), "{shown:?}");
    let programs: Vec<_> = programs
        .iter()
        .filter(|program| program.pid == root)
        .cloned()
        .collect();
    stop(&interrupted, SESSION, None, programs).await.unwrap();
    for _ in 0..100 {
        if !alive(root) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!alive(root), "the leftover was stopped");
    assert!(alive(detached), "what left its session was not");
    end(detached);
}

/// A Sovra the earlier run started (another build, say, from `cargo xtask dev`) is a
/// live Sovra, whatever its path: neither it nor what started it is a leftover.
#[tokio::test]
async fn another_running_sovra_and_what_started_it_are_never_leftovers() {
    let perl = std::path::Path::new("/usr/bin/perl");
    if !perl.is_file()
        || std::process::Command::new("setsid")
            .arg("--version")
            .output()
            .is_err()
    {
        return;
    }
    let folder = tempfile::tempdir().expect("a folder");
    let sovra = folder.path().join("sovra");
    std::fs::copy(perl, &sovra).expect("a program named sovra");
    let dead = run("a");
    let mut command = std::process::Command::new("setsid");
    command.args([
        "-f",
        "sh",
        "-c",
        &format!("{} -e 'sleep 600'; true", sovra.display()),
    ]);
    command.env(RUN_MARK, run_mark(&dead, SESSION));
    assert!(command.status().expect("setsid").success());
    let by_program = || {
        std::fs::read_dir("/proc")
            .ok()?
            .flatten()
            .find_map(|entry| {
                let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
                (std::fs::read_link(format!("/proc/{pid}/exe")).ok()? == sovra).then_some(pid)
            })
    };
    let mut nested = None;
    for _ in 0..200 {
        nested = by_program();
        if nested.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let nested = nested.expect("the other Sovra started");
    let record = Unfinished::new(
        "a".repeat(64),
        1,
        "Try the other build",
        None,
        History::WithEngine,
        dead.clone(),
    );
    let found = look(&Interrupted::Known(Box::new(record)), SESSION, None);
    end(nested);
    assert_eq!(found, Leftovers::NoneFound);
}
