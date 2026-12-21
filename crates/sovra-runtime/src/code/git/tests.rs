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
async fn a_copy_of_one_folder_of_a_repository_names_its_changes_from_that_folder() {
    // The project is the `web` folder of a larger repository.
    let repo = repository();
    let root = std::fs::canonicalize(repo.path()).unwrap();
    std::fs::create_dir_all(root.join("web/src")).unwrap();
    std::fs::write(root.join("web/src/app.txt"), "one\n").unwrap();
    shell(&root, &["add", "-A"]);
    shell(&root, &["commit", "--quiet", "-m", "Web"]);
    let trees = tempfile::tempdir().unwrap();
    let tree = std::fs::canonicalize(trees.path()).unwrap().join("copy");
    shell(
        &root,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "copy",
            tree.to_str().unwrap(),
        ],
    );
    // Saved in the copy, unsaved in the copy, and a change outside the folder.
    std::fs::write(tree.join("web/saved.txt"), "new\n").unwrap();
    shell(&tree, &["add", "-A"]);
    shell(&tree, &["commit", "--quiet", "-m", "Saved"]);
    std::fs::write(tree.join("web/src/app.txt"), "two\n").unwrap();
    std::fs::write(tree.join("README.md"), "changed\n").unwrap();

    let files = copy_changes(&tree.join("web"), &root.join("web"), 10)
        .await
        .expect("git")
        .expect("a copy");
    assert_eq!(files, ["saved.txt", "src/app.txt"]);
    // From the top of a copy everything is named as before.
    let all = copy_changes(&tree, &root, 10)
        .await
        .expect("git")
        .expect("a copy");
    assert_eq!(all, ["README.md", "web/saved.txt", "web/src/app.txt"]);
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
async fn a_project_with_nothing_saved_says_what_to_do_in_plain_words() {
    let temp = tempfile::tempdir().unwrap();
    shell(temp.path(), &["init", "--quiet"]);
    let error = new_agent_copy(temp.path(), "sovra/x", None, None)
        .await
        .err()
        .expect("no copy");
    assert_eq!(error, CopyError::No(NoCopy::NothingSaved));
    let words = error.words();
    assert!(words.contains("no starting point saved yet"), "{words}");
    plain(&words);
    // What git itself said is for the log; the person is told what to do.
    let tool = CopyError::Tool("fatal: could not create leading directories of '/p/.git'".into());
    assert_eq!(tool.words(), starting_point::COPY_FAILED);
    plain(&tool.words());
}

/// No sentence a person reads may need a programmer to explain it.
fn plain(words: &str) {
    let lower = words.to_lowercase();
    for jargon in ["commit", "git", "fatal", "repositor", "worktree", "branch"] {
        assert!(!lower.contains(jargon), "{jargon} in: {words}");
    }
}

/// A folder of the person's own that has never had any history.
fn plain_folder() -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().expect("temporary folder");
    let folder = temp.path().canonicalize().expect("resolved").join("garden");
    std::fs::create_dir_all(folder.join("src")).expect("folders");
    std::fs::write(folder.join("index.html"), "<h1>Garden</h1>\n").expect("write");
    std::fs::write(folder.join("src/app.js"), "let plants = 3;\n").expect("write");
    (temp, folder)
}

#[tokio::test]
async fn a_folder_with_no_history_gets_a_starting_point_only_after_a_yes() {
    let (_temp, folder) = plain_folder();
    // What tools make again, and what the project itself says to leave out, are
    // not part of it.
    std::fs::create_dir_all(folder.join("node_modules/left-pad")).unwrap();
    std::fs::write(folder.join("node_modules/left-pad/index.js"), "x").unwrap();
    std::fs::write(folder.join("app.pyc"), "x").unwrap();
    std::fs::write(folder.join(".gitignore"), "secret.env\n").unwrap();
    std::fs::write(folder.join("secret.env"), "KEY=1\n").unwrap();

    let state = copy_state(&folder, None).await.expect("looked");
    assert_eq!(
        state,
        CopyState::NeedsStartingPoint {
            files: 3,
            history: false,
            private: 0
        },
        "index.html, src/app.js and .gitignore"
    );
    assert!(
        !folder.join(".git").exists(),
        "looking writes nothing into the folder"
    );

    assert_eq!(save_starting_point(&folder, None).await, Ok(Some(3)));
    assert_eq!(copy_state(&folder, None).await, Ok(CopyState::Ready));
    assert_eq!(
        shell(&folder, &["log", "--format=%s"]),
        starting_point::NOTE
    );
    let saved = shell(&folder, &["ls-files"]);
    assert_eq!(saved, ".gitignore\nindex.html\nsrc/app.js");
    assert_eq!(
        save_starting_point(&folder, None).await,
        Ok(None),
        "asked once: a second yes saves nothing more"
    );
    assert_eq!(shell(&folder, &["rev-list", "--count", "HEAD"]), "1");

    // Now each agent can have its own copy, and the copies do not share files.
    let first = new_agent_copy(&folder, "sovra/beds", None, None)
        .await
        .expect("a copy");
    let second = new_agent_copy(&folder, "sovra/paths", None, None)
        .await
        .expect("another");
    assert_ne!(first.folder, second.folder);
    for copy in [&first, &second] {
        assert_eq!(
            std::fs::read_to_string(copy.folder.join("src/app.js")).unwrap(),
            "let plants = 3;\n"
        );
    }
    std::fs::write(first.folder.join("src/app.js"), "let plants = 9;\n").unwrap();
    assert_eq!(
        std::fs::read_to_string(second.folder.join("src/app.js")).unwrap(),
        "let plants = 3;\n"
    );
}

