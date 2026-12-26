//! What Sovra answers when it is asked afterwards whether a call happened,
//! and how a call that was started earlier is taken up again.

use sovra_core::workflow_files::WorkflowFiles as _;
use sovra_core::workflows::Value;

use super::*;
use crate::workflow_files::faults::Point;
use crate::workflow_files::working_name;

const NEVER_STARTED: &str = "Sovra has no record of starting this step, so nothing was changed.";
const EARLIER: &str = "Sovra started this step earlier and cannot tell whether it finished. ";
const UNREADABLE: &str = "Sovra could not read its own record of this step, so it cannot tell \
                          whether the step was already carried out.";

#[test]
fn a_call_that_never_ran_is_known_not_to_have_happened() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.folder("Archive");
    desk.write("Inbox", "a.pdf", b"x");
    // Even where the folder already looks as the call would leave it: no
    // call with this key made it so.
    desk.write("Archive", "a.pdf", b"x");
    desk.folder("Archive/2026");
    for call in [
        copy_call(&desk, 1, "a.pdf", "Inbox", "Archive", "a.pdf"),
        move_call(&desk, 2, "a.pdf", "Inbox", "Archive"),
        make_folder_call(&desk, 3, "2026", "Archive"),
        remove_copy_call(&desk, 4, "gone.pdf", "Archive", &mark(b"x")),
        move_back_call(&desk, 5, "a.pdf", "Archive", "Inbox", &mark(b"x")),
    ] {
        assert_eq!(
            did_not_happen(desk.files.already_happened(&call)),
            NEVER_STARTED,
            "{}",
            call.action
        );
    }
    // Asking changed nothing.
    assert_eq!(desk.names("Inbox"), ["a.pdf"]);
    assert_eq!(desk.names("Archive"), ["2026", "a.pdf"]);
}

#[test]
fn a_call_that_finished_is_known_to_have_happened_whatever_was_done_since() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"invoice");
    desk.write("Inbox", "b.pdf", b"other");
    let copy = copy_call(&desk, 1, "a.pdf", "Inbox", "Archive", "a.pdf");
    let moving = move_call(&desk, 2, "b.pdf", "Inbox", "Paid");
    let making = make_folder_call(&desk, 3, "2026", "Paid");
    let copied_result = happened(desk.run(&copy));
    let moved_result = happened(desk.run(&moving));
    let made_result = happened(desk.run(&making));
    let asked = |files: &LocalWorkflowFiles| {
        assert_eq!(happened(files.already_happened(&copy)), copied_result);
        assert_eq!(happened(files.already_happened(&moving)), moved_result);
        assert_eq!(happened(files.already_happened(&making)), made_result);
    };
    asked(&desk.files);
    asked(&desk.restarted());
    // Someone takes all three back by hand. The calls still happened: that
    // is what was asked, and a second copy or move must not follow.
    fs::remove_file(desk.path("Archive").join("a.pdf")).unwrap();
    fs::rename(
        desk.path("Paid").join("b.pdf"),
        desk.path("Inbox").join("b.pdf"),
    )
    .unwrap();
    fs::remove_dir(desk.path("Paid").join("2026")).unwrap();
    asked(&desk.restarted());
}

#[test]
fn a_copy_that_started_is_settled_by_what_the_folder_holds() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"invoice");
    let copy = copy_call(&desk, 1, "a.pdf", "Inbox", "Archive", "a.pdf");
    desk.files.faults.crash_at(Point::BeforePublish);
    cannot_tell(desk.run(&copy));
    let restarted = desk.restarted();

    // Nothing has the copy's name. It may have been made and removed since,
    // so this is not "did not happen".
    assert_eq!(
        cannot_tell(restarted.already_happened(&copy)),
        format!("{EARLIER}There is no file called \"a.pdf\" in \"Archive\" now.")
    );
    // Something else has the name. Sovra does not touch it, and does not
    // call it its own.
    desk.write("Archive", "a.pdf", b"another file");
    let other = format!(
        "{EARLIER}What is called \"a.pdf\" in \"Archive\" is not the file Sovra was copying."
    );
    assert_eq!(cannot_tell(restarted.already_happened(&copy)), other);
    assert_eq!(cannot_tell(run(&restarted, &copy)), other);
    assert_eq!(desk.read("Archive", "a.pdf"), b"another file");
    // The very file that was being copied has the name: it happened.
    desk.write("Archive", "a.pdf", b"invoice");
    assert_eq!(
        happened(restarted.already_happened(&copy)),
        copied("a.pdf", b"invoice")
    );
}

