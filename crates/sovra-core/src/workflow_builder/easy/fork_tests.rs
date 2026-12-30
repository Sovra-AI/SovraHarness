//! A question with a way for a yes and one for a no, and one the person answers in their
//! own words.

use serde_json::json;

use super::*;
use crate::workflows::{
    AskKind, AskStep, Comparison, DoStep, FieldKind, FormField, IfStep, Input, Reference, Step,
    Template, Value, WorkflowId, builtin_actions,
};

fn empty() -> Definition {
    Definition::draft(WorkflowId::from("art-1-0"), "Hello")
}

fn read_told(workflow: &Definition, call: &Json, told: &str) -> Result<EditsAsked, Refused> {
    edits_asked(
        &ChangeAsked::of(call.as_object().unwrap()),
        &On {
            workflow,
            catalogue: &builtin_actions(),
            now: Timestamp(1_800_000_000_000),
            zone: &LocalZone::utc(),
            steps_are_all: false,
            told: Some(told),
        },
    )
}

/// What `call` makes of `workflow`, when the person wrote `told`.
#[track_caller]
fn made(workflow: &Definition, call: &Json, told: &str) -> Definition {
    let read = read_told(workflow, call, told).unwrap_or_else(|refused| panic!("{refused:#?}"));
    let made = apply_edits(workflow, &read.edits, &builtin_actions()).expect("the desk takes it");
    assert_eq!(made.report.errors().count(), 0, "{:#?}", made.report);
    made.definition
}

#[track_caller]
fn steps(steps: &Json) -> Vec<Step> {
    made(&empty(), &json!({ "steps": steps }), "").steps
}

fn easy(workflow: &Definition) -> Vec<Json> {
    EasyWorkflow::of(workflow, &builtin_actions()).steps
}

/// "say", "ask(Yes/No)", "if[…][…]" and so on.
fn shape(steps: &[Step]) -> String {
    let all: Vec<String> = steps
        .iter()
        .map(|step| match step {
            Step::Do(step) => step.action.as_str().to_owned(),
            Step::AskMeFirst(asks) => match &asks.answer {
                AskKind::Approval => "ask".to_owned(),
                AskKind::Choice { options } => format!("ask({})", options.join("/")),
                AskKind::Form { fields } => format!("ask({})", fields[0].name),
            },
            Step::If(way) => format!("if[{}][{}]", shape(&way.then), shape(&way.otherwise)),
            Step::Wait(_) => "wait".to_owned(),
            Step::Stop(_) => "stop".to_owned(),
        })
        .collect();
    all.join(" ")
}

fn say(words: &str) -> Json {
    json!({ "do": "chat.say", "text": words })
}

/// The workflow a real person asked for in two messages.
fn okay() -> Json {
    json!([
        say("Hello"),
        { "ask": "Are you okay?", "yes": [
            say("Good!"),
            { "ask": "Why?", "id": "why", "answer": "text" },
            { "do": "ai.answer", "id": "more", "question": "Say more about this.",
              "text": "{why.answer}" },
            say("{more.answer}"),
        ] },
    ])
}

/// The shape the picture of a workflow draws as one question with a fork.
#[test]
fn a_question_with_a_way_for_a_yes_is_a_choice_and_the_if_right_after_it() {
    let read = steps(&okay());
    let [_, Step::AskMeFirst(asks), Step::If(way)] = read.as_slice() else {
        panic!("{read:#?}")
    };
    assert_eq!(
        asks.answer,
        AskKind::Choice {
            options: vec!["Yes".to_owned(), "No".to_owned()]
        }
    );
    assert_eq!(way.left, Reference::new(asks.id.as_str(), ["choice"]));
    assert_eq!(
        way.test,
        Comparison::Equals {
            value: Input::Value(Value::text("Yes"))
        }
    );
    assert_eq!(shape(&way.then), "chat.say ask(answer) ai.answer chat.say");
    assert_eq!(way.otherwise, []);
    let Step::AskMeFirst(why) = &way.then[1] else {
        panic!("a question")
    };
    assert_eq!(
        why.answer,
        AskKind::Form {
            fields: vec![FormField {
                name: "answer".to_owned(),
                label: "Your answer".to_owned(),
                kind: FieldKind::Text,
            }]
        }
    );
    let Step::Do(DoStep { inputs, .. }) = &way.then[2] else {
        panic!("the AI")
    };
    assert_eq!(
        inputs["text"],
        Input::From(Reference::new("why", ["answer"]))
    );
}

