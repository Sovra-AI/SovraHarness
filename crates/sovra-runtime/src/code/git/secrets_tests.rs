//! A password or key in a file with an ordinary name does not get into a project's
//! saved history unless the person chose it. Each test looks at what git really holds.

use super::tests::{plain_folder, repository, shell};
use super::*;

/// A made-up key, in two parts so that no credential check takes this file for a leak.
fn key() -> String {
    format!("{}{}", "AKIA", "MADEUPKEY0000000")
}

fn settings() -> String {
    format!("const key = \"{}\";\n", key())
}

fn agreed(left_out: &[&str], included: &[&str]) -> Agreed {
    let named = |paths: &[&str]| paths.iter().map(|&path| path.to_owned()).collect();
    Agreed {
        left_out: named(left_out),
        included: named(included),
    }
}

/// Everything git holds of every saved state, file by file.
fn history_holds(folder: &Path, text: &str) -> bool {
    let objects = shell(folder, &["rev-list", "--objects", "--all"]);
    objects
        .lines()
        .filter_map(|line| line.split(' ').next())
        .any(|object| {
            shell(folder, &["cat-file", "-t", object]) == "blob"
                && shell(folder, &["cat-file", "blob", object]).contains(text)
        })
}

#[tokio::test]
async fn a_key_in_an_ordinary_file_is_asked_about_and_left_out_of_the_history() {
    let (_temp, folder) = plain_folder();
    std::fs::write(folder.join("src/config.js"), settings()).unwrap();
    // A picture is not read as text, whatever its bytes spell.
    std::fs::write(
        folder.join("logo.png"),
        [b"\x89PNG\0\0", settings().as_bytes()].concat(),
    )
    .unwrap();
    assert_eq!(
        copy_state(&folder, None).await,
        Ok(CopyState::NeedsStartingPoint {
            files: 3,
            history: false,
            private: 0,
            secret: vec!["src/config.js".into()],
        })
    );
    assert!(!folder.join(".git").exists(), "looking writes nothing");

    // A yes that was not about this file saves nothing and asks about it.
    assert_eq!(
        save_starting_point(&folder, None, &Agreed::default()).await,
        Ok(StartSaved::AskAgain {
            files: 3,
            private: 0,
            secret: vec!["src/config.js".into()],
        })
    );
    assert!(!folder.join(".git").exists());

    let yes = agreed(&["src/config.js"], &[]);
    assert_eq!(
        save_starting_point(&folder, None, &yes).await,
        Ok(StartSaved::Now(3))
    );
    assert_eq!(
        shell(&folder, &["ls-files"]),
        "index.html\nlogo.png\nsrc/app.js"
    );
    assert_eq!(
        shell(&folder, &["log", "--all", "--format=", "--name-only"]),
        "index.html\nlogo.png\nsrc/app.js"
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("src/config.js")).unwrap(),
        settings(),
        "the file itself is untouched"
    );
    let list = std::fs::read_to_string(folder.join(".git/info/exclude")).unwrap();
    assert!(list.lines().any(|line| line == "/src/config.js"), "{list}");

    // It stays out of what sessions save later too, like .env. A file of the same name
    // in another folder is another file.
    let copy = new_agent_copy(&folder, "sovra/keys", None, None)
        .await
        .expect("a copy");
    std::fs::write(copy.folder.join("src/config.js"), settings()).unwrap();
    std::fs::write(copy.folder.join("config.js"), "let color = 1;\n").unwrap();
    assert_eq!(commit_work(&copy.folder, "Work", &[]).await, Ok(Vec::new()));
    assert_eq!(
        shell(&copy.folder, &["ls-files"]),
        "config.js\nindex.html\nlogo.png\nsrc/app.js"
    );
}

#[tokio::test]
async fn a_file_the_person_ticked_is_saved_with_the_others() {
    let (_temp, folder) = plain_folder();
    std::fs::write(folder.join("config.js"), settings()).unwrap();
    std::fs::write(folder.join("[notes] *.txt"), settings()).unwrap();
    let yes = agreed(&["[notes] *.txt"], &["config.js"]);
    assert_eq!(
        save_starting_point(&folder, None, &yes).await,
        Ok(StartSaved::Now(3))
    );
    assert_eq!(
        shell(&folder, &["ls-files"]),
        "config.js\nindex.html\nsrc/app.js"
    );
    assert!(history_holds(&folder, &key()));
    // Chosen once: a later change that adds no other password is not asked about.
    let copy = new_agent_copy(&folder, "sovra/colours", None, None)
        .await
        .expect("a copy");
    std::fs::write(
        copy.folder.join("config.js"),
        format!("{}let color = 2;\n", settings()),
    )
    .unwrap();
    assert_eq!(
        bring_in(&copy.folder, &folder, "Colours", &[]).await,
        Ok(shell(&folder, &["branch", "--show-current"]))
    );
}

