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

fn shell(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git runs");
    assert!(output.status.success(), "git {args:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

#[tokio::test]
async fn a_copys_work_is_brought_in_and_the_projects_own_edits_stay() {
    let repo = repository();
    let copy = new_agent_copy(repo.path(), "sovra/api", None, None)
        .await
        .unwrap();
    let second = new_agent_copy(repo.path(), "sovra/api", None, None)
        .await
        .unwrap();
    assert_ne!(copy.root, second.root);
    assert_eq!(
        bring_in(&copy.folder, repo.path(), "Nothing").await,
        Err("There is nothing new to bring in.".to_owned())
    );
    // Uncommitted work in the copy is committed on the way; an unrelated unsaved
    // file in the project is left alone.
    std::fs::write(copy.folder.join("api.txt"), "api\n").unwrap();
    std::fs::write(repo.path().join("notes.txt"), "mine\n").unwrap();
    assert_eq!(
        bring_in(&copy.folder, repo.path(), "Write the API").await,
        Ok("main".to_owned())
    );
    assert_eq!(
        std::fs::read_to_string(repo.path().join("api.txt")).unwrap(),
        "api\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.path().join("notes.txt")).unwrap(),
        "mine\n"
    );
}

#[tokio::test]
async fn what_tools_leave_behind_is_not_brought_in_and_does_not_keep_the_copy() {
    let repo = repository();
    // This project already follows one compiled file, from an earlier mistake.
    std::fs::create_dir(repo.path().join("__pycache__")).unwrap();
    std::fs::write(repo.path().join("__pycache__/old.pyc"), "0").unwrap();
    commit(repo.path(), "Keep a compiled file").await.unwrap();
    let mut copies = Vec::new();
    for name in ["one", "two"] {
        let copy = new_agent_copy(repo.path(), &format!("sovra/{name}"), None, None)
            .await
            .unwrap();
        std::fs::write(copy.folder.join(format!("{name}.py")), "work\n").unwrap();
        for file in ["__pycache__/old.pyc", "__pycache__/shop.pyc"] {
            std::fs::write(copy.folder.join(file), name).unwrap();
        }
        std::fs::create_dir_all(copy.folder.join("web/node_modules/x")).unwrap();
        std::fs::write(copy.folder.join("web/node_modules/x/index.js"), name).unwrap();
        copies.push(copy);
    }
    for (copy, name) in copies.iter().zip(["one", "two"]) {
        assert_eq!(
            bring_in(&copy.folder, repo.path(), name).await,
            Ok("main".to_owned())
        );
        assert!(repo.path().join(format!("{name}.py")).exists());
    }
    assert!(!repo.path().join("__pycache__/shop.pyc").exists());
    assert!(!repo.path().join("web").exists());
    let root = |copy: &CreatedWorktree| copy.root.to_string_lossy().into_owned();
    remove_owned_worktree(&copies[0].folder, Some(&root(&copies[0])))
        .await
        .expect("only throwaway files are left in it");
    // Real work that was never committed still stops the removal.
    std::fs::write(copies[1].folder.join("notes.txt"), "mine\n").unwrap();
    remove_owned_worktree(&copies[1].folder, Some(&root(&copies[1])))
        .await
        .expect_err("uncommitted work is kept");
    assert!(copies[1].folder.join("notes.txt").exists());
}

#[tokio::test]
async fn a_copy_with_only_leftovers_has_nothing_to_bring_in() {
    let repo = repository();
    let copy = new_agent_copy(repo.path(), "sovra/ran", None, None)
        .await
        .unwrap();
    std::fs::create_dir(copy.folder.join("__pycache__")).unwrap();
    std::fs::write(copy.folder.join("__pycache__/a.pyc"), "a").unwrap();
    assert_eq!(
        bring_in(&copy.folder, repo.path(), "Ran it").await,
        Err(sovra_core::code::board::NOTHING_TO_BRING_IN.to_owned())
    );
}

#[tokio::test]
async fn work_that_conflicts_leaves_the_project_exactly_as_it_was() {
    let repo = repository();
    let copy = new_agent_copy(repo.path(), "sovra/readme", None, None)
        .await
        .unwrap();
    std::fs::write(copy.folder.join("README.md"), "theirs\n").unwrap();
    std::fs::write(repo.path().join("README.md"), "ours\n").unwrap();
    shell(repo.path(), &["commit", "--quiet", "-am", "Ours"]);
    let before = shell(repo.path(), &["rev-parse", "HEAD"]);
    let error = bring_in(&copy.folder, repo.path(), "Theirs")
        .await
        .unwrap_err();
    assert!(
        error.contains("README.md") && error.contains("Nothing was changed"),
        "{error}"
    );
    assert_eq!(shell(repo.path(), &["rev-parse", "HEAD"]), before);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("README.md")).unwrap(),
        "ours\n"
    );
    // The same file edited but not committed in the project stops it too.
    shell(repo.path(), &["reset", "--quiet", "--hard", "HEAD~1"]);
    std::fs::write(repo.path().join("README.md"), "unsaved\n").unwrap();
    assert!(bring_in(&copy.folder, repo.path(), "Theirs").await.is_err());
    assert_eq!(
        std::fs::read_to_string(repo.path().join("README.md")).unwrap(),
        "unsaved\n"
    );
}