#[test]
fn both_ways_are_read_under_the_words_a_helper_has_for_them() {
    let (good, bad) = (json!([say("Good!")]), json!([say("Oh no.")]));
    let asks = "Are you okay?";
    let wanted = steps(&json!([{ "ask": asks, "yes": good, "no": bad }]));
    assert_eq!(shape(&wanted), "ask(Yes/No) if[chat.say][chat.say]");
    for written in [
        json!([{ "ask": asks, "yes": say("Good!"), "no": say("Oh no.") }]),
        json!([{ "ask": asks, "then": good, "otherwise": bad }]),
        json!([{ "ask": asks, "if_yes": good, "if_no": bad }]),
        json!([{ "ask": asks, "Yes": good, "No": bad }]),
        json!([{ "ask": asks, "choices": ["Yes", "No"], "yes": good, "no": bad }]),
        json!([{ "ask": asks, "answer": "yes or no", "yes": good, "no": bad }]),
        json!([{ "do": "ask", "question": asks, "yes": good, "no": bad }]),
        json!([{ "ask": asks, "yes": good }, { "no": bad }]),
        // Asked with a step of its own.
        json!([{ "ask": asks }, { "if": "{ask.approved}", "then": good, "otherwise": bad }]),
        json!([{ "ask": asks, "choices": ["Yes", "No"] },
               { "if": "{ask.choice}", "equals": "yes", "then": good, "otherwise": bad }]),
        json!([{ "ask": asks }, { "if": "{ask}", "equals": "no", "then": bad, "otherwise": good }]),
        json!([{ "ask": asks }, { "if": "{ask}", "equals": "yes", "then": good },
               { "if": "{ask}", "equals": "no", "then": bad }]),
        json!([{ "ask": asks, "yes": good }, { "if": "{ask}", "equals": "no", "then": bad }]),
    ] {
        assert_eq!(steps(&written), wanted, "{written}");
    }
    // What comes after them comes after both.
    let read = steps(&json!([{ "ask": asks, "yes": good, "no": bad }, say("Bye.")]));
    assert_eq!(shape(&read), "ask(Yes/No) if[chat.say][chat.say] chat.say");
    // No way at all is a question that lets the workflow go on.
    let read = steps(&json!([{ "ask": asks, "yes": [], "no": [] }, say("Bye.")]));
    assert_eq!(shape(&read), "ask chat.say");
}

/// After a yes-or-no question a small AI asks for the yes once more. That is left out,
/// unless the person said themselves what comes after a yes.
#[test]
fn an_if_for_the_yes_is_kept_when_the_person_asked_for_one() {
    let written = json!({ "steps": [
        { "ask": "Are you okay?" },
        { "if": "{ask.approved}", "id": "check", "then": [say("Good!")] },
    ] });
    let plain = json!({ "steps": [
        { "ask": "Are you okay?" },
        { "if": "{ask.approved}", "equals": true, "then": [say("Good!")] },
    ] });
    let told = "ask if I'm okay, then if yes say good";
    for call in [&written, &plain] {
        let read = made(&empty(), call, told);
        assert_eq!(shape(&read.steps), "ask(Yes/No) if[chat.say][]", "{call}");
    }
    let read = made(&empty(), &plain, "ask if I'm okay and say good");
    assert_eq!(shape(&read.steps), "ask chat.say");
}

/// A no that ends the workflow, written first: the rest comes after a yes.
#[test]
fn what_comes_after_a_no_that_ends_it_comes_after_the_yes() {
    let read = steps(&json!([
        { "ask": "Are you okay?" },
        { "if": "{ask}", "equals": "no", "then": [say("Rest well."), { "stop": "Bye." }] },
        say("Good!"),
        say("Go on."),
    ]));
    assert_eq!(
        shape(&read),
        "ask(Yes/No) if[chat.say chat.say][chat.say stop]"
    );
}

