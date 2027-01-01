//! Pushes against a bare repository made in a temporary folder for each test.
//! Nothing here reaches a network or a real project.

use super::*;
use crate::code::git::tests::repository;

fn run(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git is installed for these tests");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// An empty bare repository standing in for the online copy, and `repo` told
/// about it as `origin`.
pub(in crate::code) fn online_copy(repo: &Path) -> tempfile::TempDir {
    let online = tempfile::tempdir().expect("temporary folder");
    run(
        online.path(),
        &["init", "--quiet", "--bare", "--initial-branch=main"],
    );
    run(
        repo,
        &[
            "remote",
            "add",
            "origin",
            online.path().to_str().expect("path"),
        ],
    );
    online
}

#[tokio::test]
async fn a_push_sends_the_branch_and_makes_it_follow_its_online_copy() {
    let repo = repository();
    let online = online_copy(repo.path());
    run(repo.path(), &["branch", "other"]);

    let pushed = push(repo.path()).await.expect("pushed");
    assert_eq!(
        pushed,
        Pushed {
            remote: "origin".into(),
            branch: "main".into()
        }
    );
    assert_eq!(pushed.words(), "main to origin");
    assert_eq!(
        run(online.path(), &["rev-parse", "refs/heads/main"]),
        run(repo.path(), &["rev-parse", "HEAD"])
    );
    assert_eq!(
        run(online.path(), &["for-each-ref", "--format=%(refname)"]),
        "refs/heads/main",
        "only the branch checked out is pushed"
    );
    let checkout = status(repo.path()).await.unwrap().unwrap();
    assert_eq!(checkout.upstream.as_deref(), Some("origin/main"));
    assert_eq!(checkout.ahead, 0);

    // New work is ahead again, and the next push takes it.
    std::fs::write(repo.path().join("more.txt"), "more\n").unwrap();
    run(repo.path(), &["add", "more.txt"]);
    run(repo.path(), &["commit", "--quiet", "-m", "More"]);
    assert_eq!(status(repo.path()).await.unwrap().unwrap().ahead, 1);
    push(repo.path()).await.expect("pushed again");
    assert_eq!(status(repo.path()).await.unwrap().unwrap().ahead, 0);
}

#[tokio::test]
async fn a_project_with_nowhere_to_push_to_says_so() {
    let repo = repository();
    assert_eq!(push(repo.path()).await, Err(ship::NO_REMOTE.to_owned()));
}

#[tokio::test]
async fn a_folder_off_any_branch_is_not_pushed() {
    let repo = repository();
    let online = online_copy(repo.path());
    run(repo.path(), &["checkout", "--quiet", "--detach"]);
    assert_eq!(push(repo.path()).await, Err(ship::NO_BRANCH.to_owned()));
    assert_eq!(run(online.path(), &["for-each-ref"]), "");
}

#[tokio::test]
async fn work_the_online_copy_has_and_this_computer_lacks_stops_the_push_unforced() {
    let repo = repository();
    let online = online_copy(repo.path());
    push(repo.path()).await.expect("first push");

    // Someone else pushes from another copy.
    let other = tempfile::tempdir().unwrap();
    run(
        other.path(),
        &["clone", "--quiet", online.path().to_str().unwrap(), "."],
    );
    run(other.path(), &["config", "user.name", "Someone Else"]);
    run(
        other.path(),
        &["config", "user.email", "else@sovra.invalid"],
    );
    run(other.path(), &["config", "commit.gpgsign", "false"]);
    std::fs::write(other.path().join("theirs.txt"), "theirs\n").unwrap();
    run(other.path(), &["add", "theirs.txt"]);
    run(other.path(), &["commit", "--quiet", "-m", "Theirs"]);
    run(other.path(), &["push", "--quiet", "origin", "main"]);
    let theirs = run(online.path(), &["rev-parse", "refs/heads/main"]);

    std::fs::write(repo.path().join("mine.txt"), "mine\n").unwrap();
    run(repo.path(), &["add", "mine.txt"]);
    run(repo.path(), &["commit", "--quiet", "-m", "Mine"]);
    let said = push(repo.path()).await.expect_err("refused");
    assert!(said.starts_with("Nothing was pushed."), "{said}");
    assert!(said.contains("does not have yet"), "{said}");
    assert!(
        !said.contains(online.path().to_str().unwrap()),
        "the online copy's address is never shown: {said}"
    );
    assert_eq!(
        run(online.path(), &["rev-parse", "refs/heads/main"]),
        theirs,
        "their work is still there: nothing was forced"
    );
}

#[tokio::test]
async fn an_address_that_would_run_a_program_is_refused() {
    let repo = repository();
    let marker = tempfile::tempdir().unwrap();
    let touched = marker.path().join("ran");
    let address = format!("ext::sh -c touch% {}", touched.display());
    run(repo.path(), &["remote", "add", "origin", &address]);
    let said = push(repo.path()).await.expect_err("refused");
    assert!(said.starts_with("Nothing was pushed."), "{said}");
    assert!(!touched.exists(), "the program in the address never ran");
}

#[tokio::test]
async fn origin_is_chosen_among_several_and_a_followed_remote_first() {
    let repo = repository();
    let online = online_copy(repo.path());
    let second = tempfile::tempdir().unwrap();
    run(
        second.path(),
        &["init", "--quiet", "--bare", "--initial-branch=main"],
    );
    run(
        repo.path(),
        &["remote", "add", "backup", second.path().to_str().unwrap()],
    );
    assert_eq!(remote_of(repo.path(), "main").await.unwrap(), "origin");
    run(repo.path(), &["config", "branch.main.remote", "backup"]);
    assert_eq!(remote_of(repo.path(), "main").await.unwrap(), "backup");

    // Neither is called origin and the branch follows none: Sovra does not guess.
    run(repo.path(), &["config", "--unset", "branch.main.remote"]);
    run(repo.path(), &["remote", "rename", "origin", "first"]);
    assert_eq!(
        remote_of(repo.path(), "main").await,
        Err(SEVERAL_REMOTES.to_owned())
    );
    assert_eq!(
        remote_address(repo.path(), "first").await.as_deref(),
        online.path().to_str()
    );
    assert_eq!(remote_address(repo.path(), "missing").await, None);
    assert_eq!(remote_address(repo.path(), "--all").await, None);
}

#[tokio::test]
async fn a_copy_is_ahead_of_the_project_only_with_saved_work_of_its_own() {
    let repo = repository();
    let copy = tempfile::tempdir().unwrap();
    let folder = copy.path().join("side");
    run(
        repo.path(),
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "side",
            folder.to_str().unwrap(),
        ],
    );
    assert!(!ahead_of_project(&folder, repo.path()).await.unwrap());
    std::fs::write(folder.join("new.txt"), "new\n").unwrap();
    assert!(
        !ahead_of_project(&folder, repo.path()).await.unwrap(),
        "unsaved work is not saved work"
    );
    run(&folder, &["add", "new.txt"]);
    run(&folder, &["commit", "--quiet", "-m", "New"]);
    assert!(ahead_of_project(&folder, repo.path()).await.unwrap());
    run(repo.path(), &["merge", "--quiet", "side"]);
    assert!(!ahead_of_project(&folder, repo.path()).await.unwrap());
}
