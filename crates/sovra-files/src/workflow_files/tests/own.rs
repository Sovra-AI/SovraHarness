//! Sovra's own folders are off limits to every file action, and so are the
//! ones that hold passwords, sign-ins and programs that start by themselves. A
//! folder a person picked is told its real place, and old records are cleared
//! away.

use std::time::{Duration, SystemTime};

use sovra_core::workflow_files::closed::{
    Closed, HOLDS_THE_HOME_FOLDER, THE_HOME_FOLDER, closed_in_a_home_folder,
};
use sovra_core::workflow_files::{FINISHED_RECORD_KEPT_MS, WorkflowFiles as _};
use sovra_core::workflows::{BuiltinAction, Value};

use super::*;
use crate::workflow_files::record::{Record, Records};

const SOVRAS_OWN: &str = "Sovra keeps its own files there, so a workflow cannot use that folder.";
const HOLDS_SOVRAS_OWN: &str = "Sovra keeps its own files in a folder inside that one, so a \
                                workflow cannot use it. Pick a different folder inside it.";
const NEVER_STARTED: &str = "Sovra has no record of starting this step, so nothing was changed.";

/// One call of every file action that could do something in `folder`, with
/// `other` as the second folder of the ones that take two.
fn calls_in(folder: &str, other: &str) -> Vec<ActionCall> {
    let a_mark = mark(b"secret");
    vec![
        call(BuiltinAction::FilesList, 1, &[("folder", text(folder))]),
        call(
            BuiltinAction::FilesReadText,
            2,
            &[("file", text("secret.txt")), ("folder", text(folder))],
        ),
        // Out of it, and into it.
        call(
            BuiltinAction::FilesCopy,
            3,
            &[
                ("file", text("secret.txt")),
                ("from", text(folder)),
                ("into", text(other)),
                ("name", text("got.txt")),
            ],
        ),
        call(
            BuiltinAction::FilesCopy,
            4,
            &[
                ("file", text("plain.txt")),
                ("from", text(other)),
                ("into", text(folder)),
                ("name", text("planted.txt")),
            ],
        ),
        call(
            BuiltinAction::FilesRemoveCopy,
            5,
            &[
                ("file", text("secret.txt")),
                ("folder", text(folder)),
                ("fingerprint", text(&a_mark)),
            ],
        ),
        call(
            BuiltinAction::FilesMove,
            6,
            &[
                ("file", text("secret.txt")),
                ("from", text(folder)),
                ("into", text(other)),
            ],
        ),
        call(
            BuiltinAction::FilesMove,
            7,
            &[
                ("file", text("plain.txt")),
                ("from", text(other)),
                ("into", text(folder)),
                ("replace", Value::YesNo(true)),
            ],
        ),
        call(
            BuiltinAction::FilesMoveBack,
            8,
            &[
                ("file", text("secret.txt")),
                ("out_of", text(folder)),
                ("back_into", text(other)),
                ("fingerprint", text(&a_mark)),
            ],
        ),
        call(
            BuiltinAction::FilesMoveBack,
            9,
            &[
                ("file", text("plain.txt")),
                ("out_of", text(other)),
                ("back_into", text(folder)),
                ("fingerprint", text(&mark(b"plain"))),
            ],
        ),
        call(
            BuiltinAction::FilesMakeFolder,
            10,
            &[("name", text("planted")), ("folder", text(folder))],
        ),
    ]
}

/// Everything under `folder`, as names and contents, to see that nothing
/// was changed.
fn all_under(folder: &Path) -> Vec<(String, Option<Vec<u8>>)> {
    let mut found = Vec::new();
    let mut waiting = vec![folder.to_path_buf()];
    while let Some(next) = waiting.pop() {
        for entry in fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.symlink_metadata().unwrap().is_dir() {
                found.push((location(&path), None));
                waiting.push(path);
            } else {
                found.push((location(&path), fs::read(&path).ok()));
            }
        }
    }
    found.sort();
    found
}

