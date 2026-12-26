//! Claude on `OpenRouter` is asked to keep what it was sent once a message uses tools,
//! and nobody else is.

#![allow(
    clippy::unwrap_used,
    reason = "integration fixture failures must fail the test"
)]

#[path = "../../../tests/support/model_http.rs"]
#[allow(dead_code, reason = "shared with tests that read more of a request")]
mod http;

use http::{Reply, Request, Server};
use serde_json::{Value, json};
use sovra_adk::{AdkHarness, ArtifactSaver};
use sovra_core::{AgentConfig, models::*};

/// The model uses its first tool once, then answers.
fn answer(request: &Request) -> Reply {
    let messages = request.body["messages"].as_array().unwrap();
    let worked = messages.iter().any(|message| message["role"] == "tool");
    let (delta, reason) = if worked {
        (json!({"role":"assistant","content":"Noted."}), "stop")
    } else {
        let tool = &request.body["tools"][0]["function"]["name"];
        (
            json!({"role":"assistant","tool_calls":[
                {"index":0,"id":"call-1","type":"function","function":{"name":tool,"arguments":"{}"}}
            ]}),
            "tool_calls",
        )
    };
    let chunk = |delta: Value, reason: Value| {
        json!({"id":"fixture","object":"chat.completion.chunk","created":1,"model":"fixture",
            "choices":[{"index":0,"delta":delta,"finish_reason":reason}]})
    };
    Reply {
        status: 200,
        content_type: "text/event-stream",
        body: format!(
            "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
            chunk(delta, Value::Null),
            chunk(json!({}), json!(reason)),
        ),
        tail: None,
    }
}

/// What each request of one message said about the cache.
async fn asked(kind: ProviderKind, model: &str) -> Vec<Option<Value>> {
    let server = Server::new(answer);
    let mut connection = ModelConnection::new("fixture", kind);
    connection.base_url = format!("{}/v1", server.url());
    connection.authentication = Authentication::None;
    let model = ModelInfo {
        id: model.into(),
        supported_parameters: vec!["tools".into()],
        ..Default::default()
    };
    let harness = AdkHarness::from_selected_model(
        &AgentConfig::default(),
        &connection,
        &model,
        &ModelSecret::default(),
    )
    .unwrap()
    .with_artifact_saver(ArtifactSaver::from_fn(|_| async { Err("full".into()) }))
    .unwrap();
    let (events, received) = async_channel::unbounded();
    harness.run_prompt("chat", "Hello", &events).await;
    while let Ok(event) = received.try_recv() {
        assert!(
            !matches!(event, sovra_core::Event::AgentError { .. }),
            "{event:?}"
        );
    }
    let requests = server.requests.lock().unwrap();
    requests
        .iter()
        .map(|request| request.body.get("cache_control").cloned())
        .collect()
}

#[tokio::test]
async fn claude_on_openrouter_is_asked_to_keep_a_message_that_uses_tools() {
    let asks = asked(ProviderKind::OpenRouter, "anthropic/claude-sonnet-5.6").await;
    assert_eq!(asks, [None, Some(json!({"type":"ephemeral"}))]);
}

#[tokio::test]
async fn services_that_keep_it_by_themselves_are_not_asked() {
    for (kind, model) in [
        (ProviderKind::OpenRouter, "openai/gpt-5.6"),
        (
            ProviderKind::OpenAiCompatible,
            "anthropic/claude-sonnet-5.6",
        ),
    ] {
        assert_eq!(asked(kind, model).await, [None, None], "{kind:?} {model}");
    }
}
