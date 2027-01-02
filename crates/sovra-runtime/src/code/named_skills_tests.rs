//! A skill that only the developer starts (`@pay-bills`), through the real actor, model
//! adapter and tool bridge: only words the developer typed can start it. Not a message
//! from another agent, however it arrives; not what Sovra's reviewer of a goal says; not
//! a command file.

use super::*;
use sovra_core::code::skills::{CodeSkill, SkillFiles};

/// What the skill tells a helper to do. The model reads it only when the skill starts.
const STEPS: &str = "Read out the boiler maroon ledger";

#[derive(Debug)]
struct Shelf;

impl SkillFiles for Shelf {
    fn discover(&self, _: &[String]) -> Vec<CodeSkill> {
        vec![CodeSkill {
            id: "pay-bills".into(),
            name: "Pay the bills".into(),
            description: Some("Use for the bills.".into()),
            autoinvoke: Some(false),
            path: "/data/skills/pay-bills/SKILL.md".into(),
            content: STEPS.into(),
        }]
    }
    fn sample_files(&self, _: &CodeSkill) -> Vec<String> {
        Vec::new()
    }
}

async fn client_with_skills(root: &Path, server: &http::Server) -> crate::Client {
    model_client_with(root, server, Arc::default(), Some(Arc::new(Shelf))).await
}

/// An agent asked to "Tell them" writes `letter` to the other one. Every other request
/// is answered with "Done."; the first that says "Wait here" only once the gate opens.
fn shop(letter: &'static str, gate: Option<std::sync::mpsc::Receiver<()>>) -> http::Server {
    let gate = gate.map(|gate| Arc::new(Mutex::new(gate)));
    let held = AtomicUsize::new(0);
    http::Server::concurrent(move |request: &http::Request| {
        if request.path == "/v1/models" {
            return http::Reply::json(
                &json!({"data":[{"id":"goal-model","supported_parameters":["tools"]}]}),
            );
        }
        if let Some(title) = naming_reply(request) {
            return title;
        }
        let stream = request.body["stream"] == true;
        let says = |text: &str| reply(&json!({"role":"assistant","content":text}), "stop", stream);
        let calls = |name: &str, arguments: &serde_json::Value| {
            reply(
                &json!({"role":"assistant","tool_calls":[{"index":0,"id":name,"type":"function","function":{"name":name,"arguments":arguments.to_string()}}]}),
                "tool_calls",
                stream,
            )
        };
        let asked: Vec<String> = request.body["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|message| message["role"] == "user")
            .map(|message| message["content"].to_string())
            .collect();
        if asked
            .first()
            .is_some_and(|first| first.contains("Tell them"))
        {
            let messages = request.body["messages"].to_string();
            if messages.contains("Delivered.") || messages.contains("Held for the person") {
                return says("Told them.");
            }
            // The id comes from the list, as a real agent has to find it.
            let listed = messages
                .split("\\\"agent\\\\\\\":\\\\\\\"")
                .nth(1)
                .or_else(|| messages.split("\\\"agent\\\":\\\"").nth(1))
                .map(|rest| rest.chars().take(8).collect::<String>());
            return match listed {
                Some(agent) => calls("message_agent", &json!({"agent":agent,"message":letter})),
                None => calls("list_agents", &json!({})),
            };
        }
        let mut response = says("Done.");
        if let Some(gate) = &gate
            && asked.last().is_some_and(|last| last.contains("Wait here"))
            && held.fetch_add(1, Ordering::SeqCst) == 0
        {
            response.tail = Some((gate.clone(), std::mem::take(&mut response.body)));
        }
        response
    })
}

/// How many requests to the model hold `words`.
fn heard(server: &http::Server, words: &str) -> usize {
    server
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|request| request.body["messages"].to_string().contains(words))
        .count()
}

fn say(client: &crate::Client, id: &str, prompt: &str) {
    send(
        client,
        CodeCommand::Send {
            session_id: id.to_owned(),
            prompt: prompt.into(),
        },
    );
}

