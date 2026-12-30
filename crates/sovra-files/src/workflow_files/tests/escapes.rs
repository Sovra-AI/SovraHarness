//! Nothing a name or a folder holds can reach outside the folder a workflow
//! was pointed at. Every test here tries, and then looks at a file that was
//! put just outside.

use std::time::SystemTime;

use sovra_core::workflows::{BuiltinAction, Value};

use super::*;
use crate::workflow_files::faults::Point;

pub(super) const SECRET: &[u8] = b"do not touch";

/// A file just outside the folders a test works in, and everything beside it.
pub(super) struct Sentinel {
    pub(super) file: PathBuf,
    changed: SystemTime,
    beside: Vec<String>,
}

impl Sentinel {
    /// Puts `Outside/sentinel.txt` beside the folders of `desk`.
    pub(super) fn place(desk: &Desk) -> Self {
        desk.folder("Outside");
        desk.write("Outside", "sentinel.txt", SECRET);
        let file = desk.path("Outside").join("sentinel.txt");
        Self {
            changed: fs::metadata(&file).unwrap().modified().unwrap(),
            beside: desk.names("Outside"),
            file,
        }
    }

    pub(super) fn assert_untouched(&self, desk: &Desk) {
        assert_eq!(
            fs::read(&self.file).unwrap(),
            SECRET,
            "the file outside was changed"
        );
        assert_eq!(
            fs::metadata(&self.file).unwrap().modified().unwrap(),
            self.changed,
            "the file outside was written to"
        );
        assert!(
            fs::symlink_metadata(&self.file).unwrap().is_file(),
            "the file outside was replaced"
        );
        assert_eq!(
            desk.names("Outside"),
            self.beside,
            "something was put beside the file outside, or taken away"
        );
    }
}

/// One call of every file action that takes a file name, with `name` as that
/// name, in `folder` (and into `other` where the action has a second folder).
fn calls_naming(desk: &Desk, name: &str, folder: &str, other: &str) -> Vec<ActionCall> {
    let secret_mark = mark(SECRET);
    vec![
        call(
            BuiltinAction::FilesReadText,
            1,
            &[("file", text(name)), ("folder", text(&desk.folder(folder)))],
        ),
        copy_call(desk, 2, name, folder, other, "copy.txt"),
        // The name of the copy is a name too.
        copy_call(desk, 3, "plain.txt", folder, other, name),
        copy_call(desk, 4, "plain.txt", folder, folder, name),
        remove_copy_call(desk, 5, name, folder, &secret_mark),
        move_call(desk, 6, name, folder, other),
        replacing(move_call(desk, 7, name, folder, other)),
        move_back_call(desk, 8, name, folder, other, &secret_mark),
        move_back_call(desk, 9, name, other, folder, &secret_mark),
        make_folder_call(desk, 10, name, folder),
    ]
}

#[test]
fn a_name_that_climbs_or_names_a_place_is_refused_before_anything_is_opened() {
    let desk = Desk::new();
    let sentinel = Sentinel::place(&desk);
    desk.folder("Room");
    desk.folder("Other");
    desk.write("Room", "plain.txt", b"plain");
    let outside = location(&sentinel.file);
    for name in [
        "..",
        ".",
        "../Outside/sentinel.txt",
        "..\\Outside\\sentinel.txt",
        "Sub/../../Outside/sentinel.txt",
        outside.as_str(),
        "/etc/passwd",
        "C:\\Windows\\win.ini",
        "C:sentinel.txt",
        "sentinel.txt:stream",
        "",
        " ",
        "...",
        "sentinel.txt\u{0}",
        "sentinel.txt\n",
        // A name that shows as another name.
        "sen\u{200b}tinel.txt",
        "\u{202e}txt.lenitnes",
        // Names Windows keeps for itself.
        "CON",
        "nul.txt",
    ] {
        for call in calls_naming(&desk, name, "Room", "Other") {
            let reason = did_not_happen(desk.run(&call));
            assert!(
                reason.contains("cannot be used, because "),
                "{name:?} to {}: {reason}",
                call.action
            );
            // Asked afterwards, Sovra is as sure: it never started. (A read
            // is answered differently: it changes nothing either way.)
            if call.action != BuiltinAction::FilesReadText.action_name() {
                assert_eq!(
                    did_not_happen(desk.files.already_happened(&call)),
                    "Sovra has no record of starting this step, so nothing was changed."
                );
            }
        }
        sentinel.assert_untouched(&desk);
        assert_eq!(desk.names("Room"), ["plain.txt"], "{name:?}");
        assert_eq!(desk.names("Other"), [] as [&str; 0], "{name:?}");
    }
    // The words name the input and say why.
    assert_eq!(
        did_not_happen(desk.run(&move_call(
            &desk,
            20,
            "../Outside/sentinel.txt",
            "Room",
            "Other"
        ))),
        "\"File\" cannot be used, because a file name may not be empty or name a folder."
    );
    assert_eq!(
        did_not_happen(desk.run(&copy_call(&desk, 21, "plain.txt", "Room", "Other", ".."))),
        "\"Name of the copy\" cannot be used, because a file name may not be empty or name a \
         folder."
    );
    assert_eq!(
        did_not_happen(desk.run(&make_folder_call(&desk, 22, "sen\u{200b}tinel", "Room"))),
        "\"Name\" cannot be used, because it holds characters that do not show."
    );
}

