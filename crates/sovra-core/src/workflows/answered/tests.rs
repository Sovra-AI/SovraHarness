use super::*;
use crate::workflows::builtin_actions;
use crate::workflows::connected::{connected_name, tests::services, with_connected};
use crate::workflows::definition::{
    FieldKind, FormField, Input, OnExpiry, Part, Reference, Template, Value, Who, WorkflowId,
};
use crate::workflows::effects::ActionName;

fn catalogue() -> ActionCatalogue {
    with_connected(builtin_actions(), &services())
}

fn asks(answer: AskKind) -> Step {
    Step::AskMeFirst(AskStep {
        id: "ask".into(),
        question: Template::plain("What is it about?"),
        who: vec![Who::Me],
        answer,
        expires_after_ms: 60_000,
        on_expiry: OnExpiry::Refuse,
    })
}

fn boxes(labels: &[(&str, &str)]) -> AskKind {
    let boxes = labels.iter().map(|(name, label)| FormField {
        name: (*name).to_owned(),
        label: (*label).to_owned(),
        kind: FieldKind::Text,
    });
    AskKind::Form {
        fields: boxes.collect(),
    }
}

fn act(id: &str, action: impl Into<ActionName>, inputs: &[(&str, Input)]) -> Step {
    Step::Do(DoStep {
        id: id.into(),
        action: action.into(),
        connection: None,
        inputs: inputs
            .iter()
            .map(|(name, give)| ((*name).to_owned(), give.clone()))
            .collect(),
    })
}

fn from(step: &str, field: &str) -> Input {
    Input::From(Reference::new(step, [field]))
}

fn look_up(give: Input) -> Step {
    act(
        "find",
        connected_name("svc-n", "notion-search"),
        &[("query", give)],
    )
}

fn write_page(give: Input) -> Step {
    act(
        "page",
        connected_name("svc-n", "notion-create-pages"),
        &[("pages.content", give)],
    )
}

fn said(steps: &[Step], trial: bool) -> Option<String> {
    let mut definition = Definition::draft(WorkflowId::from("w"), "Test");
    definition.steps = steps.to_vec();
    answer_goes_to(&definition, &"ask".into(), trial, true, &catalogue())
}

#[test]
fn a_question_says_which_app_gets_the_answer() {
    let choice = || {
        asks(AskKind::Choice {
            options: vec!["rent".into(), "tax".into()],
        })
    };
    let notion = Some("Your answer goes to Notion.".to_owned());
    assert_eq!(
        said(&[choice(), look_up(from("ask", "choice"))], false),
        notion
    );
    // In the middle of other words, and by way of the AI.
    let around = Input::Template(Template(vec![
        Part::Text("About ".into()),
        Part::From(Reference::new("ask", ["choice"])),
    ]));
    assert_eq!(said(&[choice(), look_up(around.clone())], false), notion);
    let reads = act(
        "reads",
        "ai.answer",
        &[
            ("question", Input::Value(Value::text("Say it better"))),
            ("text", around),
        ],
    );
    let by_the_ai = [choice(), reads, write_page(from("reads", "answer"))];
    assert_eq!(said(&by_the_ai, false), notion);
    // A test run writes no page, and does look things up.
    assert_eq!(said(&by_the_ai, true), None);
    assert_eq!(
        said(&[choice(), look_up(from("ask", "choice"))], true),
        notion
    );

    // Nobody checked whose address this is.
    let letters = act(
        "find",
        connected_name("svc-o", "find"),
        &[("text", from("ask", "choice"))],
    );
    assert_eq!(
        said(&[choice(), letters], false),
        Some("Your answer goes to Letters (at letters.example.org).".to_owned())
    );
}

#[test]
fn of_more_boxes_it_says_which_one_goes() {
    let two = || asks(boxes(&[("topic", "Topic"), ("remark", "Private remark")]));
    assert_eq!(
        said(&[two(), look_up(from("ask", "topic"))], false),
        Some("What you write in \"Topic\" goes to Notion.".to_owned())
    );
    let both = [
        two(),
        look_up(from("ask", "topic")),
        write_page(from("ask", "remark")),
    ];
    assert_eq!(
        said(&both, false),
        Some("What you write in \"Topic\" and \"Private remark\" goes to Notion.".to_owned())
    );
    let one = asks(boxes(&[("topic", "Topic")]));
    assert_eq!(
        said(&[one, look_up(from("ask", "topic"))], false),
        Some("Your answer goes to Notion.".to_owned())
    );
}

#[test]
fn an_answer_that_goes_to_no_app_says_nothing() {
    let one = || asks(boxes(&[("topic", "Topic")]));
    let say = act("say", "chat.say", &[("text", from("ask", "topic"))]);
    assert_eq!(said(&[one(), say], false), None);
    // It was only asked whether there is an answer, and only a file was found by it.
    let fixed = Input::Value(Value::text("rent"));
    assert_eq!(said(&[one(), look_up(fixed.clone())], false), None);
    let read = act(
        "read",
        "files.read_text",
        &[("file", from("ask", "topic")), ("folder", fixed)],
    );
    let its_text = [one(), read, look_up(from("read", "text"))];
    assert_eq!(said(&its_text, false), None);
    let yes = [asks(AskKind::Approval), look_up(from("ask", "approved"))];
    assert_eq!(said(&yes, false), None);
}
