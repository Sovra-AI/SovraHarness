use super::*;
use crate::code::board::tests::{Desk, session};
use crate::code::{CodeEvent, CodeState};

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

fn changes(against: Against, files: Vec<FileStat>, more: usize) -> SessionChanges {
    let unsaved = files.iter().filter(|file| !file.saved).count() + more;
    SessionChanges {
        against,
        files,
        more,
        unsaved,
    }
}

/// A board of sessions, each with its folder and the files Sovra saw it change.
fn desk(sessions: &[(&str, &str, &[&str])]) -> Desk {
    let summaries: Vec<_> = sessions
        .iter()
        .map(|(id, folder, _)| session(id, folder))
        .collect();
    let mut desk = Desk::with(&summaries);
    for (id, _, files) in sessions {
        desk.see(&CodeEvent::CopyChanges {
            session_id: (*id).to_owned(),
            files: files.iter().map(|path| (*path).to_owned()).collect(),
        });
    }
    desk
}

fn cards<'a>(desk: &'a Desk, ids: &[&str]) -> Vec<&'a AgentCard> {
    ids.iter()
        .map(|id| desk.board.get(id).expect("a card"))
        .collect()
}

fn paths(files: &[FileStat]) -> Vec<&str> {
    files.iter().map(|file| file.path.as_str()).collect()
}

#[test]
fn numstat_is_read_with_odd_paths_and_files_without_lines() {
    let output =
        "12\t3\tsrc/login.rs\x000\t7\told name.txt\x00-\t-\tlogo.png\x005\t0\tdocs/a\tb.md\x00";
    assert_eq!(
        parse_numstat(output),
        vec![
            Counted {
                path: "src/login.rs".into(),
                added: 12,
                removed: 3
            },
            Counted {
                path: "old name.txt".into(),
                added: 0,
                removed: 7
            },
            // Git does not count the lines of a picture.
            Counted {
                path: "logo.png".into(),
                added: 0,
                removed: 0
            },
            // A tab in a name belongs to the name.
            Counted {
                path: "docs/a\tb.md".into(),
                added: 5,
                removed: 0
            },
        ]
    );
    assert_eq!(parse_numstat(""), Vec::new());
    assert_eq!(parse_numstat("\0\0"), Vec::new());
    assert_eq!(
        parse_numstat("not numstat\x001\t2\t\x00"),
        Vec::new(),
        "a record without three fields or without a path is not a file"
    );
}

#[test]
fn lines_of_a_new_file_are_counted_as_git_counts_them() {
    assert_eq!(count_lines(""), 0);
    assert_eq!(count_lines("one\n"), 1);
    assert_eq!(count_lines("one\ntwo"), 2);
    assert_eq!(count_lines("one\r\ntwo\r\n"), 2);
}

#[test]
fn files_come_from_git_counts_for_a_copy() {
    let counted = parse_numstat("12\t3\tsrc/login.rs\x0040\t0\tsrc/new.rs\x000\t9\tsrc/old.rs\x00");
    let statuses = vec![
        ('M', "src/login.rs".to_owned()),
        ('A', "src/new.rs".to_owned()),
        ('D', "src/old.rs".to_owned()),
    ];
    // The copy saved `new.rs` and `old.rs`; `login.rs` and a new note are not saved.
    let unsaved: BTreeSet<String> = ["src/login.rs".to_owned(), "notes.txt".to_owned()].into();
    let listed = listing(
        counted,
        &statuses,
        &["notes.txt".to_owned()],
        0,
        Some(&unsaved),
    );
    assert_eq!(
        listed.files,
        vec![
            FileStat {
                path: "notes.txt".into(),
                added: 0,
                removed: 0,
                created: true,
                deleted: false,
                saved: false,
            },
            FileStat {
                path: "src/login.rs".into(),
                added: 12,
                removed: 3,
                created: false,
                deleted: false,
                saved: false,
            },
            FileStat {
                path: "src/new.rs".into(),
                added: 40,
                removed: 0,
                created: true,
                deleted: false,
                saved: true,
            },
            FileStat {
                path: "src/old.rs".into(),
                added: 0,
                removed: 9,
                created: false,
                deleted: true,
                saved: true,
            },
        ]
    );
    assert_eq!((listed.more, listed.unsaved), (0, 2));
}

