use super::*;
use sovra_core::code::{FileState, WORKTREES_DIR, git_map::TrackingKind};

// Most of these tests hold no password, so nobody has chosen anything about one. The
// tests that do are in `secrets_tests.rs`.

async fn save_starting_point(dir: &Path, home: Option<&Path>) -> Result<Option<usize>, CopyError> {
    match super::save_starting_point(dir, home, &Agreed::default()).await? {
        StartSaved::Now(files) => Ok(Some(files)),
        StartSaved::Before => Ok(None),
        StartSaved::AskAgain { secret, .. } => panic!("asked about {secret:?}"),
    }
}

async fn bring_in(folder: &Path, project: &Path, title: &str) -> Result<String, NotBroughtIn> {
    super::bring_in(folder, project, title, &[]).await
}

async fn commit_work(dir: &Path, message: &str) -> Result<(), String> {
    let found = super::commit_work(dir, message, &[]).await?;
    assert_eq!(found, Vec::<String>::new());
    Ok(())
}

async fn save_project_changes(project: &Path, files: &[String]) -> Result<usize, String> {
    super::save_project_changes(project, files, &[])
        .await
        .map(|saved| saved.expect("no password in them"))
}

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
    run(&["config", "core.excludesFile", ".git/no-excludes"]);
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
    let tree = checkout_status(&folder)
        .await
        .expect("status")
        .expect("a repository");
    assert_eq!(tree.branch.as_deref(), Some("feat/a"));
    let linked = Path::new(tree.linked_root.as_deref().expect("linked worktree"));
    assert_eq!(
        linked.canonicalize().unwrap(),
        expected_root.canonicalize().unwrap()
    );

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

