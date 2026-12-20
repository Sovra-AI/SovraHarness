//! What the live Agents page needs from the runtime, through the real actor: each
//! agent's own number, a saved conversation read without opening it, and a message
//! to an agent that is not the one on screen.

use super::*;
use sovra_core::code::CodeEntry;
use sovra_core::code::inbox::Delivery;

/// Says "All tidy." to every request; the first one that mentions "Wait here" is
/// held until the test lets it go.
fn patient_server(gate: Arc<Mutex<std::sync::mpsc::Receiver<()>>>) -> http::Server {
    let held = AtomicUsize::new(0);
    http::Server::concurrent(move |request: &http::Request| {
        if request.path == "/v1/models" {
            return http::Reply::json(
                &json!({"data":[{"id":"goal-model","supported_parameters":["tools"]}]}),
            );
        }
        let stream = request.body["stream"] == true;
        let mut response = reply(
            &json!({"role":"assistant","content":"All tidy."}),
            "stop",
            stream,
        );
        let wanted_tools = request.body["tools"]
            .as_array()
            .is_some_and(|tools| !tools.is_empty());
        if wanted_tools
            && request.body["messages"].to_string().contains("Wait here")
            && held.fetch_add(1, Ordering::SeqCst) == 0
        {
            response.tail = Some((gate.clone(), std::mem::take(&mut response.body)));
        }
        response
    })
}

/// The next Code event that is `want`ed; every event passed on the way is checked
/// with `allowed`.
async fn until(
    client: &crate::Client,
    allowed: impl Fn(&CodeEvent) -> bool,
    want: impl Fn(&CodeEvent) -> bool,
) -> CodeEvent {
    let seen = Mutex::new(Vec::new());
    let found = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Event::Code(event) = client.events().recv().await.unwrap() {
                assert!(allowed(&event), "unexpected {event:?}");
                if want(&event) {
                    return event;
                }
                seen.lock().unwrap().push(format!("{event:?}"));
            }
        }
    })
    .await;
    found.unwrap_or_else(|deadline| panic!("{deadline}; saw {:#?}", seen.lock().unwrap()))
}

fn no_error(event: &CodeEvent) -> bool {
    !matches!(event, CodeEvent::Error(_))
}

fn ended(id: &str) -> impl Fn(&CodeEvent) -> bool {
    let id = id.to_owned();
    move |event| matches!(event, CodeEvent::TurnEnded { session_id, .. } if *session_id == id)
}

async fn peek(client: &crate::Client, id: &str) -> CodeEvent {
    send(
        client,
        CodeCommand::Peek {
            session_id: id.to_owned(),
        },
    );
    // Reading what was saved must never open the session or replace what a
    // running one shows.
    until(
        client,
        |event| {
            !matches!(
                event,
                CodeEvent::Error(_)
                    | CodeEvent::Opened(_)
                    | CodeEvent::ConversationRestored { .. }
                    | CodeEvent::Loaded { .. }
            )
        },
        |event| matches!(event, CodeEvent::Peeked { .. }),
    )
    .await
}

fn numbers(sessions: &[CodeSessionSummary]) -> Vec<(&str, Option<u32>)> {
    sessions
        .iter()
        .map(|session| (session.id.as_str(), session.number))
        .collect()
}

