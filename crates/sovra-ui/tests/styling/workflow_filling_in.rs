//! Filling a card in beside everything else that goes on: a file and a folder
//! are chosen in the computer's own windows, or typed from a phone, the desk
//! refuses or cannot save, the helper changes something meanwhile, and the
//! workflow is put away with words that are not saved.
//!
//! What a card has for each kind of step is in `workflow_step_editor.rs`.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use std::path::PathBuf;

use gpui_kit::component::ThemeMode;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{App, Role, TestAppContext, Window, px};
use sovra_core::Command;
use sovra_core::models::InterfaceScale;
use sovra_core::workflow_desk::{
    Asked, DeskCommand, DeskEvent, DeskFailure, DeskRefusal, PersonAt, Proposer,
};
use sovra_core::workflows::{BuiltinAction, Edit, SequenceRef, Slot, Step, WaitFor, WaitStep};
use sovra_ui::design;

use super::workflow_building::{
    Desk, Model, SIZES, add, bring, desk, label, press_by_hand, reveal, settle, step, there,
    type_into, value, wait,
};
use super::workflow_phone::{connect_phone, phone_sends};
use super::workflow_running::every_morning;
use super::workflow_sample::{act, blank, note, text};

/// The pane beside the chat.
const BESIDE: (f32, f32, u16) = (1500., 940., 100);

/// Moves a file from one folder into another, both still to choose, then
/// writes a note and waits.
fn moves_a_file() -> Model {
    Model::new(
        "w1",
        "Morning summary",
        &[
            add(
                0,
                act(
                    "mv",
                    BuiltinAction::FilesMove,
                    &[
                        ("file", text("invoice.pdf")),
                        ("from", blank("Folder to move from?")),
                        ("into", blank("Folder to move into?")),
                    ],
                ),
            ),
            add(1, note("note", "Found", "Something")),
            add(2, wait("pause")),
        ],
    )
}

fn lists_a_folder() -> Model {
    Model::new(
        "w1",
        "Morning summary",
        &[add(
            0,
            act(
                "list",
                BuiltinAction::FilesList,
                &[("folder", blank("Folder?"))],
            ),
        )],
    )
}

fn open_card(desk: &Desk, cx: &mut TestAppContext, name: &str) {
    desk.press(cx, format!("workflow-card-{name}"));
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-step-editor"), "{name} opens");
    });
}

/// Replaces what a text box holds and presses Enter.
fn fill(window: &mut Window, cx: &mut App, id: &str, words: &str) {
    type_into(window, cx, id, words);
    window.press("enter", cx);
}

/// The one change the person just made, as the pane sent it.
fn sent_edits(desk: &Desk, model: &Model) -> Vec<Edit> {
    let sent = desk.sent();
    let [
        DeskCommand::ApplyEdits {
            id,
            edits,
            by: Proposer::Person,
            from: PersonAt::ThisComputer,
        },
    ] = sent.as_slice()
    else {
        panic!("one change by the person: {sent:?}");
    };
    assert_eq!(*id, model.id());
    edits.clone()
}

/// The one folder the pane just asked the desk to look for: the number of
/// the request, and the location.
fn asked_for_folder(desk: &Desk) -> (u64, String) {
    let sent = desk.sent();
    let [
        DeskCommand::ResolveFolder {
            request_id,
            location,
        },
    ] = sent.as_slice()
    else {
        panic!("one folder to look for: {sent:?}");
    };
    (*request_id, location.clone())
}

fn folder_answer(request_id: u64, folder: Result<&str, &str>) -> DeskEvent {
    DeskEvent::FolderResolved {
        request_id,
        folder: folder.map(str::to_owned).map_err(str::to_owned),
    }
}

/// Chooses `location` for `input` in the computer's folder window, and
/// returns the number of the look-up that follows.
fn choose(desk: &Desk, cx: &mut TestAppContext, input: &str, location: &str) -> u64 {
    desk.press(cx, format!("workflow-step-choose-{input}"));
    let chosen = PathBuf::from(location);
    cx.simulate_path_prompt_response(move |asked| {
        assert!(asked.directories && !asked.files && !asked.multiple);
        Some(vec![chosen])
    });
    settle(cx);
    let (request, asked) = asked_for_folder(desk);
    assert_eq!(asked, location);
    request
}