#[cfg(unix)]
#[test]
fn a_name_that_is_a_link_out_of_the_folder_is_never_followed() {
    use std::os::unix::fs::symlink;
    let desk = Desk::new();
    let sentinel = Sentinel::place(&desk);
    desk.folder("Room");
    desk.folder("Other");
    desk.write("Room", "plain.txt", b"plain");
    // A link to the file outside, a link to the folder outside, a link that
    // climbs, and a link to a file inside the same folder.
    symlink(&sentinel.file, desk.path("Room").join("link.txt")).unwrap();
    symlink(desk.path("Outside"), desk.path("Room").join("way-out")).unwrap();
    symlink(
        "../Outside/sentinel.txt",
        desk.path("Room").join("climb.txt"),
    )
    .unwrap();
    symlink("plain.txt", desk.path("Room").join("inside.txt")).unwrap();
    let before = desk.names("Room");

    for name in ["link.txt", "way-out", "climb.txt", "inside.txt"] {
        for call in calls_naming(&desk, name, "Room", "Other") {
            // A copy into the other folder may be called by any free name
            // there, this one included. It has nothing to do with the link.
            if call.key == key(3) {
                continue;
            }
            // Refused, or (for a copy that is to be called by that name) the
            // name is simply taken.
            let reason = did_not_happen(desk.run(&call));
            assert!(
                reason.contains("is a link to somewhere else, and Sovra does not follow links")
                    || reason.contains("There is already a link called")
                    || reason.contains("is not an ordinary file, so Sovra will not replace it")
                    || reason.contains("There is no file called"),
                "{name} to {}: {reason}",
                call.action
            );
        }
        sentinel.assert_untouched(&desk);
        // The links themselves are still there and still links.
        assert_eq!(desk.names("Room"), before, "{name}");
        assert_eq!(desk.names("Other"), [] as [&str; 0], "{name}");
    }
    assert_eq!(desk.read("Room", "plain.txt"), b"plain");
    // A move onto a name that is a link lands on nothing, told to replace
    // or not: the link is not replaced and what it points at is not written.
    desk.write("Other", "link.txt", b"a file of that name");
    assert_eq!(
        did_not_happen(desk.run(&replacing(move_call(
            &desk, 40, "link.txt", "Other", "Room"
        )))),
        "\"link.txt\" in \"Room\" is not an ordinary file, so Sovra will not replace it."
    );
    assert_eq!(
        did_not_happen(desk.run(&move_call(&desk, 41, "link.txt", "Other", "Room"))),
        "There is already a link called \"link.txt\" in \"Room\", and Sovra never writes over \
         anything."
    );
    sentinel.assert_untouched(&desk);
    assert_eq!(desk.read("Other", "link.txt"), b"a file of that name");
    fs::remove_file(desk.path("Other").join("link.txt")).unwrap();
    // A list sees no link as a file.
    let listing = call(
        BuiltinAction::FilesList,
        30,
        &[("folder", text(&desk.folder("Room")))],
    );
    assert_eq!(
        part(&happened(desk.run(&listing)), "count"),
        &Value::number(1)
    );

    // The exact words, for the two a person is most likely to meet.
    assert_eq!(
        did_not_happen(desk.run(&move_call(&desk, 31, "link.txt", "Room", "Other"))),
        "\"link.txt\" in \"Room\" is a link to somewhere else, and Sovra does not follow links."
    );
    assert_eq!(
        did_not_happen(desk.run(&make_folder_call(&desk, 32, "way-out", "Room"))),
        "\"way-out\" in \"Room\" is a link to somewhere else, and Sovra does not follow links."
    );
}