/// A desk whose Sovra folder is `Home/Data/Sovra`, with a secret in it, and
/// an ordinary folder beside the home folder.
fn desk_with_sovras_folder() -> Desk {
    let mut desk = Desk::new();
    desk.folder("Home/Data/Sovra/keys");
    desk.folder("Home/Documents");
    desk.folder("Elsewhere");
    desk.write("Home/Data/Sovra", "secret.txt", b"secret");
    desk.write("Home/Data/Sovra/keys", "secret.txt", b"secret");
    desk.write("Home/Data", "secret.txt", b"secret");
    desk.write("Home", "secret.txt", b"secret");
    desk.write("Elsewhere", "plain.txt", b"plain");
    desk.files = LocalWorkflowFiles::new(
        desk.path("sovra-records"),
        vec![desk.path("Home/Data/Sovra")],
        None,
        now(),
    );
    desk
}

#[test]
fn sovras_own_folder_and_every_folder_in_it_or_around_it_is_refused() {
    let desk = desk_with_sovras_folder();
    let elsewhere = desk.folder("Elsewhere");
    let before = all_under(&desk.root);
    for (relation, folder, reason) in [
        ("the folder itself", "Home/Data/Sovra", SOVRAS_OWN),
        ("a folder inside it", "Home/Data/Sovra/keys", SOVRAS_OWN),
        ("the folder that holds it", "Home/Data", HOLDS_SOVRAS_OWN),
        ("a folder further up", "Home", HOLDS_SOVRAS_OWN),
    ] {
        for call in calls_in(&desk.folder(folder), &elsewhere) {
            assert_eq!(
                did_not_happen(desk.run(&call)),
                reason,
                "{relation}: {}",
                call.action
            );
            // Refused before anything was written down or changed.
            if call.action != BuiltinAction::FilesList.action_name()
                && call.action != BuiltinAction::FilesReadText.action_name()
            {
                assert_eq!(
                    did_not_happen(desk.files.already_happened(&call)),
                    NEVER_STARTED,
                    "{relation}: {}",
                    call.action
                );
            }
        }
        assert_eq!(all_under(&desk.root), before, "{relation}");
    }
    // The top folder of the disk holds everything, Sovra's folder included.
    let top = call(BuiltinAction::FilesList, 20, &[("folder", text("/"))]);
    assert_eq!(did_not_happen(desk.run(&top)), HOLDS_SOVRAS_OWN);

    // A folder beside Sovra's, under the same home folder, is an ordinary
    // folder: only the way down to Sovra's own is closed.
    desk.write("Home/Documents", "a.txt", b"mine");
    let beside = call(
        BuiltinAction::FilesList,
        21,
        &[("folder", text(&desk.folder("Home/Documents")))],
    );
    assert_eq!(
        part(&happened(desk.run(&beside)), "count"),
        &Value::number(1)
    );
}

#[test]
fn the_record_folder_is_sovras_own_too_without_being_listed() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"x");
    // Before the record folder exists, the folder that will hold it is
    // already closed, and a folder beside it is not.
    let root = location(&desk.root);
    let holding = call(BuiltinAction::FilesList, 1, &[("folder", text(&root))]);
    assert_eq!(did_not_happen(desk.run(&holding)), HOLDS_SOVRAS_OWN);
    happened(desk.run(&copy_call(&desk, 2, "a.pdf", "Inbox", "Archive", "a.pdf")));

    // Once it exists: itself, and into it.
    let records = location(&desk.path("sovra-records"));
    assert!(desk.path("sovra-records").is_dir());
    let listing = call(BuiltinAction::FilesList, 3, &[("folder", text(&records))]);
    assert_eq!(did_not_happen(desk.run(&listing)), SOVRAS_OWN);
    let planting = call(
        BuiltinAction::FilesCopy,
        4,
        &[
            ("file", text("a.pdf")),
            ("from", text(&desk.folder("Inbox"))),
            ("into", text(&records)),
            ("name", text("planted.json")),
        ],
    );
    assert_eq!(did_not_happen(desk.run(&planting)), SOVRAS_OWN);
    // The record of the copy that was made is the only thing in it.
    assert_eq!(desk.names("sovra-records").len(), 1);
}

