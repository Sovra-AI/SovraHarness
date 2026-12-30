//! What a real AI on this computer says to what a person answered, in a real run from the
//! question to the chat. Whether that is warm is for a person to read, so it is written
//! out and nothing is judged but that it does not speak of "the text".
//!
//! ```sh
//! SOVRA_LIVE_MODEL=qwen3-coder:30b cargo nextest run -p sovra-runtime \
//!   --test integration workflow_replies::real --run-ignored only --no-capture
//! ```

#![allow(
    clippy::unwrap_used,
    reason = "integration tests fail loudly by design"
)]

use std::cell::RefCell;

use serde_json::json;
use sovra_core::workflow_desk::PersonAt;
use sovra_core::workflow_runs::{RunsState, StartAnswer, WorkflowCommand};
use sovra_core::workflows::{Answer, Gave, StepId, Value};
use sovra_core::{Command, Event};

use crate::workflow_chat_tools::Chat;
use crate::workflow_live::{PATIENCE, Relay, line, set};

/// What the guide has the helper write for "expand", and what it wrote before.
const ORDERS: [&str; 2] = ["Reply warmly and say more.", "Say more about this."];
const ANSWERS: [&str; 5] = [
    "Because the move is nearly done.",
    "I slept badly and my back hurts",
    "my daughter passed her exam!!",
    "no reason really",
    "Ich habe heute frei",
];

/// Runs a workflow that asks "Why?", and gives back what its step for the AI gave.
async fn reply_to(chat: &Chat, order: &str, answered: &str) -> String {
    let easy = json!({ "steps": [
        { "ask": "Why?", "id": "why", "answer": "text" },
        { "do": "ai.answer", "id": "more", "question": order, "text": "{why.answer}" },
        { "do": "chat.say", "text": "{more.answer}" },
    ]});
    let id = chat.persons(&easy.to_string()).await;
    let view = chat.open(&id).await;
    let shown = RefCell::new(RunsState::default());
    let show = |event: &Event| {
        if let Event::Workflow(event) = event {
            shown.borrow_mut().apply(event);
        }
    };
    let send = |command| chat.client.send(Command::Workflow(command)).unwrap();
    send(WorkflowCommand::RunNow {
        workflow: id,
        seen: view.hash,
        agreed: true,
        chat: None,
        press: "press".to_owned(),
        by: PersonAt::ThisComputer,
        scheduled_too: false,
    });
    chat.event(|event| {
        show(event);
        shown.borrow().last_start.is_some() && !shown.borrow().questions.is_empty()
    })
    .await;
    let start = shown.borrow().last_start.clone();
    let Some((_, _, StartAnswer::Started { run })) = start else {
        panic!("the run starts: {start:?}");
    };
    let question = shown.borrow().questions[0].clone();
    send(WorkflowCommand::OpenRun { run: run.clone() });
    send(WorkflowCommand::Answer {
        run: run.clone(),
        wait: question.wait,
        answer: Answer::Form {
            values: [("answer".to_owned(), Value::text(answered))].into(),
        },
        content: question.content,
        by: PersonAt::ThisComputer,
    });
    // The reply, or why there is none.
    let came = || {
        let shown = shown.borrow();
        let watched = shown
            .watched
            .as_ref()
            .filter(|watched| watched.run == run)?;
        let more = StepId::from("more");
        let step = watched.steps.iter().find(|step| step.step == more)?;
        match (&step.gave, &step.why) {
            (Some(Gave::Words { text, .. }), _) => Some(text.clone()),
            (Some(other), _) => Some(format!("{other:?}")),
            (None, why) => why.clone(),
        }
    };
    chat.event(|event| {
        show(event);
        came().is_some()
    })
    .await;
    came().unwrap()
}

#[tokio::test]
#[ignore = "asks a real AI on this computer, which takes minutes and answers differently each time"]
async fn real_replies_are_to_the_person() {
    let model = set("SOVRA_LIVE_MODEL").unwrap_or_else(|| "qwen3-coder:30b".to_owned());
    line(&format!("\n{model}, asked \"Why?\" first:\n"));
    let mut cold = Vec::new();
    for order in ORDERS {
        line(&format!("The AI step says \"{order}\"\n"));
        for answered in ANSWERS {
            let relay = Relay::start();
            let chat = Chat::where_workflows_run(&model, PATIENCE, relay.url()).await;
            let reply = reply_to(&chat, order, answered).await;
            line(&format!(
                "- \"{answered}\"\n  {}\n",
                reply.replace('\n', "\n  ")
            ));
            if reply.to_lowercase().contains("the text") {
                cold.push(reply);
            }
            chat.stop().await;
        }
    }
    assert!(cold.is_empty(), "{cold:#?}");
}