#[cfg(unix)]
#[test]
fn a_folder_reached_through_a_link_is_not_opened() {
    use std::os::unix::fs::symlink;
    let desk = Desk::new();
    let sentinel = Sentinel::place(&desk);
    desk.folder("Room/Deeper");
    desk.folder("Other");
    desk.write("Room", "plain.txt", b"plain");
    desk.write("Room/Deeper", "deep.txt", b"deep");
    // The last part is a link, and a part on the way is a link.
    symlink(desk.path("Outside"), desk.path("Linked")).unwrap();
    symlink(desk.path("Room"), desk.path("Alias")).unwrap();
    let at_the_end = location(&desk.path("Linked"));
    let on_the_way = location(&desk.path("Alias").join("Deeper"));
    let room = desk.folder("Room");
    let other = desk.folder("Other");
    let secret_mark = mark(SECRET);

    let real_places = [
        location(&desk.path("Outside")),
        location(&desk.path("Room").join("Deeper")),
    ];
    for (linked, real) in [&at_the_end, &on_the_way].into_iter().zip(&real_places) {
        // Refused, and told where the folder really is so that it can be
        // picked instead.
        let words = format!(
            "\"{linked}\" is reached through a shortcut. Its real place is \"{real}\": pick that \
             folder for this step."
        );
        let calls = [
            call(BuiltinAction::FilesList, 1, &[("folder", text(linked))]),
            call(
                BuiltinAction::FilesReadText,
                2,
                &[("file", text("sentinel.txt")), ("folder", text(linked))],
            ),
            call(
                BuiltinAction::FilesCopy,
                3,
                &[
                    ("file", text("sentinel.txt")),
                    ("from", text(linked)),
                    ("into", text(&other)),
                    ("name", text("got.txt")),
                ],
            ),
            call(
                BuiltinAction::FilesCopy,
                4,
                &[
                    ("file", text("plain.txt")),
                    ("from", text(&room)),
                    ("into", text(linked)),
                    ("name", text("planted.txt")),
                ],
            ),
            call(
                BuiltinAction::FilesRemoveCopy,
                5,
                &[
                    ("file", text("sentinel.txt")),
                    ("folder", text(linked)),
                    ("fingerprint", text(&secret_mark)),
                ],
            ),
            call(
                BuiltinAction::FilesMove,
                6,
                &[
                    ("file", text("sentinel.txt")),
                    ("from", text(linked)),
                    ("into", text(&other)),
                ],
            ),
            call(
                BuiltinAction::FilesMove,
                7,
                &[
                    ("file", text("plain.txt")),
                    ("from", text(&room)),
                    ("into", text(linked)),
                    ("replace", Value::YesNo(true)),
                ],
            ),
            call(
                BuiltinAction::FilesMoveBack,
                8,
                &[
                    ("file", text("sentinel.txt")),
                    ("out_of", text(linked)),
                    ("back_into", text(&other)),
                    ("fingerprint", text(&secret_mark)),
                ],
            ),
            call(
                BuiltinAction::FilesMakeFolder,
                9,
                &[("name", text("planted")), ("folder", text(linked))],
            ),
        ];
        for call in calls {
            assert_eq!(did_not_happen(desk.run(&call)), words, "{}", call.action);
        }
        sentinel.assert_untouched(&desk);
        assert_eq!(desk.names("Other"), [] as [&str; 0]);
        assert_eq!(desk.names("Room"), ["Deeper", "plain.txt"]);
        assert_eq!(desk.names("Room/Deeper"), ["deep.txt"]);
    }
}