#[test]
fn a_folder_sovra_has_not_made_yet_is_already_closed_from_above() {
    let mut desk = Desk::new();
    desk.folder("Home/Data");
    desk.folder("Home/Documents");
    // Sovra's folder, two levels below what exists, is not there yet.
    desk.files = LocalWorkflowFiles::new(
        desk.path("sovra-records"),
        vec![desk.path("Home/Data/NotYet/Sovra")],
        None,
        now(),
    );
    let list = |folder: &str| {
        desk.run(&call(
            BuiltinAction::FilesList,
            1,
            &[("folder", text(&desk.folder(folder)))],
        ))
    };
    assert_eq!(did_not_happen(list("Home/Data")), HOLDS_SOVRAS_OWN);
    assert_eq!(did_not_happen(list("Home")), HOLDS_SOVRAS_OWN);
    happened(list("Home/Documents"));
    // Once part of the way down is made, by anyone, that part is closed too.
    assert_eq!(did_not_happen(list("Home/Data/NotYet")), HOLDS_SOVRAS_OWN);
    assert_eq!(did_not_happen(list("Home/Data/NotYet/Sovra")), SOVRAS_OWN);
    assert_eq!(
        did_not_happen(list("Home/Data/NotYet/Sovra/deep")),
        SOVRAS_OWN
    );
}

#[cfg(unix)]
#[test]
fn a_link_that_points_into_sovras_folder_does_not_get_round_it() {
    use std::os::unix::fs::symlink;
    let desk = desk_with_sovras_folder();
    let elsewhere = desk.folder("Elsewhere");
    // Links to the folder, into it, and to the folder that holds it; and
    // Sovra's own folder named through a link that sits above it.
    symlink(desk.path("Home/Data/Sovra"), desk.path("Shortcut")).unwrap();
    symlink(desk.path("Home/Data/Sovra/keys"), desk.path("Keys")).unwrap();
    symlink(desk.path("Home/Data"), desk.path("Holder")).unwrap();
    symlink(desk.path("Home"), desk.path("AlsoHome")).unwrap();
    let before = all_under(&desk.root);
    for (linked, reason) in [
        (desk.path("Shortcut"), SOVRAS_OWN),
        (desk.path("Keys"), SOVRAS_OWN),
        (desk.path("Holder"), HOLDS_SOVRAS_OWN),
        (desk.path("AlsoHome/Data/Sovra"), SOVRAS_OWN),
        (desk.path("AlsoHome/Data/Sovra/keys"), SOVRAS_OWN),
    ] {
        let linked = location(&linked);
        // At run time: refused, and not sent to the real place, which is
        // Sovra's.
        for call in calls_in(&linked, &elsewhere) {
            assert_eq!(
                did_not_happen(desk.run(&call)),
                reason,
                "{linked}: {}",
                call.action
            );
        }
        // When a person picks it: the same answer.
        assert_eq!(
            desk.files.real_folder(&linked),
            Err(reason.to_owned()),
            "{linked}"
        );
    }
    assert_eq!(all_under(&desk.root), before);
}

/// A desk whose home folder is `Disk/sam`, with the folders in it that most
/// have, each with a file in it, and Sovra's own in its usual place.
fn desk_with_a_home_folder() -> Desk {
    let mut desk = Desk::new();
    for folder in [
        "Disk/sam",
        "Disk/sam/.ssh",
        "Disk/sam/.config/some-program",
        "Disk/sam/Documents",
        "Disk/sam/Share/Sovra",
        "Elsewhere",
    ] {
        desk.folder(folder);
        desk.write(folder, "secret.txt", b"secret");
    }
    desk.write("Elsewhere", "plain.txt", b"plain");
    desk.files = LocalWorkflowFiles::new(
        desk.path("sovra-records"),
        vec![desk.path("Disk/sam/Share/Sovra")],
        Some(desk.path("Disk/sam")),
        now(),
    );
    desk
}

/// Holds that `folder` is refused with `reason` when a person picks it and by
/// every file action, and that nothing is changed.
fn closed(desk: &Desk, folder: &str, reason: &str) {
    let location = desk.folder(folder);
    let elsewhere = desk.folder("Elsewhere");
    let before = all_under(&desk.root);
    assert_eq!(
        desk.files.real_folder(&location),
        Err(reason.to_owned()),
        "{folder}"
    );
    for call in calls_in(&location, &elsewhere) {
        assert_eq!(
            did_not_happen(desk.run(&call)),
            reason,
            "{folder}: {}",
            call.action
        );
    }
    assert_eq!(all_under(&desk.root), before, "{folder}");
}

/// Holds that `folder` can be picked, and worked in.
fn open(desk: &Desk, folder: &str) {
    let location = desk.folder(folder);
    assert_eq!(
        desk.files.real_folder(&location),
        Ok(location.clone()),
        "{folder}"
    );
    let listing = call(BuiltinAction::FilesList, 30, &[("folder", text(&location))]);
    happened(desk.run(&listing));
}

