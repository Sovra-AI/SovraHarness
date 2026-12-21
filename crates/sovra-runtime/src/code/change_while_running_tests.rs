//! Changing how an agent works while it works, through the real actor, book, model
//! adapter and tool bridge: a mode applies at once (a waiting step it allows runs),
//! is saved with the agent and survives a restart; a thinking level waits for the
//! current step and says so until then.

use super::*;
use sovra_core::ai_tiers::ThinkingLevel;
use sovra_core::code::held::HeldSetting;
use sovra_core::code::{CallState, PermissionMode};

/// Writes a file as its one step, then says it understood.
fn writes_a_file() -> http::Server {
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
            "I'll write it.\n\n<function=write_file>\n<parameter=path>\nNOTES.md\n</parameter>\n<parameter=content>\nHello\n</parameter>\n</function>\n</tool_call>"
        } else {
            "Understood."
        };
        reply(&json!({"role":"assistant","content":text}), "stop", stream)
    })
}

#[tokio::test]
async fn a_mode_picked_mid_request_lets_the_waiting_step_run_and_is_kept() {
    let root = tempfile::tempdir().unwrap();
    let server = writes_a_file();
    let client = model_client(root.path(), &server).await;
    let session = open(&client, &root.path().join("shop")).await;
    assert_eq!(session.mode, PermissionMode::Manual);
    send(
        &client,
        CodeCommand::Send {
            session_id: session.id.clone(),
            prompt: "Write the notes".into(),
        },
    );
    // The step waits for the person.
    let asking = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            match client.events().recv().await.unwrap() {
                Event::Code(CodeEvent::Call { call, .. }) if call.state == CallState::Asking => {
                    return call;
                }
                Event::Code(CodeEvent::Error(message)) => panic!("{message}"),
                Event::Code(CodeEvent::TurnEnded { error, .. }) => panic!("ended: {error:?}"),
                _ => {}
            }
        }
    })
    .await
    .expect("the step asks");

    // A thinking level picked meanwhile waits for the current step and says so.
    send(
        &client,
        CodeCommand::SetThinking {
            session_id: session.id.clone(),
            level: ThinkingLevel::High,
        },
    );
    let held = next_matching(
        &client,
        |event| matches!(event, CodeEvent::ChoicesHeld { held, .. } if !held.is_empty()),
    )
    .await;
    let CodeEvent::ChoicesHeld { held, .. } = held else {
        unreachable!()
    };
    assert_eq!(
        held.get(&HeldSetting::Thinking)
            .map(sovra_core::code::held::HeldChoice::caption),
        Some("Think hard from its next step".to_owned())
    );

    // Nobody presses Allow: the person picks Edits allowed instead.
    send(
        &client,
        CodeCommand::SetMode {
            session_id: session.id.clone(),
            mode: PermissionMode::AcceptEdits,
        },
    );
    let mut changed = false;
    let mut done = false;
    let mut ended = false;
    let mut cleared = false;
    tokio::time::timeout(Duration::from_secs(20), async {
        while !(changed && done && ended && cleared) {
            match client.events().recv().await.unwrap() {
                Event::Code(CodeEvent::ModeChanged { mode, .. }) => {
                    assert_eq!(mode, PermissionMode::AcceptEdits);
                    changed = true;
                }
                Event::Code(CodeEvent::Call { call, .. }) if call.call_id == asking.call_id => {
                    assert_ne!(call.state, CallState::Declined);
                    done |= call.state == CallState::Done;
                }
                Event::Code(CodeEvent::TurnEnded { error, .. }) => {
                    assert_eq!(error, None);
                    ended = true;
                }
                Event::Code(CodeEvent::ChoicesHeld { held, .. }) if held.is_empty() => {
                    cleared = true;
                }
                Event::Code(CodeEvent::Error(message)) => panic!("{message}"),
                _ => {}
            }
        }
    })
    .await
    .expect("the waiting step ran without an answer and the request ended");
    stop(client).await;

    // Saved with the agent: a restart finds it as it was left.
    let client = model_client(root.path(), &server).await;
    let sessions = load(&client).await;
    let saved = sessions
        .iter()
        .find(|saved| saved.id == session.id)
        .expect("the agent is still there");
    assert_eq!(saved.mode, PermissionMode::AcceptEdits);
    assert_eq!(saved.thinking, ThinkingLevel::High);
    stop(client).await;
}
