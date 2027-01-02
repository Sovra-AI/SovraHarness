use super::*;
use sovra_core::mcp::{McpToolInfo, RemoteOutput};
use sovra_core::screens::{ScreenLook, SourceDraft};

/// A court service with one tool that looks and one that changes.
#[derive(Debug, Default)]
struct Court {
    calls: Mutex<Vec<(String, Value)>>,
    fails: std::sync::atomic::AtomicBool,
}

#[async_trait::async_trait]
impl RemoteToolCaller for Court {
    async fn call(&self, request: RemoteCall) -> Result<RemoteOutput, String> {
        assert_eq!(request.session_id, "", "answers stay out of the chat");
        self.calls
            .lock()
            .expect("calls")
            .push((request.tool, request.arguments));
        let text = if self.fails.load(Ordering::Relaxed) {
            TOOL_FAILED_TEXT.to_owned()
        } else {
            r#"{"rows":[{"title":"A v B"}]}"#.to_owned()
        };
        Ok(RemoteOutput {
            service_name: "Court".into(),
            text,
            widget: None,
        })
    }
}

struct Desk {
    runtime: ScreenRuntime,
    court: Arc<Court>,
    events: async_channel::Receiver<Event>,
}

fn offer(tool: &str, access: ToolAccess) -> ToolOffer {
    ToolOffer {
        service_id: "court".into(),
        service_name: "Court".into(),
        tool: McpToolInfo {
            name: tool.into(),
            title: String::new(),
            description: String::new(),
            input_schema: json!({}),
            access,
        },
    }
}

impl Desk {
    fn new() -> Self {
        let (sender, events) = async_channel::unbounded();
        let court = Arc::new(Court::default());
        let artifacts = ArtifactRuntime::new(None, sender.clone(), std::env::temp_dir(), None);
        let runtime = ScreenRuntime::new(
            artifacts,
            None,
            Box::new(|_| {
                vec![
                    offer("list_cases", ToolAccess::Reads),
                    offer("close_case", ToolAccess::Changes),
                ]
            }),
            Arc::clone(&court) as Arc<dyn RemoteToolCaller>,
            sender,
            None,
        );
        runtime.tried().note(&looked());
        Self {
            runtime,
            court,
            events,
        }
    }

    fn send(&self, command: ScreenCommand) {
        self.runtime
            .handle(&tokio::runtime::Handle::current(), command);
    }

    async fn next(&self) -> ScreenEvent {
        loop {
            let event = tokio::time::timeout(Duration::from_secs(5), self.events.recv())
                .await
                .expect("an event in time")
                .expect("runtime running");
            if let Event::Screens(event) = event {
                return event;
            }
        }
    }

    /// Builds without anyone looking, then allows and opens it.
    async fn opened(&self) -> (String, u64) {
        let built = self.runtime.build("chat", draft()).await.expect("built");
        assert_eq!(built.outcome, ScreenCheck::NotSeen);
        assert!(matches!(self.next().await, ScreenEvent::Ready { .. }));
        self.send(ScreenCommand::Allow {
            id: built.id.clone(),
            session_id: "chat".into(),
            request_id: 1,
        });
        match self.next().await {
            ScreenEvent::Opened { session, .. } => (built.id, session),
            other => panic!("opens once allowed: {other:?}"),
        }
    }

    fn ask(&self, session: u64, request_id: u32, action: &Value) {
        self.send(ScreenCommand::Request {
            session,
            message: json!({ "version": 1, "request_id": request_id, "action": action })
                .to_string(),
        });
    }

    async fn answered(&self) -> WorkspaceOutcome {
        match self.next().await {
            ScreenEvent::Replied { reply, .. } => reply.outcome,
            other => panic!("a reply, not {other:?}"),
        }
    }
}

/// The chat asking the court for its cases before it builds.
fn looked() -> RemoteCall {
    RemoteCall {
        service_id: "court".into(),
        tool: "list_cases".into(),
        arguments: json!({}),
        session_id: "chat".into(),
    }
}