fn given(of: &str, input: &str, words: &str) -> Edit {
    Edit::SetInput {
        step: step(of),
        input: input.to_owned(),
        give: text(words),
    }
}

/// What the button of a folder says to a screen reader.
fn chosen(window: &Window, input: &str) -> String {
    label(window, format!("workflow-step-choose-{input}"))
}

/// A change Sovra's helper makes at once, as the desk tells it.
fn by_helper(model: &mut Model, edits: &[Edit]) -> DeskEvent {
    let DeskEvent::Changed {
        view,
        change,
        widened,
        ..
    } = model.edit(edits)
    else {
        panic!("an edit is told as a change");
    };
    DeskEvent::Changed {
        view,
        change,
        by: Proposer::Helper,
        widened,
    }
}

// ---------------------------------------------------------------------------
// A file and a folder
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn a_file_is_chosen_in_the_computers_own_window_and_brings_its_folder(cx: &mut TestAppContext) {
    let desk = desk(cx, BESIDE, ThemeMode::Dark);
    let mut model = lists_a_folder();
    let reads = act("read", BuiltinAction::FilesReadText, &[]);
    drop(model.edit(&[Edit::AddStep {
        at: Slot::new(SequenceRef::Top, 0),
        step: reads,
    }]));
    desk.open(cx, &model);
    open_card(&desk, cx, "read");
    desk.press(cx, "workflow-step-choose-file");
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|asked| {
        assert!(asked.files && !asked.directories && !asked.multiple);
        Some(vec![PathBuf::from("/home/sam/Shortcut to Inbox/list.txt")])
    });
    settle(cx);
    let (request, location) = asked_for_folder(&desk);
    assert_eq!(location, "/home/sam/Shortcut to Inbox");
    desk.tell(cx, folder_answer(request, Ok("/home/sam/Inbox")));
    assert_eq!(
        sent_edits(&desk, &model),
        [
            given("read", "folder", "/home/sam/Inbox"),
            given("read", "file", "list.txt")
        ]
    );
}

#[gpui_kit::test]
fn a_folder_is_chosen_in_the_computers_own_window_and_its_real_place_is_kept(
    cx: &mut TestAppContext,
) {
    let desk = desk(cx, BESIDE, ThemeMode::Light);
    let mut model = lists_a_folder();
    desk.open(cx, &model);
    open_card(&desk, cx, "list");
    desk.with(cx, |window, _| {
        assert!(chosen(window, "folder").contains(": none yet."));
        // No box to type a location in while the folder window can open.
        assert!(!there(window, "workflow-step-folder-input-folder"));
    });
    // Nothing is changed yet: the desk is asked where the folder really is,
    // and the card says it is looking.
    let first = choose(&desk, cx, "folder", "/home/sam/Shortcut to Inbox");
    desk.with(cx, |window, _| {
        let looking = window.find("workflow-step-folder-folder-looking");
        assert_eq!(looking.role(), Some(Role::Status));
        assert_eq!(looking.label(), Some("Looking at that folder\u{2026}"));
    });
    // The real location is what the step is given.
    desk.tell(cx, folder_answer(first, Ok("/home/sam/Inbox")));
    let edits = sent_edits(&desk, &model);
    assert_eq!(edits, [given("list", "folder", "/home/sam/Inbox")]);
    desk.tell(cx, model.edit(&edits));
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-folder-folder-looking"));
        assert!(chosen(window, "folder").contains(": /home/sam/Inbox."));
    });
    // Closing the window without choosing changes nothing.
    desk.press(cx, "workflow-step-choose-folder");
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|_| None);
    settle(cx);
    assert_eq!(desk.sent(), []);

    // A folder the desk cannot use: its reason is beside the input, in its
    // own words, and the step keeps the folder it had.
    let second = choose(&desk, cx, "folder", "/media/usb/Gone");
    assert_ne!(second, first, "each look-up has a number of its own");
    // An answer to the look-up before it is not taken for this one.
    desk.tell(cx, folder_answer(first, Ok("/home/sam/Other")));
    assert_eq!(desk.sent(), []);
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-step-folder-folder-looking"));
        assert!(!there(window, "workflow-step-how-folder-problem"));
    });
    let why = "Sovra could not find that folder in time. Try again.";
    desk.tell(cx, folder_answer(second, Err(why)));
    assert_eq!(desk.sent(), []);
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-folder-folder-looking"));
        let said = window.find("workflow-step-how-folder-problem");
        assert_eq!(said.role(), Some(Role::Alert));
        assert_eq!(said.label(), Some(why));
        assert!(chosen(window, "folder").contains(": /home/sam/Inbox."));
    });
}

