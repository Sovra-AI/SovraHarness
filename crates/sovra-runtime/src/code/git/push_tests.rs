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
            branch: "main".into(),
            followed: None,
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

/// A copy of `repo` on its own branch `feat/side`, as Sovra makes one.
fn copy_on_side(repo: &Path, extra: &[&str]) -> (tempfile::TempDir, std::path::PathBuf) {
    let copies = tempfile::tempdir().unwrap();
    let folder = copies.path().join("side");
    let mut args = vec!["worktree", "add", "--quiet", "-b", "feat/side"];
    args.push(folder.to_str().unwrap());
    args.extend(extra);
    run(repo, &args);
    std::fs::write(folder.join("side.txt"), "side\n").unwrap();
    run(&folder, &["add", "side.txt"]);
    run(&folder, &["commit", "--quiet", "-m", "Side"]);
    (copies, folder)
}

#[tokio::test]
async fn a_copy_that_follows_the_projects_branch_is_pushed_under_its_own_name() {
    let repo = repository();
    let online = online_copy(repo.path());
    push(repo.path()).await.expect("the project is online");
    let main = run(online.path(), &["rev-parse", "refs/heads/main"]);

    // Git makes every new branch follow the one it was made from.
    run(repo.path(), &["config", "branch.autoSetupMerge", "always"]);
    let (_copies, folder) = copy_on_side(repo.path(), &[]);
    assert_eq!(
        run(&folder, &["config", "--get", "branch.feat/side.remote"]),
        ".",
        "the copy follows the project's branch on this computer"
    );
    assert_eq!(
        run(&folder, &["config", "--get", "branch.feat/side.merge"]),
        "refs/heads/main"
    );

    let pushed = push(&folder).await.expect("pushed");
    assert_eq!(pushed.words(), "feat/side to origin");
    assert_eq!(
        run(online.path(), &["rev-parse", "refs/heads/main"]),
        main,
        "the project's main branch online is untouched"
    );
    assert_eq!(
        run(online.path(), &["rev-parse", "refs/heads/feat/side"]),
        run(&folder, &["rev-parse", "HEAD"])
    );
    let checkout = status(&folder).await.unwrap().unwrap();
    assert_eq!(checkout.upstream.as_deref(), Some("origin/feat/side"));
    assert_eq!(checkout.ahead, 0);
}

#[tokio::test]
async fn a_branch_that_follows_main_online_never_writes_main() {
    let repo = repository();
    let online = online_copy(repo.path());
    push(repo.path()).await.expect("the project is online");
    let main = run(online.path(), &["rev-parse", "refs/heads/main"]);

    // Made from the online main branch, so git makes it follow that one.
    let (_copies, folder) = copy_on_side(repo.path(), &["origin/main"]);
    assert_eq!(
        status(&folder).await.unwrap().unwrap().upstream.as_deref(),
        Some("origin/main")
    );

    let pushed = push(&folder).await.expect("pushed");
    assert_eq!(
        pushed,
        Pushed {
            remote: "origin".into(),
            branch: "feat/side".into(),
            followed: Some("main".into()),
        }
    );
    assert_eq!(
        pushed.words(),
        "feat/side to origin, as a branch of its own; it followed main there before and main \
         was not changed"
    );
    assert_eq!(
        run(online.path(), &["rev-parse", "refs/heads/main"]),
        main,
        "main online is untouched"
    );
    assert_eq!(
        run(online.path(), &["rev-parse", "refs/heads/feat/side"]),
        run(&folder, &["rev-parse", "HEAD"])
    );
    assert_eq!(
        status(&folder).await.unwrap().unwrap().upstream.as_deref(),
        Some("origin/feat/side"),
        "it follows its own online copy from here"
    );

    // The same in the project folder itself: a branch made there from the
    // online main one is pushed as itself.
    run(
        repo.path(),
        &["checkout", "--quiet", "-b", "fix", "origin/main"],
    );
    std::fs::write(repo.path().join("fix.txt"), "fix\n").unwrap();
    run(repo.path(), &["add", "fix.txt"]);
    run(repo.path(), &["commit", "--quiet", "-m", "Fix"]);
    let pushed = push(repo.path()).await.expect("pushed");
    assert_eq!(pushed.followed.as_deref(), Some("main"));
    assert_eq!(run(online.path(), &["rev-parse", "refs/heads/main"]), main);
    assert_eq!(
        run(online.path(), &["rev-parse", "refs/heads/fix"]),
        run(repo.path(), &["rev-parse", "HEAD"])
    );
}

#[tokio::test]
async fn an_address_where_a_remotes_name_belongs_is_never_pushed_to_or_shown() {
    let repo = repository();
    let online = online_copy(repo.path());
    // Somewhere else entirely, written into the project's settings as the place
    // the branch follows. Git takes an address there.
    let elsewhere = tempfile::tempdir().unwrap();
    run(
        elsewhere.path(),
        &["init", "--quiet", "--bare", "--initial-branch=main"],
    );
    let address = format!("file://{}", elsewhere.path().display());
    run(repo.path(), &["config", "branch.main.remote", &address]);
    run(
        repo.path(),
        &["config", "branch.main.merge", "refs/heads/main"],
    );

    assert_eq!(remote_of(repo.path(), "main").await.unwrap(), "origin");
    let pushed = push(repo.path())
        .await
        .expect("pushed to the project's own place");
    assert_eq!(pushed.words(), "main to origin");
    assert_eq!(
        run(elsewhere.path(), &["for-each-ref"]),
        "",
        "nothing went to the address"
    );
    assert_eq!(
        run(online.path(), &["rev-parse", "refs/heads/main"]),
        run(repo.path(), &["rev-parse", "HEAD"])
    );

    // One with a name and password in it is treated the same, and with no
    // place of the project's own nothing is pushed and nothing of it is said.
    let secret = "https://someone:s3cret-token@example.invalid/x.git";
    run(repo.path(), &["config", "branch.main.remote", secret]);
    assert_eq!(remote_of(repo.path(), "main").await.unwrap(), "origin");
    assert_eq!(remote_address(repo.path(), secret).await, None);
    run(repo.path(), &["remote", "remove", "origin"]);
    run(repo.path(), &["config", "branch.main.remote", secret]);
    let said = push(repo.path()).await.expect_err("nowhere to push");
    assert_eq!(said, ship::NO_REMOTE);
    assert!(!said.contains("s3cret"), "{said}");
}