fn draft() -> ScreenDraft {
    let source = |name: &str, tool: &str| SourceDraft {
        name: name.into(),
        tool: tool.into(),
        label: String::new(),
        arguments: json!({}),
    };
    ScreenDraft {
        title: "My cases".into(),
        summary: String::new(),
        html: "<div id=\"cases\"></div>".into(),
        css: String::new(),
        // Names enough of the kit to pass the design review the first time.
        script: "await sovra.data('cases') // ui.hero( ui.list( ui.timeline( tone: icon:".into(),
        data: vec![source("cases", "list_cases"), source("close", "close_case")],
        look: ScreenLook::default(),
        packages: Vec::new(),
        ideas: Vec::new(),
    }
}

#[tokio::test]
async fn a_screen_shows_nothing_until_the_person_allows_its_services() {
    let desk = Desk::new();
    let runtime = desk.runtime.clone();
    let build = tokio::runtime::Handle::current()
        .spawn(async move { runtime.build("chat", draft()).await });
    let ScreenEvent::Ready { id, session_id } = desk.next().await else {
        panic!("announced");
    };
    assert_eq!(session_id, "chat");
    desk.send(ScreenCommand::Open {
        id,
        session_id: "chat".into(),
        request_id: 7,
    });
    let ScreenEvent::NeedsPermission { sources, .. } = desk.next().await else {
        panic!("asks first");
    };
    // The tool that changes things is asked about each time instead.
    assert_eq!(sources.len(), 1);
    let built = build.await.expect("joined").expect("built");
    assert_eq!(built.outcome, ScreenCheck::WaitingForPermission);
    assert!(desk.court.calls.lock().expect("calls").is_empty());
}

#[tokio::test]
async fn looking_runs_and_changing_waits_for_a_yes() {
    let desk = Desk::new();
    let (_, session) = desk.opened().await;
    desk.ask(
        session,
        1,
        &json!({"type":"data","name":"cases","arguments":{"open":true}}),
    );
    let WorkspaceOutcome::Ok { value } = desk.answered().await else {
        panic!("looking is allowed");
    };
    assert_eq!(value["rows"][0]["title"], "A v B");

    for (request, allow) in [(2, false), (3, true)] {
        desk.ask(
            session,
            request,
            &json!({"type":"data","name":"close","arguments":{"id":12}}),
        );
        let ScreenEvent::Ask { question, .. } = desk.next().await else {
            panic!("asks");
        };
        assert_eq!(
            question,
            ScreenQuestion::Change("Court · close case\nid: 12".into())
        );
        desk.send(ScreenCommand::Answer {
            session,
            request,
            allow,
        });
        assert_eq!(
            matches!(desk.answered().await, WorkspaceOutcome::Ok { .. }),
            allow
        );
    }
    let calls = desk.court.calls.lock().expect("calls").clone();
    assert_eq!(
        calls.iter().map(|call| call.0.as_str()).collect::<Vec<_>>(),
        ["list_cases", "close_case"]
    );
}

#[tokio::test]
async fn a_page_cannot_reach_past_its_own_sources_or_around_the_bridge() {
    let desk = Desk::new();
    let (_, session) = desk.opened().await;
    desk.ask(
        session,
        1,
        &json!({"type":"data","name":"secrets","arguments":{}}),
    );
    assert!(matches!(
        desk.answered().await,
        WorkspaceOutcome::Error { .. }
    ));
    // Going back to an earlier number is refused.
    desk.ask(
        session,
        1,
        &json!({"type":"data","name":"cases","arguments":{}}),
    );
    assert!(matches!(
        desk.answered().await,
        WorkspaceOutcome::Error { .. }
    ));
    desk.send(ScreenCommand::Request {
        session,
        message: "{}".into(),
    });
    assert!(matches!(desk.next().await, ScreenEvent::Closed { .. }));
    assert!(desk.court.calls.lock().expect("calls").is_empty());
}

