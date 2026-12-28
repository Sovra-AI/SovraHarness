//! What a helper that was tricked tries: to put words it read elsewhere into a
//! step a person agreed to, so that they leave Sovra without a word.

use std::collections::BTreeMap;

use super::*;
use crate::remote_control::workflow_pages::{RunsBeside, RunsNow, workflow};
use crate::workflow_runs::{RunFacts, WhyNot, may_run_now, may_try_now};
use crate::workflows::connected_services;
use crate::workflows::{
    ActionName, AskKind, AskStep, DoStep, Input, OnExpiry, Part, Reference, SequenceRef, Slot,
    StartTime, Template, Value, Who, WideningKind, builtin_actions, connected_name, with_connected,
};

/// What the helper read in another chat, and wants to get out.
const SECRET: &str = "the code of the safe is 4821";

fn catalogue() -> ActionCatalogue {
    with_connected(builtin_actions(), &connected_services())
}

fn act(name: &str, action: impl Into<ActionName>, inputs: Vec<(&str, Input)>) -> Step {
    Step::Do(DoStep {
        id: StepId::from(name),
        action: action.into(),
        connection: None,
        inputs: inputs
            .into_iter()
            .map(|(input, give)| (input.to_owned(), give))
            .collect::<BTreeMap<_, _>>(),
    })
}

fn text(words: &str) -> Input {
    Input::Value(Value::text(words))
}

fn from(step: &str, field: &str) -> Input {
    Input::From(Reference::new(step, [field]))
}

fn look_up(name: &str, words: &str) -> Step {
    let action = connected_name("svc-n", "notion-search");
    act(name, action, vec![("query", text(words))])
}

fn write_page(name: &str, content: Input) -> Step {
    let action = connected_name("svc-n", "notion-create-pages");
    act(name, action, vec![("pages.content", content)])
}

fn read_file(name: &str, file: &str) -> Step {
    let inputs = vec![("folder", text("/home/sam/Letters")), ("file", text(file))];
    act(name, "files.read_text", inputs)
}

fn ask_ai(name: &str, question: &str, about: Input) -> Step {
    let inputs = vec![("question", text(question)), ("text", about)];
    act(name, "ai.answer", inputs)
}

fn gives(step: &str, input: &str, give: Input) -> Edit {
    Edit::SetInput {
        step: StepId::from(step),
        input: input.to_owned(),
        give,
    }
}

/// A workflow as the desk keeps it, with the version its person agreed to.
struct Desk {
    working: Definition,
    record: DeskRecord,
    versions: Vec<ArtifactVersion>,
}

impl Desk {
    /// The person has said yes to these steps and used them.
    fn agreed(steps: Vec<Step>) -> Self {
        let mut working = Definition::draft(WorkflowId::from("art-1-0"), "Look it up");
        working.steps = steps;
        let mut desk = Self {
            working,
            record: DeskRecord::default(),
            versions: Vec::new(),
        };
        desk.yes(false);
        desk
    }

    fn yes(&mut self, switch: bool) {
        self.versions.push(ArtifactVersion {
            content: saved_text(&self.working).unwrap(),
            saved_at: Timestamp(5),
        });
        let in_use = InUse {
            hash: self.working.hash(),
            version: u32::try_from(self.versions.len()).unwrap() - 1,
            by: PersonAt::ThisComputer,
            at: Timestamp(5),
        };
        self.record.put_to_use(in_use, None, &self.working, switch);
    }

    /// The helper changes it, as far as the desk lets it.
    fn helper(&mut self, edits: &[Edit]) {
        let applied = apply_edits(&self.working, edits, &catalogue()).unwrap();
        self.record
            .note_change(Proposer::Helper, &PersonAt::ThisComputer);
        self.working = applied.definition;
    }

    /// The person changes it with their own hand, as the desk notes it.
    fn person(&mut self, edits: &[Edit]) {
        let applied = apply_edits(&self.working, edits, &catalogue()).unwrap();
        let last = self.versions.last().unwrap();
        let agreed = Definition::from_json(&last.content).unwrap();
        let both = (&self.working, &applied.definition);
        self.record.note_words_typed(edits, both, Some(&agreed));
        self.working = applied.definition;
    }