#[tokio::test]
async fn what_git_took_in_is_looked_at_before_it_is_saved() {
    // The key came into the file after the folder was looked at: only the last look,
    // at what git has taken in, can see it.
    let (_temp, folder) = plain_folder();
    std::fs::write(folder.join("config.js"), settings()).unwrap();
    let written = write_starting_point(&folder, false, &Agreed::default())
        .await
        .expect("no failure");
    assert!(matches!(written, Written::Secret(files) if files == ["config.js"]));
    assert!(
        git(
            &folder,
            &["rev-parse", "--verify", "--quiet", "HEAD"],
            QUICK
        )
        .await
        .is_ok_and(|head| !head.success),
        "nothing was saved"
    );
}

/// A name that is not plain text cannot be opened by the name Sovra was told, so the
/// look at the folder misses it, as it misses a file that changes right after.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_key_the_first_look_missed_stops_the_save_and_puts_everything_back() {
    use std::os::unix::ffi::OsStrExt as _;
    for history in [false, true] {
        let (_temp, folder) = plain_folder();
        let odd = folder.join(std::ffi::OsStr::from_bytes(b"caf\xE9.js"));
        std::fs::write(&odd, settings()).unwrap();
        if history {
            shell(&folder, &["init", "--quiet", "--initial-branch=main"]);
            shell(&folder, &["add", "index.html"]);
        }
        let list = || std::fs::read_to_string(folder.join(".git/info/exclude")).ok();
        let before = list();
        let shown = "caf\u{FFFD}.js";
        assert_eq!(
            save_starting_point(&folder, None, &Agreed::default()).await,
            Ok(StartSaved::AskAgain {
                files: 2,
                private: 0,
                secret: vec![shown.into()],
            })
        );
        assert_eq!(folder.join(".git").exists(), history);
        assert_eq!(list(), before, "their own list is as it was");
        if history {
            assert_eq!(
                shell(&folder, &["diff", "--cached", "--name-only"]),
                "index.html",
                "only what they had added themselves is still added"
            );
        }
        // Asked about by the name that could be read, and left out by it.
        assert_eq!(
            save_starting_point(&folder, None, &agreed(&[shown], &[])).await,
            Ok(StartSaved::Now(2))
        );
        assert!(!history_holds(&folder, &key()));
        assert!(odd.exists());
    }
}

#[tokio::test]
async fn a_file_the_person_added_before_is_left_out_as_they_were_told() {
    let (_temp, folder) = plain_folder();
    std::fs::write(folder.join("config.js"), settings()).unwrap();
    shell(&folder, &["init", "--quiet", "--initial-branch=main"]);
    shell(&folder, &["add", "config.js"]);
    assert_eq!(
        save_starting_point(&folder, None, &agreed(&["config.js"], &[])).await,
        Ok(StartSaved::Now(2))
    );
    assert_eq!(shell(&folder, &["ls-files"]), "index.html\nsrc/app.js");
    assert!(!history_holds(&folder, &key()));
    assert!(folder.join("config.js").exists());
}

#[tokio::test]
async fn unsaved_changes_with_a_key_are_saved_only_when_the_person_was_told() {
    let repo = repository();
    let copy = new_agent_copy(repo.path(), "sovra/notes", None, None)
        .await
        .expect("a copy");
    std::fs::write(copy.folder.join("README.md"), "agent\n").unwrap();
    // The person's own unsaved change puts a key in the same file, and another file
    // of theirs is added but not saved.
    std::fs::write(repo.path().join("README.md"), settings()).unwrap();
    std::fs::write(repo.path().join("mine.txt"), "mine\n").unwrap();
    shell(repo.path(), &["add", "mine.txt"]);
    let head = shell(repo.path(), &["rev-parse", "HEAD"]);
    assert_eq!(
        bring_in(&copy.folder, repo.path(), "Notes", &[]).await,
        Err(NotBroughtIn::Unsaved {
            files: vec!["README.md".into()],
            secret: vec!["README.md".into()],
        })
    );
    let files = ["README.md".to_owned()];
    assert_eq!(
        save_project_changes(repo.path(), &files, &[]).await,
        Ok(None)
    );
    assert_eq!(shell(repo.path(), &["rev-parse", "HEAD"]), head);
    assert_eq!(
        shell(repo.path(), &["diff", "--cached", "--name-only"]),
        "mine.txt",
        "what they had added themselves is as it was"
    );
    assert!(!history_holds(repo.path(), &key()));

    assert_eq!(
        save_project_changes(repo.path(), &files, &files).await,
        Ok(Some(1))
    );
    assert!(history_holds(repo.path(), &key()));
    assert_eq!(
        shell(repo.path(), &["diff", "--cached", "--name-only"]),
        "mine.txt"
    );
    assert_eq!(unsaved_files(repo.path()).await.unwrap(), ["mine.txt"]);
    // The key is saved already: changing something else in the file asks nothing.
    std::fs::write(
        repo.path().join("README.md"),
        format!("{}more\n", settings()),
    )
    .unwrap();
    assert_eq!(
        save_project_changes(repo.path(), &files, &[]).await,
        Ok(Some(1))
    );
}

