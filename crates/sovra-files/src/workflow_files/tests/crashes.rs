//! A copy and a move, stopped as a crash would stop them between each two of
//! their steps. Afterwards the folders are as they were or as they were meant
//! to be, never with half a file under the name the step was asked for. Asking
//! how the call ended clears away the part Sovra had written, and the same call
//! made again after a restart finishes the work.

use sovra_core::workflow_files::WorkflowFiles as _;

use super::*;
use crate::workflow_files::faults::Point;

const NEVER_STARTED: &str = "Sovra has no record of starting this step, so nothing was changed.";
const STOPPED: &str = "This step was stopped part-way.";

/// Three parts of a file, so a crash can fall after the first.
fn large() -> Vec<u8> {
    (0..700 * 1024_u32)
        .map(|byte| u8::try_from(byte % 251).unwrap())
        .collect()
}

/// How the folders stand after a crash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    /// As before the call.
    Old,
    /// As the call was meant to leave them.
    New,
    /// A move only: the whole file is in both folders. Reached only where no
    /// disk can do better: between two disks, and on a system with no rename
    /// that refuses to replace.
    Both,
}

/// What Sovra says when asked, after a restart, whether the call happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// It was still writing the file, and nothing of that is left.
    CutOff,
    CannotTell,
    Happened,
}

/// How a test's disk is made to behave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Disk {
    /// As this computer's disk is.
    AsItIs,
    /// As a system with no rename that refuses to replace.
    LinkOnly,
    /// As if the two folders were on different disks.
    TwoDisks,
}

fn set(files: &LocalWorkflowFiles, disk: Disk) {
    match disk {
        Disk::AsItIs => {}
        Disk::LinkOnly => files.faults.pretend_link_only(),
        Disk::TwoDisks => files.faults.pretend_other_disk(),
    }
}

/// Whether the file at `path` is there. Half a file is never acceptable.
fn whole(path: &Path, content: &[u8]) -> bool {
    match fs::read(path) {
        Ok(found) => {
            assert_eq!(found.len(), content.len(), "half a file under its own name");
            assert!(
                found == content,
                "a file with the wrong content under its own name"
            );
            true
        }
        Err(_) => false,
    }
}

fn assert_asked(
    files: &LocalWorkflowFiles,
    call: &ActionCall,
    into: &str,
    expected: Asked,
    result: &Value,
) {
    let asked = files.already_happened(call);
    match expected {
        Asked::CutOff => {
            assert_eq!(
                did_not_happen(asked),
                format!(
                    "Sovra was stopped while it was writing \"large.bin\" into \"{into}\". \
                     Nothing of it is left there."
                )
            );
            // Nothing is, so asked again there is nothing to tell.
            assert_eq!(did_not_happen(files.already_happened(call)), NEVER_STARTED);
        }
        Asked::CannotTell => {
            let reason = cannot_tell(asked);
            assert!(
                reason
                    .starts_with("Sovra started this step earlier and did not hear how it ended. "),
                "{reason}"
            );
        }
        Asked::Happened => assert_eq!(&happened(asked), result),
    }
}

