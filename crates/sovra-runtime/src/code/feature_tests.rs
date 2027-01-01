//! One feature, several agents, through the real actor, git, model adapter and tool
//! bridge: a shared goal, one message to several agents, a file two agents want at
//! once, a helper told mid-turn that another joined, and what is remembered of
//! agents' copies after Sovra starts again.

use super::*;
use std::path::PathBuf;
use std::sync::mpsc;

use sovra_core::code::feature::{Feature, Reach};
use sovra_core::code::starting_point::StartingPoint;
use sovra_core::code::{AgentStart, CallState, CodeAnswer, PermissionMode};

/// A helper whose answers depend on its request:
/// - "Hold on": asks to read `evidence.txt`, in a reply that is not finished until
///   `open` is released, then says so;
/// - "Write shared": writes `shared.txt` and says what came of it;
/// - anything else: "Done.".
///
/// Every coding request it was sent is kept in `heard`.
/// What ends a streamed reply.
const END: &str = "data: [DONE]\n\n";

fn helper(
    heard: Arc<Mutex<Vec<(String, String)>>>,
    open: Arc<Mutex<mpsc::Receiver<()>>>,
) -> http::Server {
    http::Server::concurrent(move |request: &http::Request| {
        if request.path == "/v1/models" {
            return http::Reply::json(
                &json!({"data":[{"id":"goal-model","supported_parameters":["tools"]}]}),
            );
        }
        if let Some(title) = agents::naming_reply(request) {
            return title;
        }
        let stream = request.body["stream"] == true;
        let mut said = String::new();
        // What the person (or Sovra in their place) asked last, and how often a
        // write was asked for: another agent's request is quoted in the notes, so
        // the whole conversation would not tell whose words they are.
        let mut asked = String::new();
        let mut results = 0;
        let mut writes = 0;
        for message in request.body["messages"].as_array().into_iter().flatten() {
            results += usize::from(message["role"] == "tool");
            let mut text = String::new();
            match &message["content"] {
                serde_json::Value::String(whole) => text.push_str(whole),
                parts => {
                    for part in parts.as_array().into_iter().flatten() {
                        text.push_str(part["text"].as_str().unwrap_or_default());
                    }
                }
            }
            if message["role"] == "user" {
                let last = text.trim_end().lines().last().unwrap_or_default();
                writes += usize::from(last.starts_with("Write shared"));
                asked = last.to_owned();
            }
            said.push_str(&text);
            said.push('\n');
        }
        heard.lock().unwrap().push((asked.clone(), said));
        let says = |text: &str| reply(&json!({"role":"assistant","content":text}), "stop", stream);
        let calls = |id: &str, name: &str, arguments: &serde_json::Value| {
            reply(
                &json!({"role":"assistant","tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":name,"arguments":arguments.to_string()}}]}),
                "tool_calls",
                stream,
            )
        };
        if asked == "Hold on" {
            if results > 0 {
                return says("Held on.");
            }
            // The reply stays open, as a slow model's does, and other requests
            // are answered meanwhile.
            let mut held = calls("read-1", "read_file", &json!({"path": "evidence.txt"}));
            assert!(
                stream && held.body.ends_with(END),
                "a streamed reply can be held"
            );
            held.body.truncate(held.body.len() - END.len());
            held.tail = Some((Arc::clone(&open), END.into()));
            return held;
        }
        if asked.starts_with("Write shared") {
            // Each such request asks for one more write.
            if results >= writes {
                return says("That is settled.");
            }
            return calls(
                &format!("write-{results}"),
                "write_file",
                &json!({"path": "shared.txt", "content": "mine"}),
            );
        }
        says("Done.")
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

async fn ended(client: &crate::Client, id: &str) {
    event(
        client,
        |event| matches!(event, CodeEvent::TurnEnded { session_id, error: None, .. } if session_id == id),
    )
    .await;
}

/// Starts an agent and returns it as soon as it is open, still working.
async fn begin(
    client: &crate::Client,
    project: &Path,
    prompt: &str,
    own_copy: bool,
    goal: Option<&str>,
) -> CodeSessionSummary {
    send(
        client,
        CodeCommand::StartAgent(AgentStart {
            name: None,
            create_folder: false,
            folder: project.to_string_lossy().into_owned(),
            prompt: prompt.into(),
            engine: None,
            mode: PermissionMode::Manual,
            own_copy,
            starting_point: StartingPoint::Ask,
            feature: goal.and_then(Feature::new),
        }),
    );
    match event(client, |event| matches!(event, CodeEvent::Opened(_))).await {
        CodeEvent::Opened(session) => session,
        other => panic!("{other:?}"),
    }
}

