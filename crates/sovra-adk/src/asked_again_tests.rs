use std::sync::Mutex;

use serde_json::{Value, json};

use super::*;
use crate::workflows::Given;

/// Says one thing after the other, and keeps what it was asked.
struct Scripted {
    replies: Mutex<Vec<Reply>>,
    asked: Mutex<Vec<Vec<Content>>>,
}

#[async_trait::async_trait]
impl Llm for Scripted {
    fn name(&self) -> &'static str {
        "scripted"
    }

    async fn generate_content(
        &self,
        request: LlmRequest,
        _stream: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        self.asked.lock().unwrap().push(request.contents);
        let parts = self.replies.lock().unwrap().remove(0).parts()?;
        Ok(given(vec![LlmResponse {
            content: Some(Content {
                role: "model".to_owned(),
                parts,
            }),
            turn_complete: true,
            ..LlmResponse::default()
        }]))
    }
}

enum Reply {
    Is(Part),
    /// The server could not read the call its model wrote.
    NotRead,
    Fails(adk_core::AdkError),
}

impl Reply {
    fn parts(self) -> adk_core::Result<Vec<Part>> {
        match self {
            Self::Is(part) => Ok(vec![part]),
            Self::NotRead => {
                let mut error =
                    adk_core::AdkError::model("XML syntax error on line 15: unexpected EOF");
                error.category = adk_core::ErrorCategory::Unavailable;
                Err(error)
            }
            Self::Fails(error) => Err(error),
        }
    }
}

fn says(text: &str) -> Reply {
    Reply::Is(Part::Text {
        text: text.to_owned(),
    })
}

fn call(name: &str) -> Reply {
    Reply::Is(Part::FunctionCall {
        name: name.to_owned(),
        args: json!({}),
        id: None,
        thought_signature: None,
    })
}

fn answer(tool: &str, response: Value) -> Content {
    Content {
        role: "function".to_owned(),
        parts: vec![Part::FunctionResponse {
            function_response: adk_core::FunctionResponseData::new(tool, response),
            id: None,
            annotations: None,
        }],
    }
}

fn person() -> Vec<Content> {
    vec![Content::new("user").with_text("Count the files and tell me.")]
}

struct Turn {
    model: Arc<Scripted>,
    llm: Arc<dyn Llm>,
}

impl Turn {
    fn new(given: Given, replies: Vec<Reply>) -> Self {
        let model = Arc::new(Scripted {
            replies: Mutex::new(replies),
            asked: Mutex::default(),
        });
        let inner: Arc<dyn Llm> = Arc::clone(&model) as _;
        Self {
            model,
            llm: AskedAgain::wrap(inner, given.wanted().unwrap()),
        }
    }

    /// What comes back: the word "call" and the name of the tool, or the words.
    fn next(&self, contents: Vec<Content>) -> String {
        let replied: adk_core::Result<Vec<LlmResponse>> = futures::executor::block_on(async {
            let request = LlmRequest::new("scripted", contents);
            let stream = self.llm.generate_content(request, true).await?;
            stream.collect::<Vec<_>>().await.into_iter().collect()
        });
        match replied {
            Ok(chunks) => {
                let called = parts(&chunks).find_map(|part| match part {
                    Part::FunctionCall { name, .. } => Some(format!("call {name}")),
                    _ => None,
                });
                called.unwrap_or_else(|| text_of(&chunks))
            }
            Err(error) => format!("error {}", error.message),
        }
    }

    fn times_asked(&self) -> usize {
        self.model.asked.lock().unwrap().len()
    }
}

const TO_PLAN: Given = Given::OnlyWorkflows {
    planning: Some(sovra_core::workflow_builder::PlanAsk::New),
    ask_again: true,
};

const TO_FILL: Given = Given::ToFillOne { empty: true };

#[test]
fn a_reply_without_the_call_is_asked_for_it_once_more_and_never_shown() {
    for (given, tool, first) in [
        (TO_PLAN, PLAN, says("There are 12 files.")),
        // A plan as text is no plan, whatever it asks at the end.
        (
            TO_PLAN,
            PLAN,
            says("1. Count\n2. Tell you\n\nShall I go on?"),
        ),
        (TO_PLAN, PLAN, says("")),
        (TO_PLAN, PLAN, Reply::NotRead),
        (TO_FILL, EDIT, says("I made the workflow.")),
        // The person has said yes already.
        (TO_FILL, EDIT, says("Shall I build it now?")),
        (TO_FILL, EDIT, Reply::NotRead),
    ] {
        let turn = Turn::new(given, vec![first, call(tool)]);
        assert_eq!(turn.next(person()), format!("call {tool}"));
        let asked = turn.model.asked.lock().unwrap();
        assert_eq!(asked.len(), 2);
        // The person's words stay where they were, and Sovra's come after them.
        assert_eq!(asked[1][0], asked[0][0]);
        let roles: Vec<&str> = asked[1]
            .iter()
            .map(|content| content.role.as_str())
            .collect();
        assert_eq!(roles, ["user", "model", "user"]);
        assert!(json!(asked[1][2]).to_string().contains(tool));
    }
}