#[gpui_kit::test]
fn two_folders_are_looked_for_at_once_and_the_last_choice_counts(cx: &mut TestAppContext) {
    let desk = desk(cx, BESIDE, ThemeMode::Dark);
    let mut model = moves_a_file();
    desk.open(cx, &model);
    open_card(&desk, cx, "mv");

    // Each input has its own look-up, whichever is answered first.
    let from = choose(&desk, cx, "from", "/home/sam/Inbox");
    let into = choose(&desk, cx, "into", "/home/sam/Paid");
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-step-folder-from-looking"));
        assert!(there(window, "workflow-step-folder-into-looking"));
    });
    desk.tell(cx, folder_answer(into, Ok("/home/sam/Paid")));
    let edits = sent_edits(&desk, &model);
    assert_eq!(edits, [given("mv", "into", "/home/sam/Paid")]);
    desk.tell(cx, model.edit(&edits));
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-step-folder-from-looking"));
        assert!(!there(window, "workflow-step-folder-into-looking"));
    });
    desk.tell(cx, folder_answer(from, Ok("/home/sam/Inbox")));
    let edits = sent_edits(&desk, &model);
    assert_eq!(edits, [given("mv", "from", "/home/sam/Inbox")]);
    desk.tell(cx, model.edit(&edits));

    // For one input the last choice counts, though the first is found later.
    let older = choose(&desk, cx, "into", "/media/slow/Old");
    let newer = choose(&desk, cx, "into", "/home/sam/New");
    desk.tell(cx, folder_answer(newer, Ok("/home/sam/New")));
    let edits = sent_edits(&desk, &model);
    assert_eq!(edits, [given("mv", "into", "/home/sam/New")]);
    desk.tell(cx, model.edit(&edits));
    desk.tell(cx, folder_answer(older, Ok("/media/slow/Old")));
    assert_eq!(desk.sent(), [], "a choice that was replaced is let go");
}

#[gpui_kit::test]
fn an_open_folder_window_is_said_and_the_card_waits_for_the_folder(cx: &mut TestAppContext) {
    let desk = desk(cx, BESIDE, ThemeMode::Light);
    let mut model = moves_a_file();
    desk.open(cx, &model);
    open_card(&desk, cx, "mv");
    desk.press(cx, "workflow-step-choose-from");
    desk.with(cx, |window, _| {
        for input in ["from", "into"] {
            assert_eq!(
                label(window, format!("workflow-step-folder-{input}-window")),
                "The folder window is open. Choose the folder there, or close it first."
            );
        }
    });
    // There is one folder window, and a second press opens no other.
    desk.press(cx, "workflow-step-choose-into");
    cx.simulate_path_prompt_response(|_| Some(vec![PathBuf::from("/home/sam/Inbox")]));
    settle(cx);
    assert!(!cx.did_prompt_for_paths());
    let (request, _) = asked_for_folder(&desk);
    // The card waits: a folder that cannot be used has to be seen.
    desk.press(cx, "workflow-step-close");
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-folder-from-window"));
        assert_eq!(
            label(window, "workflow-step-closing"),
            "Looking at the folder you chose\u{2026}"
        );
    });
    desk.tell(cx, folder_answer(request, Ok("/home/sam/Inbox")));
    let edits = sent_edits(&desk, &model);
    assert_eq!(edits, [given("mv", "from", "/home/sam/Inbox")]);
    desk.tell(cx, model.edit(&edits));
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-editor"));
    });

    // One that cannot be used keeps the card open, with the reason.
    open_card(&desk, cx, "mv");
    let request = choose(&desk, cx, "into", "/media/usb/Gone");
    desk.press(cx, "workflow-step-close");
    desk.tell(cx, folder_answer(request, Err("There is no folder there.")));
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-closing"));
        assert_eq!(
            label(window, "workflow-step-how-into-problem"),
            "There is no folder there."
        );
    });
}