async fn start(
    client: &crate::Client,
    project: &Path,
    prompt: &str,
    own_copy: bool,
    goal: Option<&str>,
) -> CodeSessionSummary {
    let session = begin(client, project, prompt, own_copy, goal).await;
    ended(client, &session.id).await;
    session
}

struct Office {
    root: tempfile::TempDir,
    #[expect(dead_code, reason = "keeps the project's folder until the test ends")]
    project: tempfile::TempDir,
    folder: PathBuf,
    heard: Arc<Mutex<Vec<(String, String)>>>,
    open: mpsc::Sender<()>,
    server: http::Server,
}

impl Office {
    fn new() -> Self {
        let project = super::super::super::git::tests::repository();
        let heard = Arc::new(Mutex::new(Vec::new()));
        let (open, gate) = mpsc::channel();
        Self {
            root: tempfile::tempdir().unwrap(),
            folder: project.path().canonicalize().unwrap(),
            project,
            server: helper(Arc::clone(&heard), Arc::new(Mutex::new(gate))),
            heard,
            open,
        }
    }

    async fn client(&self) -> crate::Client {
        model_client(self.root.path(), &self.server).await
    }

    /// Everything the last request that asked `words` carried.
    fn heard(&self, words: &str) -> String {
        let heard = self.heard.lock().unwrap().clone();
        heard
            .iter()
            .rev()
            .find(|(asked, _)| asked == words)
            .map_or_else(
                || panic!("no request asked {words:?}: {heard:#?}"),
                |(_, said)| said.clone(),
            )
    }
}

#[tokio::test]
async fn agents_started_under_one_goal_share_a_feature_and_each_is_told_it() {
    let office = Office::new();
    let client = office.client().await;
    let goal = "Build the photo page for the club";

    let upload = start(&client, &office.folder, "Add the upload", false, Some(goal)).await;
    // The same words, spaced and capitalised another way, are the same goal.
    let gallery = start(
        &client,
        &office.folder,
        "Add the gallery",
        false,
        Some("build  the photo page for the Club"),
    )
    .await;
    let shop = start(
        &client,
        &office.folder,
        "Add the till",
        false,
        Some("Open a shop"),
    )
    .await;
    let alone = start(&client, &office.folder, "Tidy the notes", false, None).await;

    let feature = upload.feature.clone().expect("a feature");
    assert_eq!(feature.goal, goal);
    assert_eq!(feature.id.len(), 16, "Sovra gives a new feature its id");
    assert_eq!(gallery.feature.as_ref().map(|f| &f.id), Some(&feature.id));
    assert_ne!(shop.feature.as_ref().map(|f| &f.id), Some(&feature.id));
    assert_eq!(alone.feature, None);

    // The first agent was alone, and was told the whole goal all the same.
    let first = office.heard("Add the upload");
    assert!(
        first.contains("The person set one overall goal for several agents, and you are one of them: \"Build the photo page for the club\"."),
        "{first}"
    );
    let second = office.heard("Add the gallery");
    assert!(
        second.contains("1 other agent is working toward it, marked \"on your goal\" below."),
        "{second}"
    );
    assert!(
        second.contains("Agent 1 \"Add the upload\" (Sovra, id ")
            && second.contains("on your goal"),
        "{second}"
    );
    let other = office.heard("Add the till");
    assert!(
        other.contains("- Asked to: \"Add the upload\", as part of another goal: \"Build the photo page for the club\""),
        "{other}"
    );

    // It is saved with the agent: Sovra reads it again when it starts.
    stop(client).await;
    let client = office.client().await;
    send(&client, CodeCommand::Load);
    let CodeEvent::Loaded { sessions, .. } =
        event(&client, |event| matches!(event, CodeEvent::Loaded { .. })).await
    else {
        unreachable!()
    };
    let saved = sessions.iter().find(|s| s.id == gallery.id).expect("saved");
    assert_eq!(saved.feature, gallery.feature);
    stop(client).await;
}