pub(super) fn shell(dir: &Path, args: &[&str]) -> String {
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
async fn overview_follows_the_real_merge_graph_and_only_lists_files_in_open_checkouts() {
    let repo = repository();
    let dir = repo.path();
    let first = shell(dir, &["rev-parse", "HEAD"]);
    let folders = tempfile::tempdir().unwrap();
    let other = folders.path().join("other checkout");
    shell(
        dir,
        &["worktree", "add", "-b", "feature", other.to_str().unwrap()],
    );
    shell(&other, &["commit", "--allow-empty", "-m", "Feature"]);
    let feature = shell(&other, &["rev-parse", "HEAD"]);
    shell(dir, &["commit", "--allow-empty", "-m", "Main"]);
    let main = shell(dir, &["rev-parse", "HEAD"]);
    shell(dir, &["merge", "--no-ff", "-m", "Joined", "feature"]);
    let merged = shell(dir, &["rev-parse", "HEAD"]);
    shell(dir, &["config", "log.showSignature", "true"]);
    std::fs::write(other.join("unopened.txt"), "not for the map").unwrap();
    shell(dir, &["mv", "README.md", "read me.md"]);
    std::fs::write(dir.join("read me.md"), "edited").unwrap();
    std::fs::write(dir.join("new file"), "new").unwrap();

    let map = overview(dir, &[]).await.unwrap().unwrap();
    assert_eq!(map.history.len(), 4);
    let latest = &map.history[0];
    assert_eq!(latest.id, merged);
    assert_eq!(latest.parents, [main, feature]);
    assert_eq!(latest.subject, "Joined");
    assert_eq!(latest.author, "Sovra Test");
    assert_ne!(latest.date, "");
    assert_eq!(map.history[3].id, first);
    assert_eq!(map.history[3].parents, Vec::<String>::new());
    let status = map.rows[0].status.as_ref().unwrap();
    let changed = status
        .files
        .iter()
        .find(|file| file.path == "read me.md")
        .unwrap();
    assert_eq!(changed.staged, FileState::Renamed);
    assert_eq!(changed.unstaged, FileState::Modified);
    assert_eq!(changed.original.as_deref(), Some("README.md"));
    assert!(
        status
            .files
            .iter()
            .any(|file| file.unstaged == FileState::Untracked)
    );
    let other = map.rows[1].worktree.as_ref().unwrap().path.clone();
    assert!(map.rows[1].status.is_none());

    let map = overview(dir, &[other]).await.unwrap().unwrap();
    assert_eq!(
        map.rows[1].status.as_ref().unwrap().files[0].path,
        "unopened.txt"
    );
    assert_eq!(shell(dir, &["rev-parse", "HEAD"]), merged);
}

#[tokio::test]
async fn overview_reading_a_diverged_or_missing_upstream_never_fetches_or_switches() {
    let repo = repository();
    let dir = repo.path();
    shell(dir, &["remote", "add", "origin", "unused"]);
    shell(dir, &["switch", "--detach"]);
    shell(dir, &["commit", "--allow-empty", "-m", "Server copy"]);
    shell(dir, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let detached = overview(dir, &[]).await.unwrap().unwrap();
    assert!(detached.rows[0].branch.is_none());
    assert_eq!(detached.history[0].subject, "Server copy");
    shell(dir, &["switch", "main"]);
    shell(dir, &["branch", "--set-upstream-to=origin/main"]);
    shell(dir, &["commit", "--allow-empty", "-m", "Local copy"]);

    let map = overview(dir, &[]).await.unwrap().unwrap();
    let tracking = map.rows[0].tracking.as_ref().unwrap();
    assert_eq!(tracking.upstream, "origin/main");
    assert_eq!(tracking.kind, TrackingKind::Remote);
    assert_eq!(
        (tracking.ahead, tracking.behind, tracking.gone),
        (1, 1, false)
    );
    shell(dir, &["update-ref", "-d", "refs/remotes/origin/main"]);
    let map = overview(dir, &[]).await.unwrap().unwrap();
    let tracking = map.rows[0].tracking.as_ref().unwrap();
    assert!(tracking.gone);
    assert_eq!(tracking.kind, TrackingKind::Remote);
    assert_eq!(tracking.upstream, "origin/main");
    assert_eq!(map.history[0].subject, "Local copy");
    assert_eq!(shell(dir, &["branch", "--show-current"]), "main");
}

#[tokio::test]
async fn a_local_upstream_named_like_a_remote_is_comparison_only() {
    let repo = repository();
    let dir = repo.path();
    shell(dir, &["branch", "origin/main"]);
    shell(dir, &["branch", "--set-upstream-to=refs/heads/origin/main"]);
    shell(dir, &["commit", "--allow-empty", "-m", "Local change"]);
    let map = overview(dir, &[]).await.unwrap().unwrap();
    let tracking = map.rows[0].tracking.as_ref().unwrap();
    assert_eq!(tracking.kind, TrackingKind::Local);
    assert_eq!(tracking.upstream, "origin/main");
    assert_eq!((tracking.ahead, tracking.behind), (1, 0));
}

#[tokio::test]
async fn overview_shows_submodule_edits_that_would_block_a_merge() {
    let repo = repository();
    let nested = repository();
    let dir = repo.path();
    shell(
        dir,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            nested.path().to_str().unwrap(),
            "embedded",
        ],
    );
    shell(dir, &["commit", "--quiet", "-m", "Include the submodule"]);
    shell(dir, &["config", "submodule.embedded.ignore", "all"]);
    std::fs::write(dir.join("embedded/README.md"), "draft").unwrap();
    assert_eq!(shell(dir, &["status", "--porcelain=v2"]), "");
    let map = overview(dir, &[]).await.unwrap().unwrap();
    let files = &map.rows[0].status.as_ref().unwrap().files;
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, "embedded");
    assert_eq!(files[0].unstaged, FileState::Modified);
}