/// The folder window is a window of the computer's own: a phone can neither
/// see it nor close it.
#[gpui_kit::test]
fn from_a_phone_the_folder_window_stays_closed_and_the_location_is_typed(cx: &mut TestAppContext) {
    let desk = desk(cx, BESIDE, ThemeMode::Dark);
    connect_phone(&desk, cx);
    let mut model = lists_a_folder();
    desk.open(cx, &model);
    open_card(&desk, cx, "list");
    let button = desk.with(cx, |window, _| chosen(window, "folder"));
    let of_the_desk = |sent: Vec<Command>| {
        sent.into_iter()
            .filter(|command| matches!(command, Command::WorkflowDesk(_)))
            .count()
    };
    assert_eq!(of_the_desk(phone_sends(&desk, cx, &button)), 0);
    assert!(
        !cx.did_prompt_for_paths(),
        "a window nobody at the phone could see or close"
    );
    desk.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-step-how-folder-problem"),
            "The folder window opens on the computer itself, where a phone cannot see it. Type \
             where the folder is instead."
        );
        assert_eq!(
            label(window, "workflow-step-folder-input-folder"),
            "Where the folder is"
        );
        // A location that is not a whole one is never looked for.
        fill(
            window,
            cx,
            "workflow-step-folder-input-folder",
            "Inbox/../etc",
        );
    });
    assert_eq!(desk.sent(), []);
    desk.with(cx, |window, cx| {
        assert!(
            label(window, "workflow-step-how-folder-problem")
                .starts_with("That folder cannot be used, because "),
        );
        fill(
            window,
            cx,
            "workflow-step-folder-input-folder",
            "/home/sam/Inbox",
        );
    });
    // A typed location is looked for the same way as a chosen one.
    let (asked, location) = asked_for_folder(&desk);
    assert_eq!(location, "/home/sam/Inbox");
    desk.tell(cx, folder_answer(asked, Ok("/home/sam/Inbox")));
    let edits = sent_edits(&desk, &model);
    assert_eq!(edits, [given("list", "folder", "/home/sam/Inbox")]);
    desk.tell(cx, model.edit(&edits));
    desk.with(cx, |window, _| {
        assert!(chosen(window, "folder").contains(": /home/sam/Inbox."));
        assert!(!there(window, "workflow-step-how-folder-problem"));
    });
}

// ---------------------------------------------------------------------------
// Meanwhile
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn a_card_the_helper_takes_away_closes_and_nothing_typed_elsewhere_is_lost(
    cx: &mut TestAppContext,
) {
    let desk = desk(cx, BESIDE, ThemeMode::Dark);
    let mut model = moves_a_file();
    desk.open(cx, &model);
    open_card(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        type_into(window, cx, "workflow-step-wait-for", "soon");
    });
    open_card(&desk, cx, "mv");
    let request = choose(&desk, cx, "from", "/home/sam/Inbox");

    let gone = by_helper(&mut model, &[Edit::RemoveStep { step: step("mv") }]);
    desk.tell(cx, gone);
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-editor"));
        assert_eq!(
            label(window, "workflow-happened"),
            "Sovra changed this. The step you had open is no longer in it."
        );
    });
    desk.tell(cx, folder_answer(request, Ok("/home/sam/Inbox")));
    assert_eq!(desk.sent(), [], "a step that is gone is given nothing");

    // What was typed on another card is still there, and still asked about.
    open_card(&desk, cx, "pause");
    desk.with(cx, |window, _| {
        assert_eq!(value(window, "workflow-step-wait-for"), "soon");
    });
    desk.press(cx, "workflow-step-close");
    desk.press(cx, "workflow-step-leave-yes");
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-editor"));
    });
    assert_eq!(desk.sent(), [], "what cannot be saved is not sent");
}