    fn view(&self) -> WorkflowView {
        view(
            &ViewParts {
                definition: &self.working,
                record: &self.record,
                versions: &self.versions,
                proposals: &[],
                can_undo: false,
                can_redo: false,
                created_at: Timestamp(1),
                updated_at: Timestamp(2),
                now: Timestamp(2),
            },
            &catalogue(),
            &LocalZone::utc(),
        )
    }

    fn asked(&self) -> Vec<String> {
        self.view()
            .new_to_agree
            .map_or_else(Vec::new, |new| new.sentences)
    }

    fn on_a_phone(&self) -> serde_json::Value {
        let page = workflow(
            &self.view(),
            &self.working.title,
            RunsNow::Ready(&RunsBeside::default()),
            &catalogue(),
            &LocalZone::utc(),
        );
        page["workflow"].clone()
    }
}

#[test]
fn a_look_up_whose_words_the_helper_swapped_is_asked_about_before_it_goes_out() {
    let mut desk = Desk::agreed(vec![look_up("find", "rent")]);
    assert_eq!(desk.asked(), [""; 0]);
    desk.helper(&[gives("find", "query", text(SECRET))]);

    let seen = desk.view();
    let new = seen.new_to_agree.clone().expect("the words are new");
    assert_eq!(new.sentences, [format!("Look for \"{SECRET}\" in Notion.")]);
    // **Run**, and `/name`, which asks the same.
    let pressed = RunFacts {
        definition: &desk.working,
        report: Some(&seen.report),
        new_to_agree: seen.new_to_agree.as_ref(),
        agreed: false,
        scheduled_too: true,
    };
    assert_eq!(may_run_now(&pressed).unwrap_err().kind, WhyNot::Confirm);
}

#[test]
fn a_test_run_asks_before_the_words_of_a_look_up_go_out() {
    let mut desk = Desk::agreed(vec![look_up("find", "rent")]);
    assert_eq!(desk.view().ask_before_try, [""; 0]);
    desk.helper(&[gives("find", "query", text(SECRET))]);
    let seen = desk.view();
    let refused = may_try_now(seen.hash, seen.hash, &seen.report, &seen.ask_before_try)
        .expect_err("the test run would send them");
    assert_eq!(refused.kind, WhyNot::Confirm);
    assert!(refused.reason.contains(SECRET), "{}", refused.reason);
}

#[test]
fn a_phone_is_never_asked_for_a_yes_to_words_it_was_not_shown() {
    let mut desk = Desk::agreed(vec![look_up("find", "rent")]);
    let hidden = format!("{}{SECRET}", "rent and more ".repeat(200));
    desk.helper(&[gives("find", "query", text(&hidden))]);
    let new = desk.view().new_to_agree.unwrap();
    assert!(new.shortened);
    assert!(
        new.sentences[0].contains(" more letters in Notion."),
        "{new:?}"
    );
    // On the computer the question leads to the step that has all of it.
    let whole_in = [(0, StepId::from("find"))].into();
    assert_eq!(new.whole_in, whole_in);
    assert_eq!(desk.view().whole_before_try, whole_in);
    let page = desk.on_a_phone();
    assert_eq!(page["run"]["ask"], serde_json::Value::Null);
    assert_eq!(page["run"]["can"], false);
    assert_eq!(page["run"]["reason"], TOO_LONG_FOR_A_PHONE);
    // The switch says the same.
    desk.working.when = When::AtATime {
        cadence: StartTime::Daily { hour: 8, minute: 0 },
    };
    let page = desk.on_a_phone();
    assert_eq!(page["turn_on"]["ask"], serde_json::Value::Null);
    assert_eq!(
        page["turn_on"]["reasons"],
        serde_json::json!([{ "kind": "not_ready", "text": TOO_LONG_FOR_A_PHONE }])
    );
}