#[tokio::test]
async fn one_message_goes_to_idle_and_busy_agents_and_says_what_became_of_each() {
    let office = Office::new();
    let client = office.client().await;
    let finished = start(&client, &office.folder, "Write the docs", false, None).await;
    let busy = begin(&client, &office.folder, "Hold on", false, None).await;
    event(
        &client,
        |event| matches!(event, CodeEvent::TurnStarted { session_id, .. } if *session_id == busy.id),
    )
    .await;
    // Half a message of the person's own waits in the finished agent's box.
    send(
        &client,
        CodeCommand::SaveDraft {
            session_id: finished.id.clone(),
            draft: "Also check the".into(),
        },
    );
    event(
        &client,
        |event| matches!(event, CodeEvent::DraftSaved { session_id, .. } if *session_id == finished.id),
    )
    .await;

    send(
        &client,
        CodeCommand::TellAgents {
            session_ids: vec![
                busy.id.clone(),
                finished.id.clone(),
                "nobody".into(),
                busy.id.clone(),
            ],
            message: "Use tabs, not spaces".into(),
        },
    );
    let CodeEvent::AgentsTold { message, reached } = event(&client, |event| {
        matches!(event, CodeEvent::AgentsTold { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(message, "Use tabs, not spaces");
    assert_eq!(reached.len(), 3, "nobody gets it twice: {reached:?}");
    assert_eq!(
        (reached[0].session_id.as_str(), &reached[0].result),
        (busy.id.as_str(), &Ok(Reach::Now))
    );
    assert_eq!(
        (reached[1].session_id.as_str(), &reached[1].result),
        (finished.id.as_str(), &Ok(Reach::StartsAgain))
    );
    assert!(reached[2].result.is_err(), "{reached:?}");

    // The finished agent was started again with the words as the person's own.
    ended(&client, &finished.id).await;
    let again = office.heard("Use tabs, not spaces");
    assert!(again.contains("Write the docs"), "{again}");
    // The busy one reads them in the turn it is in, once it gets to its next step.
    office.open.send(()).unwrap();
    ended(&client, &busy.id).await;
    let steered = office.heard("Hold on");
    assert!(
        steered.contains("the developer sent: Use tabs, not spaces"),
        "{steered}"
    );

    // Saying something to an agent changes nothing about what it may do.
    send(&client, CodeCommand::Load);
    let CodeEvent::Loaded { sessions, .. } =
        event(&client, |event| matches!(event, CodeEvent::Loaded { .. })).await
    else {
        unreachable!()
    };
    assert!(sessions.iter().all(|s| s.mode == PermissionMode::Manual));
    // Its own half-typed words are left as they were.
    assert_eq!(
        sessions
            .iter()
            .find(|s| s.id == finished.id)
            .map(|s| s.draft.as_str()),
        Some("Also check the")
    );

    // Nothing to say, or nobody to say it to, sends nothing.
    send(
        &client,
        CodeCommand::TellAgents {
            session_ids: vec![finished.id.clone()],
            message: "  ".into(),
        },
    );
    let refused = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Event::Code(CodeEvent::Error(message)) = client.events().recv().await.unwrap() {
                return message;
            }
        }
    })
    .await
    .expect("refused");
    assert_eq!(refused, "Write what the sessions should know.");
    // A command is for one agent's own box: it goes to nobody.
    send(
        &client,
        CodeCommand::TellAgents {
            session_ids: vec![finished.id.clone()],
            message: "/compact".into(),
        },
    );
    let refused = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            match client.events().recv().await.unwrap() {
                Event::Code(CodeEvent::Error(message)) => return message,
                Event::Code(CodeEvent::AgentsTold { .. } | CodeEvent::TurnStarted { .. }) => {
                    panic!("a command was sent to an agent")
                }
                _ => {}
            }
        }
    })
    .await
    .expect("refused");
    assert!(refused.starts_with("Write plain words here."), "{refused}");
    stop(client).await;
}

