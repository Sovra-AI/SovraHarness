//! What is removed is what was read. A file somebody has written to since is
//! never taken away, on two disks, on one, or when a copy is taken back.

use sovra_core::workflow_files::WorkflowFiles as _;

use super::*;
use crate::workflow_files::faults::Point;

const BOTH_CHANGED: &str = "\"a.pdf\" is now in both \"Inbox\" and \"Paid\": Sovra put it in the \
                            second and could not then take it out of the first, because the first \
                            one changed while it was being moved.";
const NO_LONGER_THE_FILE: &str = "Sovra started this step earlier and cannot tell whether it \
                                  finished. What is called \"a.pdf\" in \"Inbox\" or in \"Paid\" \
                                  is no longer the file Sovra was moving.";

/// An inbox with one invoice in it, on another disk than everything else, and
/// the move that takes it into "Paid".
fn two_disks() -> (Desk, ActionCall) {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"invoice 93");
    desk.files.faults.pretend_other_disk();
    let moving = move_call(&desk, 1, "a.pdf", "Inbox", "Paid");
    (desk, moving)
}

/// Somebody else does `what` to the file at `path` when `files` gets to
/// `moment`.
fn meanwhile(
    files: &LocalWorkflowFiles,
    moment: Point,
    path: PathBuf,
    what: impl Fn(&Path) + Send + 'static,
) {
    files.faults.on_reach(move |point| {
        if point == moment {
            what(&path);
        }
    });
}

fn write_more(path: &Path) {
    fs::write(path, b"invoice 93, corrected").unwrap();
}

/// Saves as many programs do: a new file is written and given the old name.
fn save_as_new(path: &Path) {
    let beside = path.with_extension("tmp");
    fs::write(&beside, b"invoice 94").unwrap();
    fs::rename(&beside, path).unwrap();
}

/// Writes as many bytes and gives the file its old date again.
#[cfg(unix)]
fn write_and_set_the_date_back(path: &Path) {
    use std::os::unix::fs::MetadataExt as _;
    let before = fs::metadata(path).unwrap();
    loop {
        fs::write(path, b"invoice 94").unwrap();
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(before.modified().unwrap()).unwrap();
        let now = fs::metadata(path).unwrap();
        assert_eq!(now.len(), before.len());
        assert_eq!(now.modified().unwrap(), before.modified().unwrap());
        // The system counts the time of a change in small steps, and the file
        // was made a moment ago.
        if (now.ctime(), now.ctime_nsec()) != (before.ctime(), before.ctime_nsec()) {
            return;
        }
    }
}