fn copy_crashes(disk: Disk, cases: &[(Point, Left, Asked)]) {
    let content = large();
    for &(point, left, asked) in cases {
        let desk = Desk::new();
        desk.folder("Inbox");
        desk.write("Inbox", "large.bin", &content);
        let copy = copy_call(&desk, 1, "large.bin", "Inbox", "Archive", "copy.bin");
        let result = copied("copy.bin", &content);
        let made = desk.path("Archive").join("copy.bin");

        set(&desk.files, disk);
        desk.files.faults.crash_at(point);
        assert_eq!(cannot_tell(desk.run(&copy)), STOPPED, "{point:?}");

        // The file it was copied from is never touched.
        assert_eq!(desk.read("Inbox", "large.bin"), content, "{point:?}");
        assert_eq!(desk.names("Inbox"), ["large.bin"], "{point:?}");
        // The copy is there whole or not there at all.
        let there = whole(&made, &content);
        assert_eq!(there, left == Left::New, "{point:?}");
        // Nothing but the copy and Sovra's own working file is in the folder.
        for name in desk.names("Archive") {
            assert!(
                name == "copy.bin" || is_working_name(&name),
                "{point:?}: {name}"
            );
        }

        // Sovra is opened again.
        let restarted = desk.restarted();
        set(&restarted, disk);
        assert_asked(&restarted, &copy, "Archive", asked, &result);
        let mut left = desk.names("Archive");
        left.retain(|name| is_working_name(name));
        assert_eq!(left, [] as [&str; 0], "{point:?}");
        // The same call again finishes the work and leaves nothing behind.
        assert_eq!(happened(run(&restarted, &copy)), result, "{point:?}");
        assert_eq!(desk.names("Archive"), ["copy.bin"], "{point:?}");
        assert!(whole(&made, &content));
        assert_eq!(desk.read("Inbox", "large.bin"), content);
        assert_asked(&restarted, &copy, "Archive", Asked::Happened, &result);
    }
}

#[test]
fn a_crash_at_any_step_of_a_copy_leaves_no_copy_or_the_whole_copy() {
    copy_crashes(
        Disk::AsItIs,
        &[
            (Point::RecordWriting, Left::Old, Asked::CutOff),
            (Point::TempCreated, Left::Old, Asked::CutOff),
            (Point::TempPartWritten, Left::Old, Asked::CutOff),
            (Point::BeforePermissions, Left::Old, Asked::CutOff),
            (Point::TempSynced, Left::Old, Asked::CutOff),
            (Point::RecordStarted, Left::Old, Asked::CannotTell),
            (Point::BeforePublish, Left::Old, Asked::CannotTell),
            (Point::Published, Left::New, Asked::Happened),
            (Point::RecordDone, Left::New, Asked::Happened),
        ],
    );
}

#[test]
fn a_crash_at_any_step_of_a_copy_on_a_disk_that_cannot_rename_without_replacing() {
    copy_crashes(
        Disk::LinkOnly,
        &[
            (Point::TempPartWritten, Left::Old, Asked::CutOff),
            (Point::BeforePublish, Left::Old, Asked::CannotTell),
            // The copy has its name, and Sovra's working name is still
            // beside it.
            (Point::HasBothNames, Left::New, Asked::Happened),
            (Point::Published, Left::New, Asked::Happened),
        ],
    );
}

fn move_crashes(disk: Disk, replace: bool, cases: &[(Point, Left, Asked)]) {
    let content = large();
    for &(point, left, asked) in cases {
        let desk = Desk::new();
        desk.folder("Inbox");
        desk.folder("Paid");
        desk.write("Inbox", "large.bin", &content);
        if replace {
            desk.write("Paid", "large.bin", b"the file that is to be replaced");
        }
        let mut moving = move_call(&desk, 1, "large.bin", "Inbox", "Paid");
        if replace {
            moving = replacing(moving);
        }
        let result = copied("large.bin", &content);
        let source = desk.path("Inbox").join("large.bin");
        let arrived = desk.path("Paid").join("large.bin");

        set(&desk.files, disk);
        desk.files.faults.crash_at(point);
        assert_eq!(cannot_tell(desk.run(&moving)), STOPPED, "{point:?}");

        let here = whole(&source, &content);
        let there = if replace && left == Left::Old {
            // The file that was to be replaced is still whole.
            assert_eq!(
                fs::read(&arrived).unwrap(),
                b"the file that is to be replaced",
                "{point:?}"
            );
            false
        } else {
            whole(&arrived, &content)
        };
        let found = match (here, there) {
            (true, false) => Left::Old,
            (false, true) => Left::New,
            (true, true) => Left::Both,
            (false, false) => panic!("{point:?}: the file is in neither folder"),
        };
        assert_eq!(found, left, "{point:?}");
        for name in desk.names("Paid") {
            assert!(
                name == "large.bin" || is_working_name(&name),
                "{point:?}: {name}"
            );
        }
        assert!(desk.names("Inbox").len() <= 1, "{point:?}");

        let restarted = desk.restarted();
        set(&restarted, disk);
        assert_asked(&restarted, &moving, "Paid", asked, &result);
        let mut left = desk.names("Paid");
        left.retain(|name| is_working_name(name));
        assert_eq!(left, [] as [&str; 0], "{point:?}");
        assert_eq!(happened(run(&restarted, &moving)), result, "{point:?}");
        assert_eq!(desk.names("Inbox"), [] as [&str; 0], "{point:?}");
        assert_eq!(desk.names("Paid"), ["large.bin"], "{point:?}");
        assert!(whole(&arrived, &content));
        assert_asked(&restarted, &moving, "Paid", Asked::Happened, &result);
    }
}