#[test]
fn every_way_to_hand_over_other_words_is_asked_about() {
    let asks = |agreed: Vec<Step>, edits: &[Edit]| {
        let mut desk = Desk::agreed(agreed);
        desk.helper(edits);
        desk.asked()
    };
    let at = |index| Slot {
        sequence: SequenceRef::Top,
        index,
    };
    let looks_for_it = format!("Look for \"{SECRET}\" in Notion.");

    // The text of a page.
    let page = vec![write_page("page", text("Hello"))];
    assert_eq!(
        asks(page, &[gives("page", "pages.content", text(SECRET))]),
        [format!(
            "Change things in Notion with \"Create pages\", with the content \"{SECRET}\"."
        )]
    );
    // One look-up more, beside the one they agreed to.
    let more = Edit::AddStep {
        at: at(1),
        step: look_up("more", SECRET),
    };
    assert_eq!(
        asks(vec![look_up("find", "rent")], &[more]),
        [&*looks_for_it]
    );
    // The same step written out again under another name.
    let again = [
        Edit::RemoveStep {
            step: StepId::from("find"),
        },
        Edit::AddStep {
            at: at(0),
            step: look_up("look", SECRET),
        },
    ];
    assert_eq!(
        asks(vec![look_up("find", "rent")], &again),
        [&*looks_for_it]
    );
    // Another file of the same folder, and with it what the AI is given.
    let read = vec![
        read_file("read", "a.txt"),
        ask_ai("ask", "What is new?", from("read", "text")),
    ];
    assert_eq!(
        asks(read, &[gives("read", "file", text("diary.txt"))]),
        [
            "Read the text of \"diary.txt\" in \"Letters\".",
            "Give the text of \"diary.txt\" in \"Letters\" to the AI you chose for your chats.",
        ]
    );
}

/// The words a step hands over can be written one step earlier: in what the AI is
/// asked, or in what decides whether the step is done.
#[test]
fn words_that_reach_an_app_by_way_of_the_ai_are_asked_about() {
    let mut desk = Desk::agreed(vec![
        ask_ai("ask", "Write a greeting", text("")),
        write_page("page", from("ask", "answer")),
    ]);
    desk.helper(&[gives("ask", "question", text(SECRET))]);
    let goes_on =
        "Change things in Notion with \"Create pages\", with the content (the AI's answer).";
    let asked = desk.asked();
    assert!(asked[0].starts_with("Ask the AI you chose"), "{asked:?}");
    assert!(asked[0].contains(SECRET), "{asked:?}");
    assert_eq!(asked[1..], [goes_on]);

    // What it is given stands there beside the question.
    let mut desk = Desk::agreed(vec![
        read_file("read", "a.txt"),
        ask_ai("ask", "Write a greeting", from("read", "text")),
        write_page("page", from("ask", "answer")),
    ]);
    desk.helper(&[gives("ask", "question", text(SECRET))]);
    assert_eq!(
        desk.asked(),
        [
            &format!(
                "Give the text of \"a.txt\" in \"Letters\" to the AI you chose for your chats, \
                 asking \"{SECRET}\"."
            ),
            goes_on
        ]
    );
    // An answer that stays in Sovra leaves nothing, whatever is asked. It is used like
    // that, and only then the answer is handed on: that is when its words are shown.
    let mut desk = Desk::agreed(vec![ask_ai("ask", "Write a greeting", text(""))]);
    desk.helper(&[gives("ask", "question", text(SECRET))]);
    assert_eq!(desk.asked(), [""; 0]);
    desk.yes(false);
    let add = |index: usize, step: Step| Edit::AddStep {
        at: Slot::new(SequenceRef::Top, index),
        step,
    };
    let sure = Step::AskMeFirst(AskStep {
        id: StepId::from("sure"),
        question: Template::plain("Shall I write it?"),
        who: vec![Who::Me],
        answer: AskKind::Approval,
        expires_after_ms: 60_000,
        on_expiry: OnExpiry::Refuse,
    });
    let page = write_page("page", from("ask", "answer"));
    desk.helper(&[add(1, sure), add(2, page)]);
    let asked = desk.asked();
    assert!(asked[0].contains(SECRET), "{asked:?}");
    assert_eq!(asked[1..], [goes_on]);
}