#[tokio::test]
async fn an_empty_new_project_can_have_a_starting_point() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().canonicalize().unwrap().join("new-idea");
    std::fs::create_dir_all(&folder).unwrap();
    assert_eq!(
        copy_state(&folder, None).await,
        Ok(CopyState::NeedsStartingPoint {
            files: 0,
            history: false,
            private: 0
        })
    );
    assert_eq!(save_starting_point(&folder, None).await, Ok(Some(0)));
    new_agent_copy(&folder, "sovra/first", None, None)
        .await
        .expect("a copy of an empty project");
}

#[tokio::test]
async fn a_history_with_nothing_saved_yet_gets_its_first_saved_state() {
    let (_temp, folder) = plain_folder();
    shell(&folder, &["init", "--quiet", "--initial-branch=main"]);
    shell(&folder, &["config", "commit.gpgsign", "false"]);
    // Someone who has told this computer no name can still save one.
    shell(&folder, &["config", "user.email", ""]);
    shell(&folder, &["config", "user.name", ""]);
    // One file the person already added themselves, one they did not.
    shell(&folder, &["add", "index.html"]);
    assert_eq!(
        copy_state(&folder, None).await,
        Ok(CopyState::NeedsStartingPoint {
            files: 2,
            history: true,
            private: 0
        })
    );
    assert_eq!(save_starting_point(&folder, None).await, Ok(Some(2)));
    assert_eq!(shell(&folder, &["ls-files"]), "index.html\nsrc/app.js");
    assert_eq!(
        shell(&folder, &["log", "--format=%an <%ae>"]),
        format!(
            "{} <{}>",
            starting_point::SAVED_BY.0,
            starting_point::SAVED_BY.1
        )
    );
    assert_eq!(copy_state(&folder, None).await, Ok(CopyState::Ready));
}

#[tokio::test]
async fn a_folder_inside_another_project_never_gets_a_history_of_its_own() {
    let (_temp, outer) = plain_folder();
    shell(&outer, &["init", "--quiet", "--initial-branch=main"]);
    let inner = outer.join("src");
    // The project around it has nothing saved: a starting point here would save
    // all of that project.
    let refused = copy_state(&inner, None).await.expect_err("refused");
    assert_eq!(
        refused,
        CopyError::No(NoCopy::InsideAnotherProject {
            project: "garden".into()
        })
    );
    plain(&refused.words());
    assert_eq!(
        save_starting_point(&inner, None).await,
        Err(refused),
        "a yes changes nothing"
    );
    assert!(!inner.join(".git").exists());
    assert!(
        shell(&outer, &["status", "--porcelain"]).contains("src/"),
        "nothing was saved in the project around it either"
    );
    assert!(
        std::process::Command::new("git")
            .arg("-C")
            .arg(&outer)
            .args(["rev-parse", "--verify", "--quiet", "HEAD"])
            .output()
            .is_ok_and(|output| !output.status.success())
    );

    // Once that project has something saved, the folder is copied with it.
    shell(&outer, &["config", "user.name", "Sovra Test"]);
    shell(&outer, &["config", "user.email", "test@sovra.invalid"]);
    shell(&outer, &["config", "commit.gpgsign", "false"]);
    shell(&outer, &["add", "--all"]);
    shell(&outer, &["commit", "--quiet", "-m", "First"]);
    assert_eq!(copy_state(&inner, None).await, Ok(CopyState::Ready));
    assert_eq!(save_starting_point(&inner, None).await, Ok(None));
    assert!(!inner.join(".git").exists());
}

