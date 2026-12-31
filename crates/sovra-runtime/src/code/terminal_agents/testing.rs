//! For the tests that hold a scan which finds nothing new to next to nothing: what it
//! asks of the computer, counted for each thread, and folders to scan.
use std::{
    cell::Cell,
    fs,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, SystemTime},
};

thread_local! {
    static OPENED: Cell<usize> = const { Cell::new(0) };
    static GIT: Cell<usize> = const { Cell::new(0) };
}

pub(super) fn file_opened() {
    OPENED.set(OPENED.get() + 1);
}

pub(super) fn git_started() {
    GIT.set(GIT.get() + 1);
}

/// Files and databases opened since this thread last asked.
pub(super) fn files() -> usize {
    OPENED.take()
}

/// How often Git was started since this thread last asked.
pub(super) fn git_starts() -> usize {
    GIT.take()
}

pub(super) fn git(folder: &Path, args: &[&str]) {
    let done = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args([
            "-c",
            "user.name=Sovra Test",
            "-c",
            "user.email=test@sovra.invalid",
        ])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("git is installed for these tests");
    assert!(done.success(), "git {args:?}");
}

/// Makes everything under `path` look as if it was last written a minute ago.
pub(super) fn age(path: &Path) {
    let info = fs::symlink_metadata(path).unwrap();
    if info.is_dir() {
        for entry in fs::read_dir(path).unwrap() {
            age(&entry.unwrap().path());
        }
    }
    if !info.is_symlink() {
        fs::File::open(path)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(60))
            .unwrap();
    }
}