#[cfg(unix)]
#[test]
fn a_link_swapped_in_between_the_look_and_the_use_is_not_followed() {
    use std::os::unix::fs::symlink;
    let desk = Desk::new();
    let sentinel = Sentinel::place(&desk);
    desk.folder("Room");
    desk.folder("Other");
    let target = sentinel.file.clone();
    let swap = |name: &'static str, at: Point| {
        let path = desk.path("Room").join(name);
        let target = target.clone();
        desk.files.faults.on_reach(move |point| {
            if point == at && path.symlink_metadata().is_ok_and(|found| found.is_file()) {
                fs::remove_file(&path).unwrap();
                symlink(&target, &path).unwrap();
            }
        });
    };

    // Looked at as a file, a link by the time it is opened: the open refuses.
    desk.write("Room", "a.txt", SECRET);
    swap("a.txt", Point::BeforeOpen);
    let reading = call(
        BuiltinAction::FilesReadText,
        1,
        &[
            ("file", text("a.txt")),
            ("folder", text(&desk.folder("Room"))),
        ],
    );
    assert_eq!(
        did_not_happen(desk.run(&reading)),
        "\"a.txt\" in \"Room\" is a link to somewhere else, and Sovra does not follow links."
    );
    sentinel.assert_untouched(&desk);

    desk.write("Room", "b.txt", SECRET);
    swap("b.txt", Point::BeforeOpen);
    assert_eq!(
        did_not_happen(desk.run(&copy_call(&desk, 2, "b.txt", "Room", "Other", "got.txt"))),
        "\"b.txt\" in \"Room\" is a link to somewhere else, and Sovra does not follow links."
    );
    assert_eq!(desk.names("Other"), [] as [&str; 0]);
    sentinel.assert_untouched(&desk);

    // Read and found to be the copy, a link by the time it is removed: the
    // name no longer names what was read, and nothing is removed.
    desk.write("Room", "c.txt", SECRET);
    swap("c.txt", Point::BeforeRemove);
    let removing = remove_copy_call(&desk, 3, "c.txt", "Room", &mark(SECRET));
    assert_eq!(
        did_not_happen(desk.run(&removing)),
        "\"c.txt\" in \"Room\" was changed at the last moment, so Sovra left it alone."
    );
    assert!(
        desk.has("Room", "c.txt"),
        "the link that was swapped in is left alone"
    );
    sentinel.assert_untouched(&desk);

    // Read, and a link by the time it is moved. The link itself is what
    // moves, never what it points at, and Sovra says it cannot be sure.
    desk.write("Room", "d.txt", SECRET);
    swap("d.txt", Point::BeforePlace);
    let moving = move_call(&desk, 4, "d.txt", "Room", "Other");
    assert_eq!(
        cannot_tell(desk.run(&moving)),
        "Something else changed \"d.txt\" at the same moment, so Sovra cannot be sure what is \
         now in \"Other\"."
    );
    sentinel.assert_untouched(&desk);
    assert!(
        desk.path("Other")
            .join("d.txt")
            .symlink_metadata()
            .unwrap()
            .is_symlink()
    );
    desk.files.faults.clear();
}

#[cfg(unix)]
#[test]
fn a_folder_swapped_for_a_link_while_it_is_open_changes_nothing_outside() {
    use std::os::unix::fs::symlink;
    let desk = Desk::new();
    let sentinel = Sentinel::place(&desk);
    desk.folder("Inbox");
    desk.folder("Archive");
    desk.write("Inbox", "a.pdf", b"invoice");
    // While the copy is being written, the folder it is going into is moved
    // aside and a link to the folder outside takes its name.
    let archive = desk.path("Archive");
    let aside = desk.path("Archive-real");
    let outside = desk.path("Outside");
    desk.files.faults.on_reach(move |point| {
        if point == Point::TempSynced {
            fs::rename(&archive, &aside).unwrap();
            symlink(&outside, &archive).unwrap();
        }
    });
    let copy = copy_call(&desk, 1, "a.pdf", "Inbox", "Archive", "a.pdf");
    assert_eq!(happened(desk.run(&copy)), copied("a.pdf", b"invoice"));
    desk.files.faults.clear();
    // The copy is in the folder that was opened, wherever it is called now.
    assert_eq!(desk.read("Archive-real", "a.pdf"), b"invoice");
    assert_eq!(desk.names("Archive-real"), ["a.pdf"]);
    sentinel.assert_untouched(&desk);
}