#[test]
fn what_needs_no_second_ask_is_left_as_it_is() {
    for (given, first, read) in [
        (TO_PLAN, call(PLAN), "call workflow_plan"),
        // It looks something up, and is not done.
        (TO_PLAN, call("workflow_actions"), "call workflow_actions"),
        (
            TO_PLAN,
            says("Which folder holds your invoices?"),
            "Which folder holds your invoices?",
        ),
        (TO_FILL, call(EDIT), "call workflow_edit"),
        // It has steps already, and may have all of them.
        (
            Given::ToFillOne { empty: false },
            says("It is finished."),
            "It is finished.",
        ),
    ] {
        let turn = Turn::new(given, vec![first]);
        assert_eq!(turn.next(person()), read);
        assert_eq!(turn.times_asked(), 1);
    }
    // A key that is wrong stays wrong.
    let mut refused = adk_core::AdkError::model("no such key");
    refused.category = adk_core::ErrorCategory::Unauthorized;
    let turn = Turn::new(TO_PLAN, vec![Reply::Fails(refused)]);
    assert_eq!(turn.next(person()), "error no such key");
}

#[test]
fn a_call_that_was_made_ends_the_asking_and_a_refused_one_does_not() {
    let after = |result: &str| {
        let mut contents = person();
        contents.push(Content::new("model").with_text("…"));
        contents.push(answer(EDIT, json!({ "result": result })));
        contents
    };
    let turn = Turn::new(TO_FILL, vec![says("It has two steps, and it is off.")]);
    assert_eq!(
        turn.next(after("applied")),
        "It has two steps, and it is off."
    );
    assert_eq!(turn.times_asked(), 1);

    // A workflow was changed in place of a plan for a new one.
    let turn = Turn::new(TO_PLAN, vec![says("It says hello now.")]);
    assert_eq!(turn.next(after("applied")), "It says hello now.");

    let turn = Turn::new(TO_FILL, vec![says("Please finish it by hand."), call(EDIT)]);
    assert_eq!(turn.next(after("refused")), "call workflow_edit");
    let asked = turn.model.asked.lock().unwrap();
    assert!(json!(asked[1].last()).to_string().contains("was refused"));
}

#[test]
fn a_turn_is_asked_once_more_and_not_again() {
    let mut refused = person();
    refused.push(Content::new("model").with_text("…"));
    refused.push(answer(PLAN, json!({ "result": "refused" })));
    let turn = Turn::new(
        TO_PLAN,
        vec![
            says("There are 12 files."),
            call(PLAN),
            says("I cannot do that."),
            // The next message of the person begins another turn.
            says("There are 12 files."),
            call(PLAN),
        ],
    );
    assert_eq!(turn.next(person()), "call workflow_plan");
    assert_eq!(turn.next(refused), "I cannot do that.");
    assert_eq!(turn.times_asked(), 3);
    assert_eq!(turn.next(person()), "call workflow_plan");
}

/// Seen live with `qwen2.5-coder:7b`: the answer of a tool, read out again.
#[test]
fn what_was_meant_for_a_tool_is_never_shown_to_the_person() {
    let echo = "<tool_response>{\"steps\":[{\"to\":\"Wait\"}]}</tool_response>";
    for (given, second, read) in [
        (TO_PLAN, echo, "I could not put this into a plan."),
        (TO_PLAN, " ", "I could not put this into a plan."),
        (
            TO_FILL,
            "```json\n{}\n```",
            "I could not write the steps of this workflow.",
        ),
        (
            TO_PLAN,
            "A workflow cannot call you.",
            "A workflow cannot call you.",
        ),
    ] {
        let turn = Turn::new(given, vec![says(echo), says(second)]);
        assert_eq!(turn.next(person()), read);
        assert_eq!(turn.times_asked(), 2);
    }
}

/// Seen live with `qwen2.5-coder:7b`: asked to put a question before the notification of
/// the open workflow, it wrote the step alone, and no call.
#[test]
fn a_step_that_is_no_call_is_asked_for_once_more_where_words_would_do() {
    let step = "{\"ask\":\"Is the number { list.count} correct?\"}";
    let turn = Turn::new(Given::ToChangeOne, vec![says(step), call(EDIT)]);
    assert_eq!(turn.next(person()), "call workflow_edit");
    let asked = turn.model.asked.lock().unwrap();
    assert!(json!(asked[1].last()).to_string().contains(EDIT));
    drop(asked);
    // It was only asked something, and says so on the second ask.
    let turn = Turn::new(
        Given::ToChangeOne,
        vec![says(step), says("It counts your invoices.")],
    );
    assert_eq!(turn.next(person()), "It counts your invoices.");
    // Words for the person are never asked about.
    let turn = Turn::new(Given::ToChangeOne, vec![says("It counts your invoices.")]);
    assert_eq!(turn.next(person()), "It counts your invoices.");
    assert_eq!(turn.times_asked(), 1);
    let turn = Turn::new(Given::ToChangeOne, vec![says(step), says(step)]);
    assert_eq!(
        turn.next(person()),
        "I could not make this change to the workflow."
    );
}
