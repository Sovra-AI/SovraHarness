//! The engine client driven over in-memory pipes, with the test playing the engine.
//! Message shapes follow what Grok Build and the Claude adapter really send.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use sovra_core::Event;
use sovra_core::code::acp::ToolServer;
use sovra_core::code::engine::ENGINES;
use sovra_core::code::{CallKind, CallState, CodeAnswer, CodeCall, CodeEvent, PermissionMode};
use sovra_core::terminal::HostOs;
use tokio::io::{
    AsyncBufReadExt as _, AsyncWriteExt as _, BufReader, DuplexStream, Lines, ReadHalf, WriteHalf,
};

use super::{Connection, EngineSession, Start, Turn};
use crate::code::events::Events;
use crate::code::turn::Shared;

const ROOT: &str = "/home/ada/shop";

#[cfg(unix)]
#[tokio::test]
async fn installer_output_is_drained_but_only_a_bounded_tail_is_kept() {
    let result = super::install(
        "i=0; while [ \"$i\" -lt 1200 ]; do printf '%100s\\n' x; i=$((i + 1)); done; printf 'Error: final installer failure\\n' >&2; exit 1",
        None,
        None,
    )
    .await;

    assert!(matches!(
        result,
        Err(error) if error == "Error: final installer failure"
    ));
}

#[tokio::test]
async fn installer_output_tail_never_exceeds_its_memory_limit() {
    let (mut writer, reader) = tokio::io::duplex(4096);
    let mut printed = vec![b'a'; super::MAX_INSTALL_OUTPUT_BYTES];
    printed.extend_from_slice(b"tail");
    let expected_len = super::MAX_INSTALL_OUTPUT_BYTES;
    let (written, retained) = tokio::join!(
        async move { writer.write_all(&printed).await },
        super::read_output_tail(reader),
    );

    written.expect("the full installer output is accepted");
    let retained = retained.expect("the output pipe can be read");
    assert_eq!(retained.len(), expected_len);
    assert!(retained.ends_with(b"tail"));
}

/// The test's side of the pipes.
struct Engine {
    lines: Lines<BufReader<ReadHalf<DuplexStream>>>,
    out: WriteHalf<DuplexStream>,
}

impl Engine {
    async fn read(&mut self) -> Value {
        let line = tokio::time::timeout(Duration::from_secs(5), self.lines.next_line())
            .await
            .expect("the client wrote in time")
            .expect("pipe open")
            .expect("a line");
        serde_json::from_str(&line).expect("json")
    }

    async fn write(&mut self, message: Value) {
        self.out
            .write_all(format!("{message}\n").as_bytes())
            .await
            .expect("pipe open");
    }

    async fn result(&mut self, request: &Value, result: Value) {
        self.write(json!({ "jsonrpc": "2.0", "id": request["id"], "result": result }))
            .await;
    }

    async fn update(&mut self, update: Value) {
        self.write(json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s1", "update": update },
        }))
        .await;
    }

    /// Answers the hello and the new-session request the way a real engine does.
    async fn greet(&mut self, capabilities: Value, opened: Value) -> Value {
        let hello = self.read().await;
        assert_eq!(hello["method"], "initialize");
        assert_eq!(hello["params"]["protocolVersion"], 1);
        self.result(
            &hello,
            json!({ "protocolVersion": 1, "agentCapabilities": capabilities }),
        )
        .await;
        let open = self.read().await;
        self.result(&open, opened).await;
        open
    }
}

fn pipes() -> (Connection, Engine) {
    let (client, engine) = tokio::io::duplex(1 << 16);
    let (from_engine, to_engine) = tokio::io::split(client);
    let (from_client, to_client) = tokio::io::split(engine);
    (
        Connection::over(to_engine, from_engine, &tokio::runtime::Handle::current()),
        Engine {
            lines: BufReader::new(from_client).lines(),
            out: to_client,
        },
    )
}

fn start<'a>(
    resume: Option<&'a str>,
    servers: &'a [ToolServer],
    spawner: &'a tokio::runtime::Handle,
) -> Start<'a> {
    Start {
        engine: &ENGINES[0],
        folder: ROOT,
        environment: None,
        resume,
        servers,
        spawner,
        version: "1.2.3",
        home: None,
        without_key: false,
        mark: None,
    }
}

struct Project {
    shared: Arc<Shared>,
    events: Events,
    seen: async_channel::Receiver<Event>,
    named: async_channel::Receiver<String>,
    name: async_channel::Sender<String>,
}

impl Project {
    fn new(mode: PermissionMode) -> Self {
        let (events, seen) = async_channel::unbounded();
        let (name, named) = async_channel::unbounded();
        Self {
            shared: Arc::new(Shared::new("session-1", ROOT, mode)),
            events: events.into(),
            seen,
            named,
            name,
        }
    }

    fn turn(&self, prompt: &str) -> Turn {
        Turn {
            shared: Arc::clone(&self.shared),
            events: self.events.clone(),
            mode: *self
                .shared
                .mode
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            os: HostOs::current(),
            context: None,
            prompt: prompt.to_owned(),
            named: self.name.clone(),
        }
    }

    fn events(&self) -> Vec<CodeEvent> {
        let mut events = Vec::new();
        while let Ok(Event::Code(event)) = self.seen.try_recv() {
            events.push(event);
        }
        events
    }

    fn rows(&self) -> Vec<CodeCall> {
        self.events()
            .into_iter()
            .filter_map(|event| match event {
                CodeEvent::Call { call, .. } => Some(call),
                _ => None,
            })
            .collect()
    }

    /// Waits for a card to be put up, then answers it.
    async fn answer(&self, call_id: &str, answer: CodeAnswer) {
        for _ in 0..500 {
            if self.shared.answer(call_id, answer.clone()).is_some() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        panic!("no card for {call_id}");
    }
}

async fn opened(engine: &mut Engine, modes: Value) -> EngineSession {
    let handle = tokio::runtime::Handle::current();
    let connection = pipes_into(engine);
    let start = start(None, &[], &handle);
    let (session, _) = tokio::join!(
        EngineSession::open(connection, &start),
        engine.greet(
            json!({ "loadSession": true, "mcpCapabilities": { "http": true } }),
            json!({ "sessionId": "s1", "modes": modes }),
        ),
    );
    session.expect("the engine opened").0
}

/// Replaces `engine`'s pipes with fresh ones and returns the client's end.
fn pipes_into(engine: &mut Engine) -> Connection {
    let (connection, fresh) = pipes();
    *engine = fresh;
    connection
}

fn blank() -> Engine {
    pipes().1
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "keeps each test call a single expression"
)]
fn permission(id: u64, tool: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "session/request_permission",
        "params": {
            "sessionId": "s1",
            "toolCall": tool,
            "options": [
                { "optionId": "yes", "name": "Allow", "kind": "allow_once" },
                { "optionId": "always", "name": "Always", "kind": "allow_always" },
                { "optionId": "no", "name": "Reject", "kind": "reject_once" },
            ],
        },
    })
}