// Linux only: the pipe is made through a crate this one has on Linux alone.
#[cfg(target_os = "linux")]
#[test]
fn a_pipe_is_never_read_and_never_waited_on() {
    let desk = Desk::new();
    desk.folder("Room");
    desk.folder("Other");
    let pipe = desk.path("Room").join("pipe.txt");
    nix::unistd::mkfifo(&pipe, nix::sys::stat::Mode::from_bits_truncate(0o600)).unwrap();
    // Opening a pipe to read waits for a writer that never comes. None of
    // these waits.
    let reading = call(
        BuiltinAction::FilesReadText,
        1,
        &[
            ("file", text("pipe.txt")),
            ("folder", text(&desk.folder("Room"))),
        ],
    );
    let not_ordinary = "\"pipe.txt\" in \"Room\" is not an ordinary file, so Sovra left it alone.";
    assert_eq!(did_not_happen(desk.run(&reading)), not_ordinary);
    assert_eq!(
        did_not_happen(desk.run(&copy_call(&desk, 2, "pipe.txt", "Room", "Other", "p.txt"))),
        not_ordinary
    );
    assert_eq!(
        did_not_happen(desk.run(&move_call(&desk, 3, "pipe.txt", "Room", "Other"))),
        not_ordinary
    );
    assert_eq!(
        did_not_happen(desk.run(&remove_copy_call(&desk, 4, "pipe.txt", "Room", &mark(b"")))),
        not_ordinary
    );
    assert_eq!(desk.names("Room"), ["pipe.txt"]);

    // A file that becomes a pipe between the look and the open is opened
    // without waiting, and what was opened is then seen for what it is.
    desk.write("Room", "late.txt", b"text");
    let late = desk.path("Room").join("late.txt");
    desk.files.faults.on_reach(move |point| {
        if point == Point::BeforeOpen && late.symlink_metadata().is_ok_and(|found| found.is_file())
        {
            fs::remove_file(&late).unwrap();
            nix::unistd::mkfifo(&late, nix::sys::stat::Mode::from_bits_truncate(0o600)).unwrap();
        }
    });
    let reading = call(
        BuiltinAction::FilesReadText,
        5,
        &[
            ("file", text("late.txt")),
            ("folder", text(&desk.folder("Room"))),
        ],
    );
    assert_eq!(
        did_not_happen(desk.run(&reading)),
        "\"late.txt\" in \"Room\" is not an ordinary file, so Sovra left it alone."
    );
    desk.files.faults.clear();
}

/// Whether this disk treats `one` and `other` as the same name.
fn folds(desk: &Desk, one: &str, other: &str) -> bool {
    desk.folder("Probe");
    desk.write("Probe", one, b"probe");
    let same = desk.has("Probe", other);
    fs::remove_file(desk.path("Probe").join(one)).unwrap();
    same
}

// On Linux (ext4, btrfs, xfs as they are usually set up) names that differ
// only in capitals or in how an accent is written are different files, and
// the first half of each case below runs. Untested on macOS (APFS folds
// both) and Windows (NTFS folds capitals): there the second half runs, which
// holds only what this code promises on any disk.
#[test]
fn names_that_differ_only_in_capitals_or_in_how_an_accent_is_written() {
    // "é" as one character and as "e" followed by a combining accent.
    for (one, other) in [
        ("report.pdf", "REPORT.PDF"),
        ("caf\u{e9}.txt", "cafe\u{301}.txt"),
    ] {
        let desk = Desk::new();
        let sentinel = Sentinel::place(&desk);
        desk.folder("Room");
        desk.folder("Other");
        let folding = folds(&desk, one, other);
        desk.write("Room", one, b"the first");
        desk.write("Other", "new.txt", b"the second");

        // A copy that is to be called by the other spelling.
        let copy = copy_call(&desk, 1, "new.txt", "Other", "Room", other);
        if folding {
            // To this disk the name is taken, and nothing is written over.
            let reason = did_not_happen(desk.run(&copy));
            assert!(
                reason.contains("Sovra never writes over anything"),
                "{reason}"
            );
        } else {
            assert_eq!(happened(desk.run(&copy)), copied(other, b"the second"));
            assert_eq!(desk.read("Room", other), b"the second");
        }
        // Whatever the disk does with names, the first file is as it was.
        assert_eq!(desk.read("Room", one), b"the first");

        // Removing "the copy" under the other spelling never removes the
        // first file: its content is not the content the mark is of.
        let undo = remove_copy_call(&desk, 2, other, "Room", &mark(b"the second"));
        if folding {
            let reason = did_not_happen(desk.run(&undo));
            assert!(
                reason.contains("has changed since Sovra copied it there"),
                "{reason}"
            );
        } else {
            assert_eq!(happened(desk.run(&undo)), nothing());
            assert!(!desk.has("Room", other));
        }
        assert_eq!(desk.read("Room", one), b"the first");

        // A move onto the other spelling, not told to replace.
        desk.write("Other", other, b"the third");
        let moving = move_call(&desk, 3, other, "Other", "Room");
        if folding {
            let reason = did_not_happen(desk.run(&moving));
            assert!(
                reason.contains("Sovra never writes over anything"),
                "{reason}"
            );
            assert_eq!(desk.read("Other", other), b"the third");
        } else {
            assert_eq!(happened(desk.run(&moving)), copied(other, b"the third"));
        }
        assert_eq!(desk.read("Room", one), b"the first");
        sentinel.assert_untouched(&desk);
    }
}