#[tokio::test]
async fn overview_before_the_first_commit_can_show_local_work_without_history() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    shell(dir, &["init", "--initial-branch=main"]);
    std::fs::write(dir.join("new.txt"), "new").unwrap();
    let map = overview(dir, &[]).await.unwrap().unwrap();
    assert_eq!(map.history.len(), 0);
    assert_eq!(map.rows[0].branch.as_deref(), Some("main"));
    assert!(map.rows[0].commit.is_none());
    assert_eq!(
        map.rows[0].status.as_ref().unwrap().files[0].path,
        "new.txt"
    );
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

    let checkout = status(&tree).await.expect("git").expect("a copy");
    let files = copy_changes(&tree.join("web"), &root.join("web"), 10, &checkout)
        .await
        .expect("git");
    assert_eq!(files, ["saved.txt", "src/app.txt"]);
    // From the top of a copy everything is named as before.
    let all = copy_changes(&tree, &root, 10, &checkout)
        .await
        .expect("git");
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
        Err(NotBroughtIn::Said(
            "There is nothing new to bring in.".to_owned()
        ))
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
        Err(NotBroughtIn::Said(
            sovra_core::code::board::NOTHING_TO_BRING_IN.to_owned()
        ))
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
    assert_eq!(
        error,
        NotBroughtIn::Clash {
            files: vec!["README.md".into()],
            branches: Vec::new(),
        },
        "the person's own change on main is nobody's agent"
    );
    assert_eq!(shell(repo.path(), &["rev-parse", "HEAD"]), before);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("README.md")).unwrap(),
        "ours\n"
    );
    // The same file edited but not saved in the project stops it too, and says so.
    shell(repo.path(), &["reset", "--quiet", "--hard", "HEAD~1"]);
    std::fs::write(repo.path().join("README.md"), "unsaved\n").unwrap();
    assert_eq!(
        bring_in(&copy.folder, repo.path(), "Theirs").await,
        Err(NotBroughtIn::Unsaved {
            files: vec!["README.md".into()],
            secret: Vec::new(),
        })
    );
    assert_eq!(
        std::fs::read_to_string(repo.path().join("README.md")).unwrap(),
        "unsaved\n"
    );
}

/// `first\nsecond\n…` with line `at` replaced by `with`.
fn lines(at: usize, with: &str) -> String {
    (1..=6)
        .map(|line| {
            if line == at {
                format!("{with}\n")
            } else {
                format!("line {line}\n")
            }
        })
        .collect()
}

/// A project with a six-line page saved in it.
fn project_with_page() -> tempfile::TempDir {
    let repo = repository();
    std::fs::write(repo.path().join("page.txt"), lines(0, "")).unwrap();
    shell(repo.path(), &["add", "page.txt"]);
    shell(repo.path(), &["commit", "--quiet", "-m", "Page"]);
    repo
}

#[tokio::test]
async fn two_agents_that_changed_the_same_lines_name_each_other_and_fit_by_catching_up() {
    let repo = project_with_page();
    let header = new_agent_copy(repo.path(), "sovra/fix-the-header", None, None)
        .await
        .unwrap();
    let footer = new_agent_copy(repo.path(), "sovra/fix-the-footer", None, None)
        .await
        .unwrap();
    std::fs::write(header.folder.join("page.txt"), lines(1, "header")).unwrap();
    std::fs::write(footer.folder.join("page.txt"), lines(1, "footer")).unwrap();
    assert_eq!(
        copy_behind(&footer.folder, repo.path()).await,
        Ok(Some(false))
    );
    assert_eq!(
        bring_in(&header.folder, repo.path(), "Fix the header").await,
        Ok("main".to_owned())
    );
    // The project has moved on from the second copy.
    assert_eq!(
        copy_behind(&footer.folder, repo.path()).await,
        Ok(Some(true))
    );
    let before = shell(repo.path(), &["rev-parse", "HEAD"]);
    let error = bring_in(&footer.folder, repo.path(), "Fix the footer")
        .await
        .unwrap_err();
    assert_eq!(
        error,
        NotBroughtIn::Clash {
            files: vec!["page.txt".into()],
            branches: vec!["sovra/fix-the-header".into()],
        }
    );
    assert_eq!(shell(repo.path(), &["rev-parse", "HEAD"]), before);
    assert!(!shell(repo.path(), &["status", "--porcelain"]).contains("page.txt"));
    // What the fixed request asks the agent to do: take the project's work into its
    // copy and keep both changes. Then it goes in.
    let merged = std::process::Command::new("git")
        .arg("-C")
        .arg(&footer.folder)
        .args(["merge", "--quiet", "main"])
        .output()
        .unwrap();
    assert!(
        !merged.status.success(),
        "the agent meets the overlap in its copy"
    );
    std::fs::write(
        footer.folder.join("page.txt"),
        lines(1, "header and footer"),
    )
    .unwrap();
    shell(&footer.folder, &["commit", "--quiet", "-am", "Both"]);
    assert_eq!(
        copy_behind(&footer.folder, repo.path()).await,
        Ok(Some(false))
    );
    assert_eq!(
        bring_in(&footer.folder, repo.path(), "Fix the footer").await,
        Ok("main".to_owned())
    );
    assert_eq!(
        std::fs::read_to_string(repo.path().join("page.txt")).unwrap(),
        lines(1, "header and footer")
    );
}