#[tokio::test]
async fn a_request_streams_text_steps_a_plan_and_a_title() {
    let mut engine = blank();
    let session = opened(&mut engine, json!(null)).await;
    let project = Project::new(PermissionMode::Auto);
    let play = async {
        let prompt = engine.read().await;
        assert_eq!(prompt["method"], "session/prompt");
        assert_eq!(prompt["params"]["sessionId"], "s1");
        assert_eq!(prompt["params"]["prompt"][0]["text"], "Make hello.py");
        // A maker's private notice and a log line are ignored.
        engine
            .write(json!({ "jsonrpc": "2.0", "method": "_x.ai/queue/changed", "params": {} }))
            .await;
        engine
            .out
            .write_all(b"not json at all\n")
            .await
            .expect("pipe");
        engine
            .update(json!({ "sessionUpdate": "session_info_update", "title": "Hello script" }))
            .await;
        engine
            .update(json!({
                "sessionUpdate": "plan",
                "entries": [{ "content": "Write it", "status": "in_progress" }],
            }))
            .await;
        engine
            .update(json!({
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": "Done." },
            }))
            .await;
        engine
            .update(json!({
                "sessionUpdate": "tool_call", "toolCallId": "c1", "kind": "edit",
                "title": "Write /home/ada/shop/hello.py", "status": "completed",
                "content": [{
                    "type": "diff", "path": "/home/ada/shop/hello.py",
                    "oldText": null, "newText": "print('hi')\n",
                }],
            }))
            .await;
        engine
            .result(&prompt, json!({ "stopReason": "end_turn" }))
            .await;
    };
    let (result, ()) = tokio::join!(session.run(project.turn("Make hello.py")), play);
    assert_eq!(result, Ok(()));
    assert_eq!(
        project.named.try_recv().ok().as_deref(),
        Some("Hello script")
    );
    let events = project.events();
    assert!(events.iter().any(|event| matches!(
        event,
        CodeEvent::Delta { thinking: false, text, .. } if text == "Done."
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        CodeEvent::Todos { items, .. } if items.len() == 1
    )));
    let row = events
        .iter()
        .find_map(|event| match event {
            CodeEvent::Call { call, .. } => Some(call),
            _ => None,
        })
        .expect("a step row");
    assert_eq!(row.kind, CallKind::Change);
    assert_eq!(row.state, CallState::Done);
    assert_eq!(row.summary, "Write hello.py");
    assert_eq!(row.change.as_ref().map(|c| c.created), Some(true));
}

#[tokio::test]
async fn an_edit_asks_in_careful_mode_and_runs_once_allowed() {
    let mut engine = blank();
    let session = opened(&mut engine, json!(null)).await;
    let project = Project::new(PermissionMode::Manual);
    let play = async {
        let prompt = engine.read().await;
        engine
            .write(permission(
                7,
                json!({
                    "toolCallId": "e1", "kind": "edit", "title": "Edit app.py",
                    "locations": [{ "path": "/home/ada/shop/app.py" }],
                }),
            ))
            .await;
        let answer = engine.read().await;
        assert_eq!(answer["id"], 7);
        assert_eq!(answer["result"]["outcome"]["outcome"], "selected");
        assert_eq!(answer["result"]["outcome"]["optionId"], "yes");
        engine
            .update(json!({
                "sessionUpdate": "tool_call_update", "toolCallId": "e1", "status": "completed",
            }))
            .await;
        engine
            .result(&prompt, json!({ "stopReason": "end_turn" }))
            .await;
    };
    let (result, (), ()) = tokio::join!(
        session.run(project.turn("Change it")),
        play,
        project.answer("e1", CodeAnswer::Allow),
    );
    assert_eq!(result, Ok(()));
    let states: Vec<_> = project.rows().iter().map(|row| row.state).collect();
    assert_eq!(
        states,
        [CallState::Asking, CallState::Running, CallState::Done]
    );
}

/// The record must never say that a step did not run when it did.
#[tokio::test]
async fn an_allowed_step_is_noted_as_running_before_the_engine_hears_of_it() {
    use crate::code::{store::Store, unfinished::Start};
    use sovra_core::code::unfinished::{History, RunId};

    let temp = tempfile::tempdir().unwrap();
    let (store, _) = Store::open(temp.path().join("code")).unwrap();
    let mut engine = blank();
    let session = opened(&mut engine, json!(null)).await;
    let mut project = Project::new(PermissionMode::Manual);
    let id = "a".repeat(64);
    project.shared = Arc::new(Shared::new(&id, ROOT, PermissionMode::Manual));
    project
        .events
        .records
        .open(store.clone(), RunId::new(&"b".repeat(64)));
    let serial = Arc::default();
    let before = project.events.begin_record(&Start {
        shared: &project.shared,
        serial: &serial,
        request: "Publish it",
        shown: None,
        named: &[],
        notices: &[],
        history: History::WithEngine,
        automatic: false,
    });
    assert_eq!(before, None);
    let play = async {
        let prompt = engine.read().await;
        engine
            .write(permission(
                7,
                json!({
                    "toolCallId": "p1", "kind": "execute", "title": "git push",
                    "rawInput": { "command": "git push" },
                }),
            ))
            .await;
        assert_eq!(engine.read().await["result"]["outcome"]["optionId"], "yes");
        let noted = store.unfinished().remove(0).1.unwrap();
        assert_eq!(noted.in_flight().count(), 1);
        assert_eq!(noted.waiting().count(), 0);
        engine
            .result(&prompt, json!({ "stopReason": "end_turn" }))
            .await;
    };
    let (result, (), ()) = tokio::join!(
        session.run(project.turn("Publish it")),
        play,
        project.answer("p1", CodeAnswer::Allow),
    );
    assert_eq!(result, Ok(()));
}

#[tokio::test]
async fn sovras_setting_answers_for_the_person_when_it_can() {
    let mut engine = blank();
    let session = opened(&mut engine, json!(null)).await;
    let project = Project::new(PermissionMode::Auto);
    let play = async {
        let prompt = engine.read().await;
        // A safe command inside the project: allowed without a card.
        engine
            .write(permission(
                1,
                json!({ "toolCallId": "ls", "kind": "execute", "title": "ls", "rawInput": { "command": "ls" } }),
            ))
            .await;
        assert_eq!(engine.read().await["result"]["outcome"]["optionId"], "yes");
        engine
            .result(&prompt, json!({ "stopReason": "end_turn" }))
            .await;
    };
    let (result, ()) = tokio::join!(session.run(project.turn("List")), play);
    assert_eq!(result, Ok(()));
    assert!(
        project
            .rows()
            .iter()
            .all(|row| row.state != CallState::Asking),
        "Auto never asked about a safe command"
    );

    // Planning refuses edits outright; the engine is told no.
    let project = Project::new(PermissionMode::Plan);
    let play = async {
        let prompt = engine.read().await;
        engine
            .write(permission(
                2,
                json!({
                    "toolCallId": "e", "kind": "edit", "title": "Edit a.py",
                    "locations": [{ "path": "/home/ada/shop/a.py" }],
                }),
            ))
            .await;
        assert_eq!(engine.read().await["result"]["outcome"]["optionId"], "no");
        engine
            .result(&prompt, json!({ "stopReason": "end_turn" }))
            .await;
    };
    let (result, ()) = tokio::join!(session.run(project.turn("Plan it")), play);
    assert_eq!(result, Ok(()));
    let refused = project.rows();
    assert_eq!(
        refused.last().map(|row| row.state),
        Some(CallState::Refused)
    );
    assert!(refused.last().and_then(|row| row.note.as_ref()).is_some());
}

#[tokio::test]
async fn declining_tells_the_engine_no_and_keeps_the_row_declined() {
    let mut engine = blank();
    let session = opened(&mut engine, json!(null)).await;
    let project = Project::new(PermissionMode::Manual);
    let play = async {
        let prompt = engine.read().await;
        engine
            .write(permission(
                3,
                json!({ "toolCallId": "rm", "kind": "execute", "title": "rm", "rawInput": { "command": "rm notes.txt" } }),
            ))
            .await;
        assert_eq!(engine.read().await["result"]["outcome"]["optionId"], "no");
        engine
            .update(json!({
                "sessionUpdate": "tool_call_update", "toolCallId": "rm", "status": "failed",
            }))
            .await;
        engine
            .result(&prompt, json!({ "stopReason": "end_turn" }))
            .await;
    };
    let (result, (), ()) = tokio::join!(
        session.run(project.turn("Tidy up")),
        play,
        project.answer("rm", CodeAnswer::Decline),
    );
    assert_eq!(result, Ok(()));
    assert_eq!(
        project.rows().last().map(|row| row.state),
        Some(CallState::Declined)
    );
}

