//! `files.list` and `files.read_text`.

use sovra_core::workflow_files::{CallWatch, WorkflowFiles as _};
use sovra_core::workflows::{BuiltinAction, MAX_FILES_LISTED, MAX_TEXT_READ_BYTES, Value};

use super::*;

fn list_call(desk: &Desk, folder: &str, ending: Option<&str>) -> ActionCall {
    let mut given = vec![("folder", text(&desk.folder(folder)))];
    if let Some(ending) = ending {
        given.push(("ending", text(ending)));
    }
    call(BuiltinAction::FilesList, 1, &given)
}

fn read_call(desk: &Desk, file: &str, folder: &str) -> ActionCall {
    call(
        BuiltinAction::FilesReadText,
        1,
        &[("file", text(file)), ("folder", text(&desk.folder(folder)))],
    )
}

fn listed(result: &Value) -> Vec<(String, i64)> {
    let Value::List(files) = part(result, "files") else {
        panic!("files is a list");
    };
    files
        .iter()
        .map(|file| {
            let Value::Number(size) = part(file, "size") else {
                panic!("size is a number");
            };
            (
                text_of(part(file, "name")).to_owned(),
                size.words().parse().unwrap(),
            )
        })
        .collect()
}

#[test]
fn a_list_holds_the_ordinary_files_of_the_folder_in_the_order_of_their_names() {
    let desk = Desk::new();
    desk.folder("Inbox/2026");
    desk.folder("Elsewhere");
    desk.write("Inbox", "b.txt", b"12");
    desk.write("Inbox", "a.pdf", b"12345");
    desk.write("Inbox", "C.PDF", b"");
    desk.write("Inbox/2026", "deeper.pdf", b"not listed");
    desk.write("Elsewhere", "outside.pdf", b"not listed");
    #[cfg(unix)]
    {
        // A link to a file, a link to a folder, and something that is
        // neither a file nor a folder.
        std::os::unix::fs::symlink(
            desk.path("Elsewhere").join("outside.pdf"),
            desk.path("Inbox").join("link.pdf"),
        )
        .unwrap();
        std::os::unix::fs::symlink(desk.path("Elsewhere"), desk.path("Inbox").join("way.pdf"))
            .unwrap();
        let _socket =
            std::os::unix::net::UnixListener::bind(desk.path("Inbox").join("pipe.pdf")).unwrap();
    }
    // A file Sovra is still writing is half a file, and is not listed.
    desk.write("Inbox", &a_working_name(), b"half");

    let result = happened(desk.run(&list_call(&desk, "Inbox", None)));
    assert_eq!(
        listed(&result),
        [
            ("C.PDF".to_owned(), 0),
            ("a.pdf".to_owned(), 5),
            ("b.txt".to_owned(), 2)
        ]
    );
    assert_eq!(part(&result, "count"), &Value::number(3));
    assert_eq!(part(&result, "shortened"), &Value::YesNo(false));
    // When each last changed is a time of today, in milliseconds.
    let Value::List(files) = part(&result, "files") else {
        panic!("files is a list");
    };
    let Value::Number(changed) = part(&files[0], "changed_time") else {
        panic!("changed_time is a number");
    };
    assert!(changed.words().parse::<i64>().unwrap() > 1_700_000_000_000);

    // An ending is compared as written, capitals and small letters alike.
    let pdfs = happened(desk.run(&list_call(&desk, "Inbox", Some(".pdf"))));
    assert_eq!(
        listed(&pdfs),
        [("C.PDF".to_owned(), 0), ("a.pdf".to_owned(), 5)]
    );
    assert_eq!(part(&pdfs, "count"), &Value::number(2));
    // It is never a pattern, and one written as a pattern is refused.
    assert_eq!(
        did_not_happen(desk.run(&list_call(&desk, "Inbox", Some("*.pdf")))),
        "\"Ending\" cannot be used, because a file name may not hold * ? \" < > or |, which \
         some computers cannot use."
    );

    // An empty folder is an empty list, not a failure.
    desk.folder("Empty");
    let empty = happened(desk.run(&list_call(&desk, "Empty", None)));
    assert_eq!(listed(&empty), []);
    assert_eq!(part(&empty, "shortened"), &Value::YesNo(false));
}

