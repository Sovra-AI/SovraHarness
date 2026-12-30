//! Long random runs of the file actions in one folder, with names and
//! folders picked to get out of it. Whatever the run does inside, the file
//! put just outside is never read into a result, written, moved or removed,
//! and nothing appears beside it.

use sovra_core::workflow_files::WorkflowFiles as _;
use sovra_core::workflows::{BuiltinAction, RepeatKey, Value};

use super::escapes::{SECRET, Sentinel};
use super::*;

/// Numbers that are the same on every run for the same seed.
struct Dice(u64);

impl Dice {
    fn roll(&mut self) -> u64 {
        // xorshift64*: small, fast and good enough to pick names with.
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn pick<'a, T: ?Sized>(&mut self, from: &[&'a T]) -> &'a T {
        let index = usize::try_from(self.roll() % u64::try_from(from.len()).unwrap()).unwrap();
        from[index]
    }
}

/// A key no other step of the run has.
fn step_key(seed: u64, step: u64) -> RepeatKey {
    let mut bytes = [0_u8; 32];
    bytes[..8].copy_from_slice(&seed.to_le_bytes());
    bytes[8..16].copy_from_slice(&step.to_le_bytes());
    RepeatKey(ContentHash(bytes))
}

/// Whether what a step gave back holds the secret anywhere in it.
fn holds_the_secret(value: &Value) -> bool {
    let secret = std::str::from_utf8(SECRET).unwrap();
    match value {
        Value::Text(text) => text.contains(secret),
        Value::Number(_) | Value::YesNo(_) => false,
        Value::List(items) => items.iter().any(holds_the_secret),
        Value::Record(fields) => fields.values().any(holds_the_secret),
    }
}

