use serde_json::json;

use super::*;
use crate::workflow_builder::steps_twice;
use crate::workflows::{
    AskKind, AskStep, Comparison, DoStep, FieldKind, FormField, IfStep, Number, OnExpiry, Part,
    Reference, StartDay, StartTime, StopStep, Template, Value, WaitFor, WaitStep, WorkflowId,
    builtin_actions, pickable_actions,
};
use crate::workflows::{Input, Who};

// ---------------------------------------------------------------------------
// Building and reading
// ---------------------------------------------------------------------------

fn empty() -> Definition {
    Definition::draft(WorkflowId::from("art-1-0"), "Invoices")
}

fn text(words: &str) -> Input {
    Input::Value(Value::text(words))
}

fn from(step: &str, field: &str) -> Input {
    Input::From(Reference::new(step, [field]))
}

fn blank(ask: &str) -> Input {
    Input::Blank {
        ask: ask.to_owned(),
    }
}

fn act(id: &str, action: &str, inputs: &[(&str, Input)]) -> Step {
    Step::Do(DoStep {
        id: StepId::from(id),
        action: action.into(),
        connection: None,
        inputs: inputs
            .iter()
            .map(|(name, input)| ((*name).to_owned(), input.clone()))
            .collect(),
    })
}

fn ask(id: &str, question: Vec<Part>) -> Step {
    Step::AskMeFirst(AskStep {
        id: StepId::from(id),
        question: Template(question),
        answer: AskKind::Approval,
        who: vec![Who::Me],
        expires_after_ms: 3_600_000,
        on_expiry: OnExpiry::Refuse,
    })
}

fn stop(id: &str, words: &str) -> Step {
    Step::Stop(StopStep {
        id: StepId::from(id),
        message: Template::plain(words),
    })
}

fn wait(id: &str, ms: u64) -> Step {
    Step::Wait(WaitStep {
        id: StepId::from(id),
        wait: WaitFor::Duration { ms },
    })
}

/// "There are {list.count} files."
fn there_are() -> Template {
    Template(vec![
        Part::Text("There are ".to_owned()),
        Part::From(Reference::new("list", ["count"])),
        Part::Text(" files.".to_owned()),
    ])
}

/// The number of files where a text is wanted.
fn count_in_words() -> Input {
    Input::Template(Template(vec![Part::From(Reference::new(
        "list",
        ["count"],
    ))]))
}

/// What the tools would hand over.
fn asked(call: &Json) -> ChangeAsked {
    ChangeAsked::of(call.as_object().expect("a call has named parts"))
}

fn read_on(workflow: &Definition, call: &Json) -> Result<Vec<Edit>, Refused> {
    read_as(workflow, call, false)
}

/// `all` is whether the helper was told that its steps are the whole workflow.
fn read_as(workflow: &Definition, call: &Json, all: bool) -> Result<Vec<Edit>, Refused> {
    edits_asked(
        &asked(call),
        &On {
            workflow,
            catalogue: &builtin_actions(),
            now: Timestamp(1_800_000_000_000),
            zone: &LocalZone::utc(),
            steps_are_all: all,
            told: None,
        },
    )
    .map(|read| read.edits)
}

/// The workflow a call makes out of `workflow`, by the way every change goes.
#[track_caller]
fn changed(workflow: &Definition, call: &Json) -> Definition {
    let edits = read_on(workflow, call).unwrap_or_else(|refused| panic!("{refused:#?}"));
    apply_edits(workflow, &edits, &builtin_actions())
        .expect("what the easy form reads, the desk takes")
        .definition
}

#[track_caller]
fn steps(call: &Json) -> Vec<Step> {
    changed(&empty(), &json!({ "steps": call })).steps
}

/// The one mistake in these steps.
#[track_caller]
fn wrong(call: &Json) -> Wrong {
    let refused = read_on(&empty(), &json!({ "steps": call })).expect_err("this is refused");
    assert_eq!(refused.wrong.len(), 1, "{refused:#?}");
    assert_eq!(refused.reasons, vec![refused.wrong[0].words()]);
    refused.wrong[0].clone()
}

fn list_step() -> Json {
    json!({ "do": "files.list", "id": "list", "folder": "/home/sam/Invoices" })
}

fn listed_files() -> Step {
    act(
        "list",
        "files.list",
        &[("folder", text("/home/sam/Invoices"))],
    )
}

// ---------------------------------------------------------------------------
// A whole workflow in one call
// ---------------------------------------------------------------------------

#[test]
fn one_call_writes_a_whole_workflow() {
    let made = changed(
        &empty(),
        &json!({
            "name": "Count my invoices",
            "when": "every weekday at 9:00",
            "steps": [
                list_step(),
                { "ask": "There are {list.count} files." },
                { "if": "{list.count}", "is_more_than": 10,
                  "then": [{ "do": "notify.show", "title": "Many", "text": "{list.count}" }],
                  "otherwise": [{ "stop": "There is nothing to do." }] },
                { "wait": "5 minutes" },
                { "do": "notify.show", "title": "Invoices", "text": "There are {list.count} files." },
            ],
        }),
    );
    assert_eq!(made.title, "Count my invoices");
    assert_eq!(
        made.when,
        When::AtATime {
            cadence: StartTime::Weekdays { hour: 9, minute: 0 }
        }
    );
    assert_eq!(
        made.steps,
        vec![
            listed_files(),
            ask("ask", there_are().0),
            Step::If(IfStep {
                id: "check".into(),
                left: Reference::new("list", ["count"]),
                test: Comparison::IsMoreThan {
                    value: Input::Value(Value::number(10)),
                },
                then: vec![act(
                    "show",
                    "notify.show",
                    &[("title", text("Many")), ("text", count_in_words())],
                )],
                otherwise: vec![stop("stop", "There is nothing to do.")],
            }),
            wait("wait", 300_000),
            act(
                "show-2",
                "notify.show",
                &[
                    ("title", text("Invoices")),
                    ("text", Input::Template(there_are())),
                ],
            ),
        ]
    );
    assert_eq!(check(&made, &builtin_actions()).errors().count(), 0);
}

#[test]
fn what_is_read_is_the_edits_every_other_change_is_made_of() {
    let edits = read_on(
        &empty(),
        &json!({ "name": "Count", "when": "every day at 7", "steps": [list_step()] }),
    )
    .unwrap();
    assert_eq!(
        edits,
        vec![
            Edit::Rename {
                title: Some("Count".to_owned()),
                description: None
            },
            Edit::AddStep {
                at: Slot::new(SequenceRef::Top, 0),
                step: listed_files()
            },
            Edit::SetWhen {
                when: When::AtATime {
                    cadence: StartTime::Daily { hour: 7, minute: 0 }
                }
            },
        ]
    );
}

// ---------------------------------------------------------------------------
// Forgiving where the meaning is certain
// ---------------------------------------------------------------------------