#[tokio::test]
async fn every_agent_keeps_its_number_across_a_restart_and_a_freed_one_is_reused() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("code");
    let first = client(&root);
    let one = open(&first, &temp.path().join("one")).await;
    let two = open(&first, &temp.path().join("two")).await;
    let three = open(&first, &temp.path().join("three")).await;
    assert_eq!(
        [one.number, two.number, three.number],
        [Some(1), Some(2), Some(3)]
    );
    // Opening the first one again moves it up the list; its number stays.
    send(
        &first,
        CodeCommand::Resume {
            session_id: one.id.clone(),
        },
    );
    match next(&first).await {
        CodeEvent::Opened(session) => assert_eq!(session.number, Some(1)),
        other => panic!("{other:?}"),
    }
    send(
        &first,
        CodeCommand::Archive {
            session_id: two.id.clone(),
        },
    );
    until(&first, no_error, |event| {
        matches!(event, CodeEvent::Archived { .. })
    })
    .await;
    stop(first).await;

    let second = client(&root);
    send(&second, CodeCommand::Load);
    let CodeEvent::Loaded { sessions, .. } = until(&second, no_error, |event| {
        matches!(event, CodeEvent::Loaded { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(
        numbers(&sessions),
        [
            (one.id.as_str(), Some(1)),
            (three.id.as_str(), Some(3)),
            (two.id.as_str(), None)
        ]
    );
    // A new agent takes the number the archived one gave up.
    send(
        &second,
        CodeCommand::Open {
            folder: temp.path().join("four").to_str().unwrap().to_owned(),
        },
    );
    match until(&second, no_error, |event| {
        matches!(event, CodeEvent::Opened(_))
    })
    .await
    {
        CodeEvent::Opened(session) => assert_eq!(session.number, Some(2)),
        other => panic!("{other:?}"),
    }
    // The archived one, brought back, gets the next free number.
    send(
        &second,
        CodeCommand::Resume {
            session_id: two.id.clone(),
        },
    );
    match until(&second, no_error, |event| {
        matches!(event, CodeEvent::Opened(_))
    })
    .await
    {
        CodeEvent::Opened(session) => {
            assert_eq!(session.id, two.id);
            assert_eq!(session.number, Some(4));
        }
        other => panic!("{other:?}"),
    }
    stop(second).await;
}

#[tokio::test]
async fn a_list_saved_before_numbers_is_numbered_oldest_first() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("code");
    let first = client(&root);
    let one = open(&first, &temp.path().join("one")).await;
    let two = open(&first, &temp.path().join("two")).await;
    stop(first).await;
    // What an earlier Sovra wrote: the same sessions with no numbers.
    let path = root.join("sessions.json");
    let mut book: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for session in book["sessions"].as_array_mut().unwrap() {
        assert!(session.as_object_mut().unwrap().remove("number").is_some());
    }
    std::fs::write(&path, serde_json::to_vec(&book).unwrap()).unwrap();

    let second = client(&root);
    let sessions = load(&second).await;
    assert_eq!(
        numbers(&sessions),
        [(two.id.as_str(), Some(2)), (one.id.as_str(), Some(1))]
    );
    stop(second).await;
}

#[tokio::test]
async fn a_saved_conversation_is_read_without_opening_it_and_any_agent_can_be_messaged() {
    let root = tempfile::tempdir().unwrap();
    let (release, gate) = std::sync::mpsc::channel();
    let gate = Arc::new(Mutex::new(gate));
    let server = patient_server(gate.clone());
    let first = model_client(root.path(), &server).await;
    let a = open(&first, &root.path().join("a")).await;
    let b = open(&first, &root.path().join("b")).await;
    send(
        &first,
        CodeCommand::Send {
            session_id: a.id.clone(),
            prompt: "Say hi".into(),
        },
    );
    until(&first, no_error, ended(&a.id)).await;
    stop(first).await;

    // After a restart nothing has been opened: the list is all there is.
    let second = model_client(root.path(), &server).await;
    let before = load(&second).await;
    assert_eq!(
        before.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        [b.id.as_str(), a.id.as_str()]
    );

    match peek(&second, &a.id).await {
        CodeEvent::Peeked {
            session_id,
            transcript: Some(transcript),
            error: None,
        } => {
            assert_eq!(session_id, a.id);
            assert!(!transcript.running);
            assert_eq!(
                transcript.entries.first(),
                Some(&CodeEntry::Prompt("Say hi".into()))
            );
            assert!(transcript.entries.iter().any(
                |entry| matches!(entry, CodeEntry::Reply { text, .. } if text == "All tidy.")
            ));
        }
        other => panic!("{other:?}"),
    }
    // An agent that never spoke has nothing saved, and says so at once.
    assert_eq!(
        peek(&second, &b.id).await,
        CodeEvent::Peeked {
            session_id: b.id.clone(),
            transcript: None,
            error: None,
        }
    );
    // Peeking moved nothing: the list is in the order it was, with the same numbers.
    assert_eq!(load(&second).await, before);

    // A message to an agent that was never opened in this run goes out the usual
    // way, and its saved conversation arrives with it.
    send(
        &second,
        CodeCommand::Send {
            session_id: a.id.clone(),
            prompt: "Wait here".into(),
        },
    );
    until(&second, no_error, |event| {
        matches!(event, CodeEvent::ConversationRestored { session_id, .. } if *session_id == a.id)
    })
    .await;
    until(&second, no_error, |event| {
        matches!(event, CodeEvent::TurnStarted { session_id, prompt } if *session_id == a.id && prompt == "Wait here")
    })
    .await;
    // It is running now: a peek has nothing to add and replaces nothing.
    assert_eq!(
        peek(&second, &a.id).await,
        CodeEvent::Peeked {
            session_id: a.id.clone(),
            transcript: None,
            error: None,
        }
    );
    // While it works, another message waits for it, exactly as from its own page.
    send(
        &second,
        CodeCommand::Send {
            session_id: a.id.clone(),
            prompt: "Use tabs".into(),
        },
    );
    match until(&second, no_error, |event| {
        matches!(event, CodeEvent::Inbox { .. })
    })
    .await
    {
        CodeEvent::Inbox {
            session_id,
            messages,
        } => {
            assert_eq!(session_id, a.id);
            assert_eq!(messages.len(), 1);
            assert_eq!(messages[0].text, "Use tabs");
            assert_eq!(messages[0].delivery, Delivery::Steer);
        }
        other => panic!("{other:?}"),
    }
    // A blank message is refused for any agent, with the usual words.
    send(
        &second,
        CodeCommand::Queue {
            session_id: a.id.clone(),
            prompt: "   ".into(),
        },
    );
    match until(
        &second,
        |_| true,
        |event| matches!(event, CodeEvent::Error(_)),
    )
    .await
    {
        CodeEvent::Error(message) => {
            assert_eq!(message, "Describe what you'd like the helper to do.");
        }
        other => panic!("{other:?}"),
    }
    // The other agent works meanwhile.
    send(
        &second,
        CodeCommand::Send {
            session_id: b.id.clone(),
            prompt: "Say hi".into(),
        },
    );
    until(&second, no_error, ended(&b.id)).await;

    release.send(()).unwrap();
    until(&second, no_error, ended(&a.id)).await;
    drop(release);

    // Someone else's session id is refused.
    send(
        &second,
        CodeCommand::Peek {
            session_id: "nobody".into(),
        },
    );
    until(
        &second,
        |event| !matches!(event, CodeEvent::Peeked { .. }),
        |event| matches!(event, CodeEvent::Error(_)),
    )
    .await;
    stop(second).await;
}

/// Seen live: after a restart every agent said it had worked "just now".
#[tokio::test]
async fn when_an_agent_last_worked_is_kept_across_a_restart() {
    let root = tempfile::tempdir().unwrap();
    let (_release, gate) = std::sync::mpsc::channel();
    let server = patient_server(Arc::new(Mutex::new(gate)));
    let first = model_client(root.path(), &server).await;
    let worked = open(&first, &root.path().join("worked")).await;
    let idle = open(&first, &root.path().join("idle")).await;
    let before = crate::now().0;
    send(
        &first,
        CodeCommand::Send {
            session_id: worked.id.clone(),
            prompt: "Say hi".into(),
        },
    );
    until(&first, no_error, ended(&worked.id)).await;
    stop(first).await;
    let after = crate::now().0;

    let saved = || {
        let path = root.path().join("code").join("sessions.json");
        let book: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let sessions = book["sessions"].as_array().unwrap().clone();
        move |id: &str| {
            sessions
                .iter()
                .find(|session| session["id"] == id)
                .unwrap()
                .get("last_active")
                .and_then(serde_json::Value::as_i64)
        }
    };
    let at = saved()(&worked.id).expect("when it last worked is saved");
    assert!((before..=after).contains(&at), "{before} {at} {after}");
    assert_eq!(saved()(&idle.id), None, "it never did anything");

    // Starting again, reading it and opening it are not the agent's doing.
    let second = model_client(root.path(), &server).await;
    load(&second).await;
    peek(&second, &worked.id).await;
    send(
        &second,
        CodeCommand::Resume {
            session_id: worked.id.clone(),
        },
    );
    until(&second, no_error, |event| {
        matches!(event, CodeEvent::Opened(_))
    })
    .await;
    stop(second).await;
    assert_eq!(saved()(&worked.id), Some(at));
    assert_eq!(saved()(&idle.id), None);
}

/// Closing Sovra over an agent that waits, hours later, is not the agent's doing.
#[tokio::test]
async fn closing_over_a_waiting_agent_keeps_when_it_asked() {
    let root = tempfile::tempdir().unwrap();
    let (_held, gate) = std::sync::mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let server = http::Server::concurrent(move |request: &http::Request| {
        if request.path == "/v1/models" {
            return http::Reply::json(
                &json!({"data":[{"id":"goal-model","supported_parameters":["tools"]}]}),
            );
        }
        // Long enough after the turn began to tell the two apart.
        let _ = gate
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_millis(600));
        reply(
            &json!({"role":"assistant","tool_calls":[{"index":0,"id":"run","type":"function","function":{"name":"run_command","arguments":"{\"command\":\"make deploy\"}"}}]}),
            "tool_calls",
            request.body["stream"] == true,
        )
    });
    let client = model_client(root.path(), &server).await;
    let session = open(&client, &root.path().join("shop")).await;
    send(
        &client,
        CodeCommand::Send {
            session_id: session.id.clone(),
            prompt: "Deploy it".into(),
        },
    );
    until(&client, no_error, |event| {
        matches!(event, CodeEvent::Call { call, .. } if call.state == sovra_core::code::CallState::Asking)
    })
    .await;
    let asked = crate::now().0;
    let saved = || {
        let book: serde_json::Value = serde_json::from_slice(
            &std::fs::read(root.path().join("code").join("sessions.json")).unwrap(),
        )
        .unwrap();
        book["sessions"][0]["last_active"].as_i64().expect("a time")
    };
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    // Already kept while it waits: Sovra may be stopped without closing.
    assert!(
        asked - saved() < 400,
        "{} ms before it asked",
        asked - saved()
    );
    stop(client).await;
    assert!(saved() <= asked, "{} ms after it asked", saved() - asked);
}