#[test]
fn against_the_last_save_every_file_is_unsaved() {
    let listed = listing(
        parse_numstat("1\t1\ta.rs\x002\t0\tb.rs\x00"),
        &[('M', "a.rs".to_owned()), ('M', "b.rs".to_owned())],
        &[],
        0,
        None,
    );
    assert!(listed.files.iter().all(|file| !file.saved));
    assert_eq!(listed.unsaved, 2);
}

#[test]
fn a_new_file_is_unsaved_whatever_the_unsaved_list_says() {
    let listed = listing(
        Vec::new(),
        &[],
        &["new.rs".to_owned()],
        0,
        Some(&BTreeSet::new()),
    );
    assert_eq!(listed.unsaved, 1);
    assert!(listed.files[0].created && !listed.files[0].saved);
}

#[test]
fn files_past_the_limit_are_counted_not_listed() {
    let numstat = (0..MAX_CHANGE_FILES + 7)
        .map(|n| format!("1\t0\tfile{n:04}.rs"))
        .collect::<Vec<_>>()
        .join("\0");
    let listed = listing(
        parse_numstat(&numstat),
        &[],
        &["zz-new.rs".to_owned()],
        0,
        None,
    );
    assert_eq!(listed.files.len(), MAX_CHANGE_FILES);
    assert_eq!(listed.more, 8);
    assert_eq!(
        listed.unsaved,
        MAX_CHANGE_FILES + 8,
        "unsaved counts the files that did not fit too"
    );
    assert_eq!(listed.files[0].path, "file0000.rs");
}

#[test]
fn a_path_named_twice_is_listed_once() {
    let listed = listing(
        parse_numstat("3\t1\ta.rs\x00"),
        &[('M', "a.rs".to_owned())],
        &["a.rs".to_owned()],
        0,
        None,
    );
    assert_eq!(listed.files, vec![stat("a.rs", 3, 1)]);
}

#[test]
fn a_file_saved_as_taken_out_and_written_again_is_there_and_unsaved() {
    // What git says of a copy that saved `old file.txt` as taken out and then
    // wrote it again without `git add`: taken out against the base, new in the
    // folder, and no different from the copy's last save (which has no such file).
    let saved_elsewhere = BTreeSet::new();
    let listed = listing(
        parse_numstat("0\t2\told file.txt\x004\t0\tsaved.rs\x00"),
        &[
            ('D', "old file.txt".to_owned()),
            ('A', "saved.rs".to_owned()),
        ],
        &["old file.txt".to_owned()],
        0,
        Some(&saved_elsewhere),
    );
    assert_eq!(
        listed.files,
        vec![
            // Not gone, not saved, and not new: it was in the base. Its lines are
            // the caller's to read, as for any new file.
            stat("old file.txt", 0, 2),
            FileStat {
                created: true,
                saved: true,
                ..stat("saved.rs", 4, 0)
            },
        ]
    );
    assert_eq!(listed.unsaved, 1, "the rail must not say all is saved");

    // Only a file the base did not have is new.
    let listed = listing(
        parse_numstat("0\t0\todd.bin\x00"),
        &[],
        &["odd.bin".to_owned()],
        0,
        Some(&saved_elsewhere),
    );
    assert!(listed.files[0].created && !listed.files[0].saved);
}

#[test]
fn new_files_that_were_not_named_are_counted() {
    let listed = listing(
        parse_numstat("1\t0\ta.rs\x00"),
        &[('M', "a.rs".to_owned())],
        &["b.rs".to_owned()],
        5_000,
        Some(&BTreeSet::new()),
    );
    assert_eq!(paths(&listed.files), ["a.rs", "b.rs"]);
    assert_eq!(listed.more, 5_000);
    assert_eq!(listed.unsaved, 5_001, "every new file is unsaved");
}

