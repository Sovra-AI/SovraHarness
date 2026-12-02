use super::*;
use sovra_core::code::{FileState, WORKTREES_DIR};

/// A fresh repository with one commit on `main`, isolated from the machine's
/// global identity, signing and hooks.
pub(in crate::code) fn repository() -> tempfile::TempDir {
    let temp = tempfile::tempdir().expect("temporary folder");
    let run = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(temp.path())
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .expect("git is installed for these tests");
        assert!(status.success(), "git {args:?}");
    };
    run(&["init", "--quiet", "--initial-branch=main"]);
    run(&["config", "user.name", "Sovra Test"]);
    run(&["config", "user.email", "test@sovra.invalid"]);
    run(&["config", "commit.gpgsign", "false"]);
    run(&["config", "core.hooksPath", ".git/no-hooks"]);
    std::fs::write(temp.path().join("README.md"), "hello\n").expect("write");
    run(&["add", "README.md"]);
    run(&["commit", "--quiet", "-m", "First"]);
    temp
}

#[tokio::test]
async fn saved_worktree_ownership_cannot_remove_the_main_repository() {
    let repo = repository();
    let root = std::fs::canonicalize(repo.path()).unwrap();
    assert!(
        remove_owned_worktree(&root, Some(root.to_str().unwrap()))
            .await
            .is_err()
    );
    assert!(root.join("README.md").exists());
}

#[tokio::test]
async fn a_folder_outside_any_repository_has_no_status() {
    let temp = tempfile::tempdir().expect("temporary folder");
    assert_eq!(status(temp.path()).await, Ok(None));
}

#[tokio::test]
async fn status_commit_and_switch_round_trip() {
    let repo = repository();
    let dir = repo.path();
    std::fs::write(dir.join("new file.rs"), "fn main() {}\n").expect("write");
    let before = status(dir).await.expect("status").expect("a repository");
    assert_eq!(before.branch.as_deref(), Some("main"));
    assert_eq!(before.files.len(), 1);
    assert_eq!(before.files[0].path, "new file.rs");
    assert_eq!(before.files[0].unstaged, FileState::Untracked);

    assert!(
        commit(dir, "   ").await.is_err(),
        "empty messages are refused"
    );
    let hash = commit(dir, "-starts with a dash").await.expect("commit");
    assert_eq!(hash.len(), 40);
    let after = status(dir).await.expect("status").expect("a repository");
    assert!(!after.dirty());
    assert_eq!(after.commit.as_deref(), Some(hash.as_str()));

    let nothing = commit(dir, "Again").await.expect_err("nothing to commit");
    assert_ne!(nothing, "");

    assert!(switch(dir, "bad name", true).await.is_err());
    switch(dir, "feat/login", true)
        .await
        .expect("create branch");
    let on_branch = status(dir).await.expect("status").expect("a repository");
    assert_eq!(on_branch.branch.as_deref(), Some("feat/login"));
    switch(dir, "main", false).await.expect("switch back");
}

#[tokio::test]
async fn new_worktrees_nest_under_the_main_repository_and_stay_out_of_its_status() {
    let repo = repository();
    let dir = repo.path();
    std::fs::create_dir(dir.join("app")).expect("mkdir");
    std::fs::write(dir.join("app/lib.rs"), "\n").expect("write");
    commit(dir, "Add app").await.expect("commit");

    // Opened from a sub-folder, the new session opens the same sub-folder.
    let folder = new_worktree(&dir.join("app"), "feat/a")
        .await
        .expect("worktree");
    let expected_root = dir
        .canonicalize()
        .expect("canonical")
        .join(WORKTREES_DIR)
        .join("feat-a");
    assert_eq!(
        folder.canonicalize().expect("canonical"),
        expected_root.join("app").canonicalize().expect("canonical")
    );
    let tree = status(&folder)
        .await
        .expect("status")
        .expect("a repository");
    assert_eq!(tree.branch.as_deref(), Some("feat/a"));

    // A worktree made from inside another worktree still nests under the main one.
    let second = new_worktree(&folder, "feat/b")
        .await
        .expect("second worktree");
    assert!(
        second.canonicalize().expect("canonical").starts_with(
            dir.canonicalize()
                .expect("canonical")
                .join(WORKTREES_DIR)
                .join("feat-b")
        )
    );

    let main = status(dir).await.expect("status").expect("a repository");
    assert!(!main.dirty(), "worktrees are ignored: {:?}", main.files);
    let taken = new_worktree(dir, "feat/a")
        .await
        .expect_err("branch in use");
    assert!(taken.contains("already checked out"), "{taken}");
}

#[tokio::test]
async fn removing_a_worktree_keeps_its_branch_and_refuses_unsaved_work() {
    let repo = repository();
    let dir = repo.path();
    let folder = new_worktree(dir, "feat/gone").await.expect("worktree");
    assert!(
        remove_worktree(dir).await.is_err(),
        "the main repository is not a Sovra worktree"
    );

    std::fs::write(folder.join("draft.txt"), "unsaved\n").expect("write");
    let refused = remove_worktree(&folder)
        .await
        .expect_err("untracked work blocks removal");
    assert_ne!(refused, "");
    assert!(folder.exists());

    std::fs::remove_file(folder.join("draft.txt")).expect("remove");
    remove_worktree(&folder)
        .await
        .expect("clean worktree removed");
    assert!(!folder.exists());
    switch(dir, "feat/gone", false)
        .await
        .expect("the branch outlives its worktree");
}