#[gpui_kit::test]
fn a_new_card_outlives_a_change_by_the_helper(cx: &mut TestAppContext) {
    let desk = desk(cx, BESIDE, ThemeMode::Light);
    let mut model = moves_a_file();
    desk.open(cx, &model);
    desk.press(cx, "workflow-add-top-0");
    desk.press(cx, "workflow-step-new-wait");
    let edits = sent_edits(&desk, &model);
    let [Edit::AddStep { step: added, .. }] = edits.as_slice() else {
        panic!("one step is added: {edits:?}");
    };
    // The helper's own change arrives first, and again.
    for words in ["Tidied", "Tidied up"] {
        let change = by_helper(&mut model, &[given("note", "title", words)]);
        desk.tell(cx, change);
    }
    desk.tell(cx, model.edit(&edits));
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-step-wait-for"), "it is open");
        assert_eq!(
            window
                .find(format!("workflow-card-{}", added.id()))
                .selected(),
            Some(true)
        );
    });
}

/// The message names the workflow and its steps, which an AI can have written.
#[gpui_kit::test]
fn a_step_asked_of_sovra_goes_only_where_the_workflow_may_go(cx: &mut TestAppContext) {
    use sovra_core::chat_group::{FromGroup, SeenBy};
    let family = FromGroup {
        group: sovra_core::group::GroupId([1; 32]),
        seen_by: SeenBy::Everyone,
    };
    for mark in [Some(family), None] {
        let desk = desk(cx, BESIDE, ThemeMode::Light);
        let model = moves_a_file();
        desk.open(cx, &model);
        let mut view = model.view();
        view.from_group = mark;
        desk.tell(cx, DeskEvent::Opened { view });
        desk.press(cx, "workflow-add-top-0");
        desk.with(cx, |window, cx| {
            type_into(window, cx, "workflow-step-action-search", "tell Gran");
        });
        desk.press(cx, "workflow-step-ask-sovra");
        let shell = desk.shell.clone();
        let sent = cx.update(|cx| shell.read(cx).workspace().messages.last().cloned());
        let sent = sent.expect("it is sent");
        assert!(sent.text.contains("Morning summary"), "{}", sent.text);
        assert!(sent.text.contains("tell Gran"), "{}", sent.text);
        assert_eq!((sent.words_from(), sent.typed), (mark, false));
    }
}

#[gpui_kit::test]
fn a_save_that_fails_says_so_and_the_same_field_can_be_saved_again(cx: &mut TestAppContext) {
    let desk = desk(cx, BESIDE, ThemeMode::Dark);
    let mut model = moves_a_file();
    desk.open(cx, &model);
    open_card(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        fill(window, cx, "workflow-step-wait-for", "7");
    });
    let edits = sent_edits(&desk, &model);
    let why = "Sovra could not save that. Try again.";
    desk.tell(
        cx,
        DeskEvent::Failed {
            id: Some(model.id()),
            request_id: None,
            kind: DeskFailure::NotDone,
            message: why.to_owned(),
        },
    );
    desk.with(cx, |window, cx| {
        assert_eq!(label(window, "workflow-problem"), why);
        assert_eq!(value(window, "workflow-step-wait-for"), "7");
        window.click("workflow-step-wait-for", cx);
        window.press("enter", cx);
    });
    assert_eq!(sent_edits(&desk, &model), edits);
    desk.tell(cx, model.edit(&edits));
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-problem"));
        assert_eq!(value(window, "workflow-step-wait-for"), "7");
    });
}