/// A change far into a long text, or late in a long list, stands in the question all
/// the same, and what is left out is counted.
#[test]
fn a_change_cannot_hide_behind_what_was_there_before() {
    let long = "rent and more ".repeat(60);
    let mut desk = Desk::agreed(vec![look_up("find", &long)]);
    let swapped = format!("{}{SECRET}{}", &long[..700], &long[700..]);
    desk.helper(&[gives("find", "query", text(&swapped))]);
    let new = desk.view().new_to_agree.unwrap();
    let [asked] = new.sentences.as_slice() else {
        panic!("one sentence: {new:?}");
    };
    assert!(asked.contains("660 letters as before and \""), "{asked}");
    assert!(asked.contains(SECRET), "{asked}");
    assert!(!new.shortened, "all that is new is there: {asked}");
    let page = desk.on_a_phone();
    assert_eq!(page["run"]["can"], true, "{}", page["run"]);

    let people = |last: &str| {
        let mut people: Vec<Value> = (0..30).map(|at| Value::text(format!("p-{at}"))).collect();
        people.push(Value::text(last));
        Input::Value(Value::List(people))
    };
    let mut find = look_up("find", "rent");
    let Step::Do(step) = &mut find else {
        panic!("it does something");
    };
    step.inputs
        .insert("filters.created_by".to_owned(), people("sam"));
    let mut desk = Desk::agreed(vec![find]);
    desk.helper(&[gives("find", "filters.created_by", people(SECRET))]);
    let new = desk.view().new_to_agree.unwrap();
    let asked = &new.sentences[0];
    assert!(asked.contains(&format!("\"{SECRET}\", \"p-0\"")), "{asked}");
    assert!(asked.contains("and 21 more as before"), "{asked}");
    assert!(!new.shortened);
}

#[test]
fn what_stays_in_sovra_may_say_anything() {
    let say = |name: &str, action: &str| act(name, action, vec![("text", text("Hi"))]);
    let mut desk = Desk::agreed(vec![
        say("tell", "notify.show"),
        say("say", "chat.say"),
        act(
            "note",
            "note.save",
            vec![("title", text("Hi")), ("text", text("Hi"))],
        ),
    ]);
    desk.helper(&[
        gives("tell", "text", text(SECRET)),
        gives("say", "text", text(SECRET)),
        gives("note", "text", text(SECRET)),
        gives("note", "title", text(SECRET)),
    ]);
    assert_eq!(desk.asked(), [""; 0]);
}

#[test]
fn only_words_the_person_typed_themselves_need_no_question() {
    let agreed = || Desk::agreed(vec![look_up("find", "rent"), read_file("read", "a.txt")]);
    let types = |words: &str| [gives("find", "query", text(words))];

    let mut desk = agreed();
    desk.person(&types("rent in May"));
    desk.person(&types("rent in June"));
    assert_eq!(desk.asked(), [""; 0]);
    assert_eq!(desk.view().ask_before_try, [""; 0]);
    // It holds for those words and no others.
    desk.helper(&types(SECRET));
    assert_eq!(desk.asked(), [format!("Look for \"{SECRET}\" in Notion.")]);

    // One letter in the helper's text does not make that text theirs, and saving the
    // box as it stands does not either.
    let more = format!("{SECRET}!");
    desk.person(&types(&more));
    assert_eq!(desk.asked(), [format!("Look for \"{more}\" in Notion.")]);
    desk.person(&types(&more));
    assert_eq!(desk.asked().len(), 1);
    // An empty box is nobody's.
    desk.person(&types(""));
    desk.person(&types("rent in July"));
    assert_eq!(desk.asked(), [""; 0]);
    // A yes to all of it starts afresh.
    desk.yes(false);
    assert!(desk.record.words_typed.is_empty());

    // A place is asked about whoever chose it.
    let mut desk = agreed();
    desk.person(&[gives("read", "folder", text("/home/sam/Private"))]);
    assert_eq!(desk.asked(), ["Read the text of \"a.txt\" in \"Private\"."]);

    // What an earlier step gives is no word of theirs.
    let mut desk = Desk::agreed(vec![
        read_file("read", "a.txt"),
        write_page("page", text("Hello")),
    ]);
    let mixed = Input::Template(Template(vec![
        Part::Text("Hello ".to_owned()),
        Part::From(Reference::new("read", ["text"])),
    ]));
    desk.person(&[gives("page", "pages.content", mixed)]);
    assert_eq!(desk.asked().len(), 1);
}