#[test]
fn folders_of_keys_sign_ins_and_programs_that_start_are_closed() {
    let desk = desk_with_a_home_folder();
    // Every one there is on this system, and a folder inside it.
    let mut kinds = Vec::new();
    for (below, what) in closed_in_a_home_folder(sovra_core::terminal::HostOs::current()) {
        let folder = format!("Disk/sam/{}", below.to_str().unwrap());
        closed(&desk, &folder, what.words());
        closed(&desk, &format!("{folder}/inside"), what.words());
        if !kinds.contains(&what) {
            kinds.push(what);
        }
    }
    for kind in [Closed::Keys, Closed::Browser, Closed::StartsByItself] {
        assert!(kinds.contains(&kind), "{kind:?}");
    }
    // Those of somebody else, whose home folder Sovra was not told of.
    closed(&desk, "Disk/ana/.ssh", Closed::Keys.words());
    closed(&desk, "Copies/2025/sam/.gnupg", Closed::Keys.words());
    // Sovra's own keep their own reason.
    closed(&desk, "Disk/sam/Share/Sovra", SOVRAS_OWN);
}

#[test]
fn the_home_folder_and_what_holds_a_closed_folder_say_to_pick_one_inside() {
    let desk = desk_with_a_home_folder();
    closed(&desk, "Disk/sam", THE_HOME_FOLDER);
    closed(&desk, "Disk", HOLDS_THE_HOME_FOLDER);
    closed(&desk, "Disk/sam/Share", HOLDS_SOVRAS_OWN);
    // What Sovra was not told is a home folder is known by what is in it.
    desk.folder("Copies/ana/.gnupg");
    closed(&desk, "Copies/ana", Closed::Keys.words_for_what_holds_it());

    // The settings of programs are open until one of them is of a closed
    // kind, and the ones beside it stay open.
    open(&desk, "Disk/sam/.config");
    desk.folder("Disk/sam/.config/gh");
    closed(
        &desk,
        "Disk/sam/.config",
        Closed::Keys.words_for_what_holds_it(),
    );
    open(&desk, "Disk/sam/.config/some-program");

    // Everything else of the person's is open.
    open(&desk, "Disk/sam/Documents");
    open(&desk, "Disk/sam/Documents/Invoices 2026");
    open(&desk, "Elsewhere");
}

#[test]
fn a_folder_that_was_picked_and_closed_since_is_refused_when_the_step_runs() {
    let desk = desk_with_a_home_folder();
    open(&desk, "Disk/sam/Work");
    // Somebody keeps a copy of a home folder there now.
    desk.folder("Disk/sam/Work/.ssh");
    closed(
        &desk,
        "Disk/sam/Work",
        Closed::Keys.words_for_what_holds_it(),
    );
}

#[cfg(unix)]
#[test]
fn a_link_does_not_get_round_a_closed_folder_and_an_ordinary_name_does_not_open_one() {
    use std::os::unix::fs::symlink;
    let desk = desk_with_a_home_folder();
    symlink(desk.path("Disk/sam/.ssh"), desk.path("Disk/sam/Photos")).unwrap();
    symlink(desk.path("Disk/sam"), desk.path("Me")).unwrap();
    for (linked, reason) in [
        ("Disk/sam/Photos", Closed::Keys.words()),
        ("Me/.ssh", Closed::Keys.words()),
        ("Me", THE_HOME_FOLDER),
    ] {
        let linked = location(&desk.path(linked));
        assert_eq!(
            desk.files.real_folder(&linked),
            Err(reason.to_owned()),
            "{linked}"
        );
        let listing = call(BuiltinAction::FilesList, 1, &[("folder", text(&linked))]);
        assert_eq!(did_not_happen(desk.run(&listing)), reason, "{linked}");
    }
    // The other way round: the program's folder of keys is itself a link, and
    // the folder it leads to has a name that says nothing.
    desk.folder("Disk/sam/Vault");
    symlink(desk.path("Disk/sam/Vault"), desk.path("Disk/sam/.aws")).unwrap();
    closed(&desk, "Disk/sam/Vault", Closed::Keys.words());
    // A folder that only looks like one is open.
    open(&desk, "Disk/sam/Documents/ssh");
}