#[test]
fn a_long_list_is_cut_to_the_first_names_and_says_so() {
    let desk = Desk::new();
    desk.folder("Big");
    let all = MAX_FILES_LISTED + 7;
    for number in 0..all {
        desk.write("Big", &format!("file-{number:04}.txt"), b"x");
    }
    let result = happened(desk.run(&list_call(&desk, "Big", None)));
    let files = listed(&result);
    assert_eq!(files.len(), MAX_FILES_LISTED);
    assert_eq!(files[0].0, "file-0000.txt");
    assert_eq!(
        files[MAX_FILES_LISTED - 1].0,
        format!("file-{:04}.txt", MAX_FILES_LISTED - 1)
    );
    assert_eq!(
        part(&result, "count"),
        &Value::number(i64::try_from(all).unwrap())
    );
    assert_eq!(part(&result, "shortened"), &Value::YesNo(true));
    // The same folder twice is the same list.
    assert_eq!(happened(desk.run(&list_call(&desk, "Big", None))), result);

    // Only the names of the rest are looked at. What is no file is not
    // counted there either.
    desk.folder("Big/later");
    #[cfg(unix)]
    let _socket = {
        for (name, to) in [
            ("later-file.txt", "Big/file-0000.txt"),
            ("later-folder", "Big/later"),
            ("later-nothing", "Big/not-there"),
        ] {
            std::os::unix::fs::symlink(desk.path(to), desk.path("Big").join(name)).unwrap();
        }
        std::os::unix::net::UnixListener::bind(desk.path("Big").join("later-pipe")).unwrap()
    };
    assert_eq!(happened(desk.run(&list_call(&desk, "Big", None))), result);
}

#[test]
fn a_folder_that_is_not_there_or_not_a_folder_is_refused_in_plain_words() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"x");
    let gone = location(&desk.path("Nowhere"));
    let asked = |folder: &str| {
        did_not_happen(desk.run(&call(
            BuiltinAction::FilesList,
            1,
            &[("folder", text(folder))],
        )))
    };
    assert_eq!(asked(&gone), format!("There is no folder at \"{gone}\"."));
    let under_nothing = location(&desk.path("Nowhere").join("Deeper"));
    assert_eq!(
        asked(&under_nothing),
        format!("There is no folder at \"{under_nothing}\".")
    );
    let a_file = location(&desk.path("Inbox").join("a.pdf"));
    assert_eq!(asked(&a_file), format!("\"{a_file}\" is not a folder."));
    // What the rule on a folder's location refuses never reaches the disk.
    assert_eq!(
        asked("Inbox"),
        "\"Folder\" cannot be used, because a folder is given by its full location, which \
         starts with \"/\"."
    );
    let climbing = format!("{}/../Inbox", location(&desk.path("Inbox")));
    assert_eq!(
        asked(&climbing),
        "\"Folder\" cannot be used, because a folder's location may not hold \".\", \"..\" or \
         an empty part."
    );
}

#[test]
fn a_text_file_is_read_whole_when_it_is_short() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "notes.txt", "Buy milk\nCafé at 9\n".as_bytes());
    desk.write("Inbox", "empty.txt", b"");
    let mut wide = vec![0xff, 0xfe];
    wide.extend("Größe: 3".encode_utf16().flat_map(u16::to_le_bytes));
    desk.write("Inbox", "wide.txt", &wide);

    let result = happened(desk.run(&read_call(&desk, "notes.txt", "Inbox")));
    assert_eq!(
        result,
        Value::record([
            ("text", text("Buy milk\nCafé at 9\n")),
            ("shortened", Value::YesNo(false)),
        ])
    );
    assert_eq!(
        happened(desk.run(&read_call(&desk, "empty.txt", "Inbox"))),
        Value::record([("text", text("")), ("shortened", Value::YesNo(false))])
    );
    // Text saved two bytes to a letter is read as the same words.
    assert_eq!(
        happened(desk.run(&read_call(&desk, "wide.txt", "Inbox"))),
        Value::record([
            ("text", text("Größe: 3")),
            ("shortened", Value::YesNo(false))
        ])
    );
}