#[test]
fn a_crash_at_any_step_of_a_move_leaves_the_file_in_one_folder_or_the_other() {
    move_crashes(
        Disk::AsItIs,
        false,
        &[
            (Point::RecordStarted, Left::Old, Asked::CannotTell),
            (Point::BeforePlace, Left::Old, Asked::CannotTell),
            (Point::Placed, Left::New, Asked::Happened),
            (Point::RecordDone, Left::New, Asked::Happened),
        ],
    );
}

#[test]
fn a_crash_at_any_step_of_a_move_that_replaces() {
    move_crashes(
        Disk::AsItIs,
        true,
        &[
            (Point::RecordStarted, Left::Old, Asked::CannotTell),
            (Point::BeforePlace, Left::Old, Asked::CannotTell),
            (Point::Placed, Left::New, Asked::Happened),
            (Point::RecordDone, Left::New, Asked::Happened),
        ],
    );
}

#[test]
fn a_crash_at_any_step_of_a_move_on_a_disk_that_cannot_rename_without_replacing() {
    move_crashes(
        Disk::LinkOnly,
        false,
        &[
            (Point::BeforePlace, Left::Old, Asked::CannotTell),
            // No such disk can move a file in one step that refuses to
            // replace. For a moment the file has both names, and a crash
            // there leaves both. Nothing is lost and nothing is half.
            (Point::HasBothNames, Left::Both, Asked::CannotTell),
            (Point::Placed, Left::New, Asked::Happened),
        ],
    );
}

#[test]
fn a_crash_at_any_step_of_a_move_between_two_disks() {
    for replace in [false, true] {
        move_crashes(
            Disk::TwoDisks,
            replace,
            &[
                (Point::RecordStarted, Left::Old, Asked::CannotTell),
                (Point::BeforePlace, Left::Old, Asked::CannotTell),
                (Point::RecordWriting, Left::Old, Asked::CutOff),
                (Point::TempCreated, Left::Old, Asked::CutOff),
                (Point::TempPartWritten, Left::Old, Asked::CutOff),
                (Point::BeforePermissions, Left::Old, Asked::CutOff),
                (Point::TempSynced, Left::Old, Asked::CutOff),
                (Point::BeforePublish, Left::Old, Asked::CannotTell),
                // The file is in its new folder and has not yet been taken
                // out of the old one. No disk can do both at once.
                (Point::Published, Left::Both, Asked::CannotTell),
                (Point::BeforeRemoveSource, Left::Both, Asked::CannotTell),
                (Point::SourceRemoved, Left::New, Asked::Happened),
                (Point::RecordDone, Left::New, Asked::Happened),
            ],
        );
    }
}