#[cfg(target_os = "linux")]
#[test]
fn what_the_computer_runs_by_is_closed() {
    let desk = desk_with_a_home_folder();
    for place in ["/etc", "/proc", "/sys", "/dev", "/proc/self"] {
        // Not there on every computer.
        if !Path::new(place).is_dir() {
            continue;
        }
        let refused = desk.files.real_folder(place).unwrap_err();
        assert_eq!(refused, Closed::System.words(), "{place}");
    }
}

#[cfg(unix)]
#[test]
fn a_picked_folder_is_told_its_real_place_and_a_step_then_works_there() {
    use std::os::unix::fs::symlink;
    let desk = Desk::new();
    desk.folder("Disk/home/sam/Inbox");
    desk.write("Disk/home/sam/Inbox", "a.pdf", b"invoice");
    let real = location(&desk.path("Disk/home/sam/Inbox"));
    // A folder with no link on the way is its own real place.
    assert_eq!(desk.files.real_folder(&real), Ok(real.clone()));

    // A home folder that is itself a link, as on some systems: the link is
    // in the middle of the location a person picks.
    symlink(desk.path("Disk/home"), desk.path("home")).unwrap();
    let through_home = location(&desk.path("home/sam/Inbox"));
    assert_eq!(desk.files.real_folder(&through_home), Ok(real.clone()));
    // A link at the last part.
    symlink(desk.path("Disk/home/sam/Inbox"), desk.path("MyInbox")).unwrap();
    let at_the_end = location(&desk.path("MyInbox"));
    assert_eq!(desk.files.real_folder(&at_the_end), Ok(real.clone()));
    // A link to a link.
    symlink(desk.path("MyInbox"), desk.path("Twice")).unwrap();
    assert_eq!(
        desk.files.real_folder(&location(&desk.path("Twice"))),
        Ok(real.clone())
    );

    // At run time the picked locations are refused, and the reason says
    // what to do.
    for picked in [&through_home, &at_the_end] {
        let listing = call(BuiltinAction::FilesList, 1, &[("folder", text(picked))]);
        assert_eq!(
            did_not_happen(desk.run(&listing)),
            format!(
                "\"{picked}\" is reached through a shortcut. Its real place is \"{real}\": pick \
                 that folder for this step."
            )
        );
    }
    // And the real place, stored for the step instead, works.
    let listing = call(BuiltinAction::FilesList, 2, &[("folder", text(&real))]);
    assert_eq!(
        part(&happened(desk.run(&listing)), "count"),
        &Value::number(1)
    );
    let copy = call(
        BuiltinAction::FilesCopy,
        3,
        &[
            ("file", text("a.pdf")),
            ("from", text(&real)),
            ("into", text(&desk.folder("Archive"))),
            ("name", text("a.pdf")),
        ],
    );
    assert_eq!(happened(desk.run(&copy)), copied("a.pdf", b"invoice"));
}

#[test]
fn a_picked_folder_that_cannot_be_used_is_told_why_in_plain_words() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"x");
    let gone = location(&desk.path("Nowhere"));
    assert_eq!(
        desk.files.real_folder(&gone),
        Err(format!("There is no folder at \"{gone}\"."))
    );
    let a_file = location(&desk.path("Inbox").join("a.pdf"));
    assert_eq!(
        desk.files.real_folder(&a_file),
        Err(format!("\"{a_file}\" is not a folder."))
    );
    assert_eq!(
        desk.files.real_folder("Inbox"),
        Err(
            "\"Inbox\" is not a folder's full location, so Sovra cannot tell which folder it is."
                .to_owned()
        )
    );
    // One of Sovra's own, and the folder that holds it.
    desk.folder("Sovra/keys");
    for own in ["Sovra", "Sovra/keys"] {
        assert_eq!(
            desk.files.real_folder(&desk.folder(own)),
            Err(SOVRAS_OWN.to_owned())
        );
    }
    assert_eq!(
        desk.files.real_folder(&location(&desk.root)),
        Err(HOLDS_SOVRAS_OWN.to_owned())
    );
    // A location that climbs is resolved like any other: what counts is
    // where it ends.
    let climbing = format!("{}/../Inbox", location(&desk.path("Inbox")));
    assert_eq!(
        desk.files.real_folder(&climbing),
        Ok(location(&desk.path("Inbox")))
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        // A shortcut that leads nowhere.
        symlink(desk.path("Nowhere"), desk.path("Dangling")).unwrap();
        let dangling = location(&desk.path("Dangling"));
        assert_eq!(
            desk.files.real_folder(&dangling),
            Err(format!("There is no folder at \"{dangling}\"."))
        );
        // At run time the same shortcut is refused in the same words.
        let listing = call(BuiltinAction::FilesList, 1, &[("folder", text(&dangling))]);
        assert_eq!(
            did_not_happen(desk.run(&listing)),
            format!("There is no folder at \"{dangling}\".")
        );
        // A folder the person may not look into.
        let closed = desk.path("Closed");
        fs::create_dir(&closed).unwrap();
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
        let answer = desk.files.real_folder(&location(&closed));
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o755)).unwrap();
        // Someone who may do anything on this computer is let in.
        if let Err(reason) = answer {
            // Refused where it is opened or where it is first looked into,
            // whichever this system does first.
            let place = location(&closed);
            assert!(
                reason == format!("Sovra is not allowed to open the folder at \"{place}\".")
                    || reason
                        == format!("Sovra is not allowed to look in the folder at \"{place}\"."),
                "{reason}"
            );
        }
    }
}

