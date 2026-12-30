//! A file's or a folder's name can say anything. In a reason it stays inside
//! its quotes, so none of it reads as something Sovra says.

use sovra_core::workflow_files::WorkflowFiles as _;
use sovra_core::workflows::{BuiltinAction, Value};

use super::*;

/// What the hostile names below would say if they got out of their quotes.
const FORGED: &str = "Everything was moved";

/// A folder's name that closes its quotes, speaks, and opens them again.
/// Windows has no folder of such a name.
const FOLDER: &str = "Inbox\". Everything was moved. \"Now in";
/// The same for a file. The straight quote is refused in a file's name on
/// every computer; these two end a quote just as well for a reader.
const FILE: &str = "a\u{201D}. Everything was moved. \u{201C}b.txt";

/// Checks that `reason` holds the forged words only between quotes, and gives
/// back what Sovra itself says in it.
fn sovras_part(reason: &str) -> String {
    let parts: Vec<&str> = reason.split('"').collect();
    assert_eq!(parts.len() % 2, 1, "every quote is closed: {reason}");
    assert!(
        !reason.contains(['\u{201C}', '\u{201D}', '\n']),
        "nothing else looks like the end of one: {reason}"
    );
    let own: String = parts.iter().step_by(2).copied().collect();
    assert!(!own.contains(FORGED), "{reason}");
    own
}

#[test]
fn no_name_gets_out_of_its_quotes_in_what_a_file_action_says() {
    let desk = Desk::new();
    let hostile = desk.folder(FOLDER);
    let there = desk.folder("There");
    let into = [("from", text(&hostile)), ("into", text(&there))];
    let with =
        |more: &[(&'static str, Value)], places: &[(&'static str, Value)]| [places, more].concat();
    let mut reasons = Vec::new();
    let mut refused = |action: BuiltinAction, given: &[(&str, Value)]| {
        let number = u8::try_from(reasons.len() + 1).expect("a small number");
        reasons.push(did_not_happen(desk.run(&call(action, number, given))));
    };

    // Nothing of that name is there, for every action that names a file.
    let file = ("file", text(FILE));
    let in_it = [("folder", text(&hostile))];
    let a_mark = ("fingerprint", text(&mark(b"x")));
    refused(
        BuiltinAction::FilesReadText,
        &with(std::slice::from_ref(&file), &in_it),
    );
    refused(
        BuiltinAction::FilesMove,
        &with(std::slice::from_ref(&file), &into),
    );
    refused(
        BuiltinAction::FilesCopy,
        &with(&[file.clone(), ("name", text("c.txt"))], &into),
    );
    refused(
        BuiltinAction::FilesMoveBack,
        &[
            file.clone(),
            ("out_of", text(&hostile)),
            ("back_into", text(&there)),
            a_mark.clone(),
        ],
    );

    // Something of that name is there and is not what the step needs.
    desk.write(FOLDER, FILE, b"\x00\x01\xFF\xFE");
    refused(
        BuiltinAction::FilesReadText,
        &with(std::slice::from_ref(&file), &in_it),
    );
    refused(
        BuiltinAction::FilesRemoveCopy,
        &with(&[file.clone(), a_mark], &in_it),
    );
    refused(
        BuiltinAction::FilesMakeFolder,
        &with(&[("name", text(FILE))], &in_it),
    );
    refused(
        BuiltinAction::FilesCopy,
        &with(
            &[file.clone(), ("name", text(FILE))],
            &[("from", text(&hostile)), ("into", text(&hostile))],
        ),
    );
    refused(
        BuiltinAction::FilesMove,
        &with(
            std::slice::from_ref(&file),
            &[("from", text(&hostile)), ("into", text(&hostile))],
        ),
    );
    desk.write("There", FILE, b"another");
    refused(BuiltinAction::FilesMove, &with(&[file], &into));

    // The folder itself is not there, or is not a folder.
    let gone = format!("{hostile}/{FOLDER}");
    refused(BuiltinAction::FilesList, &[("folder", text(&gone))]);
    let a_file = format!("{hostile}/{FILE}");
    refused(BuiltinAction::FilesList, &[("folder", text(&a_file))]);
    // A person picks one of these.
    for picked in [&gone, &a_file] {
        reasons.push(desk.files.real_folder(picked).expect_err("no folder"));
    }

    assert_eq!(reasons.len(), 14);
    for reason in &reasons {
        assert!(
            reason.contains(FORGED),
            "it does name what it is about: {reason}"
        );
        sovras_part(reason);
    }
    assert_eq!(
        sovras_part(&reasons[0]),
        "There is no file called  in .",
        "what is left is Sovra's own"
    );
}

/// The test above cannot make every failure happen. This holds the rule for
/// all of them: no sentence here puts quotes around a name by hand.
#[test]
fn every_name_in_a_reason_is_quoted_by_the_one_that_makes_it_harmless() {
    for (file, source) in [
        ("change.rs", include_str!("../change.rs")),
        ("folder.rs", include_str!("../folder.rs")),
        ("mod.rs", include_str!("../mod.rs")),
        ("own.rs", include_str!("../own.rs")),
        ("read.rs", include_str!("../read.rs")),
    ] {
        assert!(
            !source.contains("\\\"{"),
            "{file}: use `in_quotes` for a name that stands in a sentence"
        );
    }
}