#[test]
fn a_great_many_files_are_put_together_quickly() {
    // Each file's status is looked up, not searched for: this many files searched
    // one by one would be over a billion comparisons.
    let count = 40_000;
    let numstat = (0..count)
        .map(|n| format!("1\t1\tsrc/deep/folder/file{n:05}.rs"))
        .collect::<Vec<_>>()
        .join("\x00");
    let statuses: Vec<(char, String)> = (0..count)
        .rev()
        .map(|n| ('M', format!("src/deep/folder/file{n:05}.rs")))
        .collect();
    let untracked: Vec<String> = (0..count).map(|n| format!("new/file{n:05}.rs")).collect();
    let listed = listing(parse_numstat(&numstat), &statuses, &untracked, 0, None);
    assert_eq!(listed.files.len(), MAX_CHANGE_FILES);
    assert_eq!(listed.more, 2 * count - MAX_CHANGE_FILES);
    assert_eq!(listed.unsaved, 2 * count);
    assert_eq!(listed.files[0].path, "new/file00000.rs");
}

#[test]
fn totals_add_every_file() {
    let read = changes(
        Against::LastSave,
        vec![stat("a.rs", 12, 3), stat("b.rs", 0, 9), stat("c.png", 0, 0)],
        4,
    );
    assert_eq!(
        read.totals(),
        Totals {
            files: 7,
            added: 12,
            removed: 12
        }
    );
    assert_eq!(
        changes(Against::LastSave, Vec::new(), 0).totals(),
        Totals::default()
    );
    let huge = SessionChanges {
        against: Against::LastSave,
        files: vec![stat("a", usize::MAX, 1), stat("b", 5, usize::MAX)],
        more: usize::MAX,
        unsaved: 2,
    };
    assert_eq!(
        huge.totals(),
        Totals {
            files: usize::MAX,
            added: usize::MAX,
            removed: usize::MAX
        },
        "adding never overflows"
    );
}

#[test]
fn a_session_alone_in_its_folder_owns_everything_git_lists() {
    let read = changes(
        Against::Project {
            branch: "main".into(),
        },
        vec![stat("a.rs", 1, 0), stat("b.rs", 2, 0)],
        3,
    );
    // Sovra saw it change only one of them: a command changed the other.
    let mut desk = desk(&[
        ("a", "/shop/.sovra/worktrees/a", &["a.rs"]),
        ("b", "/shop", &["b.rs"]),
        ("c", "/shop/.sovra/worktrees/a", &[]),
    ]);
    desk.see(&CodeEvent::Archived {
        session_id: "c".into(),
    });
    let cards = cards(&desk, &["a", "b", "c"]);
    let mine = cards[0];
    assert!(cards[2].archived);
    assert!(!shares_folder(mine, &cards));
    let own = own(&read, mine, &cards);
    assert_eq!(paths(&own.files), ["a.rs", "b.rs"]);
    assert_eq!((own.others, own.more), (0, 3));
    assert_eq!(own.note(), None);
    assert_eq!(own.totals().files, 5);
}

#[test]
fn files_in_a_shared_folder_are_only_its_own() {
    let read = changes(
        Against::LastSave,
        vec![
            stat("src/cart.rs", 4, 1),
            stat("src/login.rs", 12, 3),
            stat("src/price.rs", 2, 2),
        ],
        2,
    );
    // It also changed a file that is saved since, so git no longer lists it.
    let desk = desk(&[
        ("a", "/shop", &["src/login.rs", "src/gone.rs"]),
        ("b", "/shop", &["src/cart.rs"]),
    ]);
    let cards = cards(&desk, &["a", "b"]);
    let (mine, other) = (cards[0], cards[1]);
    assert!(shares_folder(mine, &cards));
    let own_files = own(&read, mine, &cards);
    assert_eq!(paths(&own_files.files), ["src/login.rs"]);
    assert_eq!(
        own_files.others, 4,
        "two listed files and the two that did not fit may be the other session's"
    );
    assert_eq!(own_files.more, 0);
    assert_eq!(own_files.note(), Some(OTHERS_NOTE));
    assert_eq!(
        own_files.totals(),
        Totals {
            files: 1,
            added: 12,
            removed: 3
        }
    );

    // The other session sees its own part of the same answer.
    assert_eq!(paths(&own(&read, other, &cards).files), ["src/cart.rs"]);
}

