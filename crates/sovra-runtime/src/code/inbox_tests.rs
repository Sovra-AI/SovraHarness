//! Messages typed while the helper works, through the real actor, model adapter
//! and tool bridge: steered in at the next step, queued until the turn ends, and
//! held when the turn is stopped.

use super::*;
use sovra_core::code::inbox::{Delivery, QueuedMessage};

/// The first request of "Tidy the project" reads a file, its reply held until the
/// test releases it; later requests answer from what they were told.
fn held_server(gate: Arc<Mutex<std::sync::mpsc::Receiver<()>>>) -> http::Server {
    http::Server::concurrent(move |request: &http::Request| {
        if request.path == "/v1/models" {
            return http::Reply::json(
                &json!({"data":[{"id":"goal-model","supported_parameters":["tools"]}]}),
            );
        }
        let messages = request.body["messages"].to_string();
        let stream = request.body["stream"] == true;
        let says = |text: &str| reply(&json!({"role":"assistant","content":text}), "stop", stream);
        if request.body["tools"].as_array().is_none_or(Vec::is_empty) {
            return says("Tidy the project");
        }
        if messages.contains("Then write the docs") {
            return says("Docs written.");
        }
        if messages.contains("Use tabs") {
            return says("Tabs noted.");
        }
        let mut response = reply(
            &json!({"role":"assistant","tool_calls":[{"index":0,"id":"read-0","type":"function","function":{"name":"read_file","arguments":"{\"path\":\"evidence.txt\"}"}}]}),
            "tool_calls",
            stream,
        );
        response.tail = Some((gate.clone(), std::mem::take(&mut response.body)));
        response
    })
}

async fn code_event(client: &crate::Client, want: impl Fn(&CodeEvent) -> bool) -> CodeEvent {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Event::Code(event) = client.events().recv().await.unwrap() {
                if let CodeEvent::Error(message) = &event {
                    panic!("{message}");
                }
                if want(&event) {
                    return event;
                }
            }
        }
    })
    .await
    .expect("event deadline")
}

async fn inbox(client: &crate::Client) -> Vec<QueuedMessage> {
    match code_event(client, |event| matches!(event, CodeEvent::Inbox { .. })).await {
        CodeEvent::Inbox { messages, .. } => messages,
        other => panic!("{other:?}"),
    }
}

fn deliveries(messages: &[QueuedMessage]) -> Vec<(&str, Delivery)> {
    messages
        .iter()
        .map(|message| (message.text.as_str(), message.delivery))
        .collect()
}

async fn started_and_held(client: &crate::Client, session: &CodeSessionSummary) {
    send(
        client,
        CodeCommand::Send {
            session_id: session.id.clone(),
            prompt: "Tidy the project".into(),
        },
    );
    code_event(client, |event| {
        matches!(event, CodeEvent::TurnStarted { .. })
    })
    .await;
}

#[tokio::test]
async fn steered_messages_reach_the_next_step_and_queued_ones_follow_the_turn() {
    let root = tempfile::tempdir().unwrap();
    let (release, gate) = std::sync::mpsc::channel();
    let server = held_server(Arc::new(Mutex::new(gate)));
    let client = model_client(root.path(), &server).await;
    let session = open(&client, root.path()).await;
    let id = session.id.clone();
    started_and_held(&client, &session).await;

    // Enter while it works steers; ⌘Enter queues; a queued message can be removed.
    send(
        &client,
        CodeCommand::Send {
            session_id: id.clone(),
            prompt: "Use tabs".into(),
        },
    );
    assert_eq!(
        deliveries(&inbox(&client).await),
        [("Use tabs", Delivery::Steer)]
    );
    for prompt in ["Then write the docs", "Drop me"] {
        send(
            &client,
            CodeCommand::Queue {
                session_id: id.clone(),
                prompt: prompt.into(),
            },
        );
    }
    inbox(&client).await;
    let waiting = inbox(&client).await;
    assert_eq!(waiting.len(), 3);
    send(
        &client,
        CodeCommand::Unqueue {
            session_id: id.clone(),
            id: waiting[2].id,
        },
    );
    assert_eq!(
        deliveries(&inbox(&client).await),
        [
            ("Use tabs", Delivery::Steer),
            ("Then write the docs", Delivery::Queue)
        ]
    );

    // The read finishes: the steered message goes in with its result, in the same turn.
    release.send(()).unwrap();
    match code_event(&client, |event| {
        matches!(
            event,
            CodeEvent::Steered { .. } | CodeEvent::TurnEnded { .. }
        )
    })
    .await
    {
        CodeEvent::Steered { prompt, .. } => assert_eq!(prompt, "Use tabs"),
        other => panic!("{other:?}"),
    }
    assert!(ended_with(&turn_event(&client, &session).await, None));
    // Then the queued message goes out as the next request.
    match turn_event(&client, &session).await {
        CodeEvent::TurnStarted { prompt, .. } => assert_eq!(prompt, "Then write the docs"),
        other => panic!("{other:?}"),
    }
    assert!(ended_with(&turn_event(&client, &session).await, None));

    let requests = server.requests.lock().unwrap().clone();
    let steered = requests
        .iter()
        .map(|request| request.body["messages"].to_string())
        .find(|messages| messages.contains("Use tabs"))
        .expect("the steered message reached the model");
    assert!(steered.contains("developer_message"), "{steered}");
    assert!(steered.contains("verified fixture"), "{steered}");
    stop(client).await;
}

#[tokio::test]
async fn stop_holds_a_steered_message_until_it_is_sent() {
    let root = tempfile::tempdir().unwrap();
    let (release, gate) = std::sync::mpsc::channel();
    let server = held_server(Arc::new(Mutex::new(gate)));
    let client = model_client(root.path(), &server).await;
    let session = open(&client, root.path()).await;
    let id = session.id.clone();
    started_and_held(&client, &session).await;
    send(
        &client,
        CodeCommand::Send {
            session_id: id.clone(),
            prompt: "Use tabs".into(),
        },
    );
    let waiting = inbox(&client).await;
    send(
        &client,
        CodeCommand::Stop {
            session_id: id.clone(),
        },
    );
    assert!(ended_with(
        &turn_event(&client, &session).await,
        Some("Stopped.")
    ));
    // The stopped turn keeps it, waiting: it never slips into another request.
    assert_eq!(
        deliveries(&inbox(&client).await),
        [("Use tabs", Delivery::Queue)]
    );
    drop(release);
    send(
        &client,
        CodeCommand::SendQueued {
            session_id: id.clone(),
            id: waiting[0].id,
        },
    );
    assert_eq!(inbox(&client).await, []);
    match turn_event(&client, &session).await {
        CodeEvent::TurnStarted { prompt, .. } => assert_eq!(prompt, "Use tabs"),
        other => panic!("{other:?}"),
    }
    assert!(ended_with(&turn_event(&client, &session).await, None));
    stop(client).await;
}
