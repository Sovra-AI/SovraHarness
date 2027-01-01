use super::*;
use crate::code::git::tests::repository;
use sovra_core::code::changes::FileStat;

/// Runs git in a repository made for the test.
fn run(dir: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("git is installed for these tests");
    assert!(status.success(), "git {args:?}");
}

fn write(dir: &Path, path: &str, text: &str) {
    let file = dir.join(path);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).expect("folder");
    }
    std::fs::write(file, text).expect("write");
}

/// A copy of `repo` on its own branch, as Sovra makes one for a session.
fn copy_of(repo: &Path, branch: &str) -> std::path::PathBuf {
    let copy = repo.join(".sovra").join("worktrees").join(branch);
    run(
        repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            branch,
            copy.to_str().expect("a plain path"),
        ],
    );
    copy
}

fn stat(path: &str, added: usize, removed: usize) -> FileStat {
    FileStat {
        path: path.to_owned(),
        added,
        removed,
        created: false,
        deleted: false,
        saved: false,
    }
}

#[tokio::test]
async fn a_folder_without_git_has_no_history() {
    let temp = tempfile::tempdir().expect("temporary folder");
    write(temp.path(), "notes.txt", "hello\n");
    let read = changes(temp.path(), None).await.expect("read");
    assert_eq!(read.against, Against::NoHistory);
    assert_eq!(read.files, Vec::new());
    assert_eq!((read.more, read.unsaved), (0, 0));
}

#[tokio::test]
async fn a_clean_folder_has_no_changes() {
    let repo = repository();
    let read = changes(repo.path(), None).await.expect("read");
    assert_eq!(read.against, Against::LastSave);
    assert!(read.none_changed());
    assert_eq!(read.unsaved, 0);
}

#[tokio::test]
async fn the_project_folder_is_counted_against_its_last_save() {
    let repo = repository();
    let dir = repo.path();
    write(dir, "src/old.rs", "one\ntwo\nthree\n");
    run(dir, &["add", "."]);
    run(dir, &["commit", "--quiet", "-m", "Second"]);

    write(dir, "README.md", "hello\nworld\nagain\n");
    std::fs::remove_file(dir.join("src/old.rs")).expect("remove");
    write(dir, "src/new file.rs", "fn main() {}\nfn other() {}");
    write(dir, "logo.bin", "\0\0\0\n\0");
    write(dir, "staged.rs", "a\n");
    run(dir, &["add", "staged.rs"]);
    write(dir, ".gitignore", "*.log\n");
    write(dir, "build.log", "noise\n");

    let read = changes(dir, None).await.expect("read");
    assert_eq!(read.against, Against::LastSave);
    assert_eq!(
        read.files,
        vec![
            FileStat {
                created: true,
                ..stat(".gitignore", 1, 0)
            },
            stat("README.md", 2, 0),
            // Not text: listed, with no lines to count.
            FileStat {
                created: true,
                ..stat("logo.bin", 0, 0)
            },
            // A last line without a line end is a line.
            FileStat {
                created: true,
                ..stat("src/new file.rs", 2, 0)
            },
            FileStat {
                deleted: true,
                ..stat("src/old.rs", 0, 3)
            },
            // Staged and not saved: new, and counted by git itself.
            FileStat {
                created: true,
                ..stat("staged.rs", 1, 0)
            },
        ]
    );
    assert_eq!((read.more, read.unsaved), (0, 6));
}

#[tokio::test]
async fn a_repository_with_nothing_saved_lists_every_file_as_new() {
    let temp = tempfile::tempdir().expect("temporary folder");
    run(temp.path(), &["init", "--quiet", "--initial-branch=main"]);
    write(temp.path(), "a.rs", "one\ntwo\n");
    write(temp.path(), "b.rs", "one\n");
    run(temp.path(), &["add", "a.rs"]);
    let read = changes(temp.path(), None).await.expect("read");
    assert_eq!(read.against, Against::LastSave);
    assert_eq!(
        read.files,
        vec![
            FileStat {
                created: true,
                ..stat("a.rs", 2, 0)
            },
            FileStat {
                created: true,
                ..stat("b.rs", 1, 0)
            },
        ]
    );
    assert_eq!(read.unsaved, 2);
}