/// A step that cannot be put back has a question of its own right before it, and the
/// person is not asked twice.
#[test]
fn a_question_before_a_step_that_needs_one_stays_the_only_one() {
    let moves = json!({ "do": "files.move", "from": "/home/sam/In", "into": "/home/sam/Out",
                        "file": "a.txt", "replace": true });
    for written in [
        json!([{ "ask": "Move it?", "yes": [moves] }]),
        json!([{ "ask": "Move it?" }, { "if": "{ask}", "equals": "yes", "then": [moves] }]),
    ] {
        let call = json!({ "steps": written });
        let read = made(&empty(), &call, "ask me, and if yes move a.txt to Out");
        assert_eq!(shape(&read.steps), "ask files.move", "{written}");
    }
    // With something to do after a no there are two ways, and the question stays right
    // before the step.
    let call = json!({ "steps": [{ "ask": "Move it?", "yes": [moves], "no": [say("Left.")] }] });
    let read = made(&empty(), &call, "");
    assert_eq!(
        shape(&read.steps),
        "ask(Yes/No) if[ask files.move][chat.say]"
    );
}

#[test]
fn an_answer_in_own_words_is_read_and_used_by_the_name_of_its_question() {
    let used = json!({ "do": "note.save", "title": "Lunch", "text": "{lunch}" });
    let wanted = steps(&json!([
        { "ask": "What did you have for lunch?", "id": "lunch", "answer": "text" }, used
    ]));
    assert_eq!(shape(&wanted), "ask(answer) note.save");
    for answer in [
        json!({ "answer": "own words" }),
        json!({ "answer": "Free text" }),
        json!({ "type": "text" }),
        json!({ "details": [{ "name": "answer", "label": "Your answer", "kind": "text" }] }),
    ] {
        let mut asks = json!({ "ask": "What did you have for lunch?", "id": "lunch" });
        for (name, value) in answer.as_object().unwrap() {
            asks[name] = value.clone();
        }
        assert_eq!(steps(&json!([asks, used])), wanted, "{answer}");
    }
    // One box is the answer whatever its name is.
    for named in [
        "{lunch}",
        "{lunch.answer}",
        "{lunch.response}",
        "{lunch.what_you_had}",
    ] {
        let read = steps(&json!([
            { "ask": "What did you have for lunch?", "id": "lunch", "details": ["What you had"] },
            { "do": "note.save", "title": "Lunch", "text": named },
        ]));
        let Step::Do(save) = &read[1] else {
            panic!("a Do step")
        };
        assert_eq!(
            save.inputs["text"],
            Input::From(Reference::new("lunch", ["what_you_had"])),
            "{named}"
        );
    }
    // A number stays one.
    let read = steps(&json!([
        { "ask": "How much?", "id": "much", "answer": "number" },
        { "if": "{much}", "is_more_than": 3, "then": [say("Much.")] },
    ]));
    assert_eq!(shape(&read), "ask(answer) if[chat.say][]");
}

/// An answer in own words leads one way only, so what stands under its "yes" is what is
/// done once it is there. It was refused with a call that asks for a yes or a no instead,
/// and a real model never found its way out of that.
#[test]
fn what_stands_under_the_yes_of_an_answer_in_own_words_comes_after_it() {
    let save = json!({ "do": "note.save", "title": "Today's meal", "text": "{ate.answer}" });
    let eaten = |under: Json| json!([{ "ask": "Have you eaten today?", "yes": under, "no": [say("Eat something.")] }]);
    let asks = json!({ "ask": "What did you eat?", "id": "ate", "answer": "text" });
    let mut with_yes = asks.clone();
    with_yes["yes"] = json!([save]);
    let read = steps(&eaten(json!([with_yes, say("Thank you.")])));
    assert_eq!(
        shape(&read),
        "ask(Yes/No) if[ask(answer) note.save chat.say][chat.say]"
    );
    assert_eq!(read, steps(&eaten(json!([asks, save, say("Thank you.")]))));
    // What is wrong in it is told where it stands.
    let mut wrong = asks;
    wrong["yes"] = json!([{ "do": "nothing.here" }]);
    let call = json!({ "steps": [wrong] });
    let refused = read_told(&empty(), &call, "").unwrap_err();
    assert_eq!(refused.wrong[0].at, "Step 1 under \"yes\" of step 1");
}