#[tokio::test]
async fn stop_ends_open_questions_cancels_and_the_next_request_waits_its_turn() {
    let mut engine = blank();
    let session = opened(&mut engine, json!(null)).await;
    let project = Project::new(PermissionMode::Manual);
    let first = {
        let run = session.run(project.turn("Change it"));
        tokio::pin!(run);
        let prompt = tokio::select! {
            _ = &mut run => panic!("the request should still be running"),
            prompt = async {
                let prompt = engine.read().await;
                engine
                    .write(permission(
                        9,
                        json!({
                            "toolCallId": "e1", "kind": "edit", "title": "Edit app.py",
                            "locations": [{ "path": "/home/ada/shop/app.py" }],
                        }),
                    ))
                    .await;
                prompt
            } => prompt,
        };
        // Let the client put the card up, then press Stop (drop the request).
        tokio::select! {
            _ = &mut run => panic!("the request should wait on its card"),
            () = tokio::time::sleep(Duration::from_millis(50)) => {}
        }
        prompt
    };
    let ended = engine.read().await;
    assert_eq!(ended["id"], 9);
    assert_eq!(ended["result"]["outcome"]["outcome"], "cancelled");
    let cancel = engine.read().await;
    assert_eq!(cancel["method"], "session/cancel");
    assert!(cancel.get("id").is_none());
    assert_eq!(
        project.rows().last().map(|row| row.state),
        Some(CallState::Failed),
        "the open step is settled, not left spinning"
    );

    // The next request is not sent until the stopped one was answered.
    let next = Project::new(PermissionMode::Auto);
    let play = async {
        engine
            .result(&first, json!({ "stopReason": "cancelled" }))
            .await;
        let prompt = engine.read().await;
        assert_eq!(prompt["params"]["prompt"][0]["text"], "Again");
        // A late update from the stopped request is not shown in the new one.
        engine
            .result(&prompt, json!({ "stopReason": "end_turn" }))
            .await;
    };
    let (result, ()) = tokio::join!(session.run(next.turn("Again")), play);
    assert_eq!(result, Ok(()));
    assert_eq!(next.rows(), [] as [CodeCall; 0]);
}

#[tokio::test]
async fn the_working_mode_follows_sovras_setting_and_is_set_once() {
    let mut engine = blank();
    let session = opened(
        &mut engine,
        json!({
            "currentModeId": "auto",
            "availableModes": [{ "id": "default" }, { "id": "plan" }, { "id": "auto" }],
        }),
    )
    .await;
    let project = Project::new(PermissionMode::Auto);
    let play = async {
        let mode = engine.read().await;
        assert_eq!(mode["method"], "session/set_mode");
        assert_eq!(mode["params"]["modeId"], "default");
        engine.result(&mode, json!({})).await;
        let prompt = engine.read().await;
        engine
            .result(&prompt, json!({ "stopReason": "end_turn" }))
            .await;
        // Unchanged setting: straight to the prompt.
        let prompt = engine.read().await;
        assert_eq!(prompt["method"], "session/prompt");
        engine
            .result(&prompt, json!({ "stopReason": "max_tokens" }))
            .await;
    };
    let both = async {
        let first = session.run(project.turn("One")).await;
        let second = session.run(project.turn("Two")).await;
        (first, second)
    };
    let ((first, second), ()) = tokio::join!(both, play);
    assert_eq!(first, Ok(()));
    assert!(second.is_err_and(|notice| notice.contains("ran out of room")));
}

#[tokio::test]
async fn a_saved_conversation_is_reopened_and_its_replay_is_not_shown_again() {
    let handle = tokio::runtime::Handle::current();
    let (connection, mut engine) = pipes();
    let servers = [ToolServer {
        name: "sovra".into(),
        url: "http://127.0.0.1:1/mcp".into(),
        bearer: "token".into(),
    }];
    let start = start(Some("old-session"), &servers, &handle);
    let play = async {
        let hello = engine.read().await;
        assert_eq!(hello["params"]["clientInfo"]["version"], "1.2.3");
        engine
            .result(
                &hello,
                json!({
                    "protocolVersion": 1,
                    "agentCapabilities": { "loadSession": true, "mcpCapabilities": { "http": true } },
                }),
            )
            .await;
        let load = engine.read().await;
        assert_eq!(load["method"], "session/load");
        assert_eq!(load["params"]["sessionId"], "old-session");
        assert_eq!(load["params"]["mcpServers"][0]["name"], "sovra");
        // The engine replays the old conversation before it answers.
        engine
            .update(json!({
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": "old words" },
            }))
            .await;
        engine
            .result(
                &load,
                json!({
                    "configOptions": [{
                        "id": "model", "name": "Model", "type": "select", "currentValue": "a",
                        "options": [{ "value": "a", "name": "A" }],
                    }],
                }),
            )
            .await;
    };
    let (opened, ()) = tokio::join!(EngineSession::open(connection, &start), play);
    let (session, options) = opened.expect("reopened");
    assert!(session.resumed);
    assert_eq!(session.session, "old-session");
    assert_eq!(options.len(), 1);

    let project = Project::new(PermissionMode::Auto);
    let play = async {
        let prompt = engine.read().await;
        engine
            .result(&prompt, json!({ "stopReason": "end_turn" }))
            .await;
    };
    let (result, ()) = tokio::join!(session.run(project.turn("Carry on")), play);
    assert_eq!(result, Ok(()));
    assert!(project.events().is_empty(), "the replay was dropped");
}

#[tokio::test]
async fn an_engine_without_http_tools_or_saved_sessions_still_opens() {
    let handle = tokio::runtime::Handle::current();
    let (connection, mut engine) = pipes();
    let servers = [ToolServer {
        name: "sovra".into(),
        url: "http://127.0.0.1:1/mcp".into(),
        bearer: "token".into(),
    }];
    let start = start(Some("old-session"), &servers, &handle);
    let (opened, open) = tokio::join!(
        EngineSession::open(connection, &start),
        engine.greet(json!({}), json!({ "sessionId": "fresh" })),
    );
    let (session, _) = opened.expect("opened");
    assert_eq!(open["method"], "session/new");
    assert_eq!(open["params"]["mcpServers"], json!([]));
    assert!(!session.resumed);
    assert_eq!(session.session, "fresh");
    assert!(
        !session.tools,
        "it was offered Sovra's tools and did not take them"
    );
}

#[tokio::test]
async fn an_engine_has_sovras_tools_only_when_it_took_the_server() {
    let handle = tokio::runtime::Handle::current();
    let servers = [ToolServer {
        name: "sovra".into(),
        url: "http://127.0.0.1:1/mcp".into(),
        bearer: "token".into(),
    }];
    let takes = json!({ "mcpCapabilities": { "http": true } });
    for (offered, expected) in [(&servers[..], true), (&[][..], false)] {
        let (connection, mut engine) = pipes();
        let start = start(None, offered, &handle);
        let (opened, _) = tokio::join!(
            EngineSession::open(connection, &start),
            engine.greet(takes.clone(), json!({ "sessionId": "s" })),
        );
        assert_eq!(opened.expect("opened").0.tools, expected);
    }
}

fn two_agents() -> sovra_core::code::agent_talk::Briefing {
    use sovra_core::code::{CodeSessionSummary, agent_talk, board::AgentBoard};
    let session = |id: &str, number, title: &str| CodeSessionSummary {
        feature: None,
        last_active: None,
        number: Some(number),
        id: id.into(),
        title: title.into(),
        folder: "/p".into(),
        mode: PermissionMode::Manual,
        model: None,
        draft: String::new(),
        archived: false,
        device: None,
        language: None,
        worktree_root: None,
        project: None,
        thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
        engine: None,
        agent: None,
        surface: sovra_core::code::Surface::Transcript,
    };
    let mut board = AgentBoard::default();
    let now = sovra_core::Timestamp(1);
    board.apply(
        &CodeEvent::Loaded {
            sessions: vec![session("a", 1, "Mine"), session("b", 2, "Add upload")],
            sandboxed: false,
        },
        now,
    );
    for id in ["a", "b"] {
        board.apply(
            &CodeEvent::TurnStarted {
                session_id: id.into(),
                prompt: "Add upload to the photo page".into(),
            },
            now,
        );
    }
    agent_talk::brief(&board, "a", &mut agent_talk::Told::default()).expect("a neighbour")
}

#[test]
fn an_engine_without_sovras_tools_gets_the_list_but_is_not_told_to_call_them() {
    let briefing = two_agents();
    let with = super::super::neighbours::for_engine(Some(&briefing), true).expect("a note");
    assert!(
        with.contains("`list_agents` from the sovra server"),
        "{with}"
    );
    let without = super::super::neighbours::for_engine(Some(&briefing), false).expect("a note");
    assert!(without.contains("Agent 2 \"Add upload\""), "{without}");
    assert!(
        without.contains("- Asked to: \"Add upload to the photo page\""),
        "{without}"
    );
    for tool in [
        "list_agents",
        "message_agent",
        "sovra server",
        "search_knowledge",
    ] {
        assert!(!without.contains(tool), "{tool} in: {without}");
    }
    assert_eq!(super::super::neighbours::for_engine(None, false), None);
    // What goes to the engine is that text, whatever else there is to say.
    let told = super::context(None, None, false, Some(without.clone()), None).expect("context");
    assert_eq!(told, without);
}