#[tokio::test]
async fn unsaved_project_files_in_the_way_are_named_and_saved_only_when_listed() {
    let repo = project_with_page();
    let copy = new_agent_copy(repo.path(), "sovra/notes", None, None)
        .await
        .unwrap();
    std::fs::write(copy.folder.join("page.txt"), lines(6, "agent")).unwrap();
    std::fs::write(copy.folder.join("new.txt"), "agent\n").unwrap();
    // In the way: an unsaved edit to a file the work changes, and a new file of the
    // same name as one it adds. Not in the way: an unrelated new file.
    std::fs::write(repo.path().join("page.txt"), lines(1, "person")).unwrap();
    std::fs::create_dir(repo.path().join("drafts")).unwrap();
    std::fs::write(repo.path().join("drafts/mine.txt"), "mine\n").unwrap();
    std::fs::write(repo.path().join("new.txt"), "person\n").unwrap();
    let before = shell(repo.path(), &["rev-parse", "HEAD"]);
    assert_eq!(
        bring_in(&copy.folder, repo.path(), "Notes").await,
        Err(NotBroughtIn::Unsaved {
            files: vec!["new.txt".into(), "page.txt".into()],
            secret: Vec::new(),
        })
    );
    assert_eq!(shell(repo.path(), &["rev-parse", "HEAD"]), before);
    let unsaved = unsaved_files(repo.path()).await.unwrap();
    assert_eq!(unsaved, ["drafts/mine.txt", "new.txt", "page.txt"]);
    // Only what the person was shown is saved; the files themselves do not change.
    assert_eq!(
        save_project_changes(repo.path(), &["page.txt".into()]).await,
        Ok(1)
    );
    assert_eq!(
        shell(repo.path(), &["log", "-1", "--format=%s"]),
        bring_in::SAVE_NOTE
    );
    assert_eq!(
        std::fs::read_to_string(repo.path().join("page.txt")).unwrap(),
        lines(1, "person")
    );
    assert_eq!(
        unsaved_files(repo.path()).await.unwrap(),
        ["drafts/mine.txt", "new.txt"]
    );
    assert_eq!(
        bring_in(&copy.folder, repo.path(), "Notes").await,
        Err(NotBroughtIn::Unsaved {
            files: vec!["new.txt".into()],
            secret: Vec::new(),
        })
    );
    save_project_changes(repo.path(), &["new.txt".into()])
        .await
        .unwrap();
    // Both files were saved with different words, so they clash now: said as such.
    assert!(matches!(
        bring_in(&copy.folder, repo.path(), "Notes").await,
        Err(NotBroughtIn::Clash { .. })
    ));
    assert!(repo.path().join("drafts/mine.txt").exists());
    assert_eq!(
        unsaved_files(repo.path()).await.unwrap(),
        ["drafts/mine.txt"]
    );
}

