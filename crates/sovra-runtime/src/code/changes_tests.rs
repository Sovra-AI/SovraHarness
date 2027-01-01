//! The count of what a session changed, through the real actor and git, in
//! repositories made for each test.

use super::*;
use sovra_core::code::changes::{Against, FileStat};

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

struct Read {
    against: Against,
    files: Vec<FileStat>,
    more: usize,
    unsaved: usize,
}

/// The next count for `session`.
async fn counted(client: &crate::Client, session: &CodeSessionSummary) -> Read {
    let id = session.id.clone();
    match next_for(client, move |event| {
        matches!(
            event,
            CodeEvent::Changes { session_id, .. } | CodeEvent::GitFailed { session_id, .. }
                if *session_id == id
        )
    })
    .await
    {
        CodeEvent::Changes {
            against,
            files,
            more,
            unsaved,
            ..
        } => Read {
            against,
            files,
            more,
            unsaved,
        },
        other => panic!("Expected the session's changes, got {other:?}"),
    }
}

fn ask(client: &crate::Client, session: &CodeSessionSummary) {
    send(
        client,
        CodeCommand::Changes {
            session_id: session.id.clone(),
        },
    );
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

/// A session in its own copy of `repo`, on a new branch.
async fn copy_session(
    client: &crate::Client,
    session: &CodeSessionSummary,
    branch: &str,
) -> CodeSessionSummary {
    send(
        client,
        CodeCommand::NewWorktree {
            session_id: session.id.clone(),
            branch: branch.to_owned(),
        },
    );
    match next_for(client, |event| matches!(event, CodeEvent::Opened(_))).await {
        CodeEvent::Opened(side) => side,
        other => panic!("Expected the copy's session, got {other:?}"),
    }
}

#[tokio::test]
async fn changes_counts_saved_and_unsaved_work_in_a_copy() {
    let temp = tempfile::tempdir().unwrap();
    let repo = crate::code::git::tests::repository();
    let client = client(&temp.path().join("code"));
    let session = open(&client, repo.path()).await;
    let side = copy_session(&client, &session, "feat/side").await;
    let copy = Path::new(&side.folder);

    // Nothing yet: looked, and none changed.
    ask(&client, &side);
    let read = counted(&client, &side).await;
    assert_eq!(
        read.against,
        Against::Project {
            branch: "main".into()
        }
    );
    assert_eq!(read.files, Vec::new());
    assert_eq!((read.more, read.unsaved), (0, 0));

    // Saving in the copy sends the count by itself: the file is there, and saved.
    std::fs::write(copy.join("saved.rs"), "one\ntwo\nthree\n").unwrap();
    send(
        &client,
        CodeCommand::GitCommit {
            session_id: side.id.clone(),
            message: "Add saved".into(),
        },
    );
    let read = counted(&client, &side).await;
    assert_eq!(
        read.files,
        vec![FileStat {
            created: true,
            saved: true,
            ..stat("saved.rs", 3, 0)
        }]
    );
    assert_eq!(read.unsaved, 0);

    // The project moves on, and the copy changes a file without saving it.
    std::fs::write(repo.path().join("later.rs"), "in the project\n").unwrap();
    run(repo.path(), &["add", "later.rs"]);
    run(repo.path(), &["commit", "--quiet", "-m", "Later"]);
    std::fs::write(copy.join("README.md"), "hello\nworld\n").unwrap();
    ask(&client, &side);
    let read = counted(&client, &side).await;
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
                saved: true,
                ..stat("saved.rs", 3, 0)
            },
        ],
        "what the project saved since is not the copy's change"
    );
    assert_eq!((read.more, read.unsaved), (0, 1));

    // The session in the project folder is counted against its own last save.
    ask(&client, &session);
    let read = counted(&client, &session).await;
    assert_eq!(read.against, Against::LastSave);
    assert!(
        read.files
            .iter()
            .all(|file| !file.path.contains("saved.rs")),
        "{:?}",
        read.files
    );
    stop(client).await;
}