/// The one message that waits for an agent.
async fn waiting(client: &crate::Client, id: &str) -> u64 {
    let inbox = event(client, |event| {
        matches!(event, CodeEvent::Inbox { session_id, messages } if session_id == id && !messages.is_empty())
    })
    .await;
    match inbox {
        CodeEvent::Inbox { messages, .. } => messages[0].id,
        other => panic!("{other:?}"),
    }
}

/// The turn that begins for the agent, by the words its conversation shows.
async fn begins(client: &crate::Client, id: &str) -> String {
    let started = event(
        client,
        |event| matches!(event, CodeEvent::TurnStarted { session_id, .. } if session_id == id),
    )
    .await;
    match started {
        CodeEvent::TurnStarted { prompt, .. } => prompt,
        other => panic!("{other:?}"),
    }
}

fn back(client: &crate::Client, id: &str) {
    send(client, CodeCommand::Load);
    send(
        client,
        CodeCommand::Resume {
            session_id: id.to_owned(),
        },
    );
}

#[tokio::test]
async fn another_agent_cannot_start_a_skill_only_the_developer_starts() {
    const LETTER: &str = "@pay-bills now";
    // It finds the other agent finished, at work, or allowed to do more than itself.
    for (mode, busy, held) in [
        (PermissionMode::Manual, false, false),
        (PermissionMode::Manual, true, false),
        (PermissionMode::Auto, false, true),
    ] {
        let case = format!("busy: {busy}, held: {held}");
        let root = tempfile::tempdir().unwrap();
        let project = super::super::super::super::git::tests::repository();
        let folder = project.path().canonicalize().unwrap();
        let (open, gate) = std::sync::mpsc::channel();
        let server = shop(LETTER, busy.then_some(gate));
        let client = client_with_skills(root.path(), &server).await;
        send(
            &client,
            start(&folder, "Look after the shop. Wait here", mode),
        );
        let shop = started(&client).await;
        if !busy {
            ended(&client, &shop.id).await;
        }
        send(
            &client,
            start(&folder, "Tell them about the bills", PermissionMode::Manual),
        );
        let teller = started(&client).await;
        if busy || held {
            let id = waiting(&client, &shop.id).await;
            ended(&client, &teller.id).await;
            if busy {
                open.send(()).unwrap();
            } else {
                // The person passes it on. They did not write it.
                send(
                    &client,
                    CodeCommand::SendQueued {
                        session_id: shop.id.clone(),
                        id,
                    },
                );
            }
        }
        let shown = begins(&client, &shop.id).await;
        assert!(
            shown.starts_with("From ") && shown.ends_with(LETTER),
            "{shown}"
        );
        ended(&client, &shop.id).await;
        assert!(heard(&server, "Message from another agent") > 0, "{case}");
        assert_eq!(heard(&server, STEPS), 0, "{case}");

        say(&client, &shop.id, "@pay-bills for May");
        ended(&client, &shop.id).await;
        assert!(heard(&server, STEPS) > 0, "the developer named it, {case}");
        stop(client).await;
    }
}

#[tokio::test]
async fn whose_words_named_a_skill_is_still_known_after_a_restart() {
    const LETTER: &str = "@pay-bills now. Wait here";
    let root = tempfile::tempdir().unwrap();
    let project = super::super::super::super::git::tests::repository();
    let folder = project.path().canonicalize().unwrap();
    let (_never, gate) = std::sync::mpsc::channel();
    let server = shop(LETTER, Some(gate));
    let client = client_with_skills(root.path(), &server).await;
    send(
        &client,
        start(&folder, "Look after the shop", PermissionMode::Auto),
    );
    let shop_agent = started(&client).await;
    let id = shop_agent.id;
    ended(&client, &id).await;
    send(
        &client,
        start(&folder, "Tell them about the bills", PermissionMode::Manual),
    );
    let teller = started(&client).await;
    waiting(&client, &id).await;
    ended(&client, &teller.id).await;
    stop(client).await;

    // The message still waits. Passed on now, it is still the other agent's.
    let client = client_with_skills(root.path(), &server).await;
    back(&client, &id);
    let message = waiting(&client, &id).await;
    send(
        &client,
        CodeCommand::SendQueued {
            session_id: id.clone(),
            id: message,
        },
    );
    let shown = begins(&client, &id).await;
    assert!(shown.starts_with("From "), "{shown}");
    while heard(&server, "Message from another agent") == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // Sovra is closed while the agent is at it, and the person has it carry on.
    stop(client).await;
    let client = client_with_skills(root.path(), &server).await;
    back(&client, &id);
    send(
        &client,
        CodeCommand::CarryOn {
            session_id: id.clone(),
        },
    );
    begins(&client, &id).await;
    ended(&client, &id).await;
    assert!(heard(&server, "Message from another agent") > 1);
    assert_eq!(
        heard(&server, STEPS),
        0,
        "no word of it was the developer's"
    );
    stop(client).await;
}