#[tokio::test]
async fn removed_and_renamed_files_are_saved_as_such() {
    let repo = repository();
    for name in ["old.txt", "gone.txt"] {
        std::fs::write(repo.path().join(name), format!("{name}\n")).unwrap();
    }
    shell(repo.path(), &["add", "--all"]);
    shell(repo.path(), &["commit", "--quiet", "-m", "Two"]);
    std::fs::remove_file(repo.path().join("gone.txt")).unwrap();
    shell(repo.path(), &["mv", "old.txt", "new.txt"]);
    let files = unsaved_files(repo.path()).await.unwrap();
    assert_eq!(files, ["gone.txt", "new.txt", "old.txt"]);
    assert_eq!(
        save_project_changes(repo.path(), &files, &[]).await,
        Ok(Some(3))
    );
    assert_eq!(
        shell(repo.path(), &["ls-tree", "--name-only", "HEAD"]),
        "README.md\nnew.txt"
    );
    assert_eq!(shell(repo.path(), &["status", "--porcelain"]), "");
}

#[tokio::test]
async fn nothing_is_saved_in_the_middle_of_the_persons_own_merge() {
    let repo = repository();
    shell(repo.path(), &["switch", "--quiet", "-c", "side"]);
    std::fs::write(repo.path().join("side.txt"), "side\n").unwrap();
    shell(repo.path(), &["add", "--all"]);
    shell(repo.path(), &["commit", "--quiet", "-m", "Side"]);
    shell(repo.path(), &["switch", "--quiet", "main"]);
    shell(
        repo.path(),
        &["merge", "--quiet", "--no-ff", "--no-commit", "side"],
    );
    let head = shell(repo.path(), &["rev-parse", "HEAD"]);
    std::fs::write(repo.path().join("README.md"), "mine\n").unwrap();
    assert!(
        save_project_changes(repo.path(), &["README.md".into()], &[])
            .await
            .is_err()
    );
    assert_eq!(shell(repo.path(), &["rev-parse", "HEAD"]), head);
    assert!(merging(repo.path()).await.unwrap(), "their merge is open");
}

#[tokio::test]
async fn a_sessions_work_with_a_key_stays_out_of_the_project_until_chosen() {
    let repo = repository();
    let copy = new_agent_copy(repo.path(), "sovra/api", None, None)
        .await
        .expect("a copy");
    let head = shell(repo.path(), &["rev-parse", "HEAD"]);
    let tip = || shell(repo.path(), &["rev-parse", "sovra/api"]);
    // One key it saved itself and then took out again: the earlier step still has it.
    std::fs::write(copy.folder.join("first.js"), settings()).unwrap();
    shell(&copy.folder, &["add", "--all"]);
    shell(&copy.folder, &["commit", "--quiet", "-m", "With a key"]);
    std::fs::write(copy.folder.join("first.js"), "let key;\n").unwrap();
    shell(&copy.folder, &["commit", "--quiet", "-am", "Without it"]);
    let secret = |files: &[&str]| {
        Err(NotBroughtIn::Secret {
            files: files.iter().map(|&file| file.to_owned()).collect(),
        })
    };
    assert_eq!(
        bring_in(&copy.folder, repo.path(), "API", &[]).await,
        secret(&["first.js"])
    );
    // And one it left unsaved: both are named at once, and that one is not saved in
    // the copy either.
    let before = tip();
    std::fs::write(copy.folder.join("second.js"), settings()).unwrap();
    assert_eq!(
        bring_in(&copy.folder, repo.path(), "API", &[]).await,
        secret(&["first.js", "second.js"])
    );
    assert_eq!(tip(), before);
    assert_eq!(
        bring_in(&copy.folder, repo.path(), "API", &["first.js".into()]).await,
        secret(&["second.js"]),
        "a yes is for the files it named"
    );
    assert_eq!(shell(repo.path(), &["rev-parse", "HEAD"]), head);
    assert!(!repo.path().join("first.js").exists());

    let chosen = ["first.js".to_owned(), "second.js".to_owned()];
    assert_eq!(
        bring_in(&copy.folder, repo.path(), "API", &chosen).await,
        Ok("main".into())
    );
    assert_eq!(
        std::fs::read_to_string(repo.path().join("second.js")).unwrap(),
        settings()
    );
}
