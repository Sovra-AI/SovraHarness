//! The count of a session's changes while its turn is still running, through the
//! real actor, model adapter and tool bridge.

use super::*;
use sovra_core::code::changes::Against;
use sovra_core::code::{CallState, CodeAnswer};

/// Writes one file, then another, then says it understood.
fn writes_two_files() -> http::Server {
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
        let answers = request.body["messages"].as_array().map_or(0, |messages| {
            messages
                .iter()
                .filter(|message| message["role"] == "tool")
                .count()
        });
        let write = |path: &str| {
            format!(
                "I'll write it.\n\n<function=write_file>\n<parameter=path>\n{path}\n</parameter>\n<parameter=content>\nHello\n</parameter>\n</function>\n</tool_call>"
            )
        };
        let text = match (offered, answers) {
            (true, 0) => write("NOTES.md"),
            (true, 1) => write("MORE.md"),
            _ => "Understood.".to_owned(),
        };
        reply(&json!({"role":"assistant","content":text}), "stop", stream)
    })
}

#[tokio::test]
async fn a_step_that_changed_a_file_is_counted_before_the_turn_ends() {
    let root = tempfile::tempdir().unwrap();
    let repo = crate::code::git::tests::repository();
    let server = writes_two_files();
    let client = model_client(root.path(), &server).await;
    let session = open(&client, repo.path()).await;
    send(
        &client,
        CodeCommand::Send {
            session_id: session.id.clone(),
            prompt: "Write the notes".into(),
        },
    );
    let first = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            match client.events().recv().await.unwrap() {
                Event::Code(CodeEvent::Call { call, .. }) if call.state == CallState::Asking => {
                    return call;
                }
                Event::Code(CodeEvent::Changes { .. }) => panic!("nothing changed a file yet"),
                Event::Code(CodeEvent::Error(message)) => panic!("{message}"),
                Event::Code(CodeEvent::TurnEnded { error, .. }) => panic!("ended: {error:?}"),
                _ => {}
            }
        }
    })
    .await
    .expect("the step asks");
    send(
        &client,
        CodeCommand::Answer {
            session_id: session.id.clone(),
            call_id: first.call_id.clone(),
            answer: CodeAnswer::Allow,
        },
    );

    // The first file is written and the second step waits for the person, so
    // the turn cannot end: the count that arrives is from the middle of it.
    let mut done = false;
    let mut counted = false;
    let mut waiting = false;
    tokio::time::timeout(Duration::from_secs(20), async {
        while !(counted && waiting) {
            match client.events().recv().await.unwrap() {
                Event::Code(CodeEvent::Call { call, .. }) if call.call_id == first.call_id => {
                    done |= call.state == CallState::Done;
                }
                Event::Code(CodeEvent::Call { call, .. }) if call.state == CallState::Asking => {
                    waiting = true;
                }
                Event::Code(CodeEvent::Changes {
                    session_id,
                    against,
                    ..
                }) => {
                    assert_eq!(session_id, session.id);
                    assert!(done, "counted once the step is over");
                    assert_eq!(against, Against::LastSave);
                    counted = true;
                }
                Event::Code(CodeEvent::Error(message)) => panic!("{message}"),
                Event::Code(CodeEvent::TurnEnded { error, .. }) => panic!("ended: {error:?}"),
                _ => {}
            }
        }
    })
    .await
    .expect("the changes are counted while the turn still waits");
    stop(client).await;
}