#[test]
fn the_same_step_written_in_other_ways_is_the_same_step() {
    let told = act(
        "show",
        "notify.show",
        &[("title", text("Hello")), ("text", text("Good morning"))],
    );
    for way in [
        json!([{ "do": "notify.show", "title": "Hello", "text": "Good morning" }]),
        // One step and not a list.
        json!({ "do": "notify.show", "title": "Hello", "text": "Good morning" }),
        // Sent as a text.
        json!(r#"[{"do":"notify.show","title":"Hello","text":"Good morning"}]"#),
        json!([r#"{"do":"notify.show","title":"Hello","text":"Good morning"}"#]),
        // With one bracket too many, as qwen3-coder:30b sent it.
        json!("[{\"do\":\"notify.show\",\"title\":\"Hello\",\"text\":\"Good morning\"}]\n]"),
        // With one that a list does not have.
        json!("[{\"do\":\"notify.show\",\"title\":\"Hello\",\"text\":\"Good morning\"})\n]"),
        json!([{ "action": "notify.show", "title": "Hello", "text": "Good morning" }]),
        json!([{ "do": "notify.show", "inputs": { "title": "Hello", "text": "Good morning" } }]),
        json!([{ "step": { "do": "notify.show", "title": "Hello", "text": "Good morning" } }]),
        json!([{ "do": { "action": "notify.show", "title": "Hello", "text": "Good morning" } }]),
        json!([{ "do": { "action": "notify.show",
                         "inputs": { "title": "Hello", "text": "Good morning" } } }]),
        // What the box is called on the page.
        json!([{ "do": "notify.show", "title": "Hello", "message": "Good morning" }]),
        json!([{ "do": "Notify_Show", "Title": "Hello", "Text": "Good morning" }]),
        // As it is saved.
        json!([{ "do": { "id": "show", "action": "notify.show", "inputs": {
            "title": { "value": { "text": "Hello" } },
            "text": { "value": { "text": "Good morning" } } } } }]),
        json!([{ "do": "notify.show", "title": { "value": { "text": "Hello" } },
                 "text": "Good morning" }]),
    ] {
        assert_eq!(steps(&way), vec![told.clone()], "{way}");
    }
}

/// qwen3-coder:30b sent steps as a text with a bracket in it that a list does not have, was
/// shown a step that says "Good morning.", and sent the same four times more.
#[test]
fn steps_that_come_as_a_text_keep_every_word_or_are_told_to_be_a_list() {
    let words = "Good (really); \\\"good\\\") morning";
    let sent = format!("[{{\"say\":\"{words}\"}});]");
    assert_eq!(
        steps(&json!(sent)),
        steps(&json!([{ "say": "Good (really); \"good\") morning" }]))
    );
    let refused = wrong(&json!("[{\"ask\":\"Okay?\",\"yes\":[{\"say\":\"Good!\"}]"));
    assert!(
        refused.why.contains("Send \"steps\" as a list"),
        "{refused:?}"
    );
    assert_eq!(refused.write, None);
}

#[test]
fn an_earlier_result_is_named_in_a_few_ways() {
    for named in [
        "{list.count}",
        "{{list.count}}",
        "{ list.count }",
        "{files.list.count}",
        "{count}",
        "{List.count}",
    ] {
        let read = steps(&json!([
            list_step(),
            { "do": "chat.say", "text": named },
            { "do": "chat.say", "text": format!("{named} files") },
        ]));
        // It is a number, and what is said is a text: the text of it.
        assert_eq!(
            read[1],
            act("say", "chat.say", &[("text", count_in_words())]),
            "{named}"
        );
        let Step::Do(said) = &read[2] else {
            panic!("a Do step")
        };
        assert_eq!(
            said.inputs["text"],
            Input::Template(Template(vec![
                Part::From(Reference::new("list", ["count"])),
                Part::Text(" files".to_owned()),
            ]))
        );
    }
}

#[test]
fn two_braces_around_nothing_that_exists_are_plain_braces() {
    let read = steps(
        &json!([list_step(), { "do": "chat.say", "text": "{{not a step} is {{list.count}}" }]),
    );
    let Step::Do(said) = &read[1] else {
        panic!("a Do step")
    };
    assert_eq!(
        said.inputs["text"],
        Input::Template(Template(vec![
            Part::Text("{not a step} is ".to_owned()),
            Part::From(Reference::new("list", ["count"])),
        ]))
    );
}

#[test]
fn an_answer_is_used_by_the_name_of_its_question() {
    let read = steps(&json!([
        { "ask": "Where to?", "choices": ["Home", "Work"], "id": "where" },
        { "do": "chat.say", "text": "{where}" },
        { "do": "chat.say", "text": "{where.answer}" },
        { "if": "{where}", "equals": "Home", "then": [{ "stop": "Home it is." }] },
    ]));
    let Step::AskMeFirst(question) = &read[0] else {
        panic!("a question")
    };
    assert_eq!(
        question.answer,
        AskKind::Choice {
            options: vec!["Home".to_owned(), "Work".to_owned()]
        }
    );
    for step in &read[1..3] {
        let Step::Do(said) = step else {
            panic!("a Do step")
        };
        assert_eq!(said.inputs["text"], from("where", "choice"));
    }
    let Step::If(found) = &read[3] else {
        panic!("an If")
    };
    assert_eq!(found.left, Reference::new("where", ["choice"]));
}

#[test]
fn a_question_is_read_with_every_part_of_it() {
    let read = steps(&json!([
        { "ask": "Go on?", "choices": ["yes", "no"], "within": "30 minutes" },
        { "ask": "How much is it?", "without_answer": "go on",
          "details": [{ "name": "amount", "label": "How much?", "kind": "number" }, "Paid by whom"] },
        { "ask_me_first": { "question": "Really?" } },
        { "do": "ask", "question": "Sure?" },
    ]));
    let question = |step: &Step| match step {
        Step::AskMeFirst(step) => step.clone(),
        other => panic!("not a question: {other:?}"),
    };
    let first = question(&read[0]);
    assert_eq!(first.answer, AskKind::Approval);
    assert_eq!(first.expires_after_ms, 1_800_000);
    let second = question(&read[1]);
    assert_eq!(second.on_expiry, OnExpiry::Skip);
    let AskKind::Form { fields } = &second.answer else {
        panic!("a form")
    };
    assert_eq!(
        fields[0],
        FormField {
            name: "amount".to_owned(),
            label: "How much?".to_owned(),
            kind: FieldKind::Number,
        }
    );
    assert_eq!(fields[1].label, "Paid by whom");
    assert_eq!(fields[1].name, "paid_by_whom");
    assert_eq!(question(&read[2]), {
        let mut same = question(&ask("ask-3", vec![Part::Text("Really?".to_owned())]));
        same.expires_after_ms = 3_600_000;
        same
    });
    assert_eq!(question(&read[3]).question, Template::plain("Sure?"));
}

/// After a yes-or-no question a small AI asks for the yes once more. A no ends the
/// workflow by itself, so what is under that If simply comes next.
#[test]
fn an_if_that_only_asks_for_the_yes_once_more_is_left_out() {
    let list = json!({ "do": "files.list", "id": "list", "folder": "/home/sam/invoices" });
    let ask = json!({ "ask": "Is {list.count} right?" });
    let tell = json!({ "do": "notify.show", "title": "Files", "text": "{list.count}" });
    let say = json!({ "do": "chat.say", "text": "It was {list.count}." });
    let kinds = |items: &Json| -> Vec<&'static str> {
        steps(items)
            .iter()
            .map(|step| match step {
                Step::Do(_) => "do",
                Step::AskMeFirst(_) => "ask",
                Step::If(_) => "if",
                Step::Wait(_) => "wait",
                Step::Stop(_) => "stop",
            })
            .collect()
    };
    for asks in [
        json!({ "if": "{ask.choice}==yes" }),
        json!({ "if": "{ask.choice}" }),
        json!({ "if": "{ask.approved}", "equals": true, "otherwise": [{ "stop": "You said no." }] }),
        // A number holds no text, so only the answer can be meant.
        json!({ "if": "{list.count}", "contains": "yes" }),
        json!({ "if": "{list.count}", "equals": "Yes", "otherwise": [{ "stop": "No." }] }),
        json!({ "if": "{list.count}", "contains": "correct" }),
        json!({ "if": "{ list.count }", "equals": "Right", "otherwise": [{ "stop": "No." }] }),
    ] {
        let mut asks = asks;
        asks["then"] = json!([tell, say]);
        let read = json!([list, ask, asks]);
        assert_eq!(kinds(&read), ["do", "ask", "do", "do"], "{asks}");
        // What comes after it stays after it.
        let read = json!([list, ask, asks, { "stop": "The end." }]);
        assert_eq!(kinds(&read), ["do", "ask", "do", "do", "stop"], "{asks}");
    }
    // Seen live: one If for the yes, and another for the no. A no ends the workflow, so
    // what is under the second never comes.
    let no = json!([{ "stop": "The number is wrong." }]);
    for (looks, yes, not) in [
        ("{list.count}", "yes", json!("no")),
        ("{ask.approved}", "yes", json!(false)),
    ] {
        let read = |then: &Json| {
            json!([
                list, ask,
                { "if": looks, "equals": yes, "then": [tell] },
                { "if": looks, "equals": not, "then": then },
                say
            ])
        };
        assert_eq!(kinds(&read(&no)), ["do", "ask", "do", "do"], "{looks}");
    }
    let approved = |then: &Json| {
        json!([
            list, ask,
            { "if": "{ask.approved}", "equals": true, "then": [tell] },
            { "if": "{ask.approved}", "equals": false, "then": then }
        ])
    };
    assert_eq!(
        kinds(&approved(&json!([say]))),
        ["do", "ask", "if"],
        "one that does something makes two ways of them"
    );
    // Anything that says more than that stays an If, and so does one that has a name,
    // because it may be there already.
    let two = json!([{ "do": "chat.say", "text": "Not moved." }]);
    for asks in [
        json!({ "if": "{ask.approved}", "then": [tell], "otherwise": two }),
        json!({ "if": "{ask.approved}", "id": "yes", "then": [tell] }),
        json!({ "if": "{list.count}", "is_more_than": 3, "then": [tell] }),
        json!({ "if": "{list.count}", "equals": 3, "then": [tell] }),
    ] {
        assert_eq!(
            kinds(&json!([list, ask, asks])),
            ["do", "ask", "if"],
            "{asks}"
        );
    }
    let yes = json!({ "if": "{ask.approved}", "then": [tell] });
    assert_eq!(
        kinds(&json!([list, ask, { "wait": "5 minutes" }, yes])),
        ["do", "ask", "wait", "if"],
        "only right after the question"
    );
    let choose = json!({ "ask": "Is it right?", "choices": ["Yes", "Not sure"] });
    let chosen = json!({ "if": "{ask.choice}", "equals": "Yes", "then": [tell] });
    assert_eq!(
        kinds(&json!([list, choose, chosen])),
        ["do", "ask", "if"],
        "another choice does not end the workflow"
    );
}

/// The same, with nothing said of what to look for. That is not certain, so the helper
/// is shown what to write.
#[test]
fn an_if_that_looks_for_a_text_in_a_number_after_a_question_is_told_to_leave_it_out() {
    let tell = json!({ "do": "notify.show", "title": "Files", "text": "{list.count}" });
    let read = |asks: Json| {
        wrong(&json!([
            { "do": "files.list", "id": "list", "folder": "/home/sam/invoices" },
            { "ask": "Is {list.count} right?" },
            asks,
        ]))
    };
    let refused = read(json!({ "if": "{list.count}", "contains": "", "then": [tell] }));
    assert!(
        refused.why.contains("A no ends the workflow by itself"),
        "{refused:?}"
    );
    assert_eq!(refused.write.as_ref().unwrap(), &tell);
    let refused = read(json!({ "if": "{list.count}", "contains": " ", "then": [tell, tell] }));
    assert_eq!(refused.write.as_ref().unwrap(), &json!([tell, tell]));
}

/// A small AI has its own names for the answer to a yes-or-no question. There is
/// only one answer, so each of them is that one.
#[test]
fn the_yes_of_a_question_is_known_by_the_names_it_is_given() {
    for written in [
        json!({ "if": "{sure.choice}" }),
        json!({ "if": "{sure.response} == 'yes'" }),
        json!({ "if": "{sure.answer} is yes" }),
        json!({ "if": "{sure.result}", "equals": "yes" }),
        json!({ "if": "{sure.choice}", "contains": "yes" }),
        json!({ "if": "{sure.approved}", "equals": true }),
        json!({ "if": "{sure}" }),
    ] {
        let mut written = written;
        written["then"] = json!([{ "stop": "Done." }]);
        // With a name of its own it stays an If.
        written["id"] = json!("if");
        let read = steps(&json!([{ "ask": "Is that right?", "id": "sure" }, written.clone()]));
        let Step::If(found) = &read[1] else {
            panic!("an If")
        };
        assert_eq!(
            found.left,
            Reference::new("sure", ["approved"]),
            "{written}"
        );
        assert_eq!(
            found.test,
            Comparison::Equals {
                value: Input::Value(Value::YesNo(true))
            },
            "{written}"
        );
    }
    // Written together, as a program would.
    let read = steps(&json!([
        { "ask": "Is that right?", "id": "sure" },
        { "if": "{sure.choice}==yes", "id": "if", "then": [{ "stop": "Done." }] },
    ]));
    assert!(matches!(&read[1], Step::If(found) if found.left.step.as_str() == "sure"));
    // Who answered is something else, and it is not made into the answer.
    let refused = wrong(&json!([
        { "ask": "Is that right?", "id": "sure" },
        { "do": "chat.say", "text": "{sure.person}" },
    ]));
    assert_eq!(refused.at, "Step 2");
}

/// Seen live with qwen2.5-coder:7b: a question that is answered with yes or no
/// was to give the name of a file.
#[test]
fn a_yes_is_not_the_name_of_a_file() {
    for (name, is) in [("ask.choice", "a yes or no"), ("list.files", "a list")] {
        let refused = wrong(&json!([
            list_step(),
            { "ask": "Which file should I read?", "id": "ask" },
            { "do": "files.read_text", "folder": "/home/sam", "file": format!("{{{name}}}") },
        ]));
        assert_eq!(refused.at, "Step 3");
        assert!(refused.why.contains(is), "{refused:?}");
        assert!(
            refused
                .why
                .contains("and not the name of a file. Write the name")
        );
        assert!(refused.write.unwrap()["file"]["blank"].is_string());
    }
    // One that was typed or chosen can be one.
    let read = steps(&json!([
        { "ask": "Which one?", "id": "ask", "choices": ["a.txt", "b.txt"] },
        { "do": "files.read_text", "folder": "/home/sam", "file": "{ask.choice}" },
    ]));
    assert_eq!(read.len(), 2);
}

/// Seen live with qwen2.5-coder:7b: "at home or in the office?" without the two
/// answers, and a note of the one that was given.
#[test]
fn a_question_whose_answer_is_used_is_shown_with_answers_to_choose_from() {
    let refused = wrong(&json!([
        { "wait": "1 minute" },
        { "ask": "At home or in the office?" },
        { "do": "note.save", "text": "{ask.choice}", "title": "Where" },
    ]));
    assert_eq!(refused.at, "Step 2");
    assert!(
        refused.why.starts_with(
            "can only be answered with yes or no, and a later step uses the answer. Write the \
             answers there are to choose from."
        ),
        "{refused:?}"
    );
    assert_eq!(
        refused.write,
        Some(json!({ "id": "ask", "ask": "At home or in the office?", "choices": ["…", "…"] }))
    );
    // Nobody can answer this one with yes or no, so there is nothing to put right.
    let why = |more: &Json| {
        let mut ask = json!({ "ask": "Why is that?" });
        for (part, value) in more.as_object().unwrap() {
            ask[part] = value.clone();
        }
        let note = json!({ "do": "note.save", "text": "{ask.answer}", "title": "Why" });
        json!([ask, note])
    };
    let in_words = steps(&why(&json!({ "answer": "text" })));
    assert_eq!(steps(&why(&json!({}))), in_words);
    let under_a_yes = |inner: Json| json!([{ "ask": "Okay?", "id": "okay", "yes": inner }]);
    assert_eq!(
        steps(&under_a_yes(why(&json!({ "id": "ask" })))),
        steps(&under_a_yes(why(&json!({ "id": "ask", "answer": "text" }))))
    );
    let read = steps(&json!([
        { "ask": "At home or in the office?", "details": ["Where you are"] },
        { "do": "note.save", "text": "{ask.where_you_are}", "title": "Where" },
    ]));
    assert_eq!(read.len(), 2);
}

/// Seen live with qwen2.5-coder:7b.
#[test]
fn an_otherwise_that_stands_alone_goes_with_the_if_before_it() {
    let together = steps(&json!([
        list_step(),
        { "if": "{list.count}", "is_more_than": 1, "then": [{ "stop": "Many." }],
          "otherwise": [{ "stop": "Few." }] },
    ]));
    for word in ["otherwise", "else"] {
        let mut alone = json!([
            list_step(),
            { "if": "{list.count}", "is_more_than": 1, "then": [{ "stop": "Many." }] },
            {},
        ]);
        alone[2][word] = json!([{ "stop": "Few." }]);
        assert_eq!(steps(&alone), together, "{word}");
    }
    // After anything else it says nothing.
    let refused = wrong(&json!([list_step(), { "otherwise": [{ "stop": "Few." }] }]));
    assert_eq!(refused.at, "Step 2");
}

/// Seen with a small AI: "say so if it contains milk", written as one step. It was refused
/// for doing two things at once, and after two more calls nothing was built.
#[test]
fn a_step_that_says_when_it_is_done_is_an_if_around_it() {
    let read = json!({ "do": "files.read_text", "id": "read", "file": "list.txt",
        "folder": "/home/sam/Invoices" });
    let around = |step: Json| {
        steps(&json!([read, { "if": "{read.text}", "contains": "milk", "then": [step] }]))
    };
    assert_eq!(
        steps(&json!([
            read,
            { "do": "chat.say", "text": "Milk.", "if": "{ read.text }", "contains": "milk" },
        ])),
        around(json!({ "do": "chat.say", "text": "Milk." }))
    );
    assert_eq!(
        steps(&json!([read, { "stop": "Milk.", "if": "{read.text}", "contains": "milk" }])),
        around(json!({ "stop": "Milk." }))
    );
    // With steps of its own, or with nothing to look for, it can mean more than one thing.
    for more in [
        json!({ "if": "{read.text}", "contains": "milk", "then": [{ "stop": "Milk." }] }),
        json!({ "if": "{read.text}" }),
    ] {
        let mut both = more;
        both["do"] = json!("chat.say");
        both["text"] = json!("Milk.");
        let refused = wrong(&json!([read, both]));
        assert!(refused.why.contains("2 things at once"), "{refused:?}");
    }
}

/// Seen with a small AI: "more than 20 files" became `contains` 20. It was told to read a
/// file first, and asked the person which one.
#[test]
fn a_number_looked_for_in_a_number_is_told_how_numbers_are_compared() {
    for twenty in [json!("20"), json!(20)] {
        let refused = wrong(&json!([
            list_step(),
            { "if": "{list.count}", "contains": twenty, "then": [{ "stop": "Full." }] },
        ]));
        assert_eq!(refused.at, "Step 2");
        assert_eq!(
            refused.why,
            "looks for a text in {list.count}, which is a number. Compare it: \
             \"is_more_than\":20 for more than 20, or \"equals\":20 for 20 and no other number. \
             Take the one the person means."
        );
        assert_eq!(refused.write, None);
    }
}

/// Seen live with qwen2.5-coder:7b: a file was to be read, and its folder was
/// listed.
#[test]
fn words_looked_for_in_a_list_of_files_are_told_where_they_are_read() {
    let refused = wrong(&json!([
        list_step(),
        { "if": "{list.files}", "contains": "milk", "then": [{ "stop": "Milk." }] },
    ]));
    assert_eq!(refused.at, "Step 2");
    assert_eq!(
        refused.why,
        "looks for a text in {list.files}, which is a list of files and not what is in them. \
         files.read_text reads one file. Use it in place of files.list, or before this step."
    );
    assert_eq!(
        refused.write,
        Some(json!([
            { "do": "files.read_text", "id": "read", "folder": "/home/sam/Invoices",
              "file": { "blank": "Which file?" } },
            { "if": "{read.text}", "contains": "milk", "then": [{ "stop": "Milk." }] },
        ]))
    );
    // The same mistake with the number of files, and with a text a list does not have.
    for looks_at in ["{list.count}", "{list.text}", "{list.content}"] {
        let looks = json!({ "if": looks_at, "contains": "milk", "then": [{ "stop": "Milk." }] });
        for before in [vec![], vec![json!({ "ask": "Is there milk?" })]] {
            let mut items = vec![list_step()];
            items.extend(before);
            items.push(looks.clone());
            let again = wrong(&json!(items));
            assert_eq!(again.write, refused.write, "{items:?}");
        }
    }
    // The name of an action is no name of a file.
    let says = json!([
        list_step(),
        { "if": "{list.text}", "contains": "milk",
          "then": [{ "do": "chat.say", "text": "list.txt has milk." }] },
    ]);
    assert_eq!(wrong(&says).write.unwrap()[0]["file"], "list.txt");
    let says = json!([
        list_step(),
        { "if": "{list.files}", "contains": "milk",
          "then": [{ "do": "chat.say", "text": "Milk." }] },
    ]);
    assert_eq!(
        wrong(&says).write.unwrap()[0]["file"],
        json!({ "blank": "Which file?" })
    );
    // Nor is a result, also with spaces around it.
    let says = json!([
        list_step(),
        { "if": "{ list.files }", "contains": "milk", "then": [{ "stop": "list.txt has it." }] },
    ]);
    assert_eq!(wrong(&says).write.unwrap()[0]["file"], "list.txt");
    // The name of the workflow may say it.
    let named = json!({ "name": "Look for milk in list.txt", "steps": [
        list_step(),
        { "if": "{list.count}", "contains": "milk", "then": [{ "stop": "It has milk." }] },
    ] });
    let refused = read_on(&empty(), &named).unwrap_err();
    assert_eq!(
        refused.wrong[0].write.as_ref().unwrap()[0]["file"],
        "list.txt"
    );
    // With nothing there that holds a text, nothing is shown.
    let nothing = json!([
        { "ask": "Is that right?" },
        { "if": "{read.text}", "contains": "milk", "then": [{ "stop": "Milk." }] },
    ]);
    assert_eq!(wrong(&nothing).write, None);
    // A step that could not be read gives nothing, and that is said once, where it is.
    let first = wrong(&json!([
        list_step(),
        { "do": "files.read_text", "id": "read", "folder": "/home/sam/Invoices",
          "file": "{list.files[0]}" },
        { "if": "{read.text}", "contains": "milk", "then": [{ "stop": "Milk." }] },
    ]));
    assert!(first.words().contains("{list.files[0]}"), "{first:?}");
    // What is shown for another question can be asked of the result that is shown.
    let shown = |asks: Json| wrong(&json!([list_step(), asks])).write.unwrap();
    let many = json!({ "if": "{list.size}", "is_more_than": 3, "then": [{ "stop": "Many." }] });
    assert_eq!(shown(many)["if"], "{list.count}");
    // The step says itself which file it is about.
    for (says, file) in [
        ("The file list.txt holds milk.", json!("list.txt")),
        ("\"list.txt\": see list.txt.", json!("list.txt")),
        (
            "Neither a.txt nor b.txt.",
            json!({ "blank": "Which file?" }),
        ),
        (
            "Milk, e.g. today at 9.30 in {list.count}.",
            json!({ "blank": "Which file?" }),
        ),
    ] {
        let refused = wrong(&json!([
            list_step(),
            { "if": "{list.files}", "contains": "milk", "then": [{ "stop": says }] },
        ]));
        assert_eq!(refused.write.unwrap()[0]["file"], file, "{says}");
    }
    let named = wrong(&json!([list_step(), { "do": "chat.say", "text": "{list.text}" }]));
    assert!(
        named
            .why
            .ends_with("It can use {list.count}, {list.shortened}. files.read_text gives a text."),
        "{named:?}"
    );
}

#[test]
fn an_if_is_read_the_ways_it_is_said() {
    let more = Comparison::IsMoreThan {
        value: Input::Value(Value::number(10)),
    };
    let holds = Comparison::Contains {
        value: text("milk"),
    };
    for (written, test) in [
        (json!({ "if": "{list.count}", "is_more_than": 10 }), &more),
        (json!({ "if": "{list.count}", "is_more_than": "10" }), &more),
        (json!({ "if": "list.count", "more_than": 10 }), &more),
        (json!({ "if": "{list.count} > 10" }), &more),
        (json!({ "if": "{list.count} is more than 10" }), &more),
        (json!({ "if": "{read.text}", "contains": "milk" }), &holds),
        (json!({ "if": "{read.text} contains milk" }), &holds),
        (json!({ "if": "{read.text} contains 'milk'" }), &holds),
        (
            json!({ "if": "{read.text}", "is_empty": true }),
            &Comparison::IsEmpty,
        ),
        (
            json!({ "if": "{read.text} is empty" }),
            &Comparison::IsEmpty,
        ),
    ] {
        let mut written = written;
        written["then"] = json!({ "stop": "Done." });
        let read = steps(&json!([
            list_step(),
            { "do": "files.read_text", "id": "read", "file": "a.txt", "folder": "/home/sam" },
            written.clone(),
        ]));
        let Step::If(found) = &read[2] else {
            panic!("an If")
        };
        assert_eq!(&found.test, test, "{written}");
        assert_eq!(found.then, vec![stop("stop", "Done.")]);
    }
}

#[test]
fn a_yes_or_no_needs_nothing_to_look_for() {
    let read = steps(&json!([
        { "do": "files.make_folder", "id": "make", "folder": "/home/sam", "name": "Paid" },
        { "if": "{make.made}", "then": { "stop": "It is new." }, "else": { "stop": "It was there." } },
    ]));
    let Step::If(found) = &read[1] else {
        panic!("an If")
    };
    assert_eq!(
        found.test,
        Comparison::Equals {
            value: Input::Value(Value::YesNo(true))
        }
    );
    assert_eq!(found.otherwise, vec![stop("stop-2", "It was there.")]);
}

#[test]
fn what_starts_a_workflow_is_read_from_words() {
    let when =
        |words: &str| changed(&empty(), &json!({ "when": words, "steps": [list_step()] })).when;
    let at = |cadence| When::AtATime { cadence };
    for (words, start) in [
        ("by hand", When::ByHand),
        ("", When::ByHand),
        (
            "Every weekday at 9:00",
            at(StartTime::Weekdays { hour: 9, minute: 0 }),
        ),
        (
            "every weekday at nine",
            at(StartTime::Weekdays { hour: 9, minute: 0 }),
        ),
        (
            "every day at 18:30",
            at(StartTime::Daily {
                hour: 18,
                minute: 30,
            }),
        ),
        (
            "every Monday at 17:05",
            at(StartTime::Weekly {
                weekday: StartDay::Monday,
                hour: 17,
                minute: 5,
            }),
        ),
        ("every 2 hours", at(StartTime::EveryHours { hours: 2 })),
        (
            "every 30 minutes",
            at(StartTime::EveryMinutes { minutes: 30 }),
        ),
    ] {
        assert_eq!(when(words), start, "{words}");
    }
    // Put into a step, where it can only mean the workflow.
    let made = steps_and_when(&json!([
        { "do": "files.list", "id": "list", "folder": "/home/sam/Invoices", "when": "every day at 8:00" },
    ]));
    assert_eq!(made.1, at(StartTime::Daily { hour: 8, minute: 0 }));
    assert_eq!(made.0, vec![listed_files()]);
    let made = steps_and_when(&json!([{ "when": "every day at 8:00" }, list_step()]));
    assert_eq!(made.1, at(StartTime::Daily { hour: 8, minute: 0 }));
    assert_eq!(made.0, vec![listed_files()]);
}

#[track_caller]
fn steps_and_when(call: &Json) -> (Vec<Step>, When) {
    let made = changed(&empty(), &json!({ "steps": call }));
    (made.steps, made.when)
}

#[test]
fn a_time_sovra_cannot_read_is_never_taken_for_another() {
    for words in [
        "every weekday at half past nine",
        "every day at twenty to ten",
        "when a file arrives",
        "every day at 25:00",
        "every day",
        "every Monday in the morning",
        "every day at 9:75",
    ] {
        let refused =
            read_on(&empty(), &json!({ "when": words, "steps": [list_step()] })).expect_err(words);
        assert!(refused.reasons[0].starts_with("\"when\" "), "{refused:?}");
    }
    let twice = json!({ "when": "every day at 8:00", "steps": [
        { "do": "files.list", "folder": "/home/sam", "when": "every day at 9:00" },
    ] });
    let refused = read_on(&empty(), &twice).unwrap_err();
    assert!(refused.reasons[0].contains("is given twice"), "{refused:?}");
}

#[test]
fn what_is_certain_is_filled_in() {
    // A title is the workflow's name, and a copy keeps the name of its file.
    let read = steps(&json!([
        { "do": "notify.show", "text": "Done" },
        { "do": "files.copy", "file": "a.pdf", "from": "/home/sam/In/", "into": "/home/sam/Out" },
    ]));
    assert_eq!(
        read[0],
        act(
            "show",
            "notify.show",
            &[("title", text("Invoices")), ("text", text("Done"))]
        )
    );
    assert_eq!(
        read[1],
        act(
            "copy",
            "files.copy",
            &[
                ("file", text("a.pdf")),
                ("name", text("a.pdf")),
                ("from", text("/home/sam/In")),
                ("into", text("/home/sam/Out")),
            ]
        )
    );
}

/// Seen live with qwen2.5-coder:7b.
#[test]
fn what_a_small_ai_adds_without_meaning_anything_is_left_out() {
    let pause = steps(&json!([{ "do": "wait", "id": "pause", "wait": "5 minutes" }]));
    assert_eq!(pause, vec![wait("pause", 300_000)]);
    for ending in [
        json!(null),
        json!(""),
        json!("*"),
        json!("*.*"),
        json!(".*"),
    ] {
        let read = steps(&json!([
            { "do": "files.list", "folder": "/home/sam/Invoices", "ending": ending },
        ]));
        assert_eq!(read, vec![listed_files()], "{ending}");
    }
    // One more object around a place, and it is still written out in full.
    let read = steps(&json!([
        { "do": "files.list", "folder": { "folder": "/home/sam/Invoices" } },
    ]));
    assert_eq!(read, vec![listed_files()]);
}

// ---------------------------------------------------------------------------
// Never where it is not, and never for a folder
// ---------------------------------------------------------------------------

#[test]
fn a_folder_is_never_guessed_or_worked_out() {
    let missing = wrong(&json!([{ "do": "files.list", "ending": ".pdf" }]));
    assert_eq!(missing.at, "Step 1");
    assert_eq!(missing.why, "(files.list) its \"folder\" is missing.");
    assert_eq!(
        missing.write,
        Some(json!({ "do": "files.list", "ending": ".pdf",
                     "folder": { "blank": "Which folder?" } }))
    );
    for folder in ["Invoices", "~/Invoices", "{home}/Invoices", "{list.files}"] {
        let refused = wrong(&json!([{ "do": "files.list", "folder": folder }]));
        assert!(refused.why.contains("\"folder\""), "{refused:?}");
        assert_eq!(
            refused.write,
            Some(json!({ "do": "files.list", "folder": { "blank": "Which folder?" } })),
            "{folder}"
        );
    }
    let worked_out = wrong(&json!([
        { "do": "files.make_folder", "id": "make", "folder": "/home/sam", "name": "Paid" },
        { "do": "files.list", "folder": "{make.folder}" },
    ]));
    assert_eq!(worked_out.at, "Step 2");
    assert!(
        worked_out
            .why
            .contains("a place is always written out in full"),
        "{worked_out:?}"
    );
}

/// The steps a call makes of nothing, for a person who wrote `told`.
#[track_caller]
fn steps_for(told: &str, call: &Json) -> Vec<Step> {
    let workflow = empty();
    let edits = edits_asked(
        &asked(&json!({ "steps": call })),
        &On {
            workflow: &workflow,
            catalogue: &builtin_actions(),
            now: Timestamp(1_800_000_000_000),
            zone: &LocalZone::utc(),
            steps_are_all: false,
            told: Some(told),
        },
    )
    .unwrap_or_else(|refused| panic!("{refused:#?}"));
    apply_edits(&workflow, &edits.edits, &builtin_actions())
        .expect("the desk takes it")
        .definition
        .steps
}

/// Regression: "count the files in my Invoices folder" sent a small AI in circles. It had
/// not been told where the folder is, wrote the folder of an example, and never copied
/// the blank a refusal showed it.
#[test]
fn a_folder_the_person_never_gave_is_left_blank_for_them() {
    const WISH: &str = "/workflows Every Monday at nine, count the files in my Invoices folder \
                        and show me a notification with the number.";
    let blank = |ask: &str| Input::Blank {
        ask: ask.to_owned(),
    };
    let tells = json!({ "do": "notify.show", "title": "Invoices", "text": "{list.count} files" });
    let folder_of = |steps: &[Step]| match steps {
        [Step::Do(list), Step::Do(tell)] => {
            assert_eq!(list.action.as_str(), "files.list");
            assert_eq!(tell.action.as_str(), "notify.show");
            list.inputs["folder"].clone()
        }
        other => panic!("{other:#?}"),
    };
    for (folder, ask) in [
        (
            json!("/home/somebody/Invoices"),
            "Which folder is \"Invoices\"?",
        ),
        (json!("Invoices"), "Which folder is \"Invoices\"?"),
        (json!("/home/somebody/letters"), "Which folder?"),
        (Json::Null, "Which folder?"),
    ] {
        let steps = steps_for(
            WISH,
            &json!([{ "do": "files.list", "id": "list", "folder": folder }, tells]),
        );
        assert_eq!(folder_of(&steps), blank(ask), "{folder}");
    }
    // A question that is only there to be told the folder is the blank's own words, and
    // nobody is asked for a folder with yes and no every Monday.
    for (ask, used) in [
        (
            json!({ "ask": "Which folder holds your invoices?", "id": "ask" }),
            "{ask}",
        ),
        (
            json!({ "ask": "Which folder holds your invoices?", "id": "where",
                    "details": ["Folder"] }),
            "{where.folder}",
        ),
    ] {
        let list = json!({ "do": "files.list", "id": "list", "folder": used });
        let steps = steps_for(WISH, &json!([ask, list, tells]));
        assert_eq!(
            folder_of(&steps),
            blank("Which folder holds your invoices?")
        );
    }
    // One that is used for something else stays.
    let steps = steps_for(
        WISH,
        &json!([
            { "ask": "Shall I count?", "id": "ask" },
            { "do": "files.list", "id": "list", "folder": "{ask}" },
            { "do": "chat.say", "text": "You said {ask}." },
        ]),
    );
    assert_eq!(steps.len(), 3, "{steps:#?}");
}

#[test]
fn a_folder_the_person_gave_is_used_by_its_name_and_never_left_blank() {
    let told = "Count the files in /home/sam/Invoices and tell me";
    let steps = steps_for(told, &json!([{ "do": "files.list", "folder": "Invoices" }]));
    assert_eq!(
        steps,
        vec![act(
            "list",
            "files.list",
            &[("folder", text("/home/sam/Invoices"))]
        )]
    );
    // It says where one is, and the call has none: the helper looks again.
    let on = On {
        workflow: &empty(),
        catalogue: &builtin_actions(),
        now: Timestamp(1),
        zone: &LocalZone::utc(),
        steps_are_all: false,
        told: Some(told),
    };
    let without = json!({ "steps": [{ "do": "files.list" }] });
    assert!(edits_asked(&asked(&without), &on).is_err());
}

/// Regression: told to look again at "count the files", an AI added ".pdf" out of the
/// guide, and only the PDF files were counted.
#[test]
fn an_ending_out_of_the_guide_is_left_out_unless_the_person_said_it() {
    let list = json!([{ "do": "files.list", "id": "list", "folder": "/home/sam/Paid",
                        "ending": ".pdf" }]);
    let ending = |told: &str, call: &Json| match steps_for(told, call).as_slice() {
        [Step::Do(list)] => list.inputs.get("ending").cloned(),
        other => panic!("{other:#?}"),
    };
    assert_eq!(ending("Count the files in /home/sam/Paid", &list), None);
    for told in [
        "Count the PDFs in /home/sam/Paid",
        "Count what is in /home/sam/Paid\nInvoices are PDF files",
    ] {
        assert_eq!(ending(told, &list), Some(text(".pdf")), "{told}");
    }
    // Only what the guide shows is doubted.
    let mut other = list.clone();
    other[0]["ending"] = json!(".docx");
    assert_eq!(
        ending("Count the Word files in /home/sam/Paid", &other),
        Some(text(".docx"))
    );
    // One the step has stays, whoever put it there.
    let there = changed(&empty(), &json!({ "steps": list }));
    let on = On {
        workflow: &there,
        catalogue: &builtin_actions(),
        now: Timestamp(1),
        zone: &LocalZone::utc(),
        steps_are_all: false,
        told: Some("Look in /home/sam/Work as well"),
    };
    let call = json!({ "edits": [{ "change": "list", "folder": "/home/sam/Work" }] });
    let edits = edits_asked(&asked(&call), &on).unwrap();
    let now = apply_edits(&there, &edits.edits, &builtin_actions()).unwrap();
    let Step::Do(list) = &now.definition.steps[0] else {
        panic!("{now:#?}");
    };
    assert_eq!(list.inputs["ending"], text(".pdf"));
    assert_eq!(list.inputs["folder"], text("/home/sam/Work"));
}

/// "Use the files in Paid instead": the folder is another one, and a slip loses none.
#[test]
fn a_step_that_has_a_folder_gets_another_only_when_the_person_names_one() {
    let there = changed(
        &empty(),
        &json!({ "steps": [{ "do": "files.list", "id": "list", "folder": "/home/sam/Invoices" }] }),
    );
    let folder = |folder: &str| {
        let on = On {
            workflow: &there,
            catalogue: &builtin_actions(),
            now: Timestamp(1),
            zone: &LocalZone::utc(),
            steps_are_all: false,
            told: Some("Use the files in Paid instead, and only .pdf ones of Invoices"),
        };
        let call = json!({ "edits": [{ "change": "list", "folder": folder, "ending": ".pdf" }] });
        let edits = edits_asked(&asked(&call), &on)?;
        let now = apply_edits(&there, &edits.edits, &builtin_actions()).unwrap();
        match &now.definition.steps[0] {
            Step::Do(list) => Ok::<_, Refused>(list.inputs["folder"].clone()),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(
        folder("Paid"),
        Ok(Input::Blank {
            ask: "Which folder is \"Paid\"?".to_owned()
        })
    );
    assert_eq!(folder("Invoices"), Ok(text("/home/sam/Invoices")));
    assert!(folder("/home/somebody/letters").is_err());
}

/// The examples a small AI is shown hold a folder nobody has.
#[test]
fn the_folder_of_an_example_is_never_taken_for_the_persons() {
    for folder in ["/home/somebody", "/home/somebody/photos/"] {
        let refused = wrong(&json!([{ "do": "files.list", "folder": folder }]));
        assert_eq!(
            refused.why,
            "(files.list) its \"folder\" is the folder of an example. Write the full location the \
             person gave, or leave it blank with a question.",
        );
        assert_eq!(
            refused.write,
            Some(json!({ "do": "files.list", "folder": { "blank": "Which folder?" } }))
        );
    }
    let theirs = steps(&json!([{ "do": "files.list", "folder": "/home/somebody2" }]));
    assert_eq!(
        theirs[0],
        act("list", "files.list", &[("folder", text("/home/somebody2"))])
    );
}

/// Seen live with qwen3-coder:30b.
#[test]
fn parts_that_only_another_action_takes_are_told_with_that_action() {
    let refused = wrong(&json!([
        { "do": "files.list", "file": "list.txt", "folder": "/home/sam/Lists" },
    ]));
    assert_eq!(
        refused.why,
        "(files.list) has no part \"file\". files.read_text takes all that was given: use it if \
         that is what you mean."
    );
    assert_eq!(
        refused.write,
        Some(json!({ "do": "files.read_text", "file": "list.txt", "folder": "/home/sam/Lists" }))
    );
}

#[test]
fn a_blank_is_kept_with_its_question() {
    let read = steps(&json!([
        { "do": "files.list", "folder": { "blank": "Which folder holds your invoices?" } },
    ]));
    assert_eq!(
        read,
        vec![act(
            "list",
            "files.list",
            &[("folder", blank("Which folder holds your invoices?"))]
        )]
    );
}

#[test]
fn a_file_given_with_its_folder_is_shown_apart() {
    let refused = wrong(&json!([{ "do": "files.read_text", "file": "/home/sam/Lists/a.txt" }]));
    assert_eq!(
        refused.write,
        Some(json!({ "do": "files.read_text", "file": "a.txt", "folder": "/home/sam/Lists" }))
    );
}

#[test]
fn an_opposite_is_shown_the_other_way_round_and_never_read_as_its_opposite() {
    for written in [
        json!({ "if": "{list.count} is not 10" }),
        json!({ "if": "{list.count} < 10" }),
        json!({ "if": "{list.count}", "is_empty": false }),
        json!({ "if": "{list.count}", "is_less_than": 10 }),
    ] {
        let mut written = written;
        written["then"] = json!([{ "stop": "Done." }]);
        let refused = wrong(&json!([list_step(), written.clone()]));
        assert_eq!(refused.at, "Step 2", "{written}");
    }
}

// ---------------------------------------------------------------------------
// A refusal shows the right way
// ---------------------------------------------------------------------------

#[test]
fn a_result_that_does_not_exist_is_told_with_the_ones_that_do() {
    let refused = wrong(&json!([list_step(), { "ask": "Are {list.total} files right?" }]));
    assert_eq!(refused.at, "Step 2");
    assert_eq!(
        refused.why,
        "has {list.total}, which names nothing that comes before this step. It can use \
         {list.count}, {list.shortened}."
    );
    // Not in the branch it was made in, and not before it was made.
    let outside = wrong(&json!([
        list_step(),
        { "if": "{list.count}", "is_more_than": 1, "then": [
            { "do": "files.read_text", "id": "read", "file": "a.txt", "folder": "/home/sam" }] },
        { "do": "chat.say", "text": "{read.text}" },
    ]));
    assert_eq!(outside.at, "Step 3");
    let early = wrong(&json!([{ "ask": "Are {list.count} files right?" }, list_step()]));
    assert!(
        early.why.contains("No step before it gives anything back"),
        "{early:?}"
    );
}

#[test]
fn a_mistake_inside_an_if_is_placed_there() {
    let refused = wrong(&json!([
        list_step(),
        { "if": "{list.count}", "is_more_than": 10, "then": [
            { "do": "chat.say", "text": "Many." }, { "do": "chat.shout", "text": "Many!" }] },
    ]));
    assert_eq!(refused.at, "Step 2 under \"then\" of step 2");
    assert!(
        refused
            .why
            .starts_with("asks for \"chat.shout\", which is not an action. The actions are: "),
        "{refused:?}"
    );
}

#[test]
fn two_things_in_one_step_are_shown_as_two_steps() {
    let refused = wrong(&json!([
        { "do": "chat.say", "text": "Hello", "wait": "5 minutes" },
    ]));
    assert_eq!(
        refused.write,
        Some(json!([{ "say": "Hello" }, { "wait": "5 minutes" }]))
    );
}

#[test]
fn at_most_two_mistakes_are_told_and_nothing_is_changed() {
    let refused = read_on(
        &empty(),
        &json!({ "steps": [{ "do": "a" }, { "do": "b" }, { "do": "c" }, { "do": "d" }] }),
    )
    .unwrap_err();
    assert_eq!(refused.wrong.len(), 2);
    assert_eq!(refused.wrong[0].at, "Step 1");
    assert_eq!(
        refused.fix.as_deref(),
        Some(
            "Put this right and send the whole call again. There are 2 more mistakes after these."
        )
    );
}

#[test]
fn a_step_that_could_be_saved_and_never_run_is_a_mistake() {
    // A person may leave this half done. A helper is told.
    let refused = wrong(&json!([
        list_step(),
        { "if": "{list.count}", "contains": "milk", "then": [{ "stop": "Done." }] },
    ]));
    assert_eq!(refused.at, "Step 2");
}

#[test]
fn what_was_read_never_tells_the_ai_what_to_do() {
    let list = json!({ "do": "files.list", "id": "list", "folder": "/home/sam/Letters" });
    let read = json!({ "do": "files.read_text", "id": "read", "folder": "/home/sam/Letters",
                       "file": "a.txt" });
    let with = |asks: Json| json!([list, read, asks]);
    // Where it is not plain what is meant, one more call is enough.
    let asks = json!({ "do": "ai.yes_no", "question": "Does {read.text} name {list.count}?" });
    let wrong = wrong(&with(asks));
    assert_eq!(wrong.at, "Step 3");
    let steps = steps(&with(wrong.write.expect("the step to send")));
    let Some(Step::Do(last)) = steps.last() else {
        panic!("{steps:#?}");
    };
    assert_eq!(
        last.inputs["question"],
        text("Does the text name the count?")
    );

    // A change is read the same way.
    let plain = json!({ "do": "ai.answer", "id": "more", "question": "Sum it up.",
                        "text": "{read.text}" });
    let workflow = changed(&empty(), &json!({ "steps": with(plain) }));
    let edits =
        json!({ "edits": [{ "change": "more", "question": "Say it in French: {read.text}" }] });
    let Some(Step::Do(more)) = changed(&workflow, &edits).find(&"more".into()).cloned() else {
        panic!("the step is there");
    };
    assert_eq!(more.inputs["question"], text("Say it in French"));
    assert_eq!(more.inputs["text"], from("read", "text"));
}

#[test]
fn a_step_that_cannot_be_undone_gets_its_question_from_sovra() {
    let moving = json!({ "do": "files.move", "file": "a.pdf", "from": "/home/sam/In",
                         "into": "/home/sam/Out", "replace": true });
    let alone = steps(&json!([moving]));
    assert!(matches!(&alone[..], [Step::AskMeFirst(_), Step::Do(_)]));
    // One that is there already is the one that is asked.
    assert_eq!(steps(&json!([{ "ask": "Move it?" }, moving])).len(), 2);
}

#[test]
fn words_that_come_from_outside_are_never_read_for_braces() {
    // What a saved edit gives is as it stands: a person's text, or a file's.
    let edits = read_on(
        &changed(&empty(), &json!({ "steps": [list_step()] })),
        &json!({ "edits": [{ "add_step": {
            "at": { "sequence": "top", "index": 1 },
            "step": { "do": { "id": "say", "action": "chat.say", "inputs": {
                "text": { "value": { "text": "{list.count}" } } } } },
        } }] }),
    )
    .unwrap();
    let Edit::AddStep { step, .. } = &edits[0] else {
        panic!("a new step")
    };
    assert_eq!(
        *step,
        act("say", "chat.say", &[("text", text("{list.count}"))])
    );
    // Read back in the easy form it is still a plain brace.
    let made = changed(&empty(), &json!({ "steps": [list_step(), step] }));
    let again = easy_steps(&made, &builtin_actions());
    assert_eq!(again[1]["text"], "{{list.count}");
    assert_eq!(steps(&Json::Array(again)), made.steps);
}

// ---------------------------------------------------------------------------
// Changing a workflow that is there
// ---------------------------------------------------------------------------

fn there() -> Definition {
    changed(
        &empty(),
        &json!({ "steps": [
            list_step(),
            { "ask": "There are {list.count} files." },
            { "do": "notify.show", "id": "tell", "title": "Files", "text": "{list.count}" },
        ] }),
    )
}

fn ids(definition: &Definition) -> Vec<&str> {
    definition
        .outline()
        .iter()
        .map(|row| row.step.id().as_str())
        .collect()
}

#[test]
fn a_part_of_a_step_is_changed_and_the_rest_stays() {
    let there = there();
    let call = json!({ "edits": [{ "change": "list", "folder": "/home/sam/Bills" }] });
    assert_eq!(
        read_on(&there, &call).unwrap(),
        vec![Edit::SetInput {
            step: "list".into(),
            input: "folder".to_owned(),
            give: text("/home/sam/Bills"),
        }]
    );
    // By its number, with the parts in an object of their own.
    let call = json!({ "edits": { "change": 3, "to": { "title": "Bills" } } });
    let made = changed(&there, &call);
    assert_eq!(
        made.steps[2],
        act(
            "tell",
            "notify.show",
            &[("title", text("Bills")), ("text", count_in_words())]
        )
    );
    let call = json!({ "edits": [{ "change": "ask", "ask": "Are {list.count} right?" }] });
    let Step::AskMeFirst(question) = &changed(&there, &call).steps[1] else {
        panic!("a question")
    };
    assert_eq!(question.id, "ask".into());
    assert!(matches!(
        &question.question.0[..],
        [Part::Text(_), Part::From(_), Part::Text(_)]
    ));
    // A mistake in it is shown as the same change.
    let refused = read_on(
        &there,
        &json!({ "edits": [{ "change": "list", "folder": "Bills" }] }),
    )
    .unwrap_err();
    assert_eq!(
        refused.wrong[0].write,
        Some(json!({ "do": "files.list", "change": "list",
                     "folder": { "blank": "Which folder?" } }))
    );
}

#[test]
fn steps_are_taken_out_moved_and_added() {
    let there = there();
    let made = |call: Json| ids(&changed(&there, &call)).join(" ");
    assert_eq!(made(json!({ "edits": [{ "remove": "ask" }] })), "list tell");
    assert_eq!(
        made(json!({ "edits": [{ "move": "ask", "after": "tell" }] })),
        "list tell ask"
    );
    assert_eq!(
        made(json!({ "edits": [{ "move": "tell", "before": "ask" }] })),
        "list tell ask"
    );
    assert_eq!(
        made(json!({ "steps": [{ "wait": "1 minute" }], "after": "list" })),
        "list wait ask tell"
    );
    assert_eq!(
        made(json!({ "steps": [{ "wait": "1 minute" }], "before": "list" })),
        "wait list ask tell"
    );
    assert_eq!(
        made(
            json!({ "edits": [{ "add": { "wait": "1 minute" }, "after": "ask" },
                               { "remove": "tell" }] })
        ),
        "list ask wait"
    );
    assert_eq!(
        made(json!({ "steps": [{ "wait": "1 minute" }] })),
        "list ask tell wait"
    );
    let named = changed(
        &there,
        &json!({ "edits": [{ "rename": "Bills" }, { "when": "every day at 9:00" }] }),
    );
    assert_eq!(named.title, "Bills");
    assert_ne!(named.when, When::ByHand);
}

#[test]
fn a_new_step_uses_only_what_comes_before_the_place_it_goes_to() {
    let there = there();
    let call = json!({ "steps": [{ "do": "chat.say", "text": "{list.count}" }], "before": "list" });
    let refused = read_on(&there, &call).unwrap_err();
    assert!(
        refused.reasons[0].contains("names nothing that comes before"),
        "{refused:?}"
    );
    let call = json!({ "steps": [{ "do": "chat.say", "text": "{list.count}" }], "after": "list" });
    assert!(read_on(&there, &call).is_ok());
}

#[test]
fn a_step_that_is_not_there_is_told_with_the_ones_that_are() {
    let refused = read_on(&there(), &json!({ "edits": [{ "remove": "tidy" }] })).unwrap_err();
    assert_eq!(
        refused.reasons,
        vec![
            "Edit 1 names \"tidy\", and there is no such step. The steps are: \"list\", \"ask\", \
             \"tell\"."
        ]
    );
}

#[test]
fn the_same_steps_sent_again_are_not_there_twice() {
    let there = there();
    let again = json!({ "steps": [
        { "do": "files.list", "folder": "/home/sam/Invoices" },
        { "ask": "There are {list.count} files. Is that right?" },
    ] });
    let refused = read_on(&there, &again).unwrap_err();
    assert!(
        refused.reasons[0].contains("in the workflow already"),
        "{refused:?}"
    );
    // By a name that is taken, the way to change that step is shown.
    let mut other = list_step();
    other["folder"] = json!("/home/sam/Bills");
    let refused = read_on(&there, &json!({ "steps": [other] })).unwrap_err();
    assert_eq!(
        refused.wrong[0].write,
        Some(json!({ "do": "files.list", "folder": "/home/sam/Bills", "change": "list" }))
    );
}

#[test]
fn edits_as_sovra_saves_them_are_still_read_and_mix_with_easy_ones() {
    let there = there();
    let saved = json!([{ "remove_step": { "step": "ask" } }, { "rename": { "title": "A" } }]);
    assert_eq!(
        read_on(&there, &json!({ "edits": saved })).unwrap(),
        parse_edits(&saved).unwrap()
    );
    let mixed = json!({ "edits": [{ "remove_step": { "step": "ask" } }, { "rename": "A" }] });
    let made = changed(&there, &mixed);
    assert_eq!(
        (made.title.as_str(), ids(&made).join(" ")),
        ("A", "list tell".to_owned())
    );
}

#[test]
fn a_call_with_nothing_in_it_and_one_that_is_too_large_are_refused() {
    let nothing = read_on(&there(), &json!({})).unwrap_err();
    assert_eq!(nothing.reasons, vec!["This call changes nothing."]);
    let large = json!({ "steps": [{ "stop": "a".repeat(MAX_EDITS_BYTES) }] });
    let refused = read_on(&there(), &large).unwrap_err();
    assert!(refused.reasons[0].contains("too large"), "{refused:?}");
}

/// The easy form says nothing the saved form cannot, so nothing passes here
/// that the desk would hold back.
#[test]
fn it_goes_through_the_same_checker() {
    let deep = |depth: usize| {
        let mut step = json!({ "stop": "Done." });
        for _ in 0..depth {
            step = json!({ "if": "{list.count}", "is_more_than": 1, "then": [step] });
        }
        json!({ "steps": [list_step(), step] })
    };
    assert!(read_on(&empty(), &deep(40)).is_err());
    let many: Vec<Json> = (0..500).map(|_| json!({ "wait": "1 minute" })).collect();
    assert!(read_on(&empty(), &json!({ "steps": many })).is_err());
    let secret = json!({ "steps": [{ "do": "chat.say",
        "text": "Use ghp_0123456789abcdefghijABCDEFGHIJ012345" }] });
    let easy = read_on(&empty(), &secret).is_err();
    let saved = apply_edits(
        &empty(),
        &[Edit::AddStep {
            at: Slot::new(SequenceRef::Top, 0),
            step: act(
                "say",
                "chat.say",
                &[("text", text("Use ghp_0123456789abcdefghijABCDEFGHIJ012345"))],
            ),
        }],
        &builtin_actions(),
    )
    .is_err();
    assert_eq!(easy, saved);
}

// ---------------------------------------------------------------------------
// There and back
// ---------------------------------------------------------------------------

/// Numbers that look random and are the same on every run.
struct Seeded(u64);

impl Seeded {
    fn below(&mut self, limit: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^= mixed >> 31;
        usize::try_from(mixed % u64::try_from(limit).unwrap()).unwrap()
    }

    fn pick<T: Clone>(&mut self, items: &[T]) -> T {
        items[self.below(items.len())].clone()
    }
}

/// Text with everything in it that could be taken for something else.
const TEXTS: [&str; 14] = [
    "Good morning",
    "{list.count}",
    "{{list.count}}",
    "a { b",
    "}{",
    "{{{",
    "ends with {",
    " spaces around ",
    "true",
    "12",
    "é — 日本語",
    "[\"not a list\"]",
    "{\"not\":\"an object\"}",
    "two\nlines",
];

/// The results a step here can use, as it is written in a [`Reference`].
type Results = Vec<(String, &'static str, &'static str)>;

fn some_text(rng: &mut Seeded, before: &Results) -> Vec<Part> {
    (0..=rng.below(4))
        .map(|_| {
            if rng.below(2) == 0 && !before.is_empty() {
                let (step, field, _) = rng.pick(before);
                Part::From(Reference::new(step.as_str(), [field]))
            } else {
                Part::Text(rng.pick(&TEXTS).to_owned())
            }
        })
        .collect()
}

fn some_input(rng: &mut Seeded, before: &Results) -> Input {
    match rng.below(5) {
        0 => blank(rng.pick(&TEXTS)),
        1 if !before.is_empty() => {
            let (step, field, _) = rng.pick(before);
            from(&step, field)
        }
        2 => Input::Template(Template(some_text(rng, before))),
        3 => Input::Value(rng.pick(&[
            Value::number(7),
            Value::YesNo(false),
            Value::List(vec![Value::text("a"), Value::text("{b}")]),
            Value::text(""),
        ])),
        _ => text(rng.pick(&TEXTS)),
    }
}

/// A step of any kind, right or wrong: a person may leave one half done.
fn some_step(rng: &mut Seeded, before: &mut Results, next: &mut usize, depth: usize) -> Step {
    *next += 1;
    let id = match rng.below(3) {
        0 => format!("s{next}"),
        1 => format!("step-{next}-list"),
        _ => format!("Step_{next}"),
    };
    let folder = |rng: &mut Seeded| {
        rng.pick(&[
            text("/home/sam/In"),
            text("/home/sam/{In}"),
            text("/home/sam/In/"),
            text("Bills"),
            blank("Which folder?"),
        ])
    };
    match rng.below(9) {
        0 => {
            let step = act(
                &id,
                "files.list",
                &[("folder", folder(rng)), ("ending", some_input(rng, before))],
            );
            before.push((id.clone(), "count", "number"));
            before.push((id, "files", "list"));
            step
        }
        1 => {
            let step = act(
                &id,
                "files.read_text",
                &[("file", text("a.txt")), ("folder", folder(rng))],
            );
            before.push((id, "text", "text"));
            step
        }
        2 => act(
            &id,
            rng.pick(&["notify.show", "chat.say", "mystery.tool", "files.put_back"]),
            &[
                ("text", some_input(rng, before)),
                ("title", some_input(rng, before)),
            ],
        ),
        3 | 4 if depth < 3 => {
            let left = if before.is_empty() || rng.below(5) == 0 {
                Reference::new("nobody", ["count"])
            } else {
                let (step, field, _) = rng.pick(before);
                Reference::new(step.as_str(), [field])
            };
            let test = match rng.below(5) {
                0 => Comparison::Equals {
                    value: some_input(rng, before),
                },
                1 => Comparison::Contains {
                    value: some_input(rng, before),
                },
                2 => Comparison::IsMoreThan {
                    value: rng.pick(&[
                        Input::Value(Value::number(3)),
                        text("3"),
                        blank("How many?"),
                    ]),
                },
                3 => Comparison::IsEmpty,
                _ => Comparison::IsOneOf {
                    values: vec![
                        Value::text(rng.pick(&TEXTS)),
                        rng.pick(&[
                            Value::text("b"),
                            Value::Number(Number::parse("1.5").unwrap()),
                        ]),
                    ],
                },
            };
            let branch = |rng: &mut Seeded, next: &mut usize| -> Vec<Step> {
                let mut inside = before.clone();
                (0..rng.below(3))
                    .map(|_| some_step(rng, &mut inside, next, depth + 1))
                    .collect()
            };
            let (then, otherwise) = (branch(rng, next), branch(rng, next));
            Step::If(IfStep {
                id: id.as_str().into(),
                left,
                test,
                then,
                otherwise,
            })
        }
        5 => Step::Wait(WaitStep {
            id: id.as_str().into(),
            wait: rng.pick(&[
                WaitFor::Duration { ms: 300_000 },
                WaitFor::Duration { ms: 0 },
                WaitFor::Duration { ms: 5_400_001 },
                WaitFor::Until {
                    at: Timestamp(1_800_000_000_000),
                    at_most_ms: 60_000,
                },
            ]),
        }),
        6 => Step::Stop(StopStep {
            id: id.as_str().into(),
            message: Template(some_text(rng, before)),
        }),
        _ => {
            let answer = match rng.below(4) {
                0 => AskKind::Choice {
                    options: rng.pick(&[
                        vec!["Home".to_owned(), "Work".to_owned()],
                        vec!["Yes".to_owned(), "No".to_owned()],
                        vec!["{list.count}".to_owned()],
                        Vec::new(),
                    ]),
                },
                1 => AskKind::Form {
                    fields: vec![FormField {
                        name: rng.pick(&["amount", "Who has them"]).to_owned(),
                        label: rng.pick(&TEXTS).to_owned(),
                        kind: rng.pick(&[FieldKind::Text, FieldKind::Number, FieldKind::YesNo]),
                    }],
                },
                _ => AskKind::Approval,
            };
            let sam = Who::Person {
                name: "Sam".to_owned(),
            };
            let step = Step::AskMeFirst(AskStep {
                id: id.as_str().into(),
                question: Template(some_text(rng, before)),
                answer: answer.clone(),
                who: rng.pick(&[
                    vec![Who::Me],
                    vec![Who::Me, sam.clone()],
                    vec![Who::Person {
                        name: "me".to_owned(),
                    }],
                    Vec::new(),
                ]),
                expires_after_ms: rng.pick(&[3_600_000, 60_001, 0]),
                on_expiry: rng.pick(&[
                    OnExpiry::Refuse,
                    OnExpiry::Skip,
                    OnExpiry::AskSomeoneElse {
                        who: vec![sam],
                        expires_after_ms: 60_000,
                    },
                ]),
            });
            if answer == AskKind::Approval {
                before.push((id, "approved", "yes_no"));
            }
            step
        }
    }
}

fn some_workflow(seed: u64) -> Definition {
    let mut rng = Seeded(seed);
    let (mut before, mut next) = (Vec::new(), 0);
    let mut definition = empty();
    definition.steps = (0..=rng.below(6))
        .map(|_| some_step(&mut rng, &mut before, &mut next, 0))
        .collect();
    definition
}

#[test]
fn any_workflow_read_in_the_easy_form_is_written_back_the_same() {
    let catalogue = builtin_actions();
    let mut kinds: std::collections::BTreeMap<&str, (usize, usize)> =
        std::collections::BTreeMap::default();
    for seed in 0..3_000 {
        let there = some_workflow(seed);
        let written = easy_steps(&there, &catalogue);
        let sent: Vec<Json> =
            serde_json::from_str(&serde_json::to_string(&written).unwrap()).unwrap();
        // Read as a call is, without the judgement a new workflow meets: half
        // of these are not finished, and one that is there may be.
        let empty = empty();
        let mut reader = Reader::new(&catalogue, &empty);
        let read = reader.steps(&sent, &|number| format!("Step {number}"), 0);
        assert_eq!(reader.wrong, Vec::new(), "seed {seed}: {written:#?}");
        assert_eq!(read, there.steps, "seed {seed}: {written:#?}");
        assert_eq!(
            easy_steps(
                &Definition {
                    steps: read,
                    ..empty.clone()
                },
                &catalogue
            ),
            written
        );
        for (step, written) in there.steps.iter().zip(&written) {
            let kind = match step {
                Step::Do(_) => "do",
                Step::AskMeFirst(_) => "ask",
                Step::If(_) => "if",
                Step::Wait(_) => "wait",
                Step::Stop(_) => "stop",
            };
            let (flat, all) = kinds.entry(kind).or_default();
            *all += 1;
            *flat += usize::from(written.as_object().is_some_and(|step| step.len() > 1));
        }
    }
    // Many of each kind have words, or the test would show nothing.
    for (flat, all) in kinds.values() {
        assert!(*flat > 100 && all > flat, "{kinds:?}");
    }
}

#[test]
fn a_finished_workflow_goes_there_and_back_through_a_whole_call() {
    let catalogue = builtin_actions();
    let mut taken = 0;
    for seed in 0..3_000 {
        let there = some_workflow(seed);
        let sent = json!({ "steps": easy_steps(&there, &catalogue) });
        if let Ok(edits) = read_on(&empty(), &sent) {
            taken += 1;
            let made = apply_edits(&empty(), &edits, &catalogue)
                .unwrap()
                .definition;
            assert_eq!(made.steps, there.steps, "seed {seed}");
        }
    }
    assert!(taken > 50, "{taken}");
}

#[test]
fn every_start_goes_there_and_back() {
    let zone = LocalZone::utc();
    let mut starts = vec![When::ByHand];
    starts.extend(
        [
            StartTime::Daily { hour: 0, minute: 0 },
            StartTime::Daily {
                hour: 12,
                minute: 5,
            },
            StartTime::Weekdays {
                hour: 23,
                minute: 59,
            },
            StartTime::EveryHours { hours: 1 },
            StartTime::EveryHours { hours: 5 },
            StartTime::EveryMinutes { minutes: 1 },
            StartTime::EveryMinutes { minutes: 45 },
        ]
        .map(|cadence| When::AtATime { cadence }),
    );
    for weekday in [
        StartDay::Monday,
        StartDay::Tuesday,
        StartDay::Wednesday,
        StartDay::Thursday,
        StartDay::Friday,
        StartDay::Saturday,
        StartDay::Sunday,
    ] {
        starts.push(When::AtATime {
            cadence: StartTime::Weekly {
                weekday,
                hour: 8,
                minute: 30,
            },
        });
    }
    for when in starts {
        let written = write::easy_start(when);
        assert!(written.is_string(), "{written}");
        assert_eq!(
            words::start(&written, Timestamp(0), &zone),
            Ok(when),
            "{written}"
        );
    }
}

#[test]
fn a_length_of_time_goes_there_and_back() {
    use super::words::{length, length_words};
    for ms in [
        1,
        1_000,
        60_000,
        300_000,
        5_400_000,
        90_061_001,
        604_800_000,
    ] {
        assert_eq!(length(&length_words(ms)), Some(ms), "{}", length_words(ms));
    }
    for (words, ms) in [
        ("5 minutes", 300_000),
        ("5min", 300_000),
        ("an hour", 3_600_000),
        ("1 hour and 30 minutes", 5_400_000),
        ("1h 30m", 5_400_000),
        ("90 seconds", 90_000),
    ] {
        assert_eq!(length(words), Some(ms), "{words}");
    }
    for words in ["", "5", "soon", "until 9:00", "-5 minutes", "5 minutes ago"] {
        assert_eq!(length(words), None, "{words}");
    }
}

/// What is not read must not look done, least of all something only the person
/// may do.
#[test]
fn an_edit_with_a_part_that_is_not_read_is_refused() {
    let there = changed(&empty(), &json!({ "steps": [list_step()] }));
    for edit in [
        json!({ "remove": "list", "turn_on": true }),
        json!({ "move": "list", "before": "list", "accept": 0 }),
        json!({ "rename": "Mine", "on": true }),
        json!({ "when": "by hand", "run": {} }),
        json!({ "schema_version": 1, "id": "art-1", "title": "Mine", "when": "by_hand",
                "steps": [], "limits": {} }),
        json!({ "add": [{ "wait": "1 minute" }], "limits": {} }),
    ] {
        let refused = read_on(&there, &json!({ "edits": [edit] })).unwrap_err();
        assert!(
            refused.reasons[0].contains("has a part Sovra does not know"),
            "{edit}: {refused:?}"
        );
    }
    // A whole call that was put inside "edits" is one all the same.
    let inside = json!({ "edits": {
        "name": "Count", "when": "every day at 9:00", "steps": [{ "wait": "1 minute" }],
    } });
    let beside = json!({
        "name": "Count", "when": "every day at 9:00", "steps": [{ "wait": "1 minute" }],
    });
    assert_eq!(changed(&there, &inside), changed(&there, &beside));
}

#[test]
fn a_step_is_found_by_its_name_in_whichever_form_it_is() {
    let mut there = changed(
        &empty(),
        &json!({ "steps": [
            list_step(),
            { "if": "{list.count}", "is_more_than": 1, "id": "check", "then": [
                { "wait": "1 minute", "id": "pause" }] },
        ] }),
    );
    let Step::If(inside) = &mut there.steps[1] else {
        panic!("an If")
    };
    let until = WaitFor::Until {
        at: Timestamp(1_800_000_000_000),
        at_most_ms: 60_000,
    };
    inside.otherwise.push(Step::Wait(WaitStep {
        id: "until".into(),
        wait: until,
    }));
    let easy = EasyWorkflow::of(&there, &builtin_actions());
    assert_eq!(easy.when, "by hand");
    assert_eq!(easy.step("list"), Some(&easy.steps[0]));
    assert_eq!(
        easy.step("pause"),
        Some(&json!({ "id": "pause", "wait": "1 minute" }))
    );
    // There are no words for a moment on the clock, so it is as it is saved.
    assert_eq!(
        easy.step("until"),
        Some(&json!(there.find(&"until".into())))
    );
    assert_eq!(easy.step("nobody"), None);
}

// ---------------------------------------------------------------------------
// The guide
// ---------------------------------------------------------------------------

/// The examples of the guide in a folder that somebody could have.
fn examples(lines: &[EasyLine]) -> Vec<Json> {
    lines
        .iter()
        .map(|line| {
            let written = line
                .write
                .to_string()
                .replace("/home/somebody", "/home/sam");
            serde_json::from_str(&written).unwrap()
        })
        .collect()
}

#[test]
fn the_examples_are_steps_and_edits_sovra_reads() {
    let guide = easy_guide(&builtin_actions(), &pickable_actions(), None);
    // Everything there is, one after the other, is a workflow.
    let made = changed(&empty(), &json!({ "steps": examples(&guide.steps) }));
    // A question with two ways is saved as two steps.
    assert_eq!(made.steps.len(), guide.steps.len() + 1);
    let of_each: Vec<&str> = made
        .outline()
        .iter()
        .map(|row| match row.step {
            Step::Do(_) => "do",
            Step::AskMeFirst(_) => "ask",
            Step::If(_) => "if",
            Step::Wait(_) => "wait",
            Step::Stop(_) => "stop",
        })
        .collect();
    assert!(
        KINDS.iter().all(|kind| of_each.contains(kind)),
        "{of_each:?}"
    );
    for edit in examples(&guide.edits) {
        assert!(
            changed(&made, &json!({ "edits": [edit] })) != made,
            "{edit}"
        );
    }
}

/// A small AI copies what it is shown, so no folder in an example can be used.
#[test]
fn a_folder_of_an_example_is_refused() {
    let guide = easy_guide(&builtin_actions(), &pickable_actions(), None);
    let with_a_folder: Vec<&EasyLine> = guide
        .steps
        .iter()
        .filter(|line| line.write.to_string().contains("/home"))
        .collect();
    assert!(with_a_folder.len() >= 5, "{with_a_folder:#?}");
    for line in with_a_folder {
        let refused = wrong(&json!([line.write]));
        assert!(refused.why.contains("is the folder of an example"));
    }
}

#[test]
fn every_action_a_person_may_pick_is_in_the_guide_with_its_inputs() {
    let catalogue = builtin_actions();
    let guide = easy_guide(&catalogue, &pickable_actions(), None);
    let actions: Vec<&EasyLine> = guide
        .steps
        .iter()
        .filter(|line| line.write.get("do").is_some())
        .collect();
    // What says something is written the short way.
    let says = |spec: &&crate::workflows::ActionSpec| spec.name.as_str() == "chat.say";
    let say = guide
        .steps
        .iter()
        .find(|line| line.write.get("say").is_some());
    assert_eq!(say.unwrap().write, json!({ "say": "…" }));
    assert_eq!(actions.len() + 1, catalogue.pickable().count());
    for spec in catalogue.pickable().filter(|spec| !says(spec)) {
        let line = actions
            .iter()
            .find(|line| line.write["do"] == json!(spec.name))
            .unwrap_or_else(|| panic!("{}", spec.name.as_str()));
        let note = line.note.as_deref().unwrap_or_default();
        for name in spec.inputs.keys() {
            assert!(
                line.write.get(name).is_some() || note.contains(&format!("\"{name}\"")),
                "{line:?}"
            );
        }
    }
    let line = |action: &str| {
        let found = actions.iter().find(|line| line.write["do"] == action);
        (*found.unwrap()).clone()
    };
    assert_eq!(
        line("files.list"),
        EasyLine {
            to: "List the files in a folder".to_owned(),
            write: json!({ "do": "files.list", "id": "list", "folder": "/home/somebody/letters" }),
            note: Some(
                "Gives {list.count} (a number) and {list.files} (a list). May take \"ending\", \
                 like .pdf."
                    .to_owned()
            ),
        }
    );
    assert_eq!(
        line("files.move").note.unwrap(),
        "May take \"replace\", true or false. With replace true it cannot be undone, so Sovra \
         puts a question for the person before it by itself."
    );
    let one = easy_guide(&catalogue, &pickable_actions(), Some("note"));
    assert!(one.steps.len() < guide.steps.len());
    assert!(one.steps.iter().any(|line| line.write["do"] == "note.save"));
}

/// A token is about four letters of such text. The long guide is some ten
/// times the size.
#[test]
fn the_guide_is_short_enough_for_a_small_ai() {
    let guide = easy_guide(&builtin_actions(), &pickable_actions(), None);
    let whole = serde_json::to_string(&guide).unwrap();
    for (words, most) in [
        (whole, 4_200),
        (guide.words(), 3_300),
        (guide.changes(), 500),
        (guide.can_do(), 700),
    ] {
        assert!(words.len() < most, "{} letters:\n{words}", words.len());
    }
}

/// For a plan it is enough to know what there is. How a step is written would
/// only be repeated to the person.
#[test]
fn a_plan_is_made_from_what_a_workflow_can_do_in_plain_words() {
    let can = easy_guide(&builtin_actions(), &pickable_actions(), None).can_do();
    for said in [
        "- Show a notification",
        "- List the files in a folder",
        "- Ask the person, and go on after a yes",
        "- Go one of two ways, depending on an earlier result",
        "- Wait",
        "- Start by hand, every few minutes or hours, every day",
    ] {
        assert!(can.contains(said), "{said}\n{can}");
    }
    assert!(
        !can.contains(['{', '}']) && !can.contains("files.list"),
        "{can}"
    );
}

/// The schema names what the reader takes: every example fits it, and so does
/// every name in it mean something.
#[test]
fn the_schema_of_a_step_names_what_is_read() {
    let catalogue = builtin_actions();
    let schema = easy_step_schema(&catalogue, &pickable_actions(), &[]);
    let guide = easy_guide(&catalogue, &pickable_actions(), None);
    for line in &guide.steps {
        assert!(jsonschema::is_valid(&schema, &line.write), "{line:?}");
    }
    let parts = schema["properties"].as_object().unwrap();
    for kind in KINDS {
        assert!(parts.contains_key(kind), "{kind}");
    }
    let actions = parts["do"]["enum"].as_array().unwrap();
    assert_eq!(actions.len(), catalogue.pickable().count());
    for spec in catalogue.pickable() {
        assert!(actions.contains(&json!(spec.name)));
        assert!(spec.inputs.keys().all(|name| parts.contains_key(name)));
    }
    for (name, part) in parts {
        assert!(part.get("type").is_some(), "{name}: {part}");
    }
    assert!(
        schema.to_string().len() < 2_400,
        "{}",
        schema.to_string().len()
    );
}

// ---------------------------------------------------------------------------
// The steps of a workflow, written again as they are to be
// ---------------------------------------------------------------------------

fn counts() -> Definition {
    changed(
        &empty(),
        &json!({ "name": "Count my invoices", "steps": [
            list_step(),
            { "do": "notify.show", "id": "tell", "title": "Invoices", "text": "{list.count}" },
        ]}),
    )
}

/// The workflow a call makes out of `workflow` when its steps are all of them.
#[track_caller]
fn rewritten(workflow: &Definition, call: &Json) -> Definition {
    let edits = read_as(workflow, call, true).unwrap_or_else(|refused| panic!("{refused:#?}"));
    apply_edits(workflow, &edits, &builtin_actions())
        .unwrap_or_else(|refusal| panic!("{refusal:?}"))
        .definition
}

/// The steps of `counts` as the helper reads them.
fn written_steps(workflow: &Definition) -> Vec<Json> {
    EasyWorkflow::of(workflow, &builtin_actions()).steps
}

#[test]
fn steps_that_are_written_again_are_the_workflow_as_it_is_to_be() {
    let was = counts();
    let [list, tell] = written_steps(&was).try_into().unwrap();
    let paid = json!({ "do": "files.list", "id": "paid", "folder": "/home/sam/Paid" });
    let ask = json!({ "ask": "There are {list.count}. Is that right?" });
    let note = json!({ "do": "note.save", "title": "Invoices", "text": "{list.count}" });

    // One more between the two, one more at the end, and one in place of another.
    let made = rewritten(&was, &json!({ "steps": [list, paid, tell] }));
    assert_eq!(ids(&made), ["list", "paid", "tell"]);
    assert_eq!(made.steps[2], was.steps[1], "what stays is as it was");
    assert_eq!(
        ids(&rewritten(&was, &json!({ "steps": [list, ask, tell] }))),
        ["list", "ask", "tell"]
    );
    let made = rewritten(&was, &json!({ "steps": [list, note] }));
    assert_eq!(ids(&made), ["list", "save"]);

    // Only its name says that a step stays.
    let made = rewritten(
        &was,
        &json!({ "steps": [{ "id": "list" }, paid, { "id": "tell" }] }),
    );
    assert_eq!(ids(&made), ["list", "paid", "tell"]);

    // A part of one is different, another order, and one that goes into an If.
    let mut louder = tell.clone();
    louder["title"] = json!("Look");
    let asked = json!({ "steps": [list, louder] });
    assert_eq!(
        read_as(&was, &asked, true).unwrap(),
        vec![Edit::SetInput {
            step: StepId::from("tell"),
            input: "title".into(),
            give: text("Look"),
        }]
    );
    let first = json!({ "do": "chat.say", "id": "hello", "text": "Good morning." });
    let made = rewritten(&was, &json!({ "steps": [first, list, tell] }));
    assert_eq!(ids(&made), ["hello", "list", "tell"]);
    let made = rewritten(
        &made,
        &json!({ "steps": [{ "id": "list" }, { "id": "hello" }, tell] }),
    );
    assert_eq!(ids(&made), ["list", "hello", "tell"]);
    let made = rewritten(
        &was,
        &json!({ "steps": [list, { "if": "{list.count}", "is_more_than": 10, "then": [tell] }] }),
    );
    assert_eq!(ids(&made), ["list", "check", "tell"]);
    // And out of it again.
    let made = rewritten(&made, &json!({ "steps": [list, tell] }));
    assert_eq!(made.steps, was.steps);
}

/// Seen with a small AI: asked for one step more, it wrote the whole workflow again with
/// names of its own, and every step was in it twice.
#[test]
fn steps_that_are_written_again_under_other_names_are_still_those_steps() {
    let was = counts();
    let mine = json!({ "do": "files.list", "id": "list_mine", "folder": "/home/sam/Invoices" });
    let paid = json!({ "do": "files.list", "id": "list_paid", "folder": "/home/sam/Paid" });
    let both = json!({ "do": "notify.show", "id": "both", "title": "Both",
        "text": "{list_mine.count} and { list_mine.count} and {list_paid.count}" });
    let made = rewritten(&was, &json!({ "steps": [mine, paid, both] }));
    assert_eq!(ids(&made), ["list", "list_paid", "both"]);
    assert_eq!(made.steps[0], was.steps[0]);
    let Step::Do(both) = &made.steps[2] else {
        panic!("a notification");
    };
    assert_eq!(
        json!(both.inputs["text"])
            .to_string()
            .matches("\"list\"")
            .count(),
        2,
        "what it gives is used under its own name: {both:?}"
    );

    // Everything as it was but for the names, and one more.
    let tell = json!({ "do": "notify.show", "id": "say_it", "title": "Invoices",
        "text": "{list_mine.count}" });
    let made = rewritten(&was, &json!({ "steps": [mine, paid, tell] }));
    assert_eq!(ids(&made), ["list", "list_paid", "tell"]);
    assert_eq!(made.steps[2], was.steps[1]);

    // So they are from a helper that was not told to write all of them.
    let made = changed(&was, &json!({ "steps": [mine, tell, paid] }));
    assert_eq!(ids(&made), ["list", "tell", "list_paid"]);
    let refused = read_on(&was, &json!({ "steps": [mine, paid] })).unwrap_err();
    assert!(
        refused.reasons[0].contains("\"list\" once more, which is in the workflow already"),
        "{refused:?}"
    );
    // One step alone says nothing about the others.
    let made = rewritten(&was, &json!({ "steps": [mine] }));
    assert_eq!(ids(&made), ["list", "tell", "list_mine"]);
}

/// Seen with a small AI: it put the new step first, and wrote what a step gives with a
/// space on both sides. It was refused for a step that "is there already", twice.
#[test]
fn a_new_step_may_come_first_when_every_step_is_written_again() {
    let was = counts();
    let paid = json!({ "do": "files.list", "id": "list_paid", "folder": "/home/sam/Paid" });
    let mine = json!({ "do": "files.list", "id": "list_mine", "folder": "/home/sam/Invoices" });
    let tell_paid = json!({ "do": "notify.show", "id": "tell_paid", "title": "Paid",
        "text": "{ list_paid.count }" });
    let tell_mine = json!({ "do": "notify.show", "id": "tell_mine", "title": "Invoices",
        "text": "{ list_mine.count }" });
    let whole = json!({ "steps": [paid, mine, tell_paid, tell_mine] });
    let made = rewritten(&was, &whole);
    assert_eq!(ids(&made), ["list_paid", "list", "tell_paid", "tell"]);
    assert_eq!(
        [&made.steps[1], &made.steps[3]],
        [&was.steps[0], &was.steps[1]]
    );
    assert_eq!(steps_twice(&was, &made), []);

    // With one of the two missing, or from a helper that was not told that its steps are
    // all of them, the same step may be meant once more. The person is asked.
    let part = json!({ "steps": [paid, mine, tell_paid] });
    let twice = steps_twice(&was, &rewritten(&was, &part));
    assert_eq!(twice.len(), 1, "{twice:?}");
    let twice = steps_twice(&was, &changed(&was, &whole));
    assert_eq!(twice.len(), 2, "{twice:?}");
}

/// Seen with `qwen3-coder:30b`: it sent the same steps after they were made, with no name
/// for the ones inside the If, was told that a step is there "once more", and tried three
/// more calls.
#[test]
fn the_same_steps_once_more_are_told_to_be_there_already() {
    let steps = json!([
        list_step(),
        { "if": "{list.count}", "is_more_than": 3,
            "then": [{ "do": "chat.say", "text": "Many." }],
            "otherwise": [{ "stop": "Only a few." }] },
    ]);
    let was = changed(&empty(), &json!({ "steps": steps }));
    for all in [true, false] {
        let refused = read_as(&was, &json!({ "steps": steps }), all).unwrap_err();
        assert!(
            refused.reasons[0].contains("is in the workflow already, as it is written here"),
            "{refused:?}"
        );
    }
    // With another step inside the If, that step is what changes.
    let mut other = steps;
    other[1]["then"][0]["text"] = json!("A lot.");
    let made = rewritten(&was, &json!({ "steps": other }));
    assert_eq!(made.steps.len(), 2);
    assert_ne!(made.steps[1], was.steps[1]);
    assert_eq!(made.steps[0], was.steps[0]);
}

/// "What is left out is taken out" is said where a change is asked for, and it
/// holds for a call about the steps. A call for something else that copies half of them is
/// asked what it means.
#[test]
fn steps_that_are_only_half_copied_are_not_taken_for_a_removal() {
    let was = counts();
    let [list, tell] = written_steps(&was).try_into().unwrap();
    assert_eq!(ids(&rewritten(&was, &json!({ "steps": [list] }))), ["list"]);
    let refused = read_as(
        &was,
        &json!({ "when": "every Monday at 10:00", "steps": [list] }),
        true,
    )
    .unwrap_err();
    assert_eq!(
        refused.reasons,
        [
            "\"steps\" leaves out \"tell\". To take it out, send {\"remove\":\"tell\"} in \
          \"edits\". To keep everything as it is, leave \"steps\" out of the call."
        ]
    );
    // Seen with a small AI: it sent the start along as it was, was refused three times
    // and took nothing out. What is as it was does not say what the call is for.
    let monday = changed(&was, &json!({ "when": "every Monday at 10:00" }));
    let call = json!({ "name": "Count my invoices", "when": "every Monday at 10:00",
        "steps": [list] });
    assert_eq!(ids(&rewritten(&monday, &call)), ["list"]);
    // Copied whole, they change nothing beside it.
    let edits = read_as(
        &was,
        &json!({ "when": "every Monday at 10:00", "steps": [list, tell] }),
        true,
    )
    .unwrap();
    assert!(
        matches!(edits.as_slice(), [Edit::SetWhen { .. }]),
        "{edits:?}"
    );
    // A helper that was not told that its steps are all of them takes none out so.
    let paid = json!({ "do": "files.list", "id": "paid", "folder": "/home/sam/Paid" });
    let refused = read_on(&was, &json!({ "steps": [list, paid] })).unwrap_err();
    assert!(
        refused.reasons[0].contains("\"list\" once more, which is in the workflow already"),
        "{refused:?}"
    );
    let made = changed(&was, &json!({ "steps": [list, tell, paid] }));
    assert_eq!(
        ids(&made),
        ["list", "tell", "paid"],
        "and copies are no harm"
    );
    // The same step once more at the end is one more step.
    let mut again = tell;
    again.as_object_mut().unwrap().remove("id");
    let made = changed(&was, &json!({ "steps": [again] }));
    assert_eq!(ids(&made), ["list", "tell", "show"]);
}

/// A step that only has the name of one that is there says nothing about the
/// others, and none is taken out for it.
#[test]
fn a_new_step_is_never_the_whole_workflow() {
    let was = counts();
    let paid = json!({ "do": "files.list", "id": "paid", "folder": "/home/sam/Paid" });
    let made = changed(&was, &json!({ "steps": [paid], "before": "tell" }));
    assert_eq!(ids(&made), ["list", "paid", "tell"]);
    let taken = json!({ "do": "files.list", "id": "list", "folder": "/home/sam/Paid" });
    let refused = read_on(&was, &json!({ "steps": [taken] })).unwrap_err();
    assert!(
        refused.reasons[0].contains("already in the workflow"),
        "{refused:?}"
    );
}

/// Seen with a small AI: a sum in braces. Sovra shows both numbers, and says that it
/// adds nothing up.
#[test]
fn a_sum_in_a_text_is_shown_as_its_parts() {
    let paid = json!({ "do": "files.list", "id": "paid", "folder": "/home/sam/Paid" });
    let tell = json!({ "do": "chat.say", "text": "In all {list.count + paid.count} files." });
    let refused = read_on(&empty(), &json!({ "steps": [list_step(), paid, tell] })).unwrap_err();
    assert!(
        refused.reasons[0].contains(
            "has {list.count + paid.count}, and Sovra works nothing out in a text. Name each \
             result by itself, like \"{list.count} and {paid.count}\"."
        ),
        "{refused:?}"
    );
    assert_eq!(
        refused.wrong[0].write.as_ref().unwrap()["say"],
        "In all {list.count} and {paid.count} files."
    );
    // Part of a name is no minus.
    let dashed = json!({ "do": "files.list", "id": "to-pay", "folder": "/home/sam/Pay" });
    let tell = json!({ "do": "chat.say", "text": "{to-pay.count}" });
    assert_eq!(steps(&json!([dashed, tell])).len(), 2);
}

#[test]
fn what_an_if_asks_can_be_written_as_a_program_does() {
    let read = json!({
        "do": "files.read_text", "id": "read", "file": "list.txt", "folder": "/home/sam/shopping"
    });
    for asks in [
        "{read.text}.includes('milk')",
        "{read.text}.contains(\"milk\")",
    ] {
        let looks = json!({ "if": asks, "then": [{ "do": "chat.say", "text": "Milk." }] });
        let made = steps(&json!([read, looks]));
        let Step::If(step) = &made[1] else {
            panic!("{made:?}");
        };
        assert_eq!(
            step.test,
            Comparison::Contains {
                value: text("milk")
            },
            "{asks}"
        );
    }
    let looks = json!({ "if": "{read.text}.startsWith('milk')", "then": [{ "stop": "Milk." }] });
    assert!(read_on(&empty(), &json!({ "steps": [read, looks] })).is_err());
}

/// The replies of `qwen2.5-coder:7b` to "Ask me if the number is right before it shows the
/// notification.", and what is near to them.
#[test]
fn one_step_and_nothing_around_it_is_told_from_a_call() {
    for step in [
        "{\"ask\":\"Is the number of invoices correct?\"}",
        "```json\n{\"do\":\"chat.say\",\"text\":\"Hello!\"}\n```",
        " {\"wait\":\"10 minutes\"} ",
    ] {
        assert!(is_one_step(step), "{step}");
    }
    for other in [
        "",
        "Is the number of invoices correct?",
        "Sure. {\"ask\":\"Is the number right?\"}",
        "[{\"ask\":\"Is the number right?\"}]",
        "{\"steps\":[{\"ask\":\"Is the number right?\"}]}",
        "{\"name\":\"workflow_edit\",\"arguments\":{\"when\":\"by hand\"}}",
    ] {
        assert!(!is_one_step(other), "{other}");
    }
}

/// Seen with `qwen3-coder:30b`: asked to change one title, it wrote every step again and
/// gave the question an action as well. The whole change was turned down for that.
#[test]
fn a_question_that_also_says_it_speaks_in_the_chat_is_a_question() {
    let question = json!({ "ask": "There are {list.count} files. Is that right?", "id": "ask" });
    let tell = json!({ "do": "notify.show", "id": "tell", "title": "Invoices",
        "text": "{list.count}" });
    let was = changed(&empty(), &json!({ "steps": [list_step(), question, tell] }));
    let mut asks = question;
    asks["do"] = json!("chat.say");
    let mut titled = tell;
    titled["title"] = json!("Look at your invoices");
    let made = rewritten(&was, &json!({ "steps": [list_step(), asks, titled] }));
    assert_eq!(made.steps[..2], was.steps[..2]);
    assert_ne!(made.steps[2], was.steps[2]);
    // With something to say as well, they are two steps, and which comes first is not said.
    asks["text"] = json!("I counted them.");
    let refused =
        read_as(&was, &json!({ "steps": [list_step(), asks, titled] }), true).unwrap_err();
    assert!(
        refused.reasons[0].contains("2 things at once"),
        "{refused:?}"
    );
}

#[test]
fn a_list_of_no_steps_takes_out_every_one_only_when_it_is_the_whole_workflow() {
    let full = changed(
        &empty(),
        &json!({ "steps": [
            { "do": "files.list", "id": "list", "folder": if cfg!(windows) { "C:\\In" } else { "/home/sam/In" } },
            { "do": "chat.say", "id": "say", "text": "{list.count}" },
        ] }),
    );
    let none = json!({ "steps": [] });
    let edits = read_as(&full, &none, true).unwrap();
    let left = apply_edits(&full, &edits, &builtin_actions()).unwrap();
    assert_eq!(left.definition.steps, Vec::new());
    // Told apart from a call that says nothing, and from one that is about another thing.
    assert!(read_as(&full, &none, false).is_err());
    assert!(read_as(&full, &json!({}), true).is_err());
    let named = read_as(&full, &json!({ "name": "Count", "steps": [] }), true).unwrap();
    assert!(
        matches!(named.as_slice(), [Edit::Rename { .. }]),
        "{named:?}"
    );
}