/// A no written in every way there is one is still one no. It was saved as an approval,
/// which a no ends, with a way for the no after it that could never be taken.
#[test]
fn a_no_that_is_written_several_ways_is_one_no() {
    let asked = |test: &str, value: Json| {
        let mut way = json!({
            "if": "{ask.answer}", "then": [say("Eat something.")], "otherwise": [say("Good!")]
        });
        way[test] = value;
        steps(&json!([{ "ask": "Have you eaten today?" }, way]))
    };
    let wanted = asked("equals", json!("no"));
    assert_eq!(shape(&wanted), "ask(Yes/No) if[chat.say][chat.say]");
    assert_eq!(asked("is_one_of", json!(["no", "No", "NO"])), wanted);
    assert_eq!(asked("is_one_of", json!([false])), wanted);
    // Refused, qwen3-coder:30b sent the same call four times more.
    assert_eq!(asked("is_one_of", json!(["no", "n"])), wanted);
    let yes = asked("equals", json!("yes"));
    assert_eq!(asked("is_one_of", json!(["yes", "y"])), yes);
    // Sent by it too, and saved as an approval: a no ended the workflow at the question,
    // and nobody was told to eat.
    let around = json!([
        { "ask": "Have you eaten today?" },
        { "if": "{ask.answer}", "is_empty": true, "then": [say("Please answer.")],
          "otherwise": [{ "if": "{ask.answer}", "equals": "no",
                          "then": [say("Eat something.")], "otherwise": [say("Good!")] }] },
    ]);
    assert_eq!(steps(&around), wanted);
}

#[test]
fn a_question_that_mixes_its_answers_is_told_what_to_write() {
    let wrong = |step: Json| {
        let call = json!({ "steps": [step] });
        let refused = read_told(&empty(), &call, "").unwrap_err();
        assert_eq!(refused.wrong.len(), 1, "{refused:#?}");
        refused.wrong[0].clone()
    };
    let told = wrong(json!({ "ask": "Why?", "answer": "text", "no": [say("Oh.")] }));
    assert!(told.why.contains("not answered with yes or no"), "{told:?}");
    assert_eq!(
        told.write.unwrap(),
        json!({ "ask": "Why?", "no": [{ "say": "Oh." }] })
    );
    let told = wrong(json!({ "ask": "Why?", "answer": "because" }));
    assert_eq!(
        told.write.unwrap(),
        json!({ "ask": "Why?", "answer": "text" })
    );
    // A mistake in the question is told with all of it.
    let told = wrong(json!({ "ask": "Okay?", "within": "soon", "yes": [say("Good!")] }));
    assert_eq!(
        told.write.unwrap(),
        json!({ "ask": "Okay?", "within": "1 hour", "yes": [{ "say": "Good!" }] })
    );
    // And one in a step under it stands where it is.
    let told = wrong(json!({ "ask": "Okay?", "yes": [say("Good!"), { "do": "nothing.here" }] }));
    assert_eq!(told.at, "Step 2 under \"yes\" of step 1");
}

/// The answer is compared as the person is offered it.
#[test]
fn an_answer_is_compared_with_the_capitals_it_is_offered_with() {
    let read = steps(&json!([
        { "ask": "Where are you?", "id": "where", "choices": ["Home", "Work"] },
        say("Fine."),
        { "if": "{where}", "equals": "home", "then": [say("Rest.")] },
    ]));
    let Step::If(IfStep { test, .. }) = &read[2] else {
        panic!("an If")
    };
    assert_eq!(
        *test,
        Comparison::Equals {
            value: Input::Value(Value::text("Home"))
        }
    );
}

// ---------------------------------------------------------------------------
// There and back, and changes
// ---------------------------------------------------------------------------

#[test]
fn both_shapes_are_written_the_way_they_are_read() {
    let there = made(&empty(), &json!({ "steps": okay() }), "");
    let written = easy(&there);
    assert_eq!(written.len(), 2);
    let asks = &written[1];
    assert_eq!(asks["ask"], "Are you okay?");
    assert_eq!(asks["yes"][1]["answer"], "text");
    for part in ["choices", "no", "paths"] {
        assert!(asks.get(part).is_none(), "{part}: {asks}");
    }
    assert_eq!(steps(&json!(written)), there.steps);
    // Both steps are found by their names.
    let shown = EasyWorkflow::of(&there, &builtin_actions());
    for step in &there.steps[1..] {
        assert_eq!(shown.step(step.id().as_str()), Some(asks));
    }
    assert_eq!(shown.step("why"), Some(&asks["yes"][1]));
}