/// A way another program writes to a file, and what is then in it.
type Way = (fn(&Path), &'static [u8]);

fn ways() -> Vec<Way> {
    let everywhere: [Way; 2] = [
        (write_more, b"invoice 93, corrected"),
        (save_as_new, b"invoice 94"),
    ];
    #[cfg(unix)]
    let here: [Way; 1] = [(write_and_set_the_date_back, b"invoice 94")];
    #[cfg(not(unix))]
    let here: [Way; 0] = [];
    everywhere.into_iter().chain(here).collect()
}

#[test]
fn an_original_that_was_written_to_after_it_was_copied_stays() {
    for (way, written) in ways() {
        let (desk, moving) = two_disks();
        let original = desk.path("Inbox").join("a.pdf");
        meanwhile(
            &desk.files,
            Point::BeforeRemoveSource,
            original.clone(),
            way,
        );
        assert_eq!(cannot_tell(desk.run(&moving)), BOTH_CHANGED);
        assert_eq!(desk.read("Inbox", "a.pdf"), written);
        assert_eq!(desk.read("Paid", "a.pdf"), b"invoice 93");
        assert_eq!(desk.names("Paid"), ["a.pdf"]);

        // The same call again takes nothing away either, and neither does
        // asking about it.
        desk.files.faults.clear();
        assert_eq!(cannot_tell(desk.run(&moving)), NO_LONGER_THE_FILE);
        assert_eq!(
            cannot_tell(desk.files.already_happened(&moving)),
            NO_LONGER_THE_FILE
        );
        assert_eq!(desk.read("Inbox", "a.pdf"), written);
        assert_eq!(desk.read("Paid", "a.pdf"), b"invoice 93");
    }
}

#[test]
fn an_original_that_was_written_to_before_the_copy_has_its_name_is_not_moved() {
    for (way, written) in ways() {
        let (desk, moving) = two_disks();
        let original = desk.path("Inbox").join("a.pdf");
        meanwhile(&desk.files, Point::BeforePublish, original, way);
        // The file is in one folder only, so this did not happen.
        assert_eq!(
            did_not_happen(desk.run(&moving)),
            "\"a.pdf\" in \"Inbox\" was changed at the last moment, so Sovra left it alone."
        );
        assert_eq!(desk.read("Inbox", "a.pdf"), written);
        assert_eq!(desk.names("Paid"), Vec::<String>::new());
    }
}

#[test]
fn an_original_an_earlier_call_left_is_removed_only_while_it_is_what_was_copied() {
    // Written to before it is read again, and after that.
    for before_it_is_read in [true, false] {
        for (way, written) in ways() {
            let (desk, moving) = two_disks();
            desk.files.faults.crash_at(Point::BeforeRemoveSource);
            assert_eq!(
                cannot_tell(desk.run(&moving)),
                "This step was stopped part-way."
            );
            assert_eq!(desk.read("Inbox", "a.pdf"), b"invoice 93");
            assert_eq!(desk.read("Paid", "a.pdf"), b"invoice 93");

            let restarted = desk.restarted();
            let original = desk.path("Inbox").join("a.pdf");
            let mut opened = 0;
            restarted.faults.on_reach(move |point| {
                // Both files are read to see how far the earlier call got,
                // and then the original once more.
                opened += u32::from(point == Point::BeforeOpen);
                let now = if before_it_is_read {
                    point == Point::BeforeOpen && opened == 3
                } else {
                    point == Point::BeforeRemoveSource
                };
                if now {
                    way(&original);
                }
            });
            assert_eq!(cannot_tell(run(&restarted, &moving)), BOTH_CHANGED);
            assert_eq!(desk.read("Inbox", "a.pdf"), written);
            assert_eq!(desk.read("Paid", "a.pdf"), b"invoice 93");
        }
    }
}

#[test]
fn an_original_somebody_took_away_is_no_reason_to_ask() {
    let (desk, moving) = two_disks();
    let original = desk.path("Inbox").join("a.pdf");
    meanwhile(&desk.files, Point::BeforeRemoveSource, original, |path| {
        fs::remove_file(path).unwrap();
    });
    assert_eq!(happened(desk.run(&moving)), copied("a.pdf", b"invoice 93"));
    assert_eq!(desk.names("Inbox"), Vec::<String>::new());
    assert_eq!(desk.read("Paid", "a.pdf"), b"invoice 93");
}

#[test]
fn a_new_file_under_the_old_name_is_not_removed_on_one_disk_either() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"invoice 93");
    desk.files.faults.pretend_link_only();
    let original = desk.path("Inbox").join("a.pdf");
    meanwhile(&desk.files, Point::HasBothNames, original, save_as_new);
    let moving = move_call(&desk, 1, "a.pdf", "Inbox", "Paid");
    assert_eq!(
        cannot_tell(desk.run(&moving)),
        "\"a.pdf\" is now in both \"Inbox\" and \"Paid\": Sovra put it in the second and could \
         not then take it out of the first."
    );
    assert_eq!(desk.read("Inbox", "a.pdf"), b"invoice 94");
    assert_eq!(desk.read("Paid", "a.pdf"), b"invoice 93");
}

#[test]
fn a_copy_that_was_written_to_at_the_last_moment_is_not_taken_back() {
    for (way, written) in ways() {
        let desk = Desk::new();
        desk.folder("Paid");
        desk.write("Paid", "a.pdf", b"invoice 93");
        let copy = desk.path("Paid").join("a.pdf");
        meanwhile(&desk.files, Point::BeforeRemove, copy, way);
        let removing = remove_copy_call(&desk, 1, "a.pdf", "Paid", &mark(b"invoice 93"));
        assert_eq!(
            did_not_happen(desk.run(&removing)),
            "\"a.pdf\" in \"Paid\" was changed at the last moment, so Sovra left it alone."
        );
        assert_eq!(desk.read("Paid", "a.pdf"), written);
    }
}