#[test]
fn a_call_that_started_and_is_then_refused_is_not_called_did_not_happen() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"invoice");
    let copy = copy_call(&desk, 1, "a.pdf", "Inbox", "Archive", "a.pdf");
    desk.files.faults.crash_at(Point::BeforePublish);
    cannot_tell(desk.run(&copy));
    // The file it was copying has gone by the time Sovra is opened again.
    fs::remove_file(desk.path("Inbox").join("a.pdf")).unwrap();
    let restarted = desk.restarted();
    // A call that had never started would say "did not happen" here. This
    // one had begun to change the folder, so nobody can vouch for it.
    assert_eq!(
        cannot_tell(run(&restarted, &copy)),
        format!(
            "{EARLIER}There is no file called \"a.pdf\" in \"Inbox\". What Sovra had written is \
             still in \"Archive\", as \"{}\".",
            working_name(&copy.key)
        )
    );
    // It is the only one there is, so it stays.
    assert_eq!(desk.read("Archive", &working_name(&copy.key)), b"invoice");
    // That a later call was refused does not say what the first one did.
    let asked = cannot_tell(restarted.already_happened(&copy));
    assert!(asked.starts_with(EARLIER), "{asked}");
    let fresh = copy_call(&desk, 2, "a.pdf", "Inbox", "Archive", "a.pdf");
    assert_eq!(
        did_not_happen(run(&restarted, &fresh)),
        "There is no file called \"a.pdf\" in \"Inbox\"."
    );
}

#[test]
fn a_move_that_started_is_settled_by_what_both_folders_hold() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.folder("Paid");
    desk.write("Inbox", "a.pdf", b"invoice");
    let moving = move_call(&desk, 1, "a.pdf", "Inbox", "Paid");
    desk.files.faults.crash_at(Point::BeforePlace);
    cannot_tell(desk.run(&moving));
    let restarted = desk.restarted();
    let asked = || restarted.already_happened(&moving);

    // Still where it was. It may have been moved and moved back since.
    assert_eq!(
        cannot_tell(asked()),
        format!("{EARLIER}\"a.pdf\" is in \"Inbox\" now.")
    );
    // In neither folder.
    fs::rename(desk.path("Inbox").join("a.pdf"), desk.path("held.pdf")).unwrap();
    let neither = format!("{EARLIER}\"a.pdf\" is now in neither \"Inbox\" nor \"Paid\".");
    assert_eq!(cannot_tell(asked()), neither);
    // Made again with the same key, it is not called "did not happen" either.
    assert_eq!(cannot_tell(run(&restarted, &moving)), neither);
    // Another file of that name is where it was going.
    desk.write("Paid", "a.pdf", b"another");
    assert_eq!(
        cannot_tell(asked()),
        format!(
            "{EARLIER}What is called \"a.pdf\" in \"Inbox\" or in \"Paid\" is no longer the file \
             Sovra was moving."
        )
    );
    // The file itself is where it was going, and gone from where it was.
    fs::rename(desk.path("held.pdf"), desk.path("Paid").join("a.pdf")).unwrap();
    assert_eq!(happened(asked()), copied("a.pdf", b"invoice"));
    // In both.
    desk.write("Inbox", "a.pdf", b"invoice");
    assert_eq!(
        cannot_tell(asked()),
        format!("{EARLIER}\"a.pdf\" is in both \"Inbox\" and \"Paid\".")
    );
}

#[test]
fn making_a_folder_that_started_is_settled_by_whether_the_folder_is_there() {
    let desk = Desk::new();
    let paid = desk.folder("Paid");
    let made = Value::record([
        ("made", Value::YesNo(true)),
        ("folder", text(&format!("{paid}/2026"))),
    ]);
    // Stopped before the folder was made.
    let before = make_folder_call(&desk, 1, "2026", "Paid");
    desk.files.faults.crash_at(Point::BeforeMakeFolder);
    cannot_tell(desk.run(&before));
    assert!(!desk.has("Paid", "2026"));
    let restarted = desk.restarted();
    assert_eq!(
        cannot_tell(restarted.already_happened(&before)),
        format!("{EARLIER}There is no folder called \"2026\" in \"Paid\" now.")
    );
    // Made again with the same key, it makes the folder.
    assert_eq!(happened(run(&restarted, &before)), made);
    assert!(desk.path("Paid").join("2026").is_dir());

    // Stopped after the folder was made and before Sovra wrote that down.
    let desk = Desk::new();
    let paid = desk.folder("Paid");
    let made = Value::record([
        ("made", Value::YesNo(true)),
        ("folder", text(&format!("{paid}/2026"))),
    ]);
    let after = make_folder_call(&desk, 1, "2026", "Paid");
    desk.files.faults.crash_at(Point::FolderMade);
    cannot_tell(desk.run(&after));
    let restarted = desk.restarted();
    assert_eq!(happened(restarted.already_happened(&after)), made);
    assert_eq!(happened(run(&restarted, &after)), made);
    // Something that is not a folder has the name.
    let desk = Desk::new();
    desk.folder("Paid");
    let blocked = make_folder_call(&desk, 1, "2026", "Paid");
    desk.files.faults.crash_at(Point::BeforeMakeFolder);
    cannot_tell(desk.run(&blocked));
    desk.write("Paid", "2026", b"a file");
    assert_eq!(
        cannot_tell(desk.restarted().already_happened(&blocked)),
        format!("{EARLIER}What is called \"2026\" in \"Paid\" is not a folder.")
    );
}

