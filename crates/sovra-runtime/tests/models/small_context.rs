//! Local models with a 32K window must be able to chat: Sovra's own instructions
//! and tool descriptions are well under that many tokens.

use super::*;

#[tokio::test]
async fn a_32k_local_model_answers_a_greeting() {
    let server = Server::concurrent(move |request| match request.path.as_str() {
        "/api/tags" => Reply::json(&json!({"models":[{"model":"qwen2.5-coder:7b"}]})),
        "/api/show" => Reply::json(
            &json!({"capabilities":["completion","tools","insert"],"model_info":{"qwen2.context_length":32_768}}),
        ),
        "/api/version" | "/" => Reply::json(&json!({"version":"0.12.0"})),
        "/v1/chat/completions" => {
            let chunk = |text: &str, finish: Value| {
                format!(
                    "data: {}\n\n",
                    json!({"id":"s","object":"chat.completion.chunk","created":1,"model":"qwen2.5-coder:7b",
                        "choices":[{"index":0,"delta":{"role":"assistant","content":text},"finish_reason":finish}]})
                )
            };
            Reply {
                status: 200,
                content_type: "text/event-stream",
                body: format!(
                    "{}{}data: [DONE]\n\n",
                    chunk("Hello!", Value::Null),
                    chunk("", json!("stop"))
                ),
                tail: None,
            }
        }
        other => panic!("unexpected path {other}"),
    });
    let mut connection = ModelConnection::new("ollama", ProviderKind::Ollama);
    connection.base_url = server.url();
    let fixture = Fixture::new(connection, None);
    let client = fixture.start();
    let snapshot = catalog(&client).await;
    assert_eq!(snapshot.models[0].context_length, Some(32_768));
    let key = ModelKey {
        connection_id: "ollama".into(),
        model_id: "qwen2.5-coder:7b".into(),
    };
    send(&client, ModelCommand::Activate { key: key.clone() });
    event(&client, |e| {
        matches!(e, Event::Models(ModelEvent::PreferencesChanged(p)) if p.active.as_ref() == Some(&key))
    })
    .await;
    client
        .send(Command::RunPrompt {
            context: None,
            session_id: "small".into(),
            prompt: "hello!".into(),
        })
        .unwrap();
    let outcome = event(&client, |e| {
        matches!(e, Event::AgentChunk { .. } | Event::AgentError { .. })
    })
    .await;
    assert!(matches!(outcome, Event::AgentChunk { .. }), "{outcome:?}");
    stop(client).await;
}

#[tokio::test]
async fn an_8k_local_model_answers_a_question() {
    let server = Server::concurrent(move |request| match request.path.as_str() {
        "/api/tags" => Reply::json(&json!({"models":[{"model":"llama3:8b"}]})),
        "/api/show" => Reply::json(
            &json!({"capabilities":["completion","tools"],"model_info":{"llama.context_length":8_192}}),
        ),
        "/api/version" | "/" => Reply::json(&json!({"version":"0.40.16"})),
        "/v1/chat/completions" => {
            let chunk = |text: &str, finish: Value| {
                format!(
                    "data: {}\n\n",
                    json!({"id":"s","object":"chat.completion.chunk","created":1,"model":"llama3:8b",
                        "choices":[{"index":0,"delta":{"role":"assistant","content":text},"finish_reason":finish}]})
                )
            };
            Reply {
                status: 200,
                content_type: "text/event-stream",
                body: format!(
                    "{}{}data: [DONE]\n\n",
                    chunk("Use LibreELEC with Kodi.", Value::Null),
                    chunk("", json!("stop"))
                ),
                tail: None,
            }
        }
        other => panic!("unexpected path {other}"),
    });
    let mut connection = ModelConnection::new("ollama", ProviderKind::Ollama);
    connection.base_url = server.url();
    let fixture = Fixture::new(connection, None);
    let client = fixture.start();
    let snapshot = catalog(&client).await;
    assert_eq!(snapshot.models[0].context_length, Some(8_192));
    let key = ModelKey {
        connection_id: "ollama".into(),
        model_id: "llama3:8b".into(),
    };
    send(&client, ModelCommand::Activate { key: key.clone() });
    event(&client, |e| {
        matches!(e, Event::Models(ModelEvent::PreferencesChanged(p)) if p.active.as_ref() == Some(&key))
    })
    .await;
    client
        .send(Command::RunPrompt {
            context: None,
            session_id: "small-8k".into(),
            prompt: "What software runs on a Raspberry Pi connected to a TV?".into(),
        })
        .unwrap();
    let outcome = event(&client, |e| {
        matches!(e, Event::AgentChunk { .. } | Event::AgentError { .. })
    })
    .await;
    assert!(matches!(outcome, Event::AgentChunk { .. }), "{outcome:?}");
    stop(client).await;
}

#[tokio::test]
async fn a_128_token_trained_ollama_model_is_rejected_for_chat() {
    let server = Server::concurrent(move |request| match request.path.as_str() {
        "/api/tags" => Reply::json(&json!({"models":[{
            "model":"sovra-my-medium-model:latest",
            "capabilities":["completion"],
            "details":{"family":"gpt2","context_length":128}
        }]})),
        "/api/show" => Reply::json(&json!({
            "capabilities":["completion"],
            "parameters":"num_ctx 128",
            "model_info":{"general.architecture":"gpt2","gpt2.context_length":128}
        })),
        "/api/version" | "/" => Reply::json(&json!({"version":"0.40.16"})),
        other => panic!("unexpected path {other}"),
    });
    let mut connection = ModelConnection::new("ollama", ProviderKind::Ollama);
    connection.base_url = server.url();
    let fixture = Fixture::new(connection, None);
    let client = fixture.start();
    let snapshot = catalog(&client).await;
    assert_eq!(snapshot.models[0].context_length, Some(128));
    assert!(!snapshot.models[0].can_chat());
    let key = ModelKey {
        connection_id: "ollama".into(),
        model_id: "sovra-my-medium-model:latest".into(),
    };
    send(&client, ModelCommand::Activate { key });
    let error = event(&client, |e| {
        matches!(e, Event::Models(ModelEvent::Error(_)))
    })
    .await;
    assert!(
        matches!(&error, Event::Models(ModelEvent::Error(msg)) if msg.contains("too small")),
        "{error:?}"
    );
    stop(client).await;
}