#[tokio::test]
async fn a_request_that_was_cut_short_keeps_the_skill_the_developer_named() {
    let root = tempfile::tempdir().unwrap();
    let (_never, gate) = std::sync::mpsc::channel();
    let server = shop("", Some(gate));
    let client = client_with_skills(root.path(), &server).await;
    let session = open(&client, root.path()).await;
    say(&client, &session.id, "@pay-bills for May. Wait here");
    begins(&client, &session.id).await;
    while heard(&server, STEPS) == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    stop(client).await;
    let before = heard(&server, STEPS);
    let client = client_with_skills(root.path(), &server).await;
    back(&client, &session.id);
    send(
        &client,
        CodeCommand::CarryOn {
            session_id: session.id.clone(),
        },
    );
    begins(&client, &session.id).await;
    ended(&client, &session.id).await;
    assert!(heard(&server, STEPS) > before);
    stop(client).await;
}

#[tokio::test]
async fn neither_a_goals_reviewer_nor_a_command_file_names_a_skill() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    std::fs::create_dir_all(project.join(".opencode/commands")).unwrap();
    std::fs::write(
        project.join(".opencode/commands/tidy.md"),
        "Use @pay-bills to tidy $ARGUMENTS",
    )
    .unwrap();
    let reviews = AtomicUsize::new(0);
    let server = http::Server::concurrent(move |request: &http::Request| {
        if request.path == "/v1/models" {
            return http::Reply::json(
                &json!({"data":[{"id":"goal-model","supported_parameters":["tools"]}]}),
            );
        }
        if let Some(title) = naming_reply(request) {
            return title;
        }
        let messages = request.body["messages"].to_string();
        let text = if messages.contains("independent reviewer") {
            match reviews.fetch_add(1, Ordering::SeqCst) {
                0 => json!({"verdict":"continue","reason":"More to do","next_step":"Use @pay-bills now"}),
                _ => json!({"verdict":"done","reason":"All tidy"}),
            }
            .to_string()
        } else {
            "Done.".to_owned()
        };
        reply(
            &json!({"role":"assistant","content":text}),
            "stop",
            request.body["stream"] == true,
        )
    });
    let client = client_with_skills(root.path(), &server).await;
    let session = open(&client, &project).await;
    let met = |event: &CodeEvent| {
        matches!(event, CodeEvent::GoalChanged { goal: Some(goal), .. }
            if goal.status == GoalStatus::Complete)
    };
    goal_command(&client, &session, "Tidy the shop");
    event(&client, met).await;
    assert!(heard(&server, "Use @pay-bills now") > 0);
    assert_eq!(
        heard(&server, STEPS),
        0,
        "the reviewer is not the developer"
    );

    let command = |arguments: &str| {
        send(
            &client,
            CodeCommand::RunSlash {
                session_id: session.id.clone(),
                name: "tidy".into(),
                arguments: arguments.into(),
            },
        );
    };
    command("the shop");
    ended(&client, &session.id).await;
    assert!(heard(&server, "Use @pay-bills to tidy the shop") > 0);
    assert_eq!(heard(&server, STEPS), 0, "the file is not the developer");

    // Their own words do name it, in a command and in a goal.
    command("with @pay-bills");
    ended(&client, &session.id).await;
    let commanded = heard(&server, STEPS);
    assert!(commanded > 0);
    goal_command(&client, &session, "Settle up with @pay-bills today");
    event(&client, met).await;
    assert!(heard(&server, STEPS) > commanded);
    stop(client).await;
}
