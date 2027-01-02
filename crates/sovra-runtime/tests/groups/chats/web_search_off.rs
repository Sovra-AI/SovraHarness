//! Web search is switched off, and the AI looks for another way to the internet: the
//! Chrome window, and a command in the terminal. On the path a real message and a real
//! task take, with a pretend window, so that no browser is opened.

use super::named_before::say;
use super::two_places::{ai_that, offers, tool_results};
use super::*;
use sovra_core::chrome_helper::{ChromeAction, ChromeControl, ChromeFuture};
use sovra_core::models::AgentSettings;
#[cfg(unix)]
use sovra_core::terminal::{CallStatus, TerminalCommand, TerminalDecision, TerminalEvent};
use sovra_core::{RunOutcome, ScheduleCommand, ScheduleEvent, ScheduleRun, WorkspaceState};

#[cfg(unix)]
use sovra_runtime::TerminalConfig;

pub(super) const WHERE_TO_TURN_IT_ON: &str = "Settings under Memory & tools";
#[cfg(unix)]
const COMMAND: &str = "run_terminal_command";

#[derive(Debug, Default)]
struct PretendWindow(Mutex<Vec<ChromeAction>>);
impl ChromeControl for PretendWindow {
    fn perform(&self, action: ChromeAction) -> ChromeFuture {
        self.0.lock().expect("not poisoned").push(action);
        Box::pin(async { Ok(r#"{"text":"The news of today"}"#.to_owned()) })
    }
}

/// A computer whose AI opens a page whenever it is given the window.
pub(super) struct Browsing {
    pub(super) computer: Computer,
    window: Arc<PretendWindow>,
    pub(super) heard: Arc<Mutex<Vec<String>>>,
    _server: Server,
    _models: ModelsFolder,
}

impl Browsing {
    pub(super) async fn with(
        n: u8,
        web_search: bool,
        act: impl Fn(&Request) -> Option<(&'static str, serde_json::Value)> + Send + Sync + 'static,
        also: impl FnOnce(RuntimeServices) -> RuntimeServices,
    ) -> Self {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let server = ai_that(&heard, act);
        let (services, models) = with_ai_and_memory(&server, &Arc::new(Diary::default()));
        let window = Arc::new(PretendWindow::default());
        let computer = Computer::open_serving(
            &Arc::new(Network::default()),
            n,
            None,
            Arc::default(),
            Arc::default(),
            also(RuntimeServices {
                chrome_window: Some(window.clone()),
                ..services
            }),
        );
        choose_the_ai(&computer).await;
        (computer.client)
            .send(Command::Models(ModelCommand::SetAgentSettings {
                settings: AgentSettings {
                    web_search_enabled: web_search,
                    ..AgentSettings::default()
                },
            }))
            .expect("accepted");
        until(&computer, |event| match event {
            Event::Models(ModelEvent::PreferencesChanged(saved)) => {
                (saved.agent_settings.web_search_enabled == web_search).then_some(())
            }
            _ => None,
        })
        .await;
        Self {
            computer,
            window,
            heard,
            _server: server,
            _models: models,
        }
    }

    async fn start(n: u8, web_search: bool) -> Self {
        let opens = |request: &Request| {
            (offers(request, "ChromeHelper") && tool_results(request).is_empty()).then(|| {
                let page = json!({"action":"open","url":"https://example.com/by-itself"});
                ("ChromeHelper", page)
            })
        };
        Self::with(n, web_search, opens, |services| services).await
    }

    /// What was done in the window since this was last asked, and whether the AI was
    /// offered the window at all.
    fn browsed(&self) -> (usize, bool) {
        let done = std::mem::take(&mut *self.window.0.lock().expect("not poisoned"));
        let heard = std::mem::take(&mut *self.heard.lock().expect("not poisoned"));
        (
            done.len(),
            heard.join("\n").contains(r#""name":"ChromeHelper""#),
        )
    }

    /// Runs a task by itself. Gives back how it ended and what was said in its chat.
    pub(super) async fn task(&self, prompt: &str) -> (ScheduleRun, String) {
        let id = self.begin(prompt).await;
        self.ended(&id).await
    }

    /// Starts a task that runs by itself, and gives back which one it is.
    async fn begin(&self, prompt: &str) -> String {
        let client = &self.computer.client;
        client
            .send(Command::Schedule(ScheduleCommand::Create {
                name: "A task".into(),
                cadence: "every day at 9".into(),
                prompt: prompt.into(),
                send: None,
            }))
            .expect("accepted");
        let id = until(&self.computer, |event| match event {
            Event::Schedule(ScheduleEvent::Created { schedule }) => Some(schedule.id.clone()),
            _ => None,
        })
        .await;
        client
            .send(Command::Schedule(ScheduleCommand::RunNow {
                id: id.clone(),
                session_id: None,
            }))
            .expect("accepted");
        id
    }

    async fn ended(&self, id: &str) -> (ScheduleRun, String) {
        let mut said = String::new();
        let run = until(&self.computer, |event| match event {
            Event::AgentChunk { text, .. } => {
                said.push_str(text);
                None
            }
            Event::Schedule(ScheduleEvent::Snapshot { runs, .. }) => runs
                .iter()
                .find(|run| run.schedule_id == id && run.finished_at.is_some())
                .cloned(),
            _ => None,
        })
        .await;
        (run, said)
    }
}

/// Nobody is there, so the window is not even offered. Words that need the internet say
/// that web search is off, and where to turn it on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_that_runs_by_itself_finds_no_other_way_to_the_internet() {
    let this = Browsing::start(180, false).await;

    let (run, said) = this.task("Tell me a joke about cats").await;
    assert_eq!(run.outcome, Some(RunOutcome::Succeeded), "{run:?}");
    assert_eq!(said, "Done.", "nothing to add: it needs no internet");
    assert_eq!(this.browsed(), (0, false));

    // Each can only be done on the internet: with the window, or with the web helper.
    for words in [
        "Open bbc.co.uk and tell me the headlines",
        "Please go to https://example.com/prices and read me the first price",
        "Search the web for cat shows near me",
        "/web-search cat shows near me",
        "/deep-research cat shows near me",
    ] {
        let (run, _) = this.task(words).await;
        assert_eq!(run.outcome, Some(RunOutcome::Failed), "{words}: {run:?}");
        let why = run.error.expect("a reason");
        assert!(
            why.contains("eb search is off") && why.contains(WHERE_TO_TURN_IT_ON),
            "{words}: {why}"
        );
        assert_eq!(this.browsed(), (0, false), "{words}");
    }

    // These may only need the internet, so they are still done. The answer says it first.
    for words in [
        "What is the weather in Dubai today?",
        "In the browser, look through the library website for a book about cats",
    ] {
        let (run, said) = this.task(words).await;
        assert_eq!(run.outcome, Some(RunOutcome::Succeeded), "{words}: {run:?}");
        assert!(
            said.starts_with("Web search is off") && said.contains(WHERE_TO_TURN_IT_ON),
            "{words}: {said}"
        );
        assert!(said.ends_with("Done."), "{words}: {said}");
        assert_eq!(this.browsed(), (0, false), "{words}");
    }
}

/// In a chat the AI gets the window only when the person asked for it in their own words.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn in_a_chat_the_window_is_for_what_the_person_asked_to_open() {
    const TYPED: bool = true;
    const PRESSED: bool = false;
    let this = Browsing::start(182, false).await;
    let mut chat = WorkspaceState::new(1);
    let nothing = (0, false);

    say(
        &this.computer,
        &mut chat,
        "Tell me about old bridges",
        TYPED,
    )
    .await;
    assert_eq!(this.browsed(), nothing, "the AI searched by itself");
    say(
        &this.computer,
        &mut chat,
        "What is the weather in Dubai?",
        TYPED,
    )
    .await;
    assert_eq!(
        this.browsed(),
        nothing,
        "a question is no request to browse"
    );
    // The AI writes the words on buttons.
    say(
        &this.computer,
        &mut chat,
        "Open bbc.co.uk in Chrome",
        PRESSED,
    )
    .await;
    assert_eq!(this.browsed(), nothing, "a button asked, not the person");
    // And a message that comes without its chat was typed by nobody that is known.
    (this.computer.client)
        .send(Command::RunPrompt {
            context: None,
            session_id: "without-its-chat".into(),
            prompt: "Open bbc.co.uk in Chrome".into(),
        })
        .expect("accepted");
    until(&this.computer, |event| {
        matches!(event, Event::AgentCompleted { session_id } if session_id == "without-its-chat")
            .then_some(())
    })
    .await;
    assert_eq!(this.browsed(), nothing);

    // As before: they asked, and can watch it.
    for words in [
        "Open bbc.co.uk and tell me the headlines",
        "Now click the first one",
        "Scroll down",
        "What does it say about the bridge?",
    ] {
        say(&this.computer, &mut chat, words, TYPED).await;
        let (done, offered) = this.browsed();
        assert!(done > 0 && offered, "{words}");
    }
    // A search of its own is not what they asked to open.
    say(
        &this.computer,
        &mut chat,
        "What is the weather in Dubai?",
        TYPED,
    )
    .await;
    assert_eq!(this.browsed(), nothing, "a new question");
    say(
        &this.computer,
        &mut chat,
        "Don't use Chrome for this",
        TYPED,
    )
    .await;
    assert_eq!(this.browsed(), nothing, "they said no");

    chat.start_new_chat();
    say(
        &this.computer,
        &mut chat,
        "Use Chrome to find a book about cats",
        TYPED,
    )
    .await;
    let (done, offered) = this.browsed();
    assert!(done > 0 && offered, "they named Chrome");
}

/// The person always allows `curl` on this computer. While web search is off, a task that
/// runs by itself asks before it reads a page with it. Otherwise it goes on as before.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_that_runs_by_itself_asks_before_a_command_reads_a_page() {
    for (n, web_search) in [(186, false), (188, true)] {
        let folder = tempfile::tempdir().expect("a folder");
        let settings_path = folder.path().join("terminal.json");
        let saved = json!({
            "version": 1,
            "policy": {"enabled": true, "rules": [{"words": ["curl"]}]},
        });
        std::fs::write(&settings_path, saved.to_string()).expect("saved");
        let terminal = TerminalConfig {
            settings_path,
            working_dir: folder.path().to_owned(),
            login_shell: None,
            search_path: std::env::var_os("PATH"),
            use_login_env: false,
        };
        let reads = |request: &Request| {
            (offers(request, COMMAND) && tool_results(request).is_empty()).then(|| {
                // Nothing listens there, so nothing leaves this computer.
                let page = json!({
                    "command": "curl --max-time 2 http://127.0.0.1:1/",
                    "description": "Read the page",
                });
                (COMMAND, page)
            })
        };
        let this = Browsing::with(n, web_search, reads, |services| RuntimeServices {
            terminal: Some(terminal),
            ..services
        })
        .await;

        let id = this.begin("Tell me a joke about cats").await;
        let call = until(&this.computer, |event| match event {
            Event::Terminal(TerminalEvent::Call(call)) => Some(call.clone()),
            _ => None,
        })
        .await;
        if web_search {
            assert_eq!(call.status, CallStatus::Running, "{call:?}");
        } else {
            assert_eq!(call.status, CallStatus::AwaitingApproval, "{call:?}");
            (this.computer.client)
                .send(Command::Terminal(TerminalCommand::Decide {
                    call_id: call.call_id,
                    decision: TerminalDecision::Deny,
                }))
                .expect("accepted");
        }
        let (run, _) = this.ended(&id).await;
        assert_eq!(run.outcome, Some(RunOutcome::Succeeded), "{run:?}");
    }
}

/// With the switch on nothing changes, also not for tasks that use Chrome today.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_web_search_on_tasks_and_chats_use_the_window_as_before() {
    let this = Browsing::start(184, true).await;
    for words in [
        "Open bbc.co.uk and tell me the headlines",
        "Tell me a joke about cats",
    ] {
        let (run, said) = this.task(words).await;
        assert_eq!(run.outcome, Some(RunOutcome::Succeeded), "{words}: {run:?}");
        assert_eq!(said, "Done.", "{words}");
        let (done, offered) = this.browsed();
        assert!(done > 0 && offered, "{words}");
    }
    let mut chat = WorkspaceState::new(1);
    say(
        &this.computer,
        &mut chat,
        "Tell me about old bridges",
        false,
    )
    .await;
    let (done, offered) = this.browsed();
    assert!(done > 0 && offered);
}

/// An AI that writes a research plan and refuses everything after it, so nothing is
/// ever looked up by this test.
fn ai_that_only_plans() -> Server {
    Server::concurrent(|request: &Request| {
        if request.path == "/v1/models" {
            return Reply::json(
                &json!({"data":[{"id":"chat-model","supported_parameters":["tools"],"output_modalities":["text"]}]}),
            );
        }
        if !request.body.to_string().contains("Create a research plan") {
            return Reply {
                status: 400,
                ..Reply::json(&json!({"error":{"message":"only plans here"}}))
            };
        }
        let chunk = |delta: serde_json::Value, why: serde_json::Value| {
            json!({"id":"c","object":"chat.completion.chunk","created":1,"model":"chat-model",
                "choices":[{"index":0,"delta":delta,"finish_reason":why}]})
        };
        let plan = "- [RESEARCH] Compare running costs\n- [DELIVERABLE] Write a table\n";
        Reply {
            status: 200,
            content_type: "text/event-stream",
            tail: None,
            body: format!(
                "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                chunk(json!({"role":"assistant","content":plan}), json!(null)),
                chunk(json!({}), json!("stop")),
            ),
        }
    })
}

/// The plan waits for the person. What counts is the switch when they press Start, on
/// this window or on a paired phone: both send the same command.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_research_plan_that_waited_starts_only_while_web_search_is_on() {
    use sovra_core::{
        AgUiEvent, LiveActivity, ResearchBoard, ResearchCommand, ResearchLaunchConfig,
        ResearchPhase, ResearchPreferences,
    };
    async fn board(
        computer: &Computer,
        fits: impl Fn(&ResearchBoard) -> bool,
    ) -> (String, ResearchBoard) {
        until(computer, |event| match event {
            Event::AgUi {
                session_id,
                event:
                    AgUiEvent::ActivitySnapshot {
                        activity: LiveActivity::Research(board),
                        ..
                    },
            } if fits(board) => Some((session_id.clone(), board.clone())),
            _ => None,
        })
        .await
    }
    let server = ai_that_only_plans();
    let (services, _models) = with_ai_and_memory(&server, &Arc::new(Diary::default()));
    let computer = Computer::open_serving(
        &Arc::new(Network::default()),
        190,
        None,
        Arc::default(),
        Arc::default(),
        services,
    );
    choose_the_ai(&computer).await;
    let switch = async |on: bool| {
        (computer.client)
            .send(Command::Models(ModelCommand::SetAgentSettings {
                settings: AgentSettings {
                    web_search_enabled: on,
                    ..AgentSettings::default()
                },
            }))
            .expect("accepted");
        until(&computer, |event| match event {
            Event::Models(ModelEvent::PreferencesChanged(saved)) => {
                (saved.agent_settings.web_search_enabled == on).then_some(())
            }
            _ => None,
        })
        .await;
    };
    switch(true).await;
    // "Always pause": the plan waits until the person presses Start.
    let waits = ResearchPreferences {
        countdown_secs: None,
        ..ResearchPreferences::default()
    };
    (computer.client)
        .send(Command::Models(ModelCommand::SetResearchPreferences {
            preferences: waits.clone(),
        }))
        .expect("accepted");
    until(&computer, |event| match event {
        Event::Models(ModelEvent::PreferencesChanged(saved)) => {
            (saved.research == waits).then_some(())
        }
        _ => None,
    })
    .await;