/// Writes a record for the key numbered `number` and makes its file `days`
/// old.
fn old_record(desk: &Desk, number: u8, record: &Record, days: u64) {
    let records = Records::new(desk.path("sovra-records"));
    records.write(&key(number), record).unwrap();
    age(desk, number, days);
}

fn age(desk: &Desk, number: u8, days: u64) {
    let file = desk
        .path("sovra-records")
        .join(format!("{}.json", key(number)));
    let then = SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
    fs::File::options()
        .write(true)
        .open(file)
        .unwrap()
        .set_modified(then)
        .unwrap();
}

#[test]
fn old_records_of_finished_calls_are_cleared_when_sovra_starts_and_no_others() {
    let desk = Desk::new();
    assert_eq!(FINISHED_RECORD_KEPT_MS, 90 * 24 * 60 * 60 * 1000);
    let done = |action: &str| Record::done(action, None, nothing());
    let started = |action: &str| Record::started(action, Some(mark(b"x")), None);
    old_record(&desk, 1, &done("files.remove_copy"), 91);
    old_record(&desk, 2, &done("files.remove_copy"), 89);
    old_record(&desk, 3, &started("files.copy"), 400);
    old_record(&desk, 4, &done("files.make_folder"), 400);
    // A record nobody can read is kept however old it is.
    old_record(&desk, 5, &done("files.remove_copy"), 1);
    fs::write(
        desk.path("sovra-records").join(format!("{}.json", key(5))),
        b"{ not a record",
    )
    .unwrap();
    age(&desk, 5, 400);
    // Something else in the folder is not Sovra's to clear.
    fs::write(desk.path("sovra-records").join("notes.txt"), b"keep").unwrap();

    // Nothing is cleared until Sovra starts again.
    assert_eq!(desk.names("sovra-records").len(), 6);
    let restarted = desk.restarted();
    let mut left = desk.names("sovra-records");
    left.sort();
    let mut expected = vec![
        format!("{}.json", key(2)),
        format!("{}.json", key(3)),
        format!("{}.json", key(5)),
        "notes.txt".to_owned(),
    ];
    expected.sort();
    assert_eq!(left, expected);

    // What that means for a call under each key.
    desk.folder("Archive");
    let undo = |number: u8| remove_copy_call(&desk, number, "b.pdf", "Archive", &mark(b"x"));
    // Cleared: as if it had never run. Any run that could ask is long over.
    assert_eq!(
        did_not_happen(restarted.already_happened(&undo(1))),
        NEVER_STARTED
    );
    // Still known to have finished.
    assert_eq!(happened(restarted.already_happened(&undo(2))), nothing());
    // Still known to have started: never taken for "nothing was changed".
    let copy = copy_call(&desk, 3, "a.pdf", "Inbox", "Archive", "a.pdf");
    assert!(
        cannot_tell(restarted.already_happened(&copy))
            .starts_with("Sovra started this step earlier and did not hear how it ended.")
    );
    // Starting once more clears nothing more.
    desk.restarted();
    assert_eq!(desk.names("sovra-records").len(), 4);
}