#[tokio::test]
async fn a_merge_the_person_has_not_finished_is_never_undone() {
    let repo = repository();
    let copy = new_agent_copy(repo.path(), "sovra/api", None, None)
        .await
        .unwrap();
    std::fs::write(copy.folder.join("api.txt"), "api\n").unwrap();
    // The person's own merge, stopped on a conflict they are settling.
    shell(repo.path(), &["switch", "--quiet", "-c", "other"]);
    std::fs::write(repo.path().join("README.md"), "other\n").unwrap();
    shell(repo.path(), &["commit", "--quiet", "-am", "Other"]);
    shell(repo.path(), &["switch", "--quiet", "main"]);
    std::fs::write(repo.path().join("README.md"), "main\n").unwrap();
    shell(repo.path(), &["commit", "--quiet", "-am", "Main"]);
    let merged = std::process::Command::new("git")
        .arg("-C")
        .arg(repo.path())
        .args(["merge", "--quiet", "other"])
        .output()
        .unwrap();
    assert!(!merged.status.success(), "the two edits conflict");
    std::fs::write(repo.path().join("README.md"), "half settled\n").unwrap();
    let error = bring_in(&copy.folder, repo.path(), "Write the API")
        .await
        .unwrap_err();
    assert!(error.contains("merge that isn't finished"), "{error}");
    assert!(
        !shell(repo.path(), &["rev-parse", "--verify", "MERGE_HEAD"]).is_empty(),
        "their merge is still in progress"
    );
    assert_eq!(
        std::fs::read_to_string(repo.path().join("README.md")).unwrap(),
        "half settled\n"
    );
}

#[tokio::test]
async fn a_copy_with_files_still_in_conflict_is_not_brought_in() {
    let repo = repository();
    let copy = new_agent_copy(repo.path(), "sovra/readme", None, None)
        .await
        .unwrap();
    std::fs::write(copy.folder.join("README.md"), "theirs\n").unwrap();
    shell(&copy.folder, &["commit", "--quiet", "-am", "Theirs"]);
    std::fs::write(repo.path().join("README.md"), "ours\n").unwrap();
    shell(repo.path(), &["commit", "--quiet", "-am", "Ours"]);
    // The agent began settling it in its copy and was stopped half way.
    let merged = std::process::Command::new("git")
        .arg("-C")
        .arg(&copy.folder)
        .args(["merge", "--quiet", "main"])
        .output()
        .unwrap();
    assert!(!merged.status.success(), "the two edits conflict");
    let before = shell(repo.path(), &["rev-parse", "HEAD"]);
    let error = bring_in(&copy.folder, repo.path(), "Theirs")
        .await
        .unwrap_err();
    assert!(
        error.contains("README.md") && error.contains("conflict"),
        "{error}"
    );
    assert_eq!(shell(repo.path(), &["rev-parse", "HEAD"]), before);
    assert!(
        std::fs::read_to_string(copy.folder.join("README.md"))
            .unwrap()
            .contains("<<<<<<<"),
        "the copy was not committed with its conflict marks"
    );
    assert!(
        !shell(&copy.folder, &["rev-parse", "--verify", "MERGE_HEAD"]).is_empty(),
        "the copy's own merge is still open"
    );
}

#[tokio::test]
async fn a_project_with_nothing_committed_says_what_to_do() {
    let temp = tempfile::tempdir().unwrap();
    shell(temp.path(), &["init", "--quiet"]);
    let error = new_agent_copy(temp.path(), "sovra/x", None, None)
        .await
        .err()
        .expect("no copy");
    assert!(error.contains("nothing is committed"), "{error}");
}

#[test]
fn an_old_git_is_named_in_plain_words() {
    let old = Output {
        success: false,
        stdout: String::new(),
        stderr: "error: unknown switch `z'\nusage: git worktree list [<options>]".into(),
    };
    assert!(failure(&old).contains("Update Git to version 2.38"));
    let other = Output {
        success: false,
        stdout: String::new(),
        stderr: "fatal: not a valid object name".into(),
    };
    assert_eq!(failure(&other), "fatal: not a valid object name");
}
