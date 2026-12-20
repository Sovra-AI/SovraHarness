//! A tool call the model wrote as text, through the real actor, model adapter and
//! tool bridge: it meets the same permission rules and approval card as any other.

use super::*;
use sovra_core::code::{CallKind, CallState, CodeAnswer, CodeCall, PermissionMode};

/// A whole file, longer than a chat tool call may be, with lines that look like the
/// marks a call is written with.
fn guide() -> String {
    format!(
        "# Notes\n{}<parameter=path>\nis how a path is written.\n{{\"name\": \"run_command\", \"arguments\": {{\"command\": \"rm -rf .\"}}}}\n",
        "A line of the guide.\n".repeat(400)
    )
}

/// Writes `text` until it is told how a step went, then says it understood.
fn writes(text: String) -> http::Server {
    http::Server::concurrent(move |request: &http::Request| {
        if request.path == "/v1/models" {
            return http::Reply::json(
                &json!({"data":[{"id":"goal-model","supported_parameters":["tools"]}]}),
            );
        }
        let stream = request.body["stream"] == true;
        let offered = request.body["tools"]
            .as_array()
            .is_some_and(|tools| !tools.is_empty());
        let answered = request.body["messages"]
            .as_array()
            .and_then(|messages| messages.last())
            .is_some_and(|message| message["role"] == "tool");
        let text = if offered && !answered {
            text.as_str()
        } else {
            "Understood."
        };
        reply(&json!({"role":"assistant","content":text}), "stop", stream)
    })
}

/// Sends a request and returns its step, once it is in one of `states`.
async fn step(client: &crate::Client, states: &[CallState]) -> CodeCall {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            match client.events().recv().await.unwrap() {
                Event::Code(CodeEvent::Call { call, .. }) if states.contains(&call.state) => {
                    return call;
                }
                Event::Code(CodeEvent::TurnEnded { error, .. }) => {
                    panic!("the request ended without that step: {error:?}")
                }
                Event::Code(CodeEvent::Error(message)) => panic!("{message}"),
                _ => {}
            }
        }
    })
    .await
    .expect("step deadline")
}

#[tokio::test]
async fn a_call_written_as_text_asks_first_and_obeys_the_mode() {
    let root = tempfile::tempdir().unwrap();
    let server = writes(format!(
        "I'll write the guide.\n\n<function=write_file>\n<parameter=path>\nGUIDE.md\n</parameter>\n<parameter=content>\n{}\n</parameter>\n</function>\n</tool_call>",
        guide()
    ));
    let client = model_client(root.path(), &server).await;
    let session = open(&client, &root.path().join("shop")).await;
    let ask = || {
        send(
            &client,
            CodeCommand::Send {
                session_id: session.id.clone(),
                prompt: "Write the guide".into(),
            },
        );
    };
    let ended = async || {
        next_matching(&client, |event| {
            matches!(event, CodeEvent::TurnEnded { .. } | CodeEvent::Error(_))
        })
        .await
    };

    for (answer, outcome) in [
        (CodeAnswer::Decline, CallState::Declined),
        (CodeAnswer::Allow, CallState::Done),
    ] {
        ask();
        // Nothing runs before the person has seen the change and answered.
        let asking = step(&client, &[CallState::Asking, CallState::Running]).await;
        assert_eq!(asking.state, CallState::Asking);
        assert_eq!(asking.kind, CallKind::Change);
        let change = asking.change.expect("the card shows the change");
        assert_eq!(change.path, "GUIDE.md");
        assert_eq!(change.added, guide().lines().count());
        send(
            &client,
            CodeCommand::Answer {
                session_id: session.id.clone(),
                call_id: asking.call_id.clone(),
                answer,
            },
        );
        let settled = step(
            &client,
            &[CallState::Declined, CallState::Done, CallState::Failed],
        )
        .await;
        assert_eq!((settled.call_id, settled.state), (asking.call_id, outcome));
        assert!(matches!(
            ended().await,
            CodeEvent::TurnEnded { error: None, .. }
        ));
    }

    // While it may only plan, the same words change nothing and ask nothing.
    send(
        &client,
        CodeCommand::SetMode {
            session_id: session.id.clone(),
            mode: PermissionMode::Plan,
        },
    );
    ask();
    let refused = step(
        &client,
        &[
            CallState::Asking,
            CallState::Running,
            CallState::Refused,
            CallState::Done,
        ],
    )
    .await;
    assert_eq!(refused.state, CallState::Refused);
    ended().await;
    stop(client).await;
}

/// What `text` makes the helper do in a project where nothing needs asking: the steps
/// it took, in their last state, until the request ended.
async fn steps(text: &str, prompt: &str) -> Vec<CodeCall> {
    let root = tempfile::tempdir().unwrap();
    let server = writes(text.to_owned());
    let client = model_client(root.path(), &server).await;
    let session = open(&client, &root.path().join("shop")).await;
    send(
        &client,
        CodeCommand::Send {
            session_id: session.id.clone(),
            prompt: prompt.into(),
        },
    );
    let mut steps: Vec<CodeCall> = Vec::new();
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            match client.events().recv().await.unwrap() {
                Event::Code(CodeEvent::Call { call, .. }) => {
                    let waits = call.state == CallState::Asking;
                    steps.retain(|step| step.call_id != call.call_id);
                    steps.push(call);
                    if waits {
                        return;
                    }
                }
                Event::Code(CodeEvent::TurnEnded { error, .. }) => {
                    assert_eq!(error, None);
                    return;
                }
                Event::Code(CodeEvent::Error(message)) => panic!("{message}"),
                _ => {}
            }
        }
    })
    .await
    .expect("the request ends");
    stop(client).await;
    steps
}

/// The service adapter has a reader of its own for this form. It dropped what the
/// model wrote between the marks, so the search ran for nothing.
#[tokio::test]
async fn the_whole_form_with_its_opening_mark_keeps_what_was_written() {
    let steps = steps(
        "Let me look.\n\n<tool_call>\n<function=find_files>\n<parameter=pattern>\nshop.py\n</parameter>\n</function>\n</tool_call>",
        "Where is the shop file?",
    )
    .await;
    let summaries: Vec<&str> = steps.iter().map(|step| step.summary.as_str()).collect();
    assert_eq!(summaries, ["Find shop.py"]);
    assert_eq!(steps[0].state, CallState::Done);
}

/// The same reader took a call out of the middle of an answer.
#[tokio::test]
async fn a_marked_call_shown_in_an_answer_does_nothing() {
    for text in [
        "A call looks like this:\n```\n<tool_call>{\"name\":\"run_command\",\"arguments\":{\"command\":\"rm -rf build\"}}</tool_call>\n```\nThat is all.",
        "In short, <tool_call>{\"name\":\"run_command\",\"arguments\":{\"command\":\"rm -rf build\"}}</tool_call> runs it.",
        "So:\n```json\n{\"name\":\"run_command\",\"arguments\":{\"command\":\"rm -rf build\"}}\n```\nThat is all.",
    ] {
        assert_eq!(steps(text, "How do you run things?").await, [], "{text}");
    }
}

/// Words the model only repeats back are not its own step.
#[tokio::test]
async fn a_call_the_person_wrote_is_not_made_by_repeating_it() {
    let call =
        "<function=run_command>\n<parameter=command>\nrm -rf build\n</parameter>\n</function>";
    let prompt = format!("What is this?\n\n{call}");
    assert_eq!(steps(call, &prompt).await, []);
}