#[test]
fn a_move_between_two_disks_that_cannot_take_the_file_out_again_says_what_is_known() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"invoice 93");
    let moving = move_call(&desk, 1, "a.pdf", "Inbox", "Paid");
    desk.files.faults.pretend_other_disk();
    desk.files.faults.fail_at(Point::BeforeRemoveSource);
    // Not "did not happen": the file is in its new folder.
    assert_eq!(
        cannot_tell(desk.run(&moving)),
        "\"a.pdf\" is now in both \"Inbox\" and \"Paid\": Sovra put it in the second and could \
         not then take it out of the first."
    );
    assert_eq!(desk.read("Inbox", "a.pdf"), b"invoice 93");
    assert_eq!(desk.read("Paid", "a.pdf"), b"invoice 93");
    assert_eq!(desk.names("Paid"), ["a.pdf"]);
    assert_eq!(
        cannot_tell(desk.files.already_happened(&moving)),
        "Sovra started this step earlier and did not hear how it ended. \"a.pdf\" is in \
         both \"Inbox\" and \"Paid\"."
    );
    // The same call again, once the disk lets it, finishes the move.
    desk.files.faults.clear();
    desk.files.faults.pretend_other_disk();
    assert_eq!(happened(desk.run(&moving)), copied("a.pdf", b"invoice 93"));
    assert_eq!(desk.names("Inbox"), [] as [&str; 0]);
    assert_eq!(desk.read("Paid", "a.pdf"), b"invoice 93");
}

#[test]
fn a_move_between_two_disks_works_and_can_be_put_back() {
    let desk = Desk::new();
    desk.folder("Inbox");
    let content = large();
    desk.write("Inbox", "large.bin", &content);
    desk.files.faults.pretend_other_disk();
    let moving = move_call(&desk, 1, "large.bin", "Inbox", "Paid");
    let result = happened(desk.run(&moving));
    assert_eq!(result, copied("large.bin", &content));
    assert_eq!(desk.names("Inbox"), [] as [&str; 0]);
    assert_eq!(desk.names("Paid"), ["large.bin"]);
    assert_eq!(desk.read("Paid", "large.bin"), content);
    // An ordinary move between two disks never lands on a file either.
    desk.write("Inbox", "b.pdf", b"new");
    desk.write("Paid", "b.pdf", b"old");
    assert_eq!(
        did_not_happen(desk.run(&move_call(&desk, 2, "b.pdf", "Inbox", "Paid"))),
        "There is already a file called \"b.pdf\" in \"Paid\", and Sovra never writes over \
         anything."
    );
    assert_eq!(desk.read("Paid", "b.pdf"), b"old");
    assert_eq!(desk.names("Paid"), ["b.pdf", "large.bin"]);
    // And back, between the same two disks.
    let back = move_back_call(
        &desk,
        3,
        "large.bin",
        "Paid",
        "Inbox",
        text_of(part(&result, "fingerprint")),
    );
    assert_eq!(happened(desk.run(&back)), nothing());
    assert_eq!(desk.read("Inbox", "large.bin"), content);
    assert_eq!(desk.names("Paid"), ["b.pdf"]);
}

#[test]
fn a_file_that_changes_while_it_is_moved_between_two_disks_stays_where_it_was() {
    let desk = Desk::new();
    desk.folder("Inbox");
    let content = large();
    desk.write("Inbox", "large.bin", &content);
    desk.files.faults.pretend_other_disk();
    // Someone writes to the file after Sovra read it and while it is being
    // copied across.
    let source = desk.path("Inbox").join("large.bin");
    desk.files.faults.on_reach(move |point| {
        if point == Point::TempCreated {
            let mut changed = fs::read(&source).unwrap();
            changed[0] ^= 0xff;
            fs::write(&source, changed).unwrap();
        }
    });
    let moving = move_call(&desk, 1, "large.bin", "Inbox", "Paid");
    assert_eq!(
        did_not_happen(desk.run(&moving)),
        "\"large.bin\" changed while Sovra was moving it, so Sovra left it in \"Inbox\"."
    );
    assert_eq!(desk.names("Inbox"), ["large.bin"]);
    assert_eq!(desk.names("Paid"), [] as [&str; 0]);
    assert_eq!(
        did_not_happen(desk.files.already_happened(&moving)),
        NEVER_STARTED
    );
}