#[tokio::test]
async fn a_folder_with_too_much_in_it_is_refused_and_left_alone() {
    let (_temp, folder) = plain_folder();
    for number in 0..=starting_point::MAX_FILES {
        std::fs::write(folder.join(format!("note-{number}.txt")), "").unwrap();
    }
    let many = copy_state(&folder, None).await.expect_err("too many files");
    assert_eq!(many, CopyError::No(NoCopy::TooManyFiles));
    assert!(many.words().contains("more than 20,000 files"));
    plain(&many.words());
    assert_eq!(save_starting_point(&folder, None).await, Err(many));
    assert!(!folder.join(".git").exists(), "nothing was started");

    // Few files, but more bytes than every copy should carry. The file is sparse:
    // it claims its size without filling the disk.
    let (_temp, folder) = plain_folder();
    let video = std::fs::File::create(folder.join("holiday.mov")).unwrap();
    video.set_len(starting_point::MAX_BYTES + 1).unwrap();
    let big = copy_state(&folder, None).await.expect_err("too big");
    assert_eq!(big, CopyError::No(NoCopy::TooBig));
    plain(&big.words());
    assert!(!folder.join(".git").exists());
    // Left out by the project's own list, it no longer counts.
    std::fs::write(folder.join(".gitignore"), "*.mov\n").unwrap();
    assert_eq!(
        copy_state(&folder, None).await,
        Ok(CopyState::NeedsStartingPoint {
            files: 3,
            history: false,
            private: 0
        })
    );
}

#[tokio::test]
async fn the_home_folder_is_not_a_project() {
    let (_temp, folder) = plain_folder();
    let refused = copy_state(&folder, Some(&folder)).await.expect_err("home");
    assert_eq!(refused, CopyError::No(NoCopy::NotAProject));
    plain(&refused.words());
    assert!(!folder.join(".git").exists());
}

#[tokio::test]
async fn the_persons_general_folders_are_not_projects() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap().join("ada");
    for place in ["Desktop", "Documents", ".ssh"] {
        let folder = home.join(place);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("note.txt"), "x").unwrap();
        let refused = copy_state(&folder, Some(&home)).await.expect_err(place);
        assert_eq!(refused, CopyError::No(NoCopy::NotAProject), "{place}");
        assert_eq!(
            save_starting_point(&folder, Some(&home)).await,
            Err(refused)
        );
        assert!(!folder.join(".git").exists(), "{place}");
    }
    // The folder that holds the home folder is no project either.
    let above = home.parent().unwrap();
    assert_eq!(
        copy_state(above, Some(&home)).await,
        Err(CopyError::No(NoCopy::NotAProject))
    );
    // One project kept inside Documents is.
    let project = home.join("Documents/garden");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("index.html"), "x").unwrap();
    assert_eq!(
        copy_state(&project, Some(&home)).await,
        Ok(CopyState::NeedsStartingPoint {
            files: 1,
            history: false,
            private: 0
        })
    );
}

#[tokio::test]
async fn a_folder_that_holds_other_projects_is_refused_before_anything_is_written() {
    let (_temp, folder) = plain_folder();
    // One project inside it has something saved, one has a history and nothing
    // saved: git would record the first as a bare link and fail on the second.
    let saved = folder.join("shop");
    std::fs::create_dir_all(&saved).unwrap();
    std::fs::write(saved.join("shop.js"), "x").unwrap();
    shell(&saved, &["init", "--quiet", "--initial-branch=main"]);
    shell(&saved, &["config", "user.name", "Sovra Test"]);
    shell(&saved, &["config", "user.email", "test@sovra.invalid"]);
    shell(&saved, &["config", "commit.gpgsign", "false"]);
    shell(&saved, &["add", "--all"]);
    shell(&saved, &["commit", "--quiet", "-m", "First"]);
    for with_unsaved in [false, true] {
        if with_unsaved {
            let unsaved = folder.join("blog");
            std::fs::create_dir_all(&unsaved).unwrap();
            std::fs::write(unsaved.join("post.md"), "x").unwrap();
            shell(&unsaved, &["init", "--quiet"]);
        }
        let refused = copy_state(&folder, None).await.expect_err("refused");
        assert_eq!(refused, CopyError::No(NoCopy::HoldsOtherProjects));
        assert!(refused.words().contains("holds other projects"));
        plain(&refused.words());
        assert_eq!(
            save_starting_point(&folder, None).await,
            Err(refused),
            "a yes changes nothing"
        );
        assert!(!folder.join(".git").exists(), "nothing was started");
    }
    // The project inside it can be copied by itself.
    assert_eq!(copy_state(&saved, None).await, Ok(CopyState::Ready));
}