/// A person who puts the two together by hand gives the If any name.
#[test]
fn the_if_of_a_question_keeps_its_name() {
    let mut there = made(&empty(), &json!({ "steps": okay() }), "");
    let Step::If(way) = &mut there.steps[2] else {
        panic!("an If")
    };
    way.id = "check-7".into();
    let written = easy(&there);
    assert_eq!(written[1]["paths"], "check-7");
    assert_eq!(steps(&json!(written)), there.steps);
    // A helper that leaves the name out, or changes one part, does not make another.
    let mut again = json!(written);
    again[1].as_object_mut().unwrap().remove("paths");
    again[1]["ask"] = json!("Are you well?");
    let now = made(&there, &json!({ "steps": again }), "");
    assert_eq!(now.steps[2].id().as_str(), "check-7");
    let now = made(
        &there,
        &json!({ "edits": [{ "change": "ask", "ask": "Are you well?" }] }),
        "",
    );
    assert_eq!(now.steps[2], there.steps[2]);
}

#[test]
fn a_question_and_its_ways_are_changed_moved_and_taken_out_as_one_step() {
    let there = made(
        &empty(),
        &json!({ "steps": [
            say("Hello"),
            { "ask": "Are you okay?", "yes": [say("Good!")] },
            { "do": "chat.say", "id": "bye", "text": "Bye." },
        ] }),
        "",
    );
    let after = |edit: Json| shape(&made(&there, &json!({ "edits": [edit] }), "").steps);
    assert_eq!(
        after(json!({ "change": "ask", "no": [say("Oh no.")] })),
        "chat.say ask(Yes/No) if[chat.say][chat.say] chat.say"
    );
    assert_eq!(
        after(json!({ "move": "ask", "after": "bye" })),
        "chat.say chat.say ask(Yes/No) if[chat.say][]"
    );
    assert_eq!(
        after(json!({ "move": "bye", "before": "ask" })),
        "chat.say chat.say ask(Yes/No) if[chat.say][]"
    );
    assert_eq!(after(json!({ "remove": "ask" })), "chat.say chat.say");
    assert_eq!(
        after(json!({ "change": "ask", "yes": null, "answer": "text" })),
        "chat.say ask(answer) chat.say"
    );
    let added = made(
        &there,
        &json!({ "steps": [{ "wait": "1 minute" }], "after": "ask" }),
        "",
    );
    assert_eq!(
        shape(&added.steps),
        "chat.say ask(Yes/No) if[chat.say][] wait chat.say"
    );
}

/// A no to a question ended the workflow, so what came after it came after a yes.
#[test]
fn a_question_that_gets_a_way_for_a_no_keeps_what_comes_after_the_yes() {
    let there = made(
        &empty(),
        &json!({ "steps": [{ "ask": "Are you okay?" }, say("Good!"), say("Bye.")] }),
        "",
    );
    assert_eq!(shape(&there.steps), "ask chat.say chat.say");
    let now = made(
        &there,
        &json!({ "edits": [{ "change": "ask", "no": [say("Oh no.")] }] }),
        "",
    );
    assert_eq!(
        shape(&now.steps),
        "ask(Yes/No) if[chat.say chat.say][chat.say]"
    );
}

/// The person's own workflow of a question and an If that looks at its yes is written
/// again as it is.
#[test]
fn steps_that_are_there_are_not_made_into_others() {
    let mut there = made(
        &empty(),
        &json!({ "steps": [
            { "ask": "Is that right?" },
            { "wait": "1 minute", "id": "pause" },
        ] }),
        "",
    );
    let Step::AskMeFirst(AskStep { id, question, .. }) = &there.steps[0] else {
        panic!("a question")
    };
    assert_eq!(*question, Template::plain("Is that right?"));
    there.steps[1] = Step::If(IfStep {
        id: "look".into(),
        left: Reference::new(id.as_str(), ["approved"]),
        test: Comparison::Equals {
            value: Input::Value(Value::YesNo(true)),
        },
        then: vec![there.steps[1].clone()],
        otherwise: Vec::new(),
    });
    let mut again = json!(easy(&there));
    again
        .as_array_mut()
        .unwrap()
        .push(json!({ "do": "chat.say", "text": "Bye." }));
    let now = made(
        &there,
        &json!({ "steps": again }),
        "if yes wait, and then say bye",
    );
    assert_eq!(now.steps[..2], there.steps);
}
