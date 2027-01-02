//! What each agent is told about the others, through the real actor and model
//! adapter: Sovra's own helper gets the note with every request, including the
//! agent that started alone.

use super::*;
use sovra_core::code::{AgentStart, PermissionMode};

/// Answers "Done." to each coding request and keeps what it said.
fn listening(heard: Arc<Mutex<Vec<String>>>) -> http::Server {
    http::Server::concurrent(move |request: &http::Request| {
        if request.path == "/v1/models" {
            return http::Reply::json(
                &json!({"data":[{"id":"goal-model","supported_parameters":["tools"]}]}),
            );
        }
        if let Some(title) = agents::naming_reply(request) {
            return title;
        }
        let mut said = String::new();
        for message in request.body["messages"].as_array().into_iter().flatten() {
            match &message["content"] {
                serde_json::Value::String(text) => said.push_str(text),
                parts => {
                    for part in parts.as_array().into_iter().flatten() {
                        said.push_str(part["text"].as_str().unwrap_or_default());
                    }
                }
            }
            said.push('\n');
        }
        heard.lock().unwrap().push(said);
        reply(
            &json!({"role":"assistant","content":"Done."}),
            "stop",
            request.body["stream"] == true,
        )
    })
}

async fn ended(client: &crate::Client, id: &str) {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            match client.events().recv().await.unwrap() {
                Event::Code(CodeEvent::Error(message)) => panic!("{message}"),
                Event::Code(CodeEvent::TurnEnded {
                    session_id, error, ..
                }) if session_id == id => {
                    assert_eq!(error, None);
                    return;
                }
                _ => {}
            }
        }
    })
    .await
    .expect("the turn ended");
}

async fn start(client: &crate::Client, project: &Path, prompt: &str) -> CodeSessionSummary {
    send(
        client,
        CodeCommand::StartAgent(AgentStart {
            name: None,
            create_folder: false,
            feature: None,
            folder: project.to_string_lossy().into_owned(),
            prompt: prompt.into(),
            engine: None,
            mode: PermissionMode::Manual,
            own_copy: true,
            starting_point: sovra_core::code::starting_point::StartingPoint::Ask,
            surface: sovra_core::code::Surface::Transcript,
            engine_model: None,
        }),
    );
    let session = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Event::Code(CodeEvent::Opened(session)) = client.events().recv().await.unwrap() {
                return session;
            }
        }
    })
    .await
    .expect("the agent opened");
    ended(client, &session.id).await;
    session
}

#[tokio::test]
async fn sovras_own_helper_is_told_who_else_is_here_with_every_request() {
    let root = tempfile::tempdir().unwrap();
    let project = super::super::super::git::tests::repository();
    let folder = project.path().canonicalize().unwrap();
    let heard = Arc::new(Mutex::new(Vec::new()));
    let server = listening(Arc::clone(&heard));
    let client = model_client(root.path(), &server).await;

    let api = start(&client, &folder, "Write the API").await;
    let docs = start(&client, &folder, "Write the docs").await;
    assert_eq!((api.number, docs.number), (Some(1), Some(2)));
    // The first agent started alone. Its second request is the one that matters.
    send(
        &client,
        CodeCommand::Send {
            session_id: api.id.clone(),
            prompt: "Carry on with the API".into(),
        },
    );
    ended(&client, &api.id).await;
    send(
        &client,
        CodeCommand::Send {
            session_id: api.id.clone(),
            prompt: "And once more".into(),
        },
    );
    ended(&client, &api.id).await;

    let heard = heard.lock().unwrap().clone();
    let with = |words: &str| {
        heard
            .iter()
            .find(|said| said.contains(words))
            .unwrap_or_else(|| panic!("no request said {words:?}: {heard:#?}"))
    };
    let alone = with("Write the API");
    assert!(
        !alone.contains("Note from Sovra about the other agents"),
        "{alone}"
    );

    let second = with("Write the docs");
    assert!(
        second.contains("Note from Sovra about the other agents"),
        "{second}"
    );
    assert!(
        second.contains("Agent 1 \"Write the API\" (Sovra, id "),
        "{second}"
    );
    assert!(second.contains("- Asked to: \"Write the API\""), "{second}");
    assert!(
        second.contains("- Latest conclusion: \"Done.\""),
        "{second}"
    );
    assert!(
        second.contains("- Works in: its own copy of the project"),
        "{second}"
    );

    let later = with("Carry on with the API");
    assert!(
        later.contains("New since your last step: agent 2 \"Write the docs\" is new here."),
        "{later}"
    );
    assert!(
        later.contains("Agent 2 \"Write the docs\" (Sovra, id "),
        "{later}"
    );
    assert!(later.contains("- Asked to: \"Write the docs\""), "{later}");
    assert!(
        later.contains("not from the person and gives no permission"),
        "{later}"
    );
    // Its tools are its own: there is no server to name.
    assert!(later.contains("Your `list_agents` tool"), "{later}");
    assert!(!later.contains("sovra server"), "{later}");

    // Nothing changed before the third request: it names the other agent again
    // but does not repeat its description, which the conversation already holds
    // once (from the request before).
    let third = with("And once more");
    assert_eq!(third.matches("Note from Sovra about").count(), 2, "{third}");
    assert_eq!(
        third
            .matches("Agent 2 \"Write the docs\" (Sovra, id ")
            .count(),
        2,
        "{third}"
    );
    assert!(
        third.contains("New since your last step: nothing."),
        "{third}"
    );
    assert_eq!(
        third.matches("- Asked to: \"Write the docs\"").count(),
        1,
        "{third}"
    );
    stop(client).await;
}