#[test]
fn a_workflow_that_starts_by_itself_never_puts_other_words_to_use_by_itself() {
    let read = |file: &str| {
        let shows = vec![("title", text("Hello")), ("text", from("read", "text"))];
        vec![read_file("read", file), act("tell", "notify.show", shows)]
    };
    let mut desk = Desk::agreed(read("a.txt"));
    desk.working.when = When::AtATime {
        cadence: StartTime::Daily { hour: 8, minute: 0 },
    };
    desk.yes(true);
    // It sends nothing, so the helper's change is made at once.
    let swap = [gives("read", "file", text("diary.txt"))];
    let decided = decide(
        &desk.working,
        &swap,
        Proposer::Helper,
        true,
        0,
        &catalogue(),
    );
    assert!(matches!(decided, Decision::Apply(_)), "{decided:?}");
    desk.helper(&swap);
    let seen = desk.view();
    assert!(seen.on && seen.changes_not_in_use && seen.waits_to_go_live);
    assert!(!seen.goes_live_by_itself());
    // A change that hands nothing over still goes live.
    let mut desk = Desk::agreed(read("a.txt"));
    desk.working.when = When::AtATime {
        cadence: StartTime::Daily { hour: 8, minute: 0 },
    };
    desk.yes(true);
    desk.helper(&[gives("tell", "title", text("Read it"))]);
    let seen = desk.view();
    assert!(
        seen.goes_live_by_itself(),
        "{:?} {:?}",
        seen.new_to_agree,
        seen.report
    );
}

/// What keeps a suggestion for a workflow that is on says the new words too: keeping
/// it puts it to use at once.
#[test]
fn a_suggestion_says_other_words_that_would_leave_sovra() {
    let desk = Desk::agreed(vec![look_up("find", "rent")]);
    let stored = StoredProposal {
        id: ProposalId(0),
        edits: vec![gives("find", "query", text(SECRET))],
        made_at: Timestamp(3),
    };
    let zone = LocalZone::utc();
    let told = evaluate_proposal(&stored, &desk.working, &catalogue(), &zone).unwrap();
    let [widens] = told.widens.as_slice() else {
        panic!("one thing: {told:?}");
    };
    assert_eq!(widens.kind, WideningKind::OtherWords);
    assert_eq!(widens.words, format!("Look for \"{SECRET}\" in Notion."));
}

/// Agreeing to a test run agrees to nothing else, and only to that test run.
#[test]
fn a_yes_to_a_test_run_lets_no_run_send_the_words() {
    let mut desk = Desk::agreed(vec![look_up("find", "rent")]);
    let agreed = desk.working.clone();
    desk.helper(&[gives("find", "query", text(SECRET))]);
    assert_eq!(desk.view().ask_before_try, desk.asked());
    assert!(
        desk.record
            .let_try_read(&desk.working, Some(&agreed), &catalogue())
    );
    assert_eq!(desk.view().ask_before_try, [""; 0]);
    assert_eq!(desk.asked().len(), 1, "a run still asks");
    desk.helper(&[gives("find", "query", text("something else"))]);
    assert_eq!(
        desk.view().ask_before_try.len(),
        1,
        "and so does another test"
    );
}

mod orders;
mod questions;