#[test]
fn removing_a_copy_that_started_is_settled_by_whether_the_copy_is_gone() {
    let desk = Desk::new();
    desk.folder("Archive");
    desk.write("Archive", "b.pdf", b"copy");
    let undo = remove_copy_call(&desk, 1, "b.pdf", "Archive", &mark(b"copy"));
    desk.files.faults.crash_at(Point::BeforeRemove);
    cannot_tell(desk.run(&undo));
    let restarted = desk.restarted();
    assert_eq!(
        cannot_tell(restarted.already_happened(&undo)),
        format!("{EARLIER}Something called \"b.pdf\" is in \"Archive\" now.")
    );
    assert_eq!(happened(run(&restarted, &undo)), nothing());
    assert!(!desk.has("Archive", "b.pdf"));

    // Stopped after the copy was removed.
    let desk = Desk::new();
    desk.folder("Archive");
    desk.write("Archive", "b.pdf", b"copy");
    let undo = remove_copy_call(&desk, 1, "b.pdf", "Archive", &mark(b"copy"));
    desk.files.faults.crash_at(Point::Removed);
    cannot_tell(desk.run(&undo));
    assert!(!desk.has("Archive", "b.pdf"));
    let restarted = desk.restarted();
    assert_eq!(happened(restarted.already_happened(&undo)), nothing());
    assert_eq!(happened(run(&restarted, &undo)), nothing());
}

#[test]
fn a_record_sovra_cannot_read_is_never_taken_for_no_record() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"invoice");
    let copy = copy_call(&desk, 1, "a.pdf", "Inbox", "Archive", "a.pdf");
    happened(desk.run(&copy));
    fs::remove_file(desk.path("Archive").join("a.pdf")).unwrap();
    // The record is damaged.
    let record = desk
        .path("sovra-records")
        .join(format!("{}.json", copy.key));
    assert!(record.is_file());
    fs::write(&record, b"{ not a record").unwrap();
    assert_eq!(cannot_tell(desk.files.already_happened(&copy)), UNREADABLE);
    // And Sovra does not copy again on the strength of it.
    assert_eq!(cannot_tell(desk.run(&copy)), UNREADABLE);
    assert_eq!(desk.names("Archive"), [] as [&str; 0]);

    // A key that turns up under another action is not this call's record.
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"invoice");
    happened(desk.run(&copy_call(&desk, 1, "a.pdf", "Inbox", "Archive", "a.pdf")));
    let moving = move_call(&desk, 1, "a.pdf", "Inbox", "Paid");
    let mixed = "Sovra's own record of this step is for a different action, so Sovra did nothing \
                 and cannot tell what was done before.";
    assert_eq!(cannot_tell(desk.run(&moving)), mixed);
    assert_eq!(cannot_tell(desk.files.already_happened(&moving)), mixed);
    assert_eq!(desk.names("Inbox"), ["a.pdf"]);
}

#[cfg(unix)]
#[test]
fn a_call_that_cannot_write_down_what_it_is_about_to_do_does_nothing() {
    use std::os::unix::fs::PermissionsExt as _;
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"invoice");
    // Sovra's record folder is not there yet and cannot be made.
    let locked = desk.path("locked");
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
    if fs::create_dir(locked.join("probe")).is_ok() {
        // Someone who may do anything on this computer is not stopped.
        fs::remove_dir(locked.join("probe")).unwrap();
        return;
    }
    let files = LocalWorkflowFiles::new(locked.join("records"), Vec::new(), None, now());
    let words = "Sovra could not write down what it was about to do, so it did nothing.";
    assert_eq!(
        did_not_happen(run(
            &files,
            &copy_call(&desk, 1, "a.pdf", "Inbox", "Archive", "a.pdf")
        )),
        words
    );
    assert_eq!(
        did_not_happen(run(&files, &move_call(&desk, 2, "a.pdf", "Inbox", "Paid"))),
        words
    );
    assert_eq!(
        did_not_happen(run(&files, &make_folder_call(&desk, 3, "2026", "Inbox"))),
        words
    );
    assert_eq!(desk.names("Inbox"), ["a.pdf"]);
    assert_eq!(desk.names("Archive"), [] as [&str; 0]);
    assert_eq!(desk.names("Paid"), [] as [&str; 0]);
}