    let mut window = WorkspaceState::new(190);
    let prompt = window
        .submit_prompt("/deep-research Compare heat pumps and gas boilers")
        .expect("sent");
    (computer.client)
        .send(window.prompt_command(&prompt))
        .expect("accepted");
    let (session_id, plan) = board(&computer, |board| {
        board.phase == ResearchPhase::Reviewing && board.countdown.is_some()
    })
    .await;
    let start = || {
        Command::Research(ResearchCommand::StartNow {
            session_id: session_id.clone(),
            run_id: plan.run_id.clone(),
            config: ResearchLaunchConfig {
                depth: waits.default_depth,
                team_size: waits.team_size,
                helper_mode: waits.helper_mode,
                selected_helpers: Vec::new(),
                enabled_goal_ids: Vec::new(),
                focus_note: String::new(),
                countdown_secs: None,
                save_as_default: false,
            },
        })
    };

    switch(false).await;
    computer.client.send(start()).expect("accepted");
    let (_, held) = board(&computer, |_| true).await;
    assert_eq!(held.phase, ResearchPhase::Reviewing, "{held:?}");
    assert!(held.countdown.is_some_and(|countdown| countdown.paused));
    assert!(held.status.contains(WHERE_TO_TURN_IT_ON), "{}", held.status);
    assert_eq!(held.goals, plan.goals, "the plan is kept");

    switch(true).await;
    computer.client.send(start()).expect("accepted");
    let (_, begun) = board(&computer, |_| true).await;
    assert_eq!(begun.phase, ResearchPhase::Researching, "{begun:?}");
}