#[tokio::test]
async fn a_failed_service_is_an_error_not_data() {
    let desk = Desk::new();
    let (_, session) = desk.opened().await;
    desk.court.fails.store(true, Ordering::Relaxed);
    desk.ask(
        session,
        1,
        &json!({"type":"data","name":"cases","arguments":{}}),
    );
    assert_eq!(
        desk.answered().await,
        WorkspaceOutcome::Error {
            message: "Court could not do that. Try again.".into()
        }
    );
}

#[tokio::test]
async fn a_change_is_checked_kept_as_a_version_and_can_be_undone() {
    let desk = Desk::new();
    let (id, _) = desk.opened().await;
    let runtime = desk.runtime.clone();
    let change = ScreenChange {
        screen: "my CASES".into(),
        title: None,
        summary: None,
        edits: Vec::new(),
        html: Some("<h1>New</h1>".into()),
        css: None,
        script: None,
        data: None,
        look: None,
        packages: None,
        ideas: Vec::new(),
    };
    let changing = tokio::runtime::Handle::current()
        .spawn(async move { runtime.change("chat", change).await });
    assert!(matches!(desk.next().await, ScreenEvent::Ready { .. }));
    // Allowed already, so it opens at once.
    desk.send(ScreenCommand::Open {
        id: id.clone(),
        session_id: "chat".into(),
        request_id: 2,
    });
    let ScreenEvent::Opened { session, .. } = desk.next().await else {
        panic!("opens");
    };
    desk.ask(
        session,
        1,
        &json!({"type":"loaded","problems":["x is not defined"]}),
    );
    let built = changing.await.expect("joined").expect("changed");
    assert_eq!(
        built.outcome,
        ScreenCheck::Problems(vec!["x is not defined".into()])
    );

    while !matches!(desk.next().await, ScreenEvent::Replied { .. }) {}
    desk.send(ScreenCommand::Restore {
        id: id.clone(),
        version: 0,
    });
    assert!(matches!(desk.next().await, ScreenEvent::Ready { .. }));
    let (_, _, spec) = desk.runtime.read("chat", "").await.expect("the open one");
    assert_eq!(spec.html, "<div id=\"cases\"></div>");
    assert_eq!(
        desk.runtime
            .inner
            .artifacts
            .get(&id)
            .await
            .expect("kept")
            .versions
            .len(),
        2
    );
}