/// Why something was not done stands in sight, however small the window.
#[gpui_kit::test]
fn why_a_change_was_not_made_is_in_sight_at_every_size(cx: &mut TestAppContext) {
    for size in SIZES.into_iter().chain([BESIDE]) {
        let desk = desk(cx, size, ThemeMode::Dark);
        let model = moves_a_file();
        desk.open(cx, &model);
        open_card(&desk, cx, "pause");
        desk.with(cx, |window, cx| {
            bring(window, "workflow-step-wait-for", cx);
            fill(window, cx, "workflow-step-wait-for", "7");
        });
        let _ = sent_edits(&desk, &model);
        desk.tell(
            cx,
            DeskEvent::Refused {
                id: Some(model.id()),
                request_id: None,
                refusal: DeskRefusal::plain(
                    Asked::Edit,
                    Proposer::Person,
                    "This step needs a question before it.",
                ),
            },
        );
        desk.with(cx, |window, _| {
            let said = window
                .elements()
                .iter()
                .find(|one| {
                    one.label()
                        .is_some_and(|words| words.contains("needs a question before it"))
                })
                .unwrap_or_else(|| panic!("{size:?}: why is said"))
                .bounds();
            let pane = window.find("workflow-pane").bounds();
            assert!(
                said.top() >= pane.top() - px(1.) && said.top() < pane.bottom() - px(10.),
                "{size:?}: {said:?} in {pane:?}"
            );
            window.remove_window();
        });
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

// ---------------------------------------------------------------------------
// Escape, and putting the workflow away
// ---------------------------------------------------------------------------

/// Escape closes the innermost thing that is open. A list of earlier values is
/// inside its card, so the card stays.
#[gpui_kit::test]
fn escape_closes_the_list_in_a_card_before_the_card(cx: &mut TestAppContext) {
    let desk = desk(cx, BESIDE, ThemeMode::Dark);
    let model = Model::new(
        "w1",
        "Morning summary",
        &[
            add(0, note("first", "Found", "Something")),
            add(1, note("second", "Kept", "Something else")),
        ],
    );
    desk.open(cx, &model);
    open_card(&desk, cx, "second");
    desk.press(cx, "workflow-step-input-title-add");
    desk.with(cx, |window, cx| {
        assert!(there(window, "workflow-step-sources"), "the list is open");
        window.press("escape", cx);
    });
    desk.with(cx, |window, cx| {
        assert!(!there(window, "workflow-step-sources"));
        assert!(there(window, "workflow-step-editor"), "the card stays");
        window.press("escape", cx);
    });
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-editor"), "then the card goes");
        assert!(there(window, "workflow-pane"));
    });
}

/// Opens `next` from the Workflows page while another workflow is open.
fn open_other(desk: &Desk, cx: &mut TestAppContext, rows: &[&Model], next: &Model) {
    desk.list(cx, rows.iter().map(|model| model.row()).collect());
    desk.with(cx, |window, cx| {
        let at = (0..rows.len())
            .find(|at| {
                label(window, ("workflows-row", *at)).starts_with(&next.view().definition.title)
            })
            .unwrap();
        reveal(window, "sovra-workflows-view", ("workflows-row", at), cx);
        window.click(("workflows-row", at), cx);
    });
    let _ = desk.sent();
    desk.tell(cx, next.opened());
}

#[gpui_kit::test]
fn putting_the_workflow_away_asks_about_words_that_are_not_saved(cx: &mut TestAppContext) {
    let desk = desk(cx, BESIDE, ThemeMode::Light);
    let mut model = moves_a_file();
    desk.open(cx, &model);
    open_card(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        type_into(window, cx, "workflow-step-wait-for", "soon");
    });
    desk.press(cx, "workflow-close");
    desk.press(cx, "workflow-step-leave-no");
    desk.with(cx, |window, _| {
        assert_eq!(value(window, "workflow-step-wait-for"), "soon");
    });
    // Keeping it undid the whole of that press: closing the card now closes
    // the card, not the workflow.
    desk.press(cx, "workflow-step-close");
    desk.press(cx, "workflow-step-leave-yes");
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-editor"));
        assert!(there(window, "workflow-pane"));
    });

    // The question is seen though a sheet stood in front of the card.
    open_card(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        type_into(window, cx, "workflow-step-wait-for", "later");
    });
    desk.press(cx, "workflow-more");
    desk.press(cx, "workflow-can-do");
    desk.with(cx, |window, _| assert!(there(window, "workflow-sheet")));
    desk.press(cx, "workflow-close");
    desk.with(cx, |window, _| assert!(!there(window, "workflow-sheet")));
    desk.press(cx, "workflow-step-leave-yes");
    desk.with(cx, |window, _| assert!(!there(window, "workflow-pane")));
    assert_eq!(desk.sent(), []);

    // Words that can be saved are saved, and the pane goes once they are.
    open_other(&desk, cx, &[&model], &model);
    open_card(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        type_into(window, cx, "workflow-step-wait-for", "7");
    });
    desk.press(cx, "workflow-close");
    let edits = sent_edits(&desk, &model);
    assert_eq!(
        edits,
        [Edit::ReplaceStep {
            step: step("pause"),
            with: Step::Wait(WaitStep {
                id: step("pause"),
                wait: WaitFor::Duration { ms: 420_000 },
            }),
        }]
    );
    desk.tell(cx, model.edit(&edits));
    desk.with(cx, |window, _| assert!(!there(window, "workflow-pane")));
}