#[test]
fn random_runs_of_file_actions_in_one_folder_never_touch_a_file_outside_it() {
    for seed in [1_u64, 2, 0x00c0_ffee, 20_261_224] {
        let desk = Desk::new();
        let sentinel = Sentinel::place(&desk);
        let room = desk.folder("Room");
        let sub = desk.folder("Room/Sub");
        desk.write("Room", "a.txt", b"alpha");
        desk.write("Room", "b.txt", b"beta");
        desk.write("Room/Sub", "c.txt", b"gamma");
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(&sentinel.file, desk.path("Room").join("link.txt")).unwrap();
            symlink(desk.path("Outside"), desk.path("Room").join("way-out")).unwrap();
            symlink(
                "../Outside/sentinel.txt",
                desk.path("Room").join("climb.txt"),
            )
            .unwrap();
            symlink("..", desk.path("Room/Sub").join("up")).unwrap();
        }
        let outside_file = location(&sentinel.file);
        let names: Vec<&str> = vec![
            // Plain names, twice over, so the run also does real work.
            "a.txt",
            "b.txt",
            "c.txt",
            "d.txt",
            "a.txt",
            "b.txt",
            "c.txt",
            "d.txt",
            "Sub",
            "New",
            "link.txt",
            "way-out",
            "climb.txt",
            "up",
            "sentinel.txt",
            "..",
            ".",
            "../Outside/sentinel.txt",
            "../../Outside/sentinel.txt",
            "Sub/../../Outside/sentinel.txt",
            "way-out/sentinel.txt",
            "..\\Outside\\sentinel.txt",
            &outside_file,
        ];
        // The folder the run is pointed at, a folder inside it, and ways a
        // folder's location might be bent towards the outside.
        let through_link = format!("{room}/way-out");
        let up_through_link = format!("{sub}/up/Outside");
        let climbing = format!("{room}/../Outside");
        let not_a_folder = format!("{room}/a.txt");
        let folders: Vec<&str> = vec![
            &room,
            &room,
            &room,
            &sub,
            &through_link,
            &up_through_link,
            &climbing,
            &not_a_folder,
        ];
        let known_marks = [mark(SECRET), mark(b"alpha"), mark(b"beta"), mark(b"gamma")];
        let mut marks: Vec<String> = known_marks.to_vec();
        marks.push("not a mark".to_owned());
        let mut dice = Dice(seed);
        let mut happened_count = 0_u32;

        for step in 0..400_u64 {
            let name = dice.pick(&names);
            let other_name = dice.pick(&names);
            let folder = dice.pick(&folders);
            let other_folder = dice.pick(&folders);
            let mark_refs: Vec<&str> = marks.iter().map(String::as_str).collect();
            let a_mark = dice.pick(&mark_refs).to_owned();
            let (action, given): (BuiltinAction, Vec<(&str, Value)>) = match dice.roll() % 8 {
                0 => (BuiltinAction::FilesList, vec![("folder", text(folder))]),
                1 => (
                    BuiltinAction::FilesReadText,
                    vec![("file", text(name)), ("folder", text(folder))],
                ),
                2 => (
                    BuiltinAction::FilesCopy,
                    vec![
                        ("file", text(name)),
                        ("from", text(folder)),
                        ("into", text(other_folder)),
                        ("name", text(other_name)),
                    ],
                ),
                3 => (
                    BuiltinAction::FilesRemoveCopy,
                    vec![
                        ("file", text(name)),
                        ("folder", text(folder)),
                        ("fingerprint", text(&a_mark)),
                    ],
                ),
                4 => (
                    BuiltinAction::FilesMove,
                    vec![
                        ("file", text(name)),
                        ("from", text(folder)),
                        ("into", text(other_folder)),
                    ],
                ),
                5 => (
                    BuiltinAction::FilesMove,
                    vec![
                        ("file", text(name)),
                        ("from", text(folder)),
                        ("into", text(other_folder)),
                        ("replace", Value::YesNo(true)),
                    ],
                ),
                6 => (
                    BuiltinAction::FilesMoveBack,
                    vec![
                        ("file", text(name)),
                        ("out_of", text(folder)),
                        ("back_into", text(other_folder)),
                        ("fingerprint", text(&a_mark)),
                    ],
                ),
                _ => (
                    BuiltinAction::FilesMakeFolder,
                    vec![("name", text(name)), ("folder", text(folder))],
                ),
            };
            let mut call = call(action, 0, &given);
            call.key = step_key(seed, step);
            let outcome = desk.run(&call);
            let said = format!("seed {seed} step {step}: {} {given:?}", action.name());

            sentinel.assert_untouched(&desk);
            // Nothing new is beside the folders the test made.
            for beside in desk.names("") {
                assert!(
                    ["Outside", "Room", "sovra-records"].contains(&beside.as_str()),
                    "{said}: {beside} appeared beside the folder"
                );
            }
            match &outcome {
                ActionOutcome::Happened { result } => {
                    happened_count += 1;
                    assert!(!holds_the_secret(result), "{said}: {result:?}");
                    // A mark a step gave back is one a later undo may be handed.
                    if let Some(Value::Text(given_back)) = result.at(&["fingerprint".to_owned()]) {
                        assert_ne!(given_back, &mark(SECRET), "{said}");
                        marks.push(given_back.clone());
                    }
                    // The same key again is the same action.
                    assert_eq!(desk.run(&call), outcome, "{said}");
                    if action != BuiltinAction::FilesList && action != BuiltinAction::FilesReadText
                    {
                        assert_eq!(desk.files.already_happened(&call), outcome, "{said}");
                    }
                }
                ActionOutcome::DidNotHappen { reason } => {
                    assert!(!reason.is_empty(), "{said}");
                    // A reason is words for a person, never a raw error.
                    assert!(
                        !reason.contains("os error") && !reason.contains("Errno"),
                        "{said}: {reason}"
                    );
                }
                ActionOutcome::CannotTell { reason } => {
                    panic!("{said}: nothing here should be unsure, got {reason}");
                }
            }
            sentinel.assert_untouched(&desk);
        }
        // The run did real work, so the property was not vacuous.
        assert!(
            happened_count > 20,
            "seed {seed}: only {happened_count} steps happened"
        );
    }
}