#[tokio::test]
async fn an_agent_that_is_being_stopped_gets_the_message_once_it_has_stopped() {
    let office = Office::new();
    let client = office.client().await;
    let busy = begin(&client, &office.folder, "Hold on", false, None).await;
    event(
        &client,
        |event| matches!(event, CodeEvent::TurnStarted { session_id, .. } if *session_id == busy.id),
    )
    .await;

    // Stop, and in the same moment a message to several agents that names it.
    send(
        &client,
        CodeCommand::Stop {
            session_id: busy.id.clone(),
        },
    );
    send(
        &client,
        CodeCommand::TellAgents {
            session_ids: vec![busy.id.clone()],
            message: "Now use tabs".into(),
        },
    );
    let CodeEvent::AgentsTold { reached, .. } = event(&client, |event| {
        matches!(event, CodeEvent::AgentsTold { .. })
    })
    .await
    else {
        unreachable!()
    };
    // Never "got it now": the turn that is being stopped reads nothing more.
    assert_eq!(reached[0].result, Ok(Reach::StartsAgain), "{reached:?}");

    // The agent is started again with the words, as the person's own request.
    event(
        &client,
        |event| matches!(event, CodeEvent::TurnStarted { session_id, prompt } if *session_id == busy.id && prompt == "Now use tabs"),
    )
    .await;
    ended(&client, &busy.id).await;
    let again = office.heard("Now use tabs");
    assert!(again.trim_end().ends_with("Now use tabs"), "{again}");
    // Nothing is left waiting in its box.
    send(&client, CodeCommand::Load);
    event(&client, |event| matches!(event, CodeEvent::Loaded { .. })).await;
    let _ = office.open.send(());
    stop(client).await;
}