#[tokio::test]
async fn files_that_look_private_are_counted_and_never_saved() {
    let (_temp, folder) = plain_folder();
    std::fs::write(folder.join(".env"), "KEY=secret\n").unwrap();
    std::fs::write(folder.join(".env.example"), "KEY=\n").unwrap();
    std::fs::create_dir_all(folder.join("deploy/.aws")).unwrap();
    std::fs::write(folder.join("deploy/server.pem"), "-----BEGIN\n").unwrap();
    std::fs::write(folder.join("deploy/.aws/credentials"), "x\n").unwrap();
    assert_eq!(
        copy_state(&folder, None).await,
        Ok(CopyState::NeedsStartingPoint {
            files: 3,
            history: false,
            private: 3
        }),
        "index.html, src/app.js and the example; .env, the key and the credentials are left out"
    );
    assert!(!folder.join(".git").exists());
    assert_eq!(save_starting_point(&folder, None).await, Ok(Some(3)));
    assert_eq!(
        shell(&folder, &["ls-files"]),
        ".env.example\nindex.html\nsrc/app.js"
    );
    assert!(folder.join(".env").exists(), "the file itself is untouched");
    // A later save of an agent's work leaves them out too, in its own copy as well.
    let copy = new_agent_copy(&folder, "sovra/keys", None, None)
        .await
        .expect("a copy");
    std::fs::write(copy.folder.join(".env"), "KEY=other\n").unwrap();
    std::fs::write(copy.folder.join("new.js"), "x\n").unwrap();
    commit_work(&copy.folder, "Work").await.expect("saved");
    assert_eq!(
        shell(&copy.folder, &["ls-files"]),
        ".env.example\nindex.html\nnew.js\nsrc/app.js"
    );
}

#[tokio::test]
async fn the_persons_own_settings_for_saving_cannot_stop_a_starting_point() {
    let (_temp, folder) = plain_folder();
    shell(&folder, &["init", "--quiet", "--initial-branch=main"]);
    // They sign what they save with a key that is not here, and a check of theirs
    // refuses every save.
    shell(&folder, &["config", "commit.gpgsign", "true"]);
    shell(&folder, &["config", "gpg.program", "false"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let hook = folder.join(".git/hooks/pre-commit");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert_eq!(save_starting_point(&folder, None).await, Ok(Some(2)));
    assert_eq!(copy_state(&folder, None).await, Ok(CopyState::Ready));
}

#[cfg(unix)]
#[tokio::test]
async fn a_starting_point_that_fails_half_way_leaves_the_folder_as_it_was() {
    use std::os::unix::fs::PermissionsExt as _;
    let unreadable = |folder: &Path| {
        let path = folder.join("locked.txt");
        std::fs::write(&path, "x").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Someone who may read everything (root) cannot be shown this failure.
        std::fs::read(&path).is_err()
    };
    // No history before: none is left behind.
    let (_temp, folder) = plain_folder();
    if !unreadable(&folder) {
        return;
    }
    let failed = save_starting_point(&folder, None).await.expect_err("fails");
    assert!(matches!(failed, CopyError::NotSaved(_)), "{failed:?}");
    assert_eq!(failed.words(), starting_point::SAVE_FAILED);
    plain(&failed.words());
    assert!(
        !folder.join(".git").exists(),
        "the history that was begun is removed again"
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("index.html")).unwrap(),
        "<h1>Garden</h1>\n",
        "the person's files are untouched"
    );
    // Once the file can be read, the same yes works.
    std::fs::set_permissions(
        folder.join("locked.txt"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    assert_eq!(save_starting_point(&folder, None).await, Ok(Some(3)));

    // An empty history of the person's own stays, with what they had added.
    let (_temp, folder) = plain_folder();
    shell(&folder, &["init", "--quiet", "--initial-branch=main"]);
    shell(&folder, &["add", "index.html"]);
    assert!(unreadable(&folder));
    let failed = save_starting_point(&folder, None).await.expect_err("fails");
    assert!(matches!(failed, CopyError::NotSaved(_)), "{failed:?}");
    assert!(folder.join(".git").exists(), "their history is theirs");
    assert_eq!(
        shell(&folder, &["diff", "--cached", "--name-only"]),
        "index.html",
        "only what they had added themselves is still added"
    );
    assert!(
        std::process::Command::new("git")
            .arg("-C")
            .arg(&folder)
            .args(["config", "--local", "user.name"])
            .output()
            .is_ok_and(|output| !output.status.success()),
        "no name was written for a save that did not happen"
    );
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