#[tokio::test]
async fn a_copy_is_counted_from_where_it_left_the_project() {
    let repo = repository();
    let project = repo.path();
    let copy = copy_of(project, "side");

    // Saved in the copy.
    write(&copy, "src/saved.rs", "one\ntwo\nthree\n");
    run(&copy, &["add", "."]);
    run(&copy, &["commit", "--quiet", "-m", "Saved in the copy"]);
    // Saved, then changed again without saving.
    write(&copy, "src/both.rs", "one\n");
    run(&copy, &["add", "."]);
    run(&copy, &["commit", "--quiet", "-m", "More"]);
    write(&copy, "src/both.rs", "one\ntwo\n");
    // Never saved.
    write(&copy, "README.md", "hello\nworld\n");
    write(&copy, "notes.txt", "a\nb\n");

    // The project moves on after the copy left it. Counting against the branch
    // as it is now would show this file as taken out by the copy.
    write(project, "later.rs", "added in the project\n");
    run(project, &["add", "later.rs"]);
    run(
        project,
        &["commit", "--quiet", "-m", "Later in the project"],
    );

    let read = changes(&copy, Some(project)).await.expect("read");
    assert_eq!(
        read.against,
        Against::Project {
            branch: "main".into()
        }
    );
    assert_eq!(
        read.files,
        vec![
            stat("README.md", 1, 0),
            FileStat {
                created: true,
                ..stat("notes.txt", 2, 0)
            },
            FileStat {
                created: true,
                ..stat("src/both.rs", 2, 0)
            },
            FileStat {
                created: true,
                saved: true,
                ..stat("src/saved.rs", 3, 0)
            },
        ]
    );
    assert_eq!((read.more, read.unsaved), (0, 3));

    // The same folder read as a project folder counts only what is unsaved.
    let alone = changes(&copy, None).await.expect("read");
    assert_eq!(alone.against, Against::LastSave);
    let paths: Vec<&str> = alone.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(paths, ["README.md", "notes.txt", "src/both.rs"]);
    assert_eq!(alone.files[2], stat("src/both.rs", 1, 0));
}

#[tokio::test]
async fn a_copy_names_the_commit_when_the_project_has_no_branch() {
    let repo = repository();
    let project = repo.path();
    let copy = copy_of(project, "side");
    run(project, &["checkout", "--quiet", "--detach"]);
    write(&copy, "README.md", "changed\n");
    let read = changes(&copy, Some(project)).await.expect("read");
    let Against::Project { branch } = read.against else {
        panic!("counted against the project: {:?}", read.against);
    };
    assert_eq!(branch.len(), 7, "{branch}");
    assert!(branch.chars().all(|c| c.is_ascii_hexdigit()), "{branch}");
    assert_eq!(read.files, vec![stat("README.md", 1, 1)]);
}

#[tokio::test]
async fn a_copy_of_another_repository_is_counted_against_its_own_last_save() {
    let project = repository();
    // Not a copy of `project` at all: its history shares nothing with it.
    let stranger = tempfile::tempdir().expect("temporary folder");
    let dir = stranger.path();
    run(dir, &["init", "--quiet", "--initial-branch=main"]);
    run(dir, &["config", "user.name", "Sovra Test"]);
    run(dir, &["config", "user.email", "test@sovra.invalid"]);
    run(dir, &["config", "commit.gpgsign", "false"]);
    write(dir, "own.rs", "one\n");
    run(dir, &["add", "."]);
    run(dir, &["commit", "--quiet", "-m", "Own"]);
    write(dir, "own.rs", "one\ntwo\n");

    let read = changes(dir, Some(project.path())).await.expect("read");
    assert_eq!(read.against, Against::LastSave);
    assert_eq!(read.files, vec![stat("own.rs", 1, 0)]);
}

#[tokio::test]
async fn a_project_in_one_folder_of_a_repository_counts_only_that_folder() {
    let repo = repository();
    let dir = repo.path();
    write(dir, "web/app.js", "one\n");
    write(dir, "api/main.rs", "one\n");
    run(dir, &["add", "."]);
    run(dir, &["commit", "--quiet", "-m", "Two parts"]);
    write(dir, "web/app.js", "one\ntwo\n");
    write(dir, "web/new.js", "x\n");
    write(dir, "api/main.rs", "changed\n");

    let read = changes(&dir.join("web"), None).await.expect("read");
    assert_eq!(
        read.files,
        vec![
            stat("app.js", 1, 0),
            FileStat {
                created: true,
                ..stat("new.js", 1, 0)
            },
        ],
        "paths are from the session's folder, and the rest is left out"
    );
}

