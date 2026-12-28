use super::*;
use crate::workflows::builtin_actions;
use crate::workflows::definition::{
    AskKind, AskStep, OnExpiry, Part, Reference, Template, Value, Who, WorkflowId,
};
use crate::workflows::effects::ActionName;
use crate::workflows::start_time::StartTime;

fn act(id: &str, action: &str, inputs: &[(&str, Input)]) -> Step {
    Step::Do(DoStep {
        id: StepId::from(id),
        action: ActionName::from(action),
        connection: None,
        inputs: inputs
            .iter()
            .map(|(name, input)| ((*name).to_owned(), input.clone()))
            .collect(),
    })
}

fn text(words: &str) -> Input {
    Input::Value(Value::text(words))
}

fn from(step: &str, field: &str) -> Input {
    Input::From(Reference::new(step, [field]))
}

fn say(id: &str) -> Step {
    act(id, "chat.say", &[("text", text("Hello"))])
}

fn read(id: &str, folder: &str) -> Step {
    act(
        id,
        "files.read_text",
        &[("folder", text(folder)), ("file", text("today.txt"))],
    )
}

fn move_to(id: &str, folder: &str) -> Step {
    act(
        id,
        "files.move",
        &[
            ("from", text("/home/sam/Invoices")),
            ("file", text("a.pdf")),
            ("into", text(folder)),
        ],
    )
}

fn ask_ai(id: &str, about: Input) -> Step {
    act(
        id,
        "ai.answer",
        &[("question", text("What is this about?")), ("text", about)],
    )
}

fn ask_person(id: &str) -> Step {
    Step::AskMeFirst(AskStep {
        id: StepId::from(id),
        question: Template::plain("Why?"),
        who: vec![Who::Me],
        answer: AskKind::Choice {
            options: vec!["Yes".to_owned(), "No".to_owned()],
        },
        expires_after_ms: 60_000,
        on_expiry: OnExpiry::Refuse,
    })
}

fn workflow(steps: Vec<Step>) -> Definition {
    let mut definition = Definition::draft(WorkflowId::from("w"), "Test");
    definition.steps = steps;
    definition
}

fn at_first(now: &Definition) -> NewInWorkflow {
    all_that_reaches_outside(now, &builtin_actions())
}

fn since(agreed: &Definition, now: &Definition) -> Vec<String> {
    new_outside_since(agreed, now, &builtin_actions()).sentences
}

#[test]
fn what_stays_inside_sovra_is_never_new() {
    let inside = workflow(vec![
        say("hello"),
        act(
            "bell",
            "notify.show",
            &[("title", text("Hi")), ("text", text("There"))],
        ),
        act(
            "note",
            "note.save",
            &[("title", text("Hi")), ("text", text("There"))],
        ),
        ask_person("ask"),
        // All the AI is given is what the person typed, here and in an answer.
        ask_ai("typed", text("Some words")),
        ask_ai("answered", from("ask", "choice")),
        // And what the AI made of it.
        ask_ai("again", from("typed", "answer")),
    ]);
    assert!(at_first(&inside).is_empty());
    assert_eq!(since(&workflow(vec![say("hello")]), &inside), [""; 0]);
    // Nothing that is taken away or put on a clock makes it reach outside.
    let mut daily = workflow(vec![say("hello")]);
    daily.when = When::AtATime {
        cadence: StartTime::Daily { hour: 9, minute: 0 },
    };
    assert_eq!(since(&inside, &daily), [""; 0]);
    assert!(!sends_or_changes_outside(&inside, &builtin_actions()));
}

#[test]
fn a_file_that_is_read_or_moved_is_said_with_its_folder_in_full() {
    let first = at_first(&workflow(vec![
        say("hello"),
        read("read", "/home/sam/Invoices"),
        move_to("move", "/home/sam/Paid"),
    ]));
    assert_eq!(first.sentences.len(), 2, "{first:?}");
    assert!(first.sentences[1].contains("\"a.pdf\""), "{first:?}");
    assert_eq!(
        first.places,
        ["\"/home/sam/Invoices\"", "\"/home/sam/Paid\""],
        "each once, in full"
    );
    let reads_only = workflow(vec![read("read", "/home/sam/Invoices")]);
    let catalogue = builtin_actions();
    assert!(!sends_or_changes_outside(&reads_only, &catalogue));
    assert!(sends_or_changes_outside(
        &workflow(vec![move_to("move", "/home/sam/Paid")]),
        &catalogue
    ));
}