#[tokio::test]
async fn changes_counts_untracked_files() {
    let temp = tempfile::tempdir().unwrap();
    let repo = crate::code::git::tests::repository();
    let client = client(&temp.path().join("code"));
    let session = open(&client, repo.path()).await;

    std::fs::create_dir_all(repo.path().join("notes")).unwrap();
    std::fs::write(repo.path().join("notes/new file.txt"), "one\ntwo").unwrap();
    std::fs::write(repo.path().join("README.md"), "goodbye\n").unwrap();
    std::fs::write(repo.path().join(".gitignore"), "*.log\n").unwrap();
    std::fs::write(repo.path().join("build.log"), "noise\n").unwrap();

    ask(&client, &session);
    let read = counted(&client, &session).await;
    assert_eq!(read.against, Against::LastSave);
    assert_eq!(
        read.files,
        vec![
            FileStat {
                created: true,
                ..stat(".gitignore", 1, 0)
            },
            stat("README.md", 1, 1),
            FileStat {
                created: true,
                ..stat("notes/new file.txt", 2, 0)
            },
        ],
        "new files are listed with their lines; ignored ones are not"
    );
    assert_eq!((read.more, read.unsaved), (0, 3));

    // Saving them sends a fresh count with nothing left.
    send(
        &client,
        CodeCommand::GitCommit {
            session_id: session.id.clone(),
            message: "Save all".into(),
        },
    );
    let read = counted(&client, &session).await;
    assert!(read.files.is_empty(), "{:?}", read.files);
    assert_eq!(read.unsaved, 0);
    stop(client).await;
}

#[tokio::test]
async fn changes_in_a_folder_without_git_says_so() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("plain");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("notes.txt"), "hello\n").unwrap();
    let client = client(&temp.path().join("code"));
    let session = open(&client, &folder).await;

    ask(&client, &session);
    let read = counted(&client, &session).await;
    assert_eq!(read.against, Against::NoHistory);
    assert_eq!(read.files, Vec::new());
    assert_eq!((read.more, read.unsaved), (0, 0));
    stop(client).await;
}

#[tokio::test]
async fn changes_for_a_session_that_is_not_there_is_an_error() {
    let temp = tempfile::tempdir().unwrap();
    let client = client(&temp.path().join("code"));
    send(
        &client,
        CodeCommand::Changes {
            session_id: "missing".into(),
        },
    );
    assert!(matches!(
        next_for(&client, |_| false).await,
        CodeEvent::Error(_)
    ));
    stop(client).await;
}

#[tokio::test]
async fn a_count_that_fails_says_the_old_one_is_no_longer_known() {
    let repo = crate::code::git::tests::repository();
    std::fs::write(repo.path().join(".git/index"), "not an index").unwrap();
    let count = crate::code::changes::count;

    // One Sovra started by itself: no error for a page nobody looks at, and no
    // old numbers left standing either.
    let quiet = count("a".into(), repo.path(), None, false).await;
    assert_eq!(
        quiet,
        vec![CodeEvent::ChangesUnread {
            session_id: "a".into()
        }]
    );
    // One the person asked for says why as well.
    let asked = count("a".into(), repo.path(), None, true).await;
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert_eq!(asked[0], quiet[0]);
    assert!(
        matches!(&asked[1], CodeEvent::GitFailed { session_id, message }
            if session_id == "a" && !message.is_empty()),
        "{asked:?}"
    );
}

#[tokio::test]
async fn a_failed_count_through_the_actor_clears_what_was_counted() {
    let temp = tempfile::tempdir().unwrap();
    let repo = crate::code::git::tests::repository();
    let client = client(&temp.path().join("code"));
    let session = open(&client, repo.path()).await;
    std::fs::write(repo.path().join("README.md"), "changed\n").unwrap();
    ask(&client, &session);
    assert_eq!(counted(&client, &session).await.unsaved, 1);

    std::fs::write(repo.path().join(".git/index"), "not an index").unwrap();
    // Past the moment in which asking again waits for the read before.
    tokio::time::sleep(Duration::from_millis(50)).await;
    ask(&client, &session);
    let id = session.id.clone();
    let unread = next_for(&client, move |event| {
        matches!(
            event,
            CodeEvent::ChangesUnread { session_id } | CodeEvent::Changes { session_id, .. }
                if *session_id == id
        )
    })
    .await;
    assert_eq!(
        unread,
        CodeEvent::ChangesUnread {
            session_id: session.id.clone()
        }
    );
    stop(client).await;
}