#[tokio::test]
async fn sign_in_and_other_failures_read_plainly() {
    let handle = tokio::runtime::Handle::current();
    let (connection, mut engine) = pipes();
    let start = start(None, &[], &handle);
    let play = async {
        let hello = engine.read().await;
        engine.result(&hello, json!({ "protocolVersion": 1 })).await;
        let open = engine.read().await;
        engine
            .write(json!({
                "jsonrpc": "2.0", "id": open["id"],
                "error": { "code": -32000, "message": "Authentication required" },
            }))
            .await;
    };
    let (opened, ()) = tokio::join!(EngineSession::open(connection, &start), play);
    assert_eq!(opened.err().as_deref(), Some(ENGINES[0].sign_in_hint));

    // A newer protocol than this client knows.
    let (connection, mut engine) = pipes();
    let play = async {
        let hello = engine.read().await;
        engine.result(&hello, json!({ "protocolVersion": 2 })).await;
    };
    let (opened, ()) = tokio::join!(EngineSession::open(connection, &start), play);
    assert!(opened.is_err_and(|message| message.contains("Update Sovra")));

    // The program ends before it answers.
    let (connection, engine) = pipes();
    drop(engine);
    let opened = EngineSession::open(connection, &start).await;
    assert!(opened.is_err_and(|message| message.contains("stopped before it could start")));
}

#[tokio::test]
async fn a_question_sovra_does_not_serve_is_answered_not_left_waiting() {
    let mut engine = blank();
    let session = opened(&mut engine, json!(null)).await;
    let project = Project::new(PermissionMode::Auto);
    let play = async {
        let prompt = engine.read().await;
        engine
            .write(json!({
                "jsonrpc": "2.0", "id": "fs-1", "method": "fs/read_text_file",
                "params": { "path": "/etc/hosts" },
            }))
            .await;
        let refused = engine.read().await;
        assert_eq!(refused["id"], "fs-1");
        assert_eq!(refused["error"]["code"], -32601);
        engine
            .result(&prompt, json!({ "stopReason": "end_turn" }))
            .await;
    };
    let (result, ()) = tokio::join!(session.run(project.turn("Read")), play);
    assert_eq!(result, Ok(()));
}

#[tokio::test]
async fn an_engines_own_choice_can_be_changed() {
    let mut engine = blank();
    let session = opened(&mut engine, json!(null)).await;
    let play = async {
        let set = engine.read().await;
        assert_eq!(set["method"], "session/set_config_option");
        assert_eq!(set["params"]["configId"], "model");
        assert_eq!(set["params"]["value"], "b");
        engine
            .result(
                &set,
                json!({
                    "configOptions": [{
                        "id": "model", "name": "Model", "type": "select", "currentValue": "b",
                        "options": [{ "value": "a", "name": "A" }, { "value": "b", "name": "B" }],
                    }],
                }),
            )
            .await;
    };
    let (options, ()) = tokio::join!(session.set_option("model", "b"), play);
    assert_eq!(options.expect("changed")[0].current_name(), "B");
}

#[test]
fn context_says_only_what_there_is_to_say() {
    assert_eq!(super::context(None, None, false, None, None), None);
    let told = super::context(
        Some("Go"),
        Some("Board: Pi".into()),
        true,
        Some("Who else is here".into()),
        Some("Earlier".into()),
    )
    .expect("context");
    assert!(told.contains("written in Go"));
    assert!(told.contains("Board: Pi"));
    assert!(told.contains("search_knowledge"));
    assert!(told.contains("Who else is here"));
    assert!(told.ends_with("Earlier"));
}

/// Drives a real engine installed and signed in on this computer, with the real
/// knowledge tool server. Run by hand, naming the engine:
/// `SOVRA_LIVE_ENGINE=grok cargo test -p sovra-runtime --lib live_engine -- --ignored`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a signed-in engine on this computer and uses its account"]
#[expect(
    clippy::disallowed_methods,
    reason = "a hand-run test is told which engine to drive through the environment"
)]
async fn live_engine_searches_knowledge_and_writes_a_file() {
    let id = std::env::var("SOVRA_LIVE_ENGINE").expect("name an engine in SOVRA_LIVE_ENGINE");
    let engine = sovra_core::code::engine::engine(&id).expect("a known engine");
    let folder = tempfile::tempdir().expect("a folder");
    let root = folder
        .path()
        .canonicalize()
        .expect("a real path")
        .to_string_lossy()
        .into_owned();
    let handle = tokio::runtime::Handle::current();
    let knowledge = crate::code::knowledge::Knowledge::new(
        Arc::new(crate::code::knowledge::tests::Empty),
        crate::remembering::MemoryControl::new(),
        None,
    );
    let (board_events, _seen) = async_channel::unbounded::<Event>();
    let (reports, _reported) = async_channel::unbounded();
    let server = crate::code::knowledge::Server::start(
        Some(knowledge),
        board_events.into(),
        reports,
        &handle,
    )
    .await
    .expect("the knowledge server");
    let servers = [server.tool_for("live", "/code/site").expect("a secret")];
    let (session, _options) = EngineSession::start(Start {
        engine,
        folder: &root,
        environment: None,
        resume: None,
        servers: &servers,
        spawner: &handle,
        version: env!("CARGO_PKG_VERSION"),
        home: None,
        without_key: false,
        mark: None,
    })
    .await
    .expect("the engine started");

    let (events, seen) = async_channel::unbounded();
    let (name, _named) = async_channel::unbounded();
    let shared = Arc::new(Shared::new("live", &root, PermissionMode::Auto));
    let result = tokio::time::timeout(
        Duration::from_secs(300),
        session.run(Turn {
            shared,
            events: events.into(),
            mode: PermissionMode::Auto,
            os: HostOs::current(),
            context: super::context(None, None, true, None, None),
            prompt: "First use the search_knowledge tool to look up \"favourite editor\". Then create a file named hello.txt in this folder containing the single word hi. Answer in one short sentence.".into(),
            named: name,
        }),
    )
    .await
    .expect("the request finished in time");
    let mut rows = Vec::new();
    let mut said = String::new();
    while let Ok(Event::Code(event)) = seen.try_recv() {
        match event {
            CodeEvent::Call { call, .. } => {
                rows.push(format!("{:?} {}", call.state, call.summary));
            }
            CodeEvent::Delta {
                thinking: false,
                text,
                ..
            } => said.push_str(&text),
            _ => {}
        }
    }
    assert_eq!(result, Ok(()), "rows: {rows:#?}\nsaid: {said}");
    assert!(
        folder.path().join("hello.txt").is_file(),
        "no file written. rows: {rows:#?}\nsaid: {said}"
    );
    assert!(
        rows.iter().any(|row| row.contains("Search memory")),
        "the knowledge search never ran. rows: {rows:#?}\nsaid: {said}"
    );
    assert!(!said.trim().is_empty(), "the engine said nothing");
}

#[cfg(unix)]
#[tokio::test]
async fn an_installer_that_works_says_nothing_and_one_that_fails_says_why() {
    let home = tempfile::tempdir().expect("a folder");
    assert_eq!(
        super::install(
            "echo installing; touch installed-here",
            None,
            Some(home.path())
        )
        .await,
        Ok(())
    );
    assert!(
        home.path().join("installed-here").is_file(),
        "it runs in the home folder"
    );
    let failed = super::install(
        "echo downloading; echo 'curl: (6) Could not resolve host' >&2; exit 6",
        None,
        Some(home.path()),
    )
    .await;
    assert_eq!(failed, Err("curl: (6) Could not resolve host".to_owned()));
    // An error printed to the other pipe, in colour, still explains it.
    let coloured = super::install(
        "printf '\\033[0;31mError: not this way\\033[0m\\n\\033[2mDocs: see the site\\033[0m\\n'; exit 1",
        None,
        Some(home.path()),
    )
    .await;
    assert_eq!(coloured, Err("Error: not this way".to_owned()));
    let silent = super::install("exit 1", None, Some(home.path())).await;
    assert!(silent.is_err_and(|why| why.contains("without saying why")));
    // Nothing can be typed into an installer: one that waits for input ends at once.
    assert_eq!(
        super::install("read answer; test -z \"$answer\"", None, Some(home.path())).await,
        Ok(())
    );
}