#[test]
fn a_shared_folder_with_only_its_own_changes_says_nothing_more() {
    let read = changes(Against::LastSave, vec![stat("a.rs", 1, 0)], 0);
    let desk = desk(&[("a", "/shop", &["a.rs"]), ("b", "/shop", &[])]);
    let cards = cards(&desk, &["a", "b"]);
    let own = own(&read, cards[0], &cards);
    assert_eq!(paths(&own.files), ["a.rs"]);
    assert_eq!(own.note(), None);
}

#[test]
fn not_looked_yet_is_not_none_changed() {
    let mut state = CodeState::default();
    assert_eq!(state.changes.get("a"), None, "nothing read: no entry");

    state.apply(&CodeEvent::Changes {
        session_id: "a".into(),
        against: Against::LastSave,
        files: Vec::new(),
        more: 0,
        unsaved: 0,
    });
    assert!(
        state
            .changes
            .get("a")
            .is_some_and(SessionChanges::none_changed)
    );

    state.apply(&CodeEvent::Changes {
        session_id: "b".into(),
        against: Against::NoHistory,
        files: Vec::new(),
        more: 0,
        unsaved: 0,
    });
    assert!(
        !state.changes["b"].none_changed(),
        "a folder without history cannot say that nothing changed"
    );
}

#[test]
fn a_read_that_failed_leaves_no_old_count_behind() {
    let mut state = CodeState::default();
    state.apply(&CodeEvent::Changes {
        session_id: "a".into(),
        against: Against::LastSave,
        files: vec![stat("a.rs", 1, 0)],
        more: 0,
        unsaved: 1,
    });
    state.apply(&CodeEvent::ChangesUnread {
        session_id: "b".into(),
    });
    assert!(state.changes.contains_key("a"), "another session's is kept");
    state.apply(&CodeEvent::ChangesUnread {
        session_id: "a".into(),
    });
    assert_eq!(state.changes.get("a"), None, "not looked at, not stale");
}

#[test]
fn the_latest_read_replaces_the_one_before_and_goes_with_the_session() {
    let mut state = CodeState::default();
    let read = |files: Vec<FileStat>| CodeEvent::Changes {
        session_id: "a".into(),
        against: Against::Project {
            branch: "main".into(),
        },
        unsaved: files.len(),
        files,
        more: 0,
    };
    state.apply(&read(vec![stat("a.rs", 1, 0), stat("b.rs", 2, 0)]));
    state.apply(&read(vec![stat("a.rs", 5, 1)]));
    assert_eq!(
        state.changes.get("a"),
        Some(&changes(
            Against::Project {
                branch: "main".into()
            },
            vec![stat("a.rs", 5, 1)],
            0
        ))
    );
    state.apply(&CodeEvent::Archived {
        session_id: "a".into(),
    });
    assert_eq!(state.changes.get("a"), None);
}

#[test]
fn reads_while_a_step_settles_are_three_seconds_apart() {
    assert!(due(None, Timestamp(10)));
    assert!(!due(Some(Timestamp(10_000)), Timestamp(10_000)));
    assert!(!due(Some(Timestamp(10_000)), Timestamp(12_999)));
    assert!(due(Some(Timestamp(10_000)), Timestamp(13_000)));
    assert!(
        due(Some(Timestamp(10_000)), Timestamp(9_000)),
        "a clock set back does not stop the reads"
    );
    assert!(due(Some(Timestamp(i64::MIN)), Timestamp(i64::MAX)));
}