#[tokio::test]
async fn more_files_than_fit_are_counted() {
    use sovra_core::code::changes::MAX_CHANGE_FILES;
    let repo = repository();
    for n in 0..MAX_CHANGE_FILES + 5 {
        write(repo.path(), &format!("many/file{n:04}.txt"), "x\n");
    }
    let read = changes(repo.path(), None).await.expect("read");
    assert_eq!(read.files.len(), MAX_CHANGE_FILES);
    assert_eq!(read.more, 5);
    assert_eq!(read.unsaved, MAX_CHANGE_FILES + 5);
    assert!(
        read.files
            .iter()
            .all(|file| file.created && file.added == 1)
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_new_link_is_listed_without_reading_where_it_points() {
    let repo = repository();
    let outside = tempfile::tempdir().expect("temporary folder");
    write(outside.path(), "secret.txt", "one\ntwo\nthree\n");
    std::os::unix::fs::symlink(
        outside.path().join("secret.txt"),
        repo.path().join("link.txt"),
    )
    .expect("link");
    let read = changes(repo.path(), None).await.expect("read");
    assert_eq!(
        read.files,
        vec![FileStat {
            created: true,
            ..stat("link.txt", 0, 0)
        }]
    );
}

#[tokio::test]
async fn a_file_saved_as_taken_out_and_written_again_is_there_and_unsaved() {
    let repo = repository();
    let project = repo.path();
    let copy = copy_of(project, "side");
    // The copy saves the file as taken out, then writes it again without
    // telling git: against the project git counts it as gone, and new.
    run(&copy, &["rm", "--quiet", "README.md"]);
    run(&copy, &["commit", "--quiet", "-m", "Take it out"]);
    write(&copy, "README.md", "back\nwith\nthree lines\n");

    let read = changes(&copy, Some(project)).await.expect("read");
    assert_eq!(
        read.files,
        vec![stat("README.md", 3, 1)],
        "there, not saved, and not new: the project has it"
    );
    assert_eq!((read.more, read.unsaved), (0, 1));

    // Left gone, it is gone and saved.
    std::fs::remove_file(copy.join("README.md")).expect("remove");
    let read = changes(&copy, Some(project)).await.expect("read");
    assert_eq!(
        read.files,
        vec![FileStat {
            deleted: true,
            saved: true,
            ..stat("README.md", 0, 1)
        }]
    );
    assert_eq!(read.unsaved, 0);
}

#[tokio::test]
async fn a_file_git_was_told_to_forget_is_still_there() {
    let repo = repository();
    let dir = repo.path();
    // Taken out of what git follows, and left in the folder.
    run(dir, &["rm", "--quiet", "--cached", "README.md"]);
    let read = changes(dir, None).await.expect("read");
    assert_eq!(read.files, vec![stat("README.md", 1, 1)]);
    assert_eq!(read.unsaved, 1);
}

/// A folder of downloaded packages that nothing tells git to leave out: more
/// new files than git's answer may be held in one piece.
#[cfg(unix)]
#[tokio::test]
async fn a_folder_with_a_great_many_new_files_is_still_counted() {
    use sovra_core::code::changes::MAX_CHANGE_FILES;
    const FILES: usize = 7_200;
    let repo = repository();
    let dir = repo.path();
    write(dir, "README.md", "hello\nworld\n");
    let deep = format!(
        "packages/{}/{}/{}",
        "a".repeat(200),
        "b".repeat(200),
        "c".repeat(200)
    );
    std::fs::create_dir_all(dir.join(&deep)).expect("folders");
    for n in 0..FILES {
        std::fs::write(dir.join(format!("{deep}/file{n:05}.js")), "").expect("write");
    }
    // The list is longer than the most one git answer may be: read whole, it fails.
    let whole = git(
        dir,
        &["ls-files", "--others", "--exclude-standard", "-z"],
        SLOW,
    )
    .await;
    assert_eq!(whole.err().as_deref(), Some(super::super::TOO_MUCH_OUTPUT));

    let read = changes(dir, None).await.expect("counted all the same");
    assert_eq!(read.files.len(), MAX_CHANGE_FILES);
    assert_eq!(read.files[0], stat("README.md", 1, 0));
    assert_eq!(read.files[1].path, format!("{deep}/file00000.js"));
    assert_eq!(
        read.files[MAX_CHANGE_FILES - 1].path,
        format!("{deep}/file{:05}.js", MAX_CHANGE_FILES - 2)
    );
    assert_eq!(read.more, FILES + 1 - MAX_CHANGE_FILES);
    assert_eq!(read.unsaved, FILES + 1);
}

#[tokio::test]
async fn a_folder_git_cannot_read_is_an_error() {
    let repo = repository();
    write(repo.path(), ".git/index", "not an index");
    let error = changes(repo.path(), None).await.expect_err("git fails");
    assert_ne!(error, "");
}