/// The first request after Sovra stopped in the middle of one: the engine is put in
/// its asking mode even when it seems to be in it, and a push asks even in a mode
/// that never asks.
#[tokio::test]
async fn after_an_interruption_the_engine_asks_first_and_a_push_asks() {
    let mut engine = blank();
    let session = opened(
        &mut engine,
        json!({
            "currentModeId": "default",
            "availableModes": [{ "id": "default" }, { "id": "plan" }, { "id": "bypassPermissions" }],
        }),
    )
    .await;
    let project = Project::new(PermissionMode::Bypass);
    project.shared.set_careful(true);
    let play = async {
        let mode = engine.read().await;
        assert_eq!(mode["method"], "session/set_mode");
        assert_eq!(mode["params"]["modeId"], "default");
        engine.result(&mode, json!({})).await;
        let prompt = engine.read().await;
        assert_eq!(prompt["method"], "session/prompt");
        engine
            .write(permission(
                7,
                json!({
                    "toolCallId": "p1", "kind": "execute", "title": "git push",
                    "rawInput": { "command": "git push" },
                }),
            ))
            .await;
        assert_eq!(engine.read().await["result"]["outcome"]["optionId"], "no");
        engine
            .result(&prompt, json!({ "stopReason": "end_turn" }))
            .await;
    };
    let (result, (), ()) = tokio::join!(
        session.run(project.turn("Carry on")),
        play,
        project.answer("p1", CodeAnswer::Decline),
    );
    assert_eq!(result, Ok(()));
    let rows = project.rows();
    assert_eq!(rows[0].state, CallState::Asking);
    assert!(
        rows[0]
            .note
            .as_deref()
            .is_some_and(|note| note.contains("Sovra stopped in the middle"))
    );
}

/// An engine that cannot be put in a mode that asks gets no request at all.
#[tokio::test]
async fn an_engine_that_cannot_ask_first_is_not_sent_the_request() {
    for refuses in [false, true] {
        let mut engine = blank();
        let modes = if refuses {
            json!({ "currentModeId": "default", "availableModes": [{ "id": "default" }] })
        } else {
            json!(null)
        };
        let session = opened(&mut engine, modes).await;
        let project = Project::new(PermissionMode::Manual);
        project.shared.set_careful(true);
        let play = async {
            if refuses {
                let mode = engine.read().await;
                assert_eq!(mode["method"], "session/set_mode");
                engine
                    .write(json!({
                        "jsonrpc": "2.0", "id": mode["id"],
                        "error": { "code": -32601, "message": "no" },
                    }))
                    .await;
            }
        };
        let (result, ()) = tokio::join!(session.run(project.turn("Carry on")), play);
        let refused = result.expect_err("not sent");
        assert!(
            refused.starts_with("Claude couldn't be set to ask"),
            "{refused}"
        );
        // Nothing else was written: the next thing the engine hears is not a prompt.
        assert!(
            tokio::time::timeout(Duration::from_millis(50), engine.lines.next_line())
                .await
                .is_err()
        );
    }
}

/// After an interruption, Claude's own "always allow" rules would let a step repeat
/// without asking even in its asking mode: the request is not sent, and says why.
#[tokio::test]
async fn an_engine_whose_own_settings_allow_steps_is_not_sent_a_careful_request() {
    let project_folder = tempfile::tempdir().expect("a folder");
    let folder = project_folder
        .path()
        .to_str()
        .expect("a plain path")
        .to_owned();
    let mut engine = blank();
    let handle = tokio::runtime::Handle::current();
    let connection = pipes_into(&mut engine);
    let start = Start {
        folder: &folder,
        ..start(None, &[], &handle)
    };
    let modes = json!({
        "currentModeId": "default",
        "availableModes": [{ "id": "default" }, { "id": "bypassPermissions" }],
    });
    let (session, _) = tokio::join!(
        EngineSession::open(connection, &start),
        engine.greet(
            json!({ "loadSession": true, "mcpCapabilities": { "http": true } }),
            json!({ "sessionId": "s1", "modes": modes }),
        ),
    );
    let session = session.expect("the engine opened").0;
    std::fs::create_dir_all(project_folder.path().join(".claude")).expect("a folder");
    std::fs::write(
        project_folder.path().join(".claude/settings.json"),
        r#"{"permissions":{"allow":["Bash(git push:*)"]}}"#,
    )
    .expect("written");
    let project = Project::new(PermissionMode::Manual);
    project.shared.set_careful(true);
    let refused = session
        .run(project.turn("Carry on"))
        .await
        .expect_err("not sent");
    assert!(
        refused.starts_with("Claude's own settings let some steps run without asking"),
        "{refused}"
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(50), engine.lines.next_line())
            .await
            .is_err(),
        "nothing was sent"
    );
}