#[tokio::test]
async fn keeping_a_screen_clears_its_temporary_mark() {
    let desk = Desk::new();
    let (id, _) = desk.opened().await;
    let mark = async || {
        desk.runtime
            .inner
            .artifacts
            .get(&id)
            .await
            .expect("saved")
            .source
            .message_id
    };
    assert_eq!(mark().await, UNKEPT_SCREEN_MESSAGE);
    desk.send(ScreenCommand::Keep { id: id.clone() });
    for _ in 0..50 {
        if mark().await.is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the mark is cleared");
}

#[tokio::test]
async fn a_screen_is_not_built_on_answers_nobody_has_looked_at() {
    let desk = Desk::new();
    let refused = desk.runtime.build("another chat", draft()).await;
    let message = refused.expect_err("the field names would be guesses");
    assert!(message.contains("connected_"), "{message}");
    assert!(message.contains("cases"), "{message}");
    desk.runtime.tried().note(&RemoteCall {
        session_id: "another chat".into(),
        ..looked()
    });
    // The tool that makes a change is never asked for just to look.
    desk.runtime
        .build("another chat", draft())
        .await
        .expect("built once it has looked");
}

#[tokio::test]
async fn a_screen_waits_for_research_and_for_the_persons_answers() {
    let runtime = Desk::new().runtime;
    let first = runtime.ready("chat", "turn-1", false);
    assert!(first.is_err_and(|why| why.contains("research_screen")));
    runtime.step("chat", ScreenStep::Researched);
    let second = runtime.ready("chat", "turn-1", false);
    assert!(second.is_err_and(|why| why.contains("ask_about_screen")));
    // "Just build it" skips the questions, never the research.
    assert_eq!(runtime.ready("chat", "turn-1", true), Ok(()));
    assert!(runtime.ready("elsewhere", "turn-1", true).is_err());
    assert_eq!(runtime.may_ask("chat"), Ok(()));
    let turn = "turn-1".to_owned();
    runtime.step("chat", ScreenStep::Asked { turn });
    assert!(runtime.may_ask("chat").is_err(), "one form for each screen");
    assert!(
        runtime.ready("chat", "turn-1", true).is_err(),
        "it asked, so it waits"
    );
    assert_eq!(runtime.ready("chat", "turn-2", false), Ok(()));
    runtime.build("chat", draft()).await.expect("built");
    assert!(runtime.ready("chat", "turn-3", false).is_err());
}

#[tokio::test]
async fn a_bland_first_draft_is_improved_before_anyone_sees_it() {
    let runtime = Desk::new().runtime;
    let bland = || ScreenDraft {
        script: "await sovra.data('cases')".into(),
        ..draft()
    };
    let back = runtime.build("chat", bland()).await;
    assert!(back.is_err_and(|why| why.contains("ui.hero")));
    assert!(runtime.build("chat", bland()).await.is_err());
    runtime.build("chat", bland()).await.expect("twice at most");
}

#[tokio::test]
async fn making_a_new_screen_never_rewrites_an_older_one() {
    let runtime = Desk::new().runtime;
    runtime.tried().note(&RemoteCall {
        session_id: "later".into(),
        ..looked()
    });
    let old = runtime.build("chat", draft()).await.expect("built");
    let turn = "turn-1".to_owned();
    runtime.step("later", ScreenStep::Asked { turn });
    let change = |screen: &str| ScreenChange {
        screen: screen.into(),
        title: Some("Changed".into()),
        ..serde_json::from_value(json!({})).expect("empty change")
    };
    let refused = runtime.change("later", change("My cases")).await;
    assert!(refused.is_err_and(|why| why.contains("build_screen")));
    // Once nothing new is being made, asking for that screen by name works.
    runtime.build("later", draft()).await.expect("built");
    runtime
        .change("later", change(&old.id))
        .await
        .expect("changed");
}

/// The AI writes a screen's text from a group's notes. Another chat's AI that looks a
/// screen up by name must not read them there, nor put a second group's into it.
#[tokio::test]
async fn a_screen_written_with_a_groups_notes_is_read_only_for_that_group() {
    use sovra_core::chat_group::{FromGroup, LEFT_OUT, SeenBy};
    use sovra_core::group::GroupId;
    let from = |group: u8| {
        Some(FromGroup {
            group: GroupId([group; 32]),
            seen_by: SeenBy::Everyone,
        })
    };
    let (family, work) = (from(1), from(2));
    let runtime = Desk::new().runtime;
    for chat in ["office", "plain"] {
        runtime.tried().note(&RemoteCall {
            session_id: chat.into(),
            ..looked()
        });
    }
    let change = |screen: &str| ScreenChange {
        screen: screen.into(),
        title: Some("Changed".into()),
        ..serde_json::from_value(json!({})).expect("empty change")
    };
    let built = (runtime.maker(family).build("chat", draft()).await).expect("built");
    let kept = runtime.inner.artifacts.get(&built.id).await.expect("kept");
    assert_eq!(kept.source.from_group(), family);
    for turn in [work, None] {
        let other = runtime.maker(turn);
        for asked in ["My cases", built.id.as_str()] {
            let refused = other.read("office", asked).await.expect_err("left out");
            assert_eq!(refused, LEFT_OUT);
            let refused = other.change("office", change(asked)).await;
            assert_eq!(refused.expect_err("left out"), LEFT_OUT);
        }
        let none = other.read("office", "Shopping").await.expect_err("none");
        assert!(!none.contains("My cases"), "{none}");
    }
    let family_reads = runtime.maker(family).read("home", &built.id).await;
    assert!(family_reads.is_ok());

    // One that holds nobody's words holds a group's once a chat for it changes it.
    let plain = (runtime.maker(None).build("plain", draft()).await).expect("built");
    (runtime
        .maker(work)
        .change("office", change(&plain.id))
        .await)
        .expect("changed");
    let kept = runtime.inner.artifacts.get(&plain.id).await.expect("kept");
    assert_eq!(kept.source.from_group(), work);
}