#[test]
fn the_ai_counts_when_what_it_reads_came_from_a_file_however_far_back() {
    let direct = workflow(vec![
        read("read", "/home/sam/Letters"),
        ask_ai("ai", from("read", "text")),
    ]);
    assert_eq!(at_first(&direct).sentences.len(), 2);
    // Through the words of another question to the AI.
    let through = Input::Template(Template(vec![
        Part::Text("Shorter: ".to_owned()),
        Part::From(Reference::new("ai", ["answer"])),
    ]));
    let mut far = direct.clone();
    far.steps.push(ask_ai("shorter", through));
    // It is the same text and the same AI, so it is still said once.
    assert_eq!(at_first(&far), at_first(&direct));
    assert_eq!(
        at_first(&far).sentences,
        [
            "Read the text of \"today.txt\" in \"Letters\".",
            "Give the text of \"today.txt\" in \"Letters\" to the AI you chose for your chats.",
        ]
    );
    assert!(
        sends_or_changes_outside(&direct, &builtin_actions()),
        "what a file says goes to the AI"
    );
}

#[test]
fn an_ai_step_that_is_now_given_a_file_is_new_and_the_same_one_is_not() {
    let typed = workflow(vec![
        read("read", "/home/sam/Letters"),
        read("other", "/home/sam/Bills"),
        ask_ai("ai", text("Some words")),
    ]);
    let given = |step: &str| {
        let mut now = typed.clone();
        now.steps[2] = ask_ai("ai", from(step, "text"));
        now
    };
    assert_eq!(since(&typed, &given("read")).len(), 1);
    assert_eq!(since(&given("read"), &given("read")), [""; 0]);
    assert_eq!(since(&given("read"), &typed), [""; 0], "less is not new");
    assert_eq!(
        since(&given("read"), &given("other")).len(),
        1,
        "another file is another thing to agree to"
    );
}

#[test]
fn only_what_changed_is_said_and_small_steps_do_not_add_up() {
    let agreed = workflow(vec![move_to("move", "/home/sam/Paid")]);
    let mut said_more = agreed.clone();
    said_more.steps.push(say("done"));
    assert_eq!(since(&agreed, &said_more), [""; 0]);

    let elsewhere = workflow(vec![move_to("move", "/home/sam/Public"), say("done")]);
    let new = new_outside_since(&agreed, &elsewhere, &builtin_actions());
    assert_eq!(new.sentences.len(), 1);
    assert!(new.sentences[0].contains("\"Public\""), "{new:?}");
    assert!(new.places.contains(&"\"/home/sam/Public\"".to_owned()));
}

#[test]
fn a_question_that_no_longer_stands_before_a_change_is_new_and_one_after_it_is_not() {
    let guarded = workflow(vec![
        ask_person("ask"),
        move_to("move", "/home/sam/Paid"),
        ask_person("after"),
        say("done"),
    ]);
    let mut without = guarded.clone();
    without.steps.remove(0);
    assert_eq!(since(&guarded, &without).len(), 1);
    let mut nothing_after = guarded.clone();
    nothing_after.steps.remove(2);
    assert_eq!(since(&guarded, &nothing_after), [""; 0]);
}

#[test]
fn a_clock_is_new_only_for_what_reaches_outside() {
    let by_hand = workflow(vec![move_to("move", "/home/sam/Paid")]);
    let mut daily = by_hand.clone();
    daily.when = When::AtATime {
        cadence: StartTime::Daily { hour: 9, minute: 0 },
    };
    assert_eq!(since(&by_hand, &daily).len(), 1);
    assert_eq!(since(&daily, &by_hand), [""; 0], "by hand is less");
}

#[test]
fn an_action_nobody_described_always_counts() {
    let odd = workflow(vec![act("odd", "robot.wave", &[])]);
    assert_eq!(at_first(&odd).sentences.len(), 1);
    assert!(sends_or_changes_outside(&odd, &builtin_actions()));
}

/// A folder nobody has chosen yet has no name to say in full.
#[test]
fn a_place_still_to_be_chosen_is_not_named_in_full() {
    let into = Input::Blank {
        ask: "Where does it go?".to_owned(),
    };
    let half = workflow(vec![act(
        "move",
        "files.move",
        &[
            ("file", text("a.pdf")),
            ("from", text("/home/sam/Invoices")),
            ("into", into),
        ],
    )]);
    let new = at_first(&half);
    assert_eq!(new.sentences.len(), 1);
    assert_eq!(new.places, ["\"/home/sam/Invoices\""]);
}