async fn step(client: &crate::Client, id: &str, state: CallState) -> sovra_core::code::CodeCall {
    match event(client, |event| {
        matches!(event, CodeEvent::Call { session_id, call } if session_id == id && call.state == state)
    })
    .await
    {
        CodeEvent::Call { call, .. } => call,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn sovras_helper_is_refused_a_file_another_agent_is_changing_and_told_who_has_it() {
    let office = Office::new();
    let client = office.client().await;
    // The first agent asks to write the file, and the person has not answered.
    let first = begin(&client, &office.folder, "Write shared", false, None).await;
    let asking = step(&client, &first.id, CallState::Asking).await;

    let second = begin(&client, &office.folder, "Write shared too", false, None).await;
    let refused = step(&client, &second.id, CallState::Refused).await;
    assert_eq!(
        refused.note.as_deref(),
        Some(
            "Not changed: shared.txt is being changed in another session right now. Session 1 \"Write shared\" (Sovra) has it."
        )
    );
    ended(&client, &second.id).await;
    let told = office.heard("Write shared too");
    assert!(
        told.contains("Sovra did not make this change: agent 1 \\\"Write shared\\\" (Sovra) is changing shared.txt right now, in this same folder"),
        "{told}"
    );

    // The first agent's turn ends: the file is free, and the second is asked as usual.
    send(
        &client,
        CodeCommand::Answer {
            session_id: first.id.clone(),
            call_id: asking.call_id,
            answer: CodeAnswer::Decline,
        },
    );
    ended(&client, &first.id).await;
    send(
        &client,
        CodeCommand::Send {
            session_id: second.id.clone(),
            prompt: "Write shared again".into(),
        },
    );
    let asked = step(&client, &second.id, CallState::Asking).await;
    send(
        &client,
        CodeCommand::Answer {
            session_id: second.id.clone(),
            call_id: asked.call_id,
            answer: CodeAnswer::Decline,
        },
    );
    ended(&client, &second.id).await;
    stop(client).await;
}

#[tokio::test]
async fn a_helper_in_a_long_turn_is_told_once_that_another_agent_joined() {
    let office = Office::new();
    let client = office.client().await;
    let long = begin(&client, &office.folder, "Hold on", false, None).await;
    event(
        &client,
        |event| matches!(event, CodeEvent::TurnStarted { session_id, .. } if *session_id == long.id),
    )
    .await;
    // Two agents join while it waits for its model; each turn of theirs ends.
    let docs = start(&client, &office.folder, "Write the docs", false, None).await;
    start(&client, &office.folder, "Write the tests", false, None).await;
    // A second request of an agent already known is no news.
    send(
        &client,
        CodeCommand::Send {
            session_id: docs.id.clone(),
            prompt: "And the index".into(),
        },
    );
    ended(&client, &docs.id).await;

    office.open.send(()).unwrap();
    ended(&client, &long.id).await;
    let after = office.heard("Hold on");
    assert!(
        after.contains("Note from Sovra: another agent started on this project while you work."),
        "{after}"
    );
    assert_eq!(
        after
            .matches("Note from Sovra: another agent started")
            .count(),
        2,
        "{after}"
    );
    assert!(
        after.contains("Agent 2 \\\"Write the docs\\\" (Sovra, id "),
        "{after}"
    );
    assert!(
        after.contains("Agent 3 \\\"Write the tests\\\" (Sovra, id "),
        "{after}"
    );
    assert!(
        after.contains("verified fixture"),
        "it came with the step's result: {after}"
    );
    assert!(
        !after.contains("the developer sent"),
        "never as the person's words: {after}"
    );
    stop(client).await;
}

#[tokio::test]
async fn after_a_restart_agents_whose_work_is_not_brought_in_are_still_known_with_their_files() {
    let office = Office::new();
    let client = office.client().await;
    let upload = start(&client, &office.folder, "Add the upload", true, None).await;
    let gallery = start(&client, &office.folder, "Add the gallery", true, None).await;
    // Both changed the same file in their own copies; one of them saved its work.
    for session in [&upload, &gallery] {
        std::fs::write(Path::new(&session.folder).join("app.txt"), &session.title).unwrap();
    }
    std::fs::write(Path::new(&upload.folder).join("upload.txt"), "new").unwrap();
    let git = |args: &[&str]| {
        let done = std::process::Command::new("git")
            .arg("-C")
            .arg(&gallery.folder)
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            done.status.success(),
            "{}",
            String::from_utf8_lossy(&done.stderr)
        );
    };
    git(&["add", "-A"]);
    git(&["commit", "-m", "gallery"]);
    stop(client).await;

    let client = office.client().await;
    send(&client, CodeCommand::Load);
    let mut seen = BTreeMap::new();
    while seen.len() < 2 {
        if let CodeEvent::CopyChanges { session_id, files } = event(&client, |event| {
            matches!(event, CodeEvent::CopyChanges { .. })
        })
        .await
        {
            seen.insert(session_id, files);
        }
    }
    assert_eq!(seen[&upload.id], ["app.txt", "upload.txt"]);
    assert_eq!(seen[&gallery.id], ["app.txt"], "saved work counts too");

    // Neither has worked since the restart, and a third agent is told about both.
    let third = start(&client, &office.folder, "Fix the footer", true, None).await;
    let told = office.heard("Fix the footer");
    for name in ["Add the upload", "Add the gallery"] {
        assert!(
            told.contains(&format!("\"{name}\" (Sovra, id "))
                && told.contains("finished, its work is not yet in the project"),
            "{name}: {told}"
        );
    }
    assert!(
        told.contains("- Files changed: \"app.txt\", \"upload.txt\""),
        "{told}"
    );
    assert_ne!(third.folder, upload.folder);
    stop(client).await;
}

#[tokio::test]
async fn a_session_whose_helper_is_working_is_not_saved_or_pushed_from_under_it() {
    use sovra_core::code::ship::{self, ShipState, Target};

    let office = Office::new();
    let client = office.client().await;
    let busy = begin(&client, &office.folder, "Hold on", false, None).await;
    event(
        &client,
        |event| matches!(event, CodeEvent::TurnStarted { session_id, .. } if *session_id == busy.id),
    )
    .await;
    std::fs::write(office.folder.join("half.rs"), "// half written\n").unwrap();

    for target in [Target::Save, Target::PushProject] {
        send(
            &client,
            CodeCommand::Ship {
                session_id: busy.id.clone(),
                target,
                message: "Too early".into(),
            },
        );
        let told = event(
            &client,
            |event| matches!(event, CodeEvent::Shipping { session_id, .. } if *session_id == busy.id),
        )
        .await;
        let CodeEvent::Shipping { step, state, .. } = told else {
            unreachable!()
        };
        assert_eq!(
            (step, state),
            (
                target.step(),
                ShipState::Failed(ship::STILL_WORKING.to_owned())
            )
        );
    }
    let log = std::process::Command::new("git")
        .arg("-C")
        .arg(&office.folder)
        .args(["log", "-1", "--format=%s"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&log.stdout).trim(),
        "First",
        "nothing was saved while the helper worked"
    );

    office.open.send(()).unwrap();
    ended(&client, &busy.id).await;
    stop(client).await;
}
