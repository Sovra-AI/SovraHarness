//! Two agents on one project, through the real actor, git, model adapter and tool
//! bridge: each starts in its own copy, one writes to the other, and their work is
//! brought into the project.

use super::*;
use sovra_core::code::{AgentStart, PermissionMode};

/// "Write the API" answers at once; "Tell them" looks up the other agent and writes
/// to it; an agent that was written to says it has read it.
fn office() -> http::Server {
    http::Server::concurrent(move |request: &http::Request| {
        if request.path == "/v1/models" {
            return http::Reply::json(
                &json!({"data":[{"id":"goal-model","supported_parameters":["tools"]}]}),
            );
        }
        let messages = request.body["messages"].to_string();
        let stream = request.body["stream"] == true;
        let says = |text: &str| reply(&json!({"role":"assistant","content":text}), "stop", stream);
        let calls = |id: &str, name: &str, arguments: &serde_json::Value| {
            reply(
                &json!({"role":"assistant","tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":name,"arguments":arguments.to_string()}}]}),
                "tool_calls",
                stream,
            )
        };
        if messages.contains("Message from another agent") {
            return says("Read it.");
        }
        if !messages.contains("Tell them") {
            return says("API written.");
        }
        if messages.contains("Delivered.") || messages.contains("Held for the person") {
            return says("Told them.");
        }
        // The id comes from the list, as a real agent has to find it.
        let listed = messages
            .split("\\\"agent\\\\\\\":\\\\\\\"")
            .nth(1)
            .or_else(|| messages.split("\\\"agent\\\":\\\"").nth(1))
            .map(|rest| rest.chars().take(8).collect::<String>());
        match listed {
            Some(agent) => calls(
                "tell-1",
                "message_agent",
                &json!({"agent": agent, "message": "The port is 8080."}),
            ),
            None => calls("list-1", "list_agents", &json!({})),
        }
    })
}

async fn event(client: &crate::Client, want: impl Fn(&CodeEvent) -> bool) -> CodeEvent {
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

fn start(project: &Path, prompt: &str, mode: PermissionMode) -> CodeCommand {
    CodeCommand::StartAgent(AgentStart {
        folder: project.to_string_lossy().into_owned(),
        prompt: prompt.into(),
        engine: None,
        mode,
        own_copy: true,
    })
}

async fn started(client: &crate::Client) -> CodeSessionSummary {
    match event(client, |event| matches!(event, CodeEvent::Opened(_))).await {
        CodeEvent::Opened(session) => session,
        other => panic!("{other:?}"),
    }
}

async fn ended(client: &crate::Client, id: &str) {
    event(
        client,
        |event| matches!(event, CodeEvent::TurnEnded { session_id, error: None, .. } if session_id == id),
    )
    .await;
}

#[tokio::test]
async fn agents_start_in_their_own_copies_and_write_to_each_other() {
    let root = tempfile::tempdir().unwrap();
    let project = super::super::super::git::tests::repository();
    let folder = project.path().canonicalize().unwrap();
    let server = office();
    let client = model_client(root.path(), &server).await;

    send(
        &client,
        start(&folder, "Write the API", PermissionMode::Manual),
    );
    let api = started(&client).await;
    assert_eq!(api.title, "Write the API");
    assert_eq!(api.project.as_deref(), folder.to_str());
    assert!(api.worktree_root.is_some());
    assert_ne!(api.folder, folder.to_string_lossy());
    ended(&client, &api.id).await;

    // The same words again get a copy of their own, not a refusal.
    send(
        &client,
        start(&folder, "Write the API", PermissionMode::Plan),
    );
    let twin = started(&client).await;
    assert_ne!(twin.folder, api.folder);
    ended(&client, &twin.id).await;
    send(
        &client,
        CodeCommand::Archive {
            session_id: twin.id.clone(),
        },
    );
    event(&client, |event| matches!(event, CodeEvent::Archived { .. })).await;

    send(
        &client,
        start(&folder, "Tell them the port", PermissionMode::Manual),
    );
    let teller = started(&client).await;
    let woken = event(
        &client,
        |event| matches!(event, CodeEvent::TurnStarted { session_id, .. } if *session_id == api.id),
    )
    .await;
    assert!(
        matches!(&woken, CodeEvent::TurnStarted { prompt, .. } if prompt == "From Tell them the port: The port is 8080."),
        "{woken:?}"
    );
    let mut waiting: std::collections::BTreeSet<String> =
        [api.id.clone(), teller.id.clone()].into();
    while !waiting.is_empty() {
        if let CodeEvent::TurnEnded {
            session_id, error, ..
        } = event(&client, |event| {
            matches!(event, CodeEvent::TurnEnded { .. })
        })
        .await
        {
            assert_eq!(error, None);
            waiting.remove(&session_id);
        }
    }
    stop(client).await;
}

#[tokio::test]
async fn a_message_to_an_agent_that_asks_less_waits_for_the_person() {
    let root = tempfile::tempdir().unwrap();
    let project = super::super::super::git::tests::repository();
    let folder = project.path().canonicalize().unwrap();
    let server = office();
    let client = model_client(root.path(), &server).await;
    send(
        &client,
        start(&folder, "Write the API", PermissionMode::Auto),
    );
    let api = started(&client).await;
    ended(&client, &api.id).await;
    send(
        &client,
        start(&folder, "Tell them the port", PermissionMode::Manual),
    );
    let teller = started(&client).await;
    let held = event(
        &client,
        |event| matches!(event, CodeEvent::Inbox { messages, .. } if !messages.is_empty()),
    )
    .await;
    let CodeEvent::Inbox {
        session_id,
        messages,
    } = held
    else {
        panic!("an inbox");
    };
    assert_eq!(session_id, api.id);
    assert_eq!(
        messages[0].delivery,
        sovra_core::code::inbox::Delivery::Held
    );
    ended(&client, &teller.id).await;
    stop(client).await;
}

#[tokio::test]
async fn a_request_that_cannot_start_stays_in_the_box() {
    let root = tempfile::tempdir().unwrap();
    let project = super::super::super::git::tests::repository();
    let client = client_without_files(&root.path().join("code"));
    send(
        &client,
        start(project.path(), "Write the API", PermissionMode::Manual),
    );
    // Nothing can read the project here, so the first request can't go out.
    let mut draft = None;
    let mut errors = Vec::new();
    tokio::time::timeout(Duration::from_secs(20), async {
        while errors.is_empty() {
            match client.events().recv().await.unwrap() {
                Event::Code(CodeEvent::DraftSaved { draft: text, .. }) => draft = Some(text),
                Event::Code(CodeEvent::AgentNotStarted { title, message }) => {
                    assert_eq!(title, "Write the API");
                    errors.push(message);
                }
                _ => {}
            }
        }
    })
    .await
    .expect("an answer");
    assert_eq!(draft.as_deref(), Some("Write the API"), "{errors:?}");
    stop(client).await;
}