#[test]
fn a_long_text_file_is_cut_on_a_whole_character_and_says_so() {
    let desk = Desk::new();
    desk.folder("Inbox");
    // Three bytes to a letter, so the limit does not fall between letters.
    let euros = "€".repeat(MAX_TEXT_READ_BYTES / 3 + 10);
    desk.write("Inbox", "long.txt", euros.as_bytes());
    let result = happened(desk.run(&read_call(&desk, "long.txt", "Inbox")));
    let read = text_of(part(&result, "text"));
    assert_eq!(read.len(), MAX_TEXT_READ_BYTES - MAX_TEXT_READ_BYTES % 3);
    assert!(read.chars().all(|letter| letter == '€'));
    assert_eq!(part(&result, "shortened"), &Value::YesNo(true));

    // A file far longer than Sovra reads at all: the part that is read ends
    // in the middle of a letter, and that letter is left off, not made up.
    let far_longer = "€".repeat(MAX_TEXT_READ_BYTES * 2);
    desk.write("Inbox", "huge.txt", far_longer.as_bytes());
    let result = happened(desk.run(&read_call(&desk, "huge.txt", "Inbox")));
    let read = text_of(part(&result, "text"));
    assert_eq!(read.len(), MAX_TEXT_READ_BYTES - MAX_TEXT_READ_BYTES % 3);
    assert!(read.chars().all(|letter| letter == '€'));
    assert_eq!(part(&result, "shortened"), &Value::YesNo(true));

    // Exactly at the limit nothing is cut.
    let exact = "a".repeat(MAX_TEXT_READ_BYTES);
    desk.write("Inbox", "exact.txt", exact.as_bytes());
    let result = happened(desk.run(&read_call(&desk, "exact.txt", "Inbox")));
    assert_eq!(text_of(part(&result, "text")).len(), MAX_TEXT_READ_BYTES);
    assert_eq!(part(&result, "shortened"), &Value::YesNo(false));
}

#[test]
fn what_is_not_a_text_file_is_refused_in_plain_words() {
    let desk = Desk::new();
    desk.folder("Inbox/Folder");
    desk.folder("Elsewhere");
    desk.write(
        "Inbox",
        "picture.png",
        &[0x89, b'P', b'N', b'G', 0, 1, 2, 3, 0xff],
    );
    desk.write("Elsewhere", "secret.txt", b"not yours");
    let refused = |file: &str| did_not_happen(desk.run(&read_call(&desk, file, "Inbox")));

    assert_eq!(
        refused("a.pdf"),
        "There is no file called \"a.pdf\" in \"Inbox\"."
    );
    assert_eq!(
        refused("picture.png"),
        "\"picture.png\" in \"Inbox\" is not a text file, so Sovra did not read it."
    );
    assert_eq!(
        refused("Folder"),
        "\"Folder\" in \"Inbox\" is a folder, not a file."
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            desk.path("Elsewhere").join("secret.txt"),
            desk.path("Inbox").join("link.txt"),
        )
        .unwrap();
        assert_eq!(
            refused("link.txt"),
            "\"link.txt\" in \"Inbox\" is a link to somewhere else, and Sovra does not follow \
             links."
        );
        let _socket =
            std::os::unix::net::UnixListener::bind(desk.path("Inbox").join("door")).unwrap();
        assert_eq!(
            refused("door"),
            "\"door\" in \"Inbox\" is not an ordinary file, so Sovra left it alone."
        );
    }
    // A name Sovra keeps for a file it is still writing.
    let working = a_working_name();
    desk.write("Inbox", &working, b"half a file");
    assert_eq!(
        refused(&working),
        format!(
            "\"{working}\" is a name Sovra keeps for a file it is still writing, so no step may \
             use it."
        )
    );
}

#[test]
fn a_read_that_nobody_waits_for_any_more_stops_and_changed_nothing() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "notes.txt", b"words");
    let watch = CallWatch::new();
    watch.stop();
    for call in [
        list_call(&desk, "Inbox", None),
        read_call(&desk, "notes.txt", "Inbox"),
    ] {
        assert_eq!(
            did_not_happen(desk.files.carry_out(&call, &watch)),
            "The time this step was given ran out before it was finished, and nothing was \
             changed."
        );
    }
    // Asked afterwards, a read is simply something to do again.
    assert_eq!(
        did_not_happen(
            desk.files
                .already_happened(&list_call(&desk, "Inbox", None))
        ),
        "Reading changes nothing, so this step can simply be done again."
    );
}

#[test]
fn a_call_that_is_not_a_file_action_or_is_given_the_wrong_things_did_not_happen() {
    let desk = Desk::new();
    let inbox = desk.folder("Inbox");
    assert_eq!(
        did_not_happen(desk.run(&call(
            BuiltinAction::NotifyShow,
            1,
            &[("title", text("Hello")), ("text", text("There"))]
        ))),
        "\"notify.show\" is not something Sovra does with files."
    );
    assert_eq!(
        did_not_happen(desk.run(&call(
            BuiltinAction::FilesReadText,
            1,
            &[("folder", text(&inbox))]
        ))),
        "This step was not given \"File\"."
    );
    assert_eq!(
        did_not_happen(desk.run(&call(
            BuiltinAction::FilesList,
            1,
            &[("folder", text(&inbox)), ("deep", Value::YesNo(true))]
        ))),
        "This step was given \"deep\", which \"files.list\" does not take."
    );
}