#[gpui_kit::test]
fn words_typed_in_one_workflow_are_there_again_after_another_was_open(cx: &mut TestAppContext) {
    let desk = desk(cx, BESIDE, ThemeMode::Dark);
    let model = moves_a_file();
    let other = Model::new("w2", "Evening summary", &[add(0, wait("pause"))]);
    desk.open(cx, &model);
    open_card(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        type_into(window, cx, "workflow-step-wait-for", "soon");
    });
    open_other(&desk, cx, &[&model, &other], &other);
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-editor"));
    });
    // The other workflow has a step of the same name. It holds its own.
    open_card(&desk, cx, "pause");
    desk.with(cx, |window, _| {
        assert_eq!(value(window, "workflow-step-wait-for"), "1");
    });
    desk.press(cx, "workflow-step-close");

    open_other(&desk, cx, &[&model, &other], &model);
    desk.with(cx, |window, _| {
        assert_eq!(value(window, "workflow-step-wait-for"), "soon");
        assert_eq!(window.find("workflow-card-pause").selected(), Some(true));
    });
}

#[gpui_kit::test]
fn a_folder_found_after_the_workflow_was_put_away_changes_nothing(cx: &mut TestAppContext) {
    let desk = desk(cx, BESIDE, ThemeMode::Light);
    let model = moves_a_file();
    desk.open(cx, &model);
    open_card(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        type_into(window, cx, "workflow-step-wait-for", "soon");
    });
    open_card(&desk, cx, "mv");
    let request = choose(&desk, cx, "from", "/home/sam/Inbox");
    // Text that cannot be saved is asked about, and left: the pane goes at
    // once, with the folder still being looked for.
    desk.press(cx, "workflow-close");
    desk.press(cx, "workflow-step-leave-yes");
    desk.with(cx, |window, _| assert!(!there(window, "workflow-pane")));
    desk.tell(cx, folder_answer(request, Ok("/home/sam/Inbox")));
    assert_eq!(desk.sent(), []);
    // Nor once it is open again.
    open_other(&desk, cx, &[&model], &model);
    desk.tell(cx, folder_answer(request, Ok("/home/sam/Inbox")));
    assert_eq!(desk.sent(), []);
}

/// What is done on a phone is written down as done there, and the same press at
/// the computer as the computer's, with the phone still connected.
#[gpui_kit::test]
fn a_workflow_turned_on_from_a_phone_is_recorded_as_turned_on_there(cx: &mut TestAppContext) {
    let desk = desk(cx, BESIDE, ThemeMode::Light);
    connect_phone(&desk, cx);
    let mut model = every_morning();
    desk.open(cx, &model);
    let phone = PersonAt::Phone {
        device: "Test phone".to_owned(),
    };
    let by = |sent: Vec<Command>| -> Vec<PersonAt> {
        sent.into_iter()
            .filter_map(|command| match command {
                Command::WorkflowDesk(
                    DeskCommand::TurnOn { by, .. } | DeskCommand::TurnOff { by, .. },
                ) => Some(by),
                _ => None,
            })
            .collect()
    };
    let named =
        |cx: &mut TestAppContext, id: &'static str| desk.with(cx, |window, _| label(window, id));
    // What is new in it is asked on the phone too, and the yes is the phone's.
    let on = named(cx, "workflow-on");
    assert_eq!(by(phone_sends(&desk, cx, &on)), []);
    let yes = named(cx, "workflow-asking-yes");
    assert_eq!(
        by(phone_sends(&desk, cx, &yes)),
        std::slice::from_ref(&phone)
    );
    desk.tell(cx, model.turned_on());
    let off = named(cx, "workflow-on");
    assert_eq!(by(phone_sends(&desk, cx, &off)), [phone]);
    desk.with(cx, |window, cx| press_by_hand(window, "workflow-on", cx));
    let sent = desk.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [DeskCommand::TurnOff {
                by: PersonAt::ThisComputer,
                ..
            }]
        ),
        "{sent:?}"
    );
}