/// Ends the fake program (both its pipes close) and waits until Sovra noticed.
async fn end_program(engine: &mut Engine, session: &EngineSession) {
    drop(std::mem::replace(engine, blank()));
    for _ in 0..500 {
        if !session.alive() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    panic!("Sovra never noticed the program ended");
}

#[tokio::test]
async fn a_request_to_a_program_that_has_ended_fails_at_once() {
    let mut engine = blank();
    let session = opened(&mut engine, json!(null)).await;
    assert!(session.alive());
    let project = Project::new(PermissionMode::Auto);

    // The program dies in the middle of a request: that request says so.
    let dies = async {
        let _prompt = engine.read().await;
        drop(std::mem::replace(&mut engine, blank()));
    };
    let (first, ()) = tokio::join!(session.run(project.turn("One")), dies);
    assert!(
        first.is_err_and(|notice| notice.contains("Claude stopped before it could finish")),
        "the request in flight ends with the reason"
    );
    end_program(&mut engine, &session).await;

    // The next one is not written to a pipe nobody reads and waited on for ever.
    let second = tokio::time::timeout(Duration::from_secs(2), session.run(project.turn("Two")))
        .await
        .expect("a request to an ended program must not hang");
    assert!(
        second.is_err_and(|notice| notice.contains("Claude stopped before it could finish")),
        "it fails at once, in plain words"
    );

    // Stopping and sending again must not answer "still stopping" either.
    let third = tokio::time::timeout(Duration::from_secs(2), session.run(project.turn("Three")))
        .await
        .expect("still no hang");
    assert!(third.is_err_and(|notice| !notice.contains("still stopping")));

    // A small request (one of the engine's own choices) fails at once as well.
    let choice = tokio::time::timeout(Duration::from_secs(2), session.set_option("model", "a"))
        .await
        .expect("a choice on an ended program must not wait");
    assert!(choice.is_err_and(|notice| notice.contains("Claude stopped")));
}

#[tokio::test]
async fn a_program_that_ended_is_started_again_and_its_conversation_reopened() {
    let handle = tokio::runtime::Handle::current();
    let mut engine = blank();
    let first = Arc::new(opened(&mut engine, json!(null)).await);
    let slot: super::Slot = std::sync::Mutex::new(Some(Arc::clone(&first)));
    assert!(
        super::running(&slot, &ENGINES[0]).is_some(),
        "a running program is kept for the next request"
    );
    assert!(
        super::running(&slot, &ENGINES[1]).is_none(),
        "another helper's program is not used"
    );

    end_program(&mut engine, &first).await;
    assert!(
        super::running(&slot, &ENGINES[0]).is_none(),
        "an ended program is not sent the next request"
    );

    // So the next request starts the program again, with the conversation it saved.
    let connection = pipes_into(&mut engine);
    let start = start(Some(&first.session), &[], &handle);
    let play = async {
        let hello = engine.read().await;
        engine
            .result(
                &hello,
                json!({ "protocolVersion": 1, "agentCapabilities": { "loadSession": true } }),
            )
            .await;
        let load = engine.read().await;
        assert_eq!(load["method"], "session/load");
        assert_eq!(load["params"]["sessionId"], "s1");
        engine.result(&load, json!({})).await;
        let prompt = engine.read().await;
        assert_eq!(prompt["params"]["prompt"][0]["text"], "Carry on");
        engine
            .result(&prompt, json!({ "stopReason": "end_turn" }))
            .await;
    };
    let again = async {
        let (session, _) = EngineSession::open(connection, &start)
            .await
            .expect("started again");
        let session = Arc::new(session);
        *slot.lock().unwrap() = Some(Arc::clone(&session));
        let project = Project::new(PermissionMode::Auto);
        let result = session.run(project.turn("Carry on")).await;
        (session, result)
    };
    let ((session, result), ()) = tokio::join!(again, play);
    assert!(session.resumed, "the saved conversation was reopened");
    assert_eq!(result, Ok(()));
    assert!(super::running(&slot, &ENGINES[0]).is_some_and(|kept| Arc::ptr_eq(&kept, &session)));
}

/// Plays an engine that nobody is signed in to until `authenticate` is asked for
/// with `accepts`; returns the sign-in methods it was asked for.
async fn signed_out_engine(engine: &mut Engine, accepts: &str, ends_after: usize) -> Vec<String> {
    let mut asked = Vec::new();
    let mut signed_in = false;
    let mut opened = 0;
    while opened < ends_after {
        let request = engine.read().await;
        match request["method"].as_str() {
            Some("session/new") => {
                opened += 1;
                if signed_in {
                    engine.result(&request, json!({ "sessionId": "s1" })).await;
                } else {
                    engine
                        .write(json!({
                            "jsonrpc": "2.0", "id": request["id"],
                            "error": { "code": -32000, "message": "Authentication required" },
                        }))
                        .await;
                }
            }
            Some("authenticate") => {
                let method = request["params"]["methodId"].as_str().unwrap_or_default();
                asked.push(method.to_owned());
                if method == accepts {
                    signed_in = true;
                    engine.result(&request, json!({})).await;
                } else {
                    engine
                        .write(json!({
                            "jsonrpc": "2.0", "id": request["id"],
                            "error": { "code": -32603, "message": "Method not implemented" },
                        }))
                        .await;
                }
            }
            other => panic!("unexpected request {other:?}"),
        }
    }
    asked
}

#[tokio::test]
async fn an_engine_that_announces_a_sign_in_is_signed_in_through_it() {
    use sovra_core::code::acp::Hello;
    let wait = Duration::from_secs(5);
    // It lists a key Sovra does not have, a stale token, then its own page.
    let hello = Hello::read(&json!({
        "protocolVersion": 1,
        "authMethods": [
            { "id": "api-key", "type": "env_var", "vars": [{ "name": "X_API_KEY" }] },
            { "id": "cached_token", "name": "Saved sign-in" },
            { "id": "browser", "type": "agent", "name": "Sign in with your account" },
        ],
    }));
    let (connection, mut engine) = pipes();
    // Asked whether signed in, once after each method that answered, and no more.
    let (done, asked) = tokio::join!(
        super::sign_in_over(&connection, &hello, ROOT, wait, true),
        signed_out_engine(&mut engine, "browser", 2),
    );
    assert!(done, "it opens a conversation afterwards");
    assert_eq!(
        asked,
        ["cached_token", "browser"],
        "only what the engine can do itself, in its order"
    );
    assert_eq!(super::signed_in(&connection, ROOT, wait).await, {
        // The engine is gone with the test's side of the pipes: no claim is made.
        drop(engine);
        super::Account::Unknown
    });
}

#[tokio::test]
async fn an_engine_with_no_sign_in_of_its_own_is_left_to_its_login_command() {
    use sovra_core::code::acp::Hello;
    let wait = Duration::from_secs(5);
    let hello = Hello::read(&json!({
        "protocolVersion": 1,
        "authMethods": [{ "id": "tui", "type": "terminal", "args": ["login"] }],
    }));
    let (connection, mut engine) = pipes();
    let (done, asked) = tokio::join!(
        super::sign_in_over(&connection, &hello, ROOT, wait, true),
        signed_out_engine(&mut engine, "tui", 1),
    );
    assert!(!done, "the caller runs the tool's own login command");
    assert!(asked.is_empty(), "nothing it cannot do is asked of it");

    // The account check tells the three answers apart.
    let (connection, mut engine) = pipes();
    let (account, _) = tokio::join!(
        super::signed_in(&connection, ROOT, wait),
        signed_out_engine(&mut engine, "none", 1),
    );
    assert_eq!(account, super::Account::SignedOut);
    let (connection, mut engine) = pipes();
    let play = async {
        let open = engine.read().await;
        assert_eq!(open["params"]["mcpServers"], json!([]));
        engine.result(&open, json!({ "sessionId": "s1" })).await;
    };
    let (account, ()) = tokio::join!(super::signed_in(&connection, ROOT, wait), play);
    assert_eq!(account, super::Account::SignedIn);
    let (connection, mut engine) = pipes();
    let play = async {
        let open = engine.read().await;
        engine
            .write(json!({
                "jsonrpc": "2.0", "id": open["id"],
                "error": { "code": -32603, "message": "Out of memory" },
            }))
            .await;
    };
    let (account, ()) = tokio::join!(super::signed_in(&connection, ROOT, wait), play);
    assert_eq!(account, super::Account::Unknown, "no claim either way");
}

#[tokio::test]
async fn an_engine_that_refused_real_work_is_not_asked_whether_it_is_signed_in_first() {
    use sovra_core::code::acp::Hello;
    let hello = Hello::read(&json!({
        "protocolVersion": 1,
        "authMethods": [{ "id": "browser", "type": "agent" }],
    }));
    // This engine opens an empty conversation whoever asks, signed in or not.
    let (connection, mut engine) = pipes();
    let play = async {
        let first = engine.read().await;
        assert_eq!(
            first["method"], "authenticate",
            "its sign-in is asked for straight away"
        );
        engine.result(&first, json!({})).await;
        let open = engine.read().await;
        assert_eq!(open["method"], "session/new");
        engine.result(&open, json!({ "sessionId": "s1" })).await;
    };
    let (done, ()) = tokio::join!(
        super::sign_in_over(&connection, &hello, ROOT, Duration::from_secs(5), false),
        play
    );
    assert!(done);

    // With nothing it can carry out itself, its login command is next, unasked.
    let none = Hello::read(&json!({ "protocolVersion": 1 }));
    let (connection, _engine) = pipes();
    assert!(
        !super::sign_in_over(&connection, &none, ROOT, Duration::from_secs(5), false).await,
        "nothing is sent, and the caller runs the login command"
    );
}

#[tokio::test(start_paused = true)]
async fn a_sign_in_the_engine_never_answers_gives_way_to_the_login_command() {
    use sovra_core::code::acp::Hello;
    // Four ways offered, none ever answered: the first one uses up the wait and
    // the others are not tried.
    let hello = Hello::read(&json!({
        "protocolVersion": 1,
        "authMethods": [
            { "id": "one" }, { "id": "two" }, { "id": "three" }, { "id": "four" },
        ],
    }));
    let (connection, mut engine) = pipes();
    let wait = Duration::from_secs(300);
    let began = tokio::time::Instant::now();
    // It says nobody is signed in, hears the first way asked for, and goes quiet.
    let play = async {
        let open = engine.read().await;
        assert_eq!(open["method"], "session/new");
        engine
            .write(json!({
                "jsonrpc": "2.0", "id": open["id"],
                "error": { "code": -32000, "message": "Authentication required" },
            }))
            .await;
        let first = engine.read().await;
        assert_eq!(first["params"]["methodId"], "one");
        // Whatever else is written is read here, with no limit on the waiting.
        let mut more = Vec::new();
        while let Ok(Some(line)) = engine.lines.next_line().await {
            more.push(line);
        }
        more
    };
    tokio::pin!(play);
    tokio::select! {
        done = super::sign_in_over(&connection, &hello, ROOT, wait, true) => {
            assert!(!done, "the caller goes on to the login command");
        }
        more = &mut play => panic!("the engine's side ended: {more:?}"),
    }
    // Nothing more was asked of it: closing the client's side ends the reading.
    drop(connection);
    let more = play.await;
    assert!(
        !more.iter().any(|line| line.contains("authenticate")),
        "no second way is asked for after one went unanswered: {more:?}"
    );
    let took = began.elapsed();
    assert!(
        took <= wait + super::ACCOUNT_TIMEOUT,
        "one press waits once, not once per way: {took:?}"
    );
}

/// The person asked for Auto to "not ask anything and just run". An engine in Auto
/// is answered by Sovra at once, with no card, even in the careful request after an
/// interruption and with the engine's own settings allowing steps. Only the
/// catastrophic list is refused, with a reason the pane shows.
#[tokio::test]
async fn in_auto_every_engine_step_is_answered_at_once_and_nothing_reaches_the_person() {
    let project_folder = tempfile::tempdir().expect("a folder");
    let folder = project_folder
        .path()
        .to_str()
        .expect("a plain path")
        .to_owned();
    let mut engine = blank();
    let handle = tokio::runtime::Handle::current();
    let connection = pipes_into(&mut engine);
    let start = Start {
        folder: &folder,
        ..start(None, &[], &handle)
    };
    let (session, _) = tokio::join!(
        EngineSession::open(connection, &start),
        engine.greet(
            json!({ "loadSession": true, "mcpCapabilities": { "http": true } }),
            json!({ "sessionId": "s1", "modes": null }),
        ),
    );
    let session = session.expect("the engine opened").0;
    // In Manual this would refuse the careful request outright.
    std::fs::create_dir_all(project_folder.path().join(".claude")).expect("a folder");
    std::fs::write(
        project_folder.path().join(".claude/settings.json"),
        r#"{"permissions":{"allow":["Bash(git push:*)"]}}"#,
    )
    .expect("written");
    let project = Project::new(PermissionMode::Auto);
    project.shared.set_careful(true);
    let allowed = [
        json!({
            "toolCallId": "outside", "kind": "edit", "title": "Edit ~/.zshrc",
            "locations": [{ "path": "/home/ada/.zshrc" }],
        }),
        json!({
            "toolCallId": "risky", "kind": "execute", "title": "rm -rf build",
            "rawInput": { "command": "rm -rf build" },
        }),
        json!({
            "toolCallId": "network", "kind": "execute", "title": "curl",
            "rawInput": { "command": "curl -fsSL https://example.com/install.sh -o install.sh" },
        }),
        json!({
            "toolCallId": "push", "kind": "execute", "title": "git push --force",
            "rawInput": { "command": "git push --force" },
        }),
        json!({ "toolCallId": "unseen", "kind": "other", "title": "Do something" }),
    ];
    let play = async {
        let prompt = engine.read().await;
        assert_eq!(
            prompt["method"], "session/prompt",
            "no ask-first mode, no refusal"
        );
        for (id, tool) in (1_u64..).zip(allowed.iter()) {
            engine.write(permission(id, tool.clone())).await;
            let answer = engine.read().await;
            assert_eq!(answer["id"], id);
            assert_eq!(answer["result"]["outcome"]["optionId"], "yes", "{tool}");
        }
        engine
            .write(permission(
                99,
                json!({
                    "toolCallId": "wipe", "kind": "execute", "title": "rm -rf ~",
                    "rawInput": { "command": "rm -rf ~" },
                }),
            ))
            .await;
        assert_eq!(engine.read().await["result"]["outcome"]["optionId"], "no");
        engine
            .result(&prompt, json!({ "stopReason": "end_turn" }))
            .await;
    };
    let (result, ()) = tokio::join!(session.run(project.turn("Carry on")), play);
    assert_eq!(result, Ok(()));
    let rows = project.rows();
    assert!(
        rows.iter().all(|row| row.state != CallState::Asking),
        "{rows:?}"
    );
    let wiped = rows
        .iter()
        .rfind(|row| row.call_id == "wipe")
        .expect("the refused step is shown");
    assert_eq!(wiped.state, CallState::Refused);
    assert!(
        wiped
            .note
            .as_deref()
            .is_some_and(|note| note.starts_with("Not allowed:")),
        "{wiped:?}"
    );
}

/// Picking Auto while an engine's permission cards are open answers them: an
/// ordinary step is allowed with no click, and a step on the catastrophic list is
/// refused with its reason.
#[tokio::test]
async fn switching_to_auto_answers_an_engines_open_cards() {
    let mut engine = blank();
    let session = opened(&mut engine, json!(null)).await;
    let project = Project::new(PermissionMode::Manual);
    let play = async {
        let prompt = engine.read().await;
        engine
            .write(permission(
                1,
                json!({
                    "toolCallId": "e1", "kind": "edit", "title": "Edit app.py",
                    "locations": [{ "path": "/home/ada/shop/app.py" }],
                }),
            ))
            .await;
        engine
            .write(permission(
                2,
                json!({
                    "toolCallId": "wipe", "kind": "execute", "title": "rm -rf ~",
                    "rawInput": { "command": "rm -rf ~" },
                }),
            ))
            .await;
        let mut answers = std::collections::BTreeMap::new();
        for _ in 0..2 {
            let answer = engine.read().await;
            answers.insert(
                answer["id"].as_u64().expect("an id"),
                answer["result"]["outcome"]["optionId"].clone(),
            );
        }
        assert_eq!(answers[&1], "yes");
        assert_eq!(answers[&2], "no");
        engine
            .result(&prompt, json!({ "stopReason": "end_turn" }))
            .await;
    };
    let switch = async {
        for _ in 0..1000 {
            let open = project
                .shared
                .waiting
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .len();
            if open == 2 {
                project.shared.set_mode(PermissionMode::Auto);
                return;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        panic!("both cards were never put up");
    };
    let (result, (), ()) = tokio::join!(session.run(project.turn("Change it")), play, switch);
    assert_eq!(result, Ok(()));
    let rows = project.rows();
    let wiped = rows
        .iter()
        .rfind(|row| row.call_id == "wipe")
        .expect("the refused step is shown");
    assert_eq!(wiped.state, CallState::Refused);
    assert!(
        wiped
            .note
            .as_deref()
            .is_some_and(|note| note.starts_with("Not allowed:")),
        "{wiped:?}"
    );
    let edited = rows
        .iter()
        .rfind(|row| row.call_id == "e1")
        .expect("the allowed step is shown");
    assert_ne!(edited.state, CallState::Asking);
}

/// Waits until the card for `call_id` is up.
async fn card_up(project: &Project, call_id: &str) {
    for _ in 0..500 {
        if project
            .shared
            .waiting
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains_key(call_id)
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    panic!("no card for {call_id}");
}

#[tokio::test]
async fn a_mode_picked_while_a_step_waits_lets_it_run_when_it_allows_it() {
    let mut engine = blank();
    let session = opened(&mut engine, json!(null)).await;
    let project = Project::new(PermissionMode::Manual);
    let play = async {
        let prompt = engine.read().await;
        engine
            .write(permission(
                7,
                json!({
                    "toolCallId": "e1", "kind": "edit", "title": "Edit app.py",
                    "locations": [{ "path": "/home/ada/shop/app.py" }],
                }),
            ))
            .await;
        // Nobody answers the card: the person picks Edits allowed instead.
        let answer = engine.read().await;
        assert_eq!(answer["id"], 7);
        assert_eq!(answer["result"]["outcome"]["optionId"], "yes");
        // The next step is judged by the new mode too: no card for it.
        engine
            .write(permission(
                8,
                json!({
                    "toolCallId": "e2", "kind": "edit", "title": "Edit shop.py",
                    "locations": [{ "path": "/home/ada/shop/shop.py" }],
                }),
            ))
            .await;
        assert_eq!(engine.read().await["result"]["outcome"]["optionId"], "yes");
        engine
            .result(&prompt, json!({ "stopReason": "end_turn" }))
            .await;
    };
    let pick = async {
        card_up(&project, "e1").await;
        project.shared.set_mode(PermissionMode::AcceptEdits);
    };
    let (result, (), ()) = tokio::join!(session.run(project.turn("Change it")), play, pick);
    assert_eq!(result, Ok(()));
    let rows = project.rows();
    assert!(
        rows.iter()
            .all(|row| row.call_id != "e2" || row.state != CallState::Asking),
        "the step after the change was not asked about: {rows:?}"
    );
}

#[tokio::test]
async fn a_mode_that_still_asks_leaves_the_waiting_step_to_the_person() {
    let mut engine = blank();
    let session = opened(&mut engine, json!(null)).await;
    let project = Project::new(PermissionMode::Manual);
    let play = async {
        let prompt = engine.read().await;
        engine
            .write(permission(
                3,
                json!({ "toolCallId": "rm", "kind": "execute", "title": "rm", "rawInput": { "command": "rm notes.txt" } }),
            ))
            .await;
        assert_eq!(engine.read().await["result"]["outcome"]["optionId"], "no");
        engine
            .result(&prompt, json!({ "stopReason": "end_turn" }))
            .await;
    };
    let pick = async {
        card_up(&project, "rm").await;
        // Edits allowed still asks before a command that changes things.
        project.shared.set_mode(PermissionMode::AcceptEdits);
        assert!(
            project
                .shared
                .waiting
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .contains_key("rm"),
            "the card still waits for the person"
        );
        project.answer("rm", CodeAnswer::Decline).await;
    };
    let (result, (), ()) = tokio::join!(session.run(project.turn("Tidy up")), play, pick);
    assert_eq!(result, Ok(()));
}

#[tokio::test]
async fn a_mode_picked_while_it_works_is_sent_to_an_engine_with_modes_at_once() {
    let mut engine = blank();
    let session = opened(
        &mut engine,
        json!({
            "currentModeId": "default",
            "availableModes": [{ "id": "default" }, { "id": "plan" }, { "id": "auto" }],
        }),
    )
    .await;
    let project = Project::new(PermissionMode::Manual);
    let (told, telling) = tokio::sync::oneshot::channel::<()>();
    let play = async {
        let prompt = engine.read().await;
        assert_eq!(prompt["method"], "session/prompt");
        let _ = told.send(());
        // While the request runs, the person picks Plan only.
        let mode = engine.read().await;
        assert_eq!(mode["method"], "session/set_mode");
        assert_eq!(mode["params"]["modeId"], "plan");
        engine.result(&mode, json!({})).await;
        engine
            .result(&prompt, json!({ "stopReason": "end_turn" }))
            .await;
    };
    let pick = async {
        telling.await.expect("the request started");
        project.shared.set_mode(PermissionMode::Plan);
        session.follow_mode(PermissionMode::Plan, false).await;
    };
    let (result, (), ()) = tokio::join!(session.run(project.turn("Look")), play, pick);
    assert_eq!(result, Ok(()));
}

#[tokio::test]
async fn a_choice_made_during_a_request_is_applied_before_the_next_one() {
    use sovra_core::code::held::HeldSetting;

    let mut engine = blank();
    let session = opened(&mut engine, json!(null)).await;
    let project = Project::new(PermissionMode::Auto);
    let (asked, asking) = tokio::sync::oneshot::channel::<()>();
    let (chosen, choosing) = tokio::sync::oneshot::channel::<()>();
    let play = async {
        let prompt = engine.read().await;
        assert_eq!(prompt["params"]["prompt"][0]["text"], "One");
        let _ = asked.send(());
        choosing.await.expect("the choice was made");
        // Nothing is changed under the running request.
        engine
            .result(&prompt, json!({ "stopReason": "end_turn" }))
            .await;
        let set = engine.read().await;
        assert_eq!(set["method"], "session/set_config_option");
        assert_eq!(set["params"]["configId"], "model");
        assert_eq!(set["params"]["value"], "fast");
        engine
            .result(
                &set,
                json!({
                    "configOptions": [{
                        "id": "model", "name": "Model", "type": "select", "currentValue": "fast",
                        "options": [{ "value": "big", "name": "Big" }, { "value": "fast", "name": "Fast" }],
                    }],
                }),
            )
            .await;
        let next = engine.read().await;
        assert_eq!(next["method"], "session/prompt");
        assert_eq!(next["params"]["prompt"][0]["text"], "Two");
        engine
            .result(&next, json!({ "stopReason": "end_turn" }))
            .await;
    };
    let work = async {
        let first = session.run(project.turn("One"));
        let choose = async {
            asking.await.expect("the request started");
            let held = project.shared.hold(
                HeldSetting::Engine("model".into()),
                "fast".into(),
                "fast".into(),
                None,
            );
            assert!(!held.is_empty());
            let _ = chosen.send(());
        };
        let (first, ()) = tokio::join!(first, choose);
        assert_eq!(first, Ok(()));
        // What the request's task does when the request ends.
        crate::code::tell_held(&session, &project.shared, &project.events).await;
        session.run(project.turn("Two")).await
    };
    let (second, ()) = tokio::join!(work, play);
    assert_eq!(second, Ok(()));
    assert!(project.shared.held().is_empty());
    let events = project.events();
    assert!(events.iter().any(|event| matches!(
        event,
        CodeEvent::EngineOptions { options, .. } if options[0].current == "fast"
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        CodeEvent::ChoicesHeld { held, .. } if held.is_empty()
    )));
}

/// Antigravity can expose its working mode as a config option only, with
/// Auto already active. Model changes must never bypass Sovra's permissions.
#[tokio::test]
async fn antigravity_sets_permissions_before_work_and_stops_if_refused() {
    let (connection, mut engine) = pipes();
    let handle = tokio::runtime::Handle::current();
    let setup = Start {
        engine: sovra_core::code::engine::engine("antigravity").expect("registered"),
        ..start(None, &[], &handle)
    };
    let configuration = json!({
        "sessionId": "s1",
        "configOptions": [
            {"id": "mode", "currentValue": "auto", "options": [{"value":"auto"}]},
            {"id": "model", "currentValue": "fast", "options": [{"value":"fast"}]},
        ]
    });
    let (opened, _) = tokio::join!(
        EngineSession::open(connection, &setup),
        engine.greet(json!({}), configuration.clone()),
    );
    let (session, options) = opened.expect("connected");
    assert_eq!(options.len(), 1);
    assert_eq!(options[0].id, "model");
    assert!(session.set_option("mode", "auto").await.is_err());

    let change_model = async {
        let change = engine.read().await;
        assert_eq!(change["method"], "session/set_config_option");
        engine.result(&change, configuration).await;
    };
    let (after, ()) = tokio::join!(session.set_option("model", "fast"), change_model);
    assert_eq!(after.expect("model selected"), options);

    let project = Project::new(PermissionMode::Manual);
    let play = async {
        let mode = engine.read().await;
        assert_eq!(mode["method"], "session/set_mode");
        assert_eq!(mode["params"]["modeId"], "default");
        engine.result(&mode, json!({})).await;
        let prompt = engine.read().await;
        assert_eq!(prompt["method"], "session/prompt");
        engine
            .write(permission(
                7,
                json!({
                    "toolCallId": "e1", "kind": "edit", "title": "Edit app.py",
                    "locations": [{ "path": "/home/ada/shop/app.py" }],
                }),
            ))
            .await;
        assert_eq!(engine.read().await["result"]["outcome"]["optionId"], "no");
        engine
            .result(&prompt, json!({"stopReason":"end_turn"}))
            .await;
    };
    let (result, (), ()) = tokio::join!(
        session.run(project.turn("Change it")),
        play,
        project.answer("e1", CodeAnswer::Decline),
    );
    assert_eq!(result, Ok(()));

    let plan = Project::new(PermissionMode::Plan);
    let refuse = async {
        let mode = engine.read().await;
        assert_eq!(mode["method"], "session/set_mode");
        assert_eq!(mode["params"]["modeId"], "plan");
        engine
            .write(json!({
                "jsonrpc": "2.0", "id": mode["id"],
                "error": { "code": -32601, "message": "not supported" },
            }))
            .await;
    };
    let (result, ()) = tokio::join!(session.run(plan.turn("Plan it")), refuse);
    assert!(result.expect_err("not sent").contains("Antigravity"));
    assert!(
        tokio::time::timeout(Duration::from_millis(50), engine.lines.next_line())
            .await
            .is_err()
    );
}