#[tokio::test]
async fn saving_the_projects_changes_leaves_what_the_person_staged_alone() {
    let repo = project_with_page();
    std::fs::write(repo.path().join("page.txt"), lines(2, "two")).unwrap();
    std::fs::write(repo.path().join("README.md"), "staged\n").unwrap();
    shell(repo.path(), &["add", "README.md"]);
    assert_eq!(
        save_project_changes(repo.path(), &["page.txt".into()]).await,
        Ok(1)
    );
    assert_eq!(
        shell(repo.path(), &["show", "--name-only", "--format=", "HEAD"]),
        "page.txt"
    );
    assert_eq!(
        shell(repo.path(), &["diff", "--cached", "--name-only"]),
        "README.md"
    );
}

#[tokio::test]
async fn a_bring_in_that_stops_part_way_is_undone_and_said_so() {
    let repo = project_with_page();
    let copy = new_agent_copy(repo.path(), "sovra/api", None, None)
        .await
        .unwrap();
    std::fs::write(copy.folder.join("api.txt"), "api\n").unwrap();
    // The project moved on too, so joining them makes a step of its own.
    std::fs::write(repo.path().join("README.md"), "moved on\n").unwrap();
    shell(repo.path(), &["commit", "--quiet", "-am", "Moved on"]);
    // A check of the person's own refuses the joining step half way.
    let hooks = repo.path().join(".git/test-hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let hook = hooks.join("pre-merge-commit");
    std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    shell(
        repo.path(),
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    let before = shell(repo.path(), &["rev-parse", "HEAD"]);
    assert_eq!(
        bring_in(&copy.folder, repo.path(), "Write the API").await,
        Err(NotBroughtIn::Said(bring_in::UNDONE.to_owned()))
    );
    assert_eq!(shell(repo.path(), &["rev-parse", "HEAD"]), before);
    assert!(!repo.path().join("api.txt").exists());
    assert!(
        std::process::Command::new("git")
            .arg("-C")
            .arg(repo.path())
            .args(["rev-parse", "--verify", "--quiet", "MERGE_HEAD"])
            .status()
            .is_ok_and(|status| !status.success()),
        "nothing half done is left"
    );
    assert_eq!(shell(repo.path(), &["status", "--porcelain"]), "");
}

#[tokio::test]
async fn an_earlier_bring_in_sovra_was_closed_during_is_undone_and_said_so() {
    let repo = project_with_page();
    let copy = new_agent_copy(repo.path(), "sovra/api", None, None)
        .await
        .unwrap();
    std::fs::write(copy.folder.join("api.txt"), "api\n").unwrap();
    shell(&copy.folder, &["add", "api.txt"]);
    shell(&copy.folder, &["commit", "--quiet", "-m", "API"]);
    // Sovra was closed half way through joining this copy's work, which it had noted.
    shell(
        repo.path(),
        &["merge", "--quiet", "--no-commit", "--no-ff", "sovra/api"],
    );
    let tip = shell(repo.path(), &["rev-parse", "sovra/api"]);
    let tree = shell(repo.path(), &["write-tree"]);
    note_try(repo.path(), &tip, &tree).await;
    let before = shell(repo.path(), &["rev-parse", "HEAD"]);
    assert_eq!(
        bring_in(&copy.folder, repo.path(), "Write the API").await,
        Err(NotBroughtIn::Said(bring_in::EARLIER_UNDONE.to_owned()))
    );
    assert_eq!(shell(repo.path(), &["rev-parse", "HEAD"]), before);
    assert_eq!(shell(repo.path(), &["status", "--porcelain"]), "");
    assert_eq!(
        bring_in(&copy.folder, repo.path(), "Write the API").await,
        Ok("main".to_owned())
    );
    assert!(repo.path().join("api.txt").exists());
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
    assert!(
        matches!(&error, NotBroughtIn::Said(words) if words.contains("isn't finished")),
        "{error:?}"
    );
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
async fn a_merge_of_the_agents_work_the_person_began_keeps_what_they_staged() {
    let repo = project_with_page();
    let copy = new_agent_copy(repo.path(), "sovra/api", None, None)
        .await
        .unwrap();
    std::fs::write(copy.folder.join("api.txt"), "api\n").unwrap();
    shell(&copy.folder, &["add", "api.txt"]);
    shell(&copy.folder, &["commit", "--quiet", "-m", "API"]);
    // The person began joining the agent's work themselves, to look it over, and
    // staged a fix of their own on top. Sovra noted nothing.
    shell(
        repo.path(),
        &["merge", "--quiet", "--no-commit", "--no-ff", "sovra/api"],
    );
    std::fs::write(repo.path().join("api.txt"), "api, fixed\n").unwrap();
    shell(repo.path(), &["add", "api.txt"]);
    let error = bring_in(&copy.folder, repo.path(), "Write the API")
        .await
        .unwrap_err();
    assert!(
        matches!(&error, NotBroughtIn::Said(words) if words.contains("isn't finished")),
        "{error:?}"
    );
    assert_ne!(
        shell(repo.path(), &["rev-parse", "--verify", "MERGE_HEAD"]),
        "",
        "their merge is still open"
    );
    assert_eq!(
        shell(repo.path(), &["show", ":api.txt"]),
        "api, fixed",
        "what they staged is still staged"
    );
    // A note Sovra left from its own try does not make it undo a merge whose staged
    // result is not the one Sovra worked out.
    let tip = shell(repo.path(), &["rev-parse", "sovra/api"]);
    note_try(
        repo.path(),
        &tip,
        "0000000000000000000000000000000000000000",
    )
    .await;
    let error = bring_in(&copy.folder, repo.path(), "Write the API")
        .await
        .unwrap_err();
    assert!(
        matches!(&error, NotBroughtIn::Said(words) if words.contains("isn't finished")),
        "{error:?}"
    );
    assert_eq!(shell(repo.path(), &["show", ":api.txt"]), "api, fixed");
}

#[tokio::test]
async fn a_file_kept_only_on_this_computer_is_never_replaced_or_offered_for_saving() {
    let repo = repository();
    std::fs::write(repo.path().join(".gitignore"), "secret.json\n").unwrap();
    shell(repo.path(), &["add", ".gitignore"]);
    shell(
        repo.path(),
        &["commit", "--quiet", "-m", "Keep secrets out"],
    );
    std::fs::write(repo.path().join("secret.json"), "my keys\n").unwrap();
    let copy = new_agent_copy(repo.path(), "sovra/settings", None, None)
        .await
        .unwrap();
    // The agent stops leaving the file out and saves its own.
    std::fs::write(copy.folder.join(".gitignore"), "").unwrap();
    std::fs::write(copy.folder.join("secret.json"), "the agent's\n").unwrap();
    let before = shell(repo.path(), &["rev-parse", "HEAD"]);
    let error = bring_in(&copy.folder, repo.path(), "Add settings")
        .await
        .unwrap_err();
    assert_eq!(
        error,
        NotBroughtIn::Said(bring_in::private_in_the_way(
            "Add settings",
            &["secret.json".into()]
        ))
    );
    assert_eq!(shell(repo.path(), &["rev-parse", "HEAD"]), before);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("secret.json")).unwrap(),
        "my keys\n"
    );
    // Once the person moves theirs, the work goes in.
    std::fs::rename(
        repo.path().join("secret.json"),
        repo.path().join("secret.mine.json"),
    )
    .unwrap();
    assert_eq!(
        bring_in(&copy.folder, repo.path(), "Add settings").await,
        Ok("main".to_owned())
    );
}

#[tokio::test]
async fn something_staged_in_a_project_that_moved_on_is_named_and_can_be_saved() {
    let repo = project_with_page();
    let copy = new_agent_copy(repo.path(), "sovra/api", None, None)
        .await
        .unwrap();
    std::fs::write(copy.folder.join("api.txt"), "api\n").unwrap();
    // The project moved on, so joining makes a step of its own, and the person has
    // staged a file the work does not touch.
    std::fs::write(repo.path().join("README.md"), "moved on\n").unwrap();
    shell(repo.path(), &["commit", "--quiet", "-am", "Moved on"]);
    std::fs::write(repo.path().join("notes.txt"), "notes\n").unwrap();
    shell(repo.path(), &["add", "notes.txt"]);
    let before = shell(repo.path(), &["rev-parse", "HEAD"]);
    assert_eq!(
        bring_in(&copy.folder, repo.path(), "Write the API").await,
        Err(NotBroughtIn::Unsaved {
            files: vec!["notes.txt".into()],
            secret: Vec::new(),
        })
    );
    assert_eq!(shell(repo.path(), &["rev-parse", "HEAD"]), before);
    assert_eq!(
        save_project_changes(repo.path(), &["notes.txt".into()]).await,
        Ok(1)
    );
    assert_eq!(
        bring_in(&copy.folder, repo.path(), "Write the API").await,
        Ok("main".to_owned())
    );
    assert!(repo.path().join("api.txt").exists());
}

#[tokio::test]
async fn git_refusing_to_join_unrelated_work_is_said_without_its_own_words() {
    let repo = project_with_page();
    let copy = new_agent_copy(repo.path(), "sovra/api", None, None)
        .await
        .unwrap();
    // The copy's line of work no longer shares anything with the project.
    shell(
        &copy.folder,
        &["switch", "--quiet", "--orphan", "sovra/elsewhere"],
    );
    std::fs::write(copy.folder.join("api.txt"), "api\n").unwrap();
    shell(&copy.folder, &["add", "api.txt"]);
    shell(&copy.folder, &["commit", "--quiet", "-m", "API"]);
    let before = shell(repo.path(), &["rev-parse", "HEAD"]);
    assert_eq!(
        bring_in(&copy.folder, repo.path(), "Write the API").await,
        Err(NotBroughtIn::Said(bring_in::NOT_READ.to_owned()))
    );
    assert_eq!(shell(repo.path(), &["rev-parse", "HEAD"]), before);
}

#[tokio::test]
async fn a_copy_that_only_caught_up_with_the_project_is_not_blamed_for_a_clash() {
    let repo = project_with_page();
    let header = new_agent_copy(repo.path(), "sovra/fix-the-header", None, None)
        .await
        .unwrap();
    let footer = new_agent_copy(repo.path(), "sovra/fix-the-footer", None, None)
        .await
        .unwrap();
    let menu = new_agent_copy(repo.path(), "sovra/fix-the-menu", None, None)
        .await
        .unwrap();
    std::fs::write(header.folder.join("page.txt"), lines(1, "header")).unwrap();
    std::fs::write(footer.folder.join("page.txt"), lines(1, "footer")).unwrap();
    std::fs::write(menu.folder.join("menu.txt"), "menu\n").unwrap();
    shell(&menu.folder, &["add", "menu.txt"]);
    shell(&menu.folder, &["commit", "--quiet", "-m", "Menu"]);
    assert_eq!(
        bring_in(&header.folder, repo.path(), "Fix the header").await,
        Ok("main".to_owned())
    );
    // The menu agent updates its copy from the project, as Sovra asks it to.
    shell(&menu.folder, &["merge", "--quiet", "--no-edit", "main"]);
    assert_eq!(
        bring_in(&footer.folder, repo.path(), "Fix the footer").await,
        Err(NotBroughtIn::Clash {
            files: vec!["page.txt".into()],
            branches: vec!["sovra/fix-the-header".into()],
        })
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
        matches!(&error, NotBroughtIn::Said(words) if words.contains("README.md") && words.contains("part way through")),
        "{error:?}"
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
pub(super) fn plain_folder() -> (tempfile::TempDir, PathBuf) {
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
            private: 0,
            secret: Vec::new(),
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
            private: 0,
            secret: Vec::new(),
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
            private: 0,
            secret: Vec::new(),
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
            private: 0,
            secret: Vec::new(),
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
            private: 0,
            secret: Vec::new(),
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
            private: 3,
            secret: Vec::new(),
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
