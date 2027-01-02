//! A session that is a coding program's own screen, through the real actor and a real
//! terminal. The programs are pretend ones in a folder of the test, the only place where
//! programs are looked for, so nothing installed on the computer is ever started.

use super::*;
use sovra_core::code::Surface;
use sovra_core::code::console::AGENT;
use sovra_core::code::terminal_state::TerminalState;
use sovra_core::models::AgentSettings;
use std::path::PathBuf;

/// Writes down what it is started with and every line typed into it. "ring" makes it
/// ask for the person, as a program does that wants to know whether it may do something.
const PROGRAM: &str = r#"#!/bin/sh
here="${0%/*}"
for word in "$@"; do printf '%s\n' "$word"; done >> "$here/started"
printf 'end of start\n' >> "$here/started"
printf 'ready\n'
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$here/typed"
  [ "$line" = ring ] && printf '\a'
done
"#;
/// The program that answers in Sovra's conversation: nobody asked for it here.
const HIDDEN: &str = r#"#!/bin/sh
printf 'started\n' >> "${0%/*}/hidden"
"#;
const LETTER: &str = "The port is 8080.";

/// A computer with the pretend programs, and every request its AI heard.
struct Desk {
    client: crate::Client,
    programs: PathBuf,
    project: PathBuf,
    heard: Arc<Mutex<Vec<String>>>,
    _root: tempfile::TempDir,
    _project: tempfile::TempDir,
    _server: http::Server,
}

impl Desk {
    async fn open(web_search: bool) -> Self {
        let root = tempfile::tempdir().unwrap();
        let project = super::super::super::super::git::tests::repository();
        let programs = root.path().join("programs");
        std::fs::create_dir(&programs).unwrap();
        for name in ["claude", "codex", "grok", "opencode", "agy"] {
            install(&programs.join(name), PROGRAM);
        }
        for name in ["claude-agent-acp", "npx"] {
            install(&programs.join(name), HIDDEN);
        }
        let heard = Arc::new(Mutex::new(Vec::new()));
        let server = teller(&heard);
        // Something that **Run** can start.
        let files = Arc::new(crate::code::turn::tests::Memory::default());
        files.seed("Cargo.toml", "[package]\n");
        let client = model_client_in(
            root.path(),
            &server,
            files,
            None,
            Some(crate::terminal::TerminalConfig {
                settings_path: root.path().join("terminal.json"),
                working_dir: root.path().to_owned(),
                login_shell: Some("/bin/sh".into()),
                search_path: Some(programs.clone().into_os_string()),
                use_login_env: false,
            }),
        )
        .await;
        let desk = Self {
            client,
            programs,
            project: project.path().canonicalize().unwrap(),
            heard,
            _root: root,
            _project: project,
            _server: server,
        };
        desk.web_search(web_search).await;
        desk
    }

    async fn web_search(&self, on: bool) {
        self.client
            .send(Command::Models(ModelCommand::SetAgentSettings {
                settings: AgentSettings {
                    web_search_enabled: on,
                    ..AgentSettings::default()
                },
            }))
            .unwrap();
        model_event(&self.client, |event| {
            matches!(event, ModelEvent::PreferencesChanged(saved)
                if saved.agent_settings.web_search_enabled == on)
        })
        .await;
    }

    fn start(&self, prompt: &str, engine: &str) -> CodeCommand {
        let CodeCommand::StartAgent(start) = start(&self.project, prompt, PermissionMode::Manual)
        else {
            unreachable!("a start");
        };
        CodeCommand::StartAgent(AgentStart {
            engine: Some(engine.into()),
            surface: Surface::Terminal,
            ..start
        })
    }

    /// A session in `engine`'s own screen, once the program runs.
    async fn program(&self, prompt: &str, engine: &str) -> CodeSessionSummary {
        send(&self.client, self.start(prompt, engine));
        let session = started(&self.client).await;
        assert_eq!(session.surface, Surface::Terminal);
        self.written("started", "end of start").await;
        session
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.programs.join(file)).unwrap_or_default()
    }

    /// Until the program of `session` stands where `there` says.
    async fn stands(&self, session: &CodeSessionSummary, there: impl Fn(TerminalState) -> bool) {
        event(&self.client, |event| {
            matches!(event, CodeEvent::TerminalAgent { session_id, state, .. }
                if *session_id == session.id && there(*state))
        })
        .await;
    }

    /// Another agent of the project writes to `program`. Gives back what it was told.
    async fn another_agent_writes(&self, program: &CodeSessionSummary) -> String {
        send(
            &self.client,
            start(&self.project, "Tell them the port", PermissionMode::Manual),
        );
        let teller = started(&self.client).await;
        loop {
            match event(&self.client, |event| {
                matches!(
                    event,
                    CodeEvent::TurnStarted { .. } | CodeEvent::TurnEnded { .. }
                )
            })
            .await
            {
                CodeEvent::TurnEnded {
                    session_id, error, ..
                } if session_id == teller.id => {
                    assert_eq!(error, None);
                    break;
                }
                CodeEvent::TurnStarted { session_id, prompt } => {
                    assert_ne!(
                        session_id, program.id,
                        "a second helper began in the program's session with {prompt:?}"
                    );
                }
                _ => {}
            }
        }
        self.nothing_hidden();
        assert!(!self.read("typed").contains(LETTER), "typed as the person");
        let heard = self.heard.lock().unwrap().last().cloned().unwrap();
        let (_, answer) = heard.rsplit_once("\"role\":\"tool\"").expect("an answer");
        answer.to_owned()
    }

    /// From now on every pretend program asks for pasted text to be marked, as the
    /// real ones do once they have drawn their message box.
    fn programs_ask_for_marked_pastes(&self) {
        let asks = PROGRAM.replace("printf 'ready\\n'", "printf '\\033[?2004hready\\n'");
        assert_ne!(asks, PROGRAM);
        install(&self.programs.join("claude"), &asks);
    }

    /// Until Sovra heard `session`'s program ask for that.
    async fn pastes_are_marked(&self, session: &CodeSessionSummary) {
        for _ in 0..400 {
            send(
                &self.client,
                CodeCommand::ConsoleScroll {
                    session_id: session.id.clone(),
                    console: AGENT,
                    lines: 0,
                },
            );
            let shown = event(&self.client, |event| {
                matches!(event, CodeEvent::Console { session_id, .. } if *session_id == session.id)
            })
            .await;
            if matches!(shown, CodeEvent::Console { screen: Some(screen), .. } if screen.bracketed_paste)
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the program never asked for marked pastes");
    }

    /// What a pretend program wrote down, once `words` are in it.
    async fn written(&self, file: &str, words: &str) -> String {
        for _ in 0..400 {
            let written = self.read(file);
            if written.contains(words) {
                return written;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("“{words}” is not in {file}: {}", self.read(file));
    }

    /// Why a command was refused.
    async fn refused(&self, command: CodeCommand) -> String {
        send(&self.client, command);
        match next_matching(&self.client, |event| {
            matches!(event, CodeEvent::Error(_) | CodeEvent::TurnStarted { .. })
        })
        .await
        {
            CodeEvent::Error(why) => why,
            other => panic!("{other:?}"),
        }
    }

    fn nothing_hidden(&self) {
        assert_eq!(
            self.read("hidden"),
            "",
            "no second conversation beside the screen"
        );
    }
}

fn install(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::write(path, script).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
}

/// "Tell them" looks up the other agent and writes to it, once.
fn teller(heard: &Arc<Mutex<Vec<String>>>) -> http::Server {
    let heard = Arc::clone(heard);
    http::Server::concurrent(move |request: &http::Request| {
        if request.path == "/v1/models" {
            return http::Reply::json(
                &json!({"data":[{"id":"goal-model","supported_parameters":["tools"]}]}),
            );
        }
        if let Some(title) = naming_reply(request) {
            return title;
        }
        let messages = request.body["messages"].to_string();
        heard.lock().unwrap().push(messages.clone());
        let stream = request.body["stream"] == true;
        let calls = |id: &str, name: &str, arguments: &serde_json::Value| {
            reply(
                &json!({"role":"assistant","tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":name,"arguments":arguments.to_string()}}]}),
                "tool_calls",
                stream,
            )
        };
        if !messages.contains("Tell them") || messages.contains("tell-1") {
            return reply(
                &json!({"role":"assistant","content":"Done."}),
                "stop",
                stream,
            );
        }
        let listed = messages
            .split("\\\"agent\\\\\\\":\\\\\\\"")
            .nth(1)
            .or_else(|| messages.split("\\\"agent\\\":\\\"").nth(1))
            .map(|rest| rest.chars().take(8).collect::<String>());
        match listed {
            Some(agent) => calls(
                "tell-1",
                "message_agent",
                &json!({"agent": agent, "message": LETTER}),
            ),
            None => calls("list-1", "list_agents", &json!({})),
        }
    })
}

/// Such a session has one helper: the program that the person sees.
#[tokio::test]
async fn a_message_to_a_program_in_its_own_screen_starts_no_second_helper_there() {
    let desk = Desk::open(true).await;
    let program = desk.program("Write the API", "claude").await;
    let answer = desk.another_agent_writes(&program).await;
    // The sender is told why, so that it can tell the person instead.
    assert!(answer.contains("its own screen"), "{answer}");
    assert!(answer.contains("Tell the person"), "{answer}");
    stop(desk.client).await;
}

/// "Only the person can start it again" holds here as for every other session.
#[tokio::test]
async fn a_program_the_person_ended_is_not_started_again_by_another_agent() {
    let desk = Desk::open(true).await;
    let program = desk.program("Write the API", "claude").await;
    send(
        &desk.client,
        CodeCommand::ConsoleClose {
            session_id: program.id.clone(),
            console: AGENT,
        },
    );
    desk.stands(&program, |state| !state.runs()).await;
    std::fs::remove_file(desk.programs.join("started")).unwrap();
    let answer = desk.another_agent_writes(&program).await;
    assert!(answer.contains("its own screen"), "{answer}");
    assert_eq!(desk.read("started"), "");
    stop(desk.client).await;
}

#[tokio::test]
async fn what_the_person_asks_is_typed_into_the_program_and_starts_nothing_beside_it() {
    let desk = Desk::open(true).await;
    let program = desk.program("Write the API", "claude").await;
    let id = || program.id.clone();

    // A message for after the one it works on: the program keeps its own queue.
    send(
        &desk.client,
        CodeCommand::Queue {
            session_id: id(),
            prompt: "Then write the guide".into(),
        },
    );
    desk.written("typed", "Then write the guide").await;

    // **Update from project**, once it has finished and waits.
    desk.stands(&program, |state| {
        state == TerminalState::Waiting { rang: false }
    })
    .await;
    send(&desk.client, CodeCommand::FitToProject { session_id: id() });
    desk.written("typed", "This request is from Sovra").await;

    // What Sovra would ask its own helper has no conversation to go to.
    for command in [
        CodeCommand::Run { session_id: id() },
        CodeCommand::RunSlash {
            session_id: id(),
            name: "tidy".into(),
            arguments: String::new(),
        },
    ] {
        let why = desk.refused(command).await;
        assert!(why.contains("its own screen"), "{why}");
    }
    desk.nothing_hidden();
    stop(desk.client).await;
}

/// Enter could take the answer that the program has highlighted, such as "Yes".
#[tokio::test]
async fn nothing_is_typed_into_a_program_that_asked_for_the_person() {
    let desk = Desk::open(true).await;
    let program = desk.program("Write the API", "claude").await;
    let message = |prompt: &str| CodeCommand::Send {
        session_id: program.id.clone(),
        prompt: prompt.into(),
    };
    send(&desk.client, message("ring"));
    desk.stands(&program, |state| {
        state == TerminalState::Waiting { rang: true }
    })
    .await;

    // The message box and a paired phone, a message for later, and the button.
    for command in [
        message("Use the other file"),
        CodeCommand::Queue {
            session_id: program.id.clone(),
            prompt: "Use the other file".into(),
        },
        CodeCommand::FitToProject {
            session_id: program.id.clone(),
        },
    ] {
        let why = desk.refused(command).await;
        assert!(why.contains("waiting for your answer"), "{why}");
    }
    // The box empties itself on Send: what was refused comes back as its draft.
    desk.refused(message("Use the other file")).await;
    send(
        &desk.client,
        CodeCommand::SaveDraft {
            session_id: program.id.clone(),
            draft: String::new(),
        },
    );
    let kept = event(&desk.client, |event| {
        matches!(event, CodeEvent::DraftSaved { .. })
    })
    .await;
    assert!(
        matches!(&kept, CodeEvent::DraftSaved { draft, .. } if draft == "Use the other file"),
        "{kept:?}"
    );
    // **Message several sessions…** says it for this one.
    send(
        &desk.client,
        CodeCommand::TellAgents {
            session_ids: vec![program.id.clone()],
            message: "Use the other file".into(),
        },
    );
    let CodeEvent::AgentsTold { reached, .. } = event(&desk.client, |event| {
        matches!(event, CodeEvent::AgentsTold { .. })
    })
    .await
    else {
        unreachable!("what became of it");
    };
    let why = reached[0].result.clone().unwrap_err();
    assert!(why.contains("waiting for your answer"), "{why}");

    // Once they have answered it there, messages go in again.
    send(
        &desk.client,
        CodeCommand::ConsoleInput {
            session_id: program.id.clone(),
            console: AGENT,
            data: "no\r".into(),
        },
    );
    send(&desk.client, message("Now the guide"));
    let typed = desk.written("typed", "Now the guide").await;
    assert_eq!(typed, "ring\nno\nNow the guide\n");
    stop(desk.client).await;
}

#[tokio::test]
async fn a_message_does_not_become_a_command_the_program_runs_unasked() {
    let desk = Desk::open(true).await;
    let program = desk.program("Write the API", "claude").await;
    let message = |prompt: &str| CodeCommand::Send {
        session_id: program.id.clone(),
        prompt: prompt.into(),
    };
    for command in ["!touch here", "  \n!touch here"] {
        let why = desk.refused(message(command)).await;
        assert!(why.contains("could run a command"), "{why}");
    }
    // Everything else is typed as it is written.
    send(&desk.client, message("Stop! Use the other file"));
    desk.written("typed", "Stop! Use the other file").await;
    assert!(!desk.read("typed").contains("touch here"));
    desk.nothing_hidden();
    stop(desk.client).await;
}

/// A phone's message goes this way too: it becomes the same [`CodeCommand::Send`].
#[tokio::test]
async fn a_message_cannot_end_its_own_paste_and_go_on_as_typing() {
    let desk = Desk::open(true).await;
    desk.programs_ask_for_marked_pastes();
    let program = desk.program("Write the API", "claude").await;
    desk.pastes_are_marked(&program).await;
    let message = |prompt: &str| CodeCommand::Send {
        session_id: program.id.clone(),
        prompt: prompt.into(),
    };
    // Taking the whole mark out of the middle used to leave another whole one.
    let split = "Look here\u{1b}[20\u{1b}[201~1~\n!touch here";
    send(&desk.client, message(split));
    let typed = desk.written("typed", "!touch here").await;
    let pasted = typed
        .strip_prefix("\u{1b}[200~Look here")
        .expect("a marked paste");
    assert_eq!(
        pasted.find("\u{1b}[201~"),
        Some(pasted.trim_end().len() - "\u{1b}[201~".len()),
        "the paste ends before the message does: {typed:?}"
    );
    // Nor does something the program would drop stand before the `!`.
    for command in ["!touch it", "\u{7}!touch it", "\u{1b}[201~!touch it"] {
        let why = desk.refused(message(command)).await;
        assert!(why.contains("could run a command"), "{command:?}: {why}");
    }
    assert!(!desk.read("typed").contains("touch it"));
    stop(desk.client).await;
}

#[tokio::test]
async fn while_each_line_is_its_own_enter_no_line_starts_a_command() {
    let desk = Desk::open(true).await;
    // This one does not ask for marked pastes, as none does while it starts.
    let program = desk.program("Write the API", "claude").await;
    let message = |prompt: &str| CodeCommand::Send {
        session_id: program.id.clone(),
        prompt: prompt.into(),
    };
    for command in [
        "Use this\n!touch here",
        "Use this\r!touch here",
        "Use this\n\u{1b} !touch here\nThanks",
    ] {
        let why = desk.refused(message(command)).await;
        assert!(why.contains("could run a command"), "{command:?}: {why}");
    }
    send(&desk.client, message("Use this\nIt works!"));
    let typed = desk.written("typed", "It works!").await;
    assert_eq!(typed, "Use this\nIt works!\n");
    stop(desk.client).await;
}

#[tokio::test]
async fn with_web_search_off_a_program_starts_without_its_own() {
    // (engine, the word that leaves its web tools out)
    let told = [
        ("claude", "--disallowedTools=WebSearch,WebFetch"),
        ("codex", "web_search=disabled"),
        ("grok", "--disable-web-search"),
    ];
    for (engine, word) in told {
        let desk = Desk::open(false).await;
        let program = desk.program("Write the API", engine).await;
        let words = desk.read("started");
        let lines: Vec<&str> = words.lines().collect();
        assert!(lines.contains(&word), "{engine}: {words}");
        // The request stays whole, and last.
        assert!(
            words.ends_with("\nWrite the API\nend of start\n"),
            "{engine}: {words}"
        );

        // Carried on: the switch is read again each time the program starts.
        let again = async || {
            std::fs::remove_file(desk.programs.join("started")).unwrap();
            send(
                &desk.client,
                CodeCommand::ConsoleClose {
                    session_id: program.id.clone(),
                    console: AGENT,
                },
            );
            send(
                &desk.client,
                CodeCommand::ConsoleOpen {
                    session_id: program.id.clone(),
                    console: AGENT,
                    cols: 80,
                    rows: 24,
                },
            );
            desk.written("started", "end of start").await
        };
        let words = again().await;
        assert!(words.lines().any(|line| line == word), "{engine}: {words}");
        desk.web_search(true).await;
        let words = again().await;
        assert!(!words.lines().any(|line| line == word), "{engine}: {words}");
        stop(desk.client).await;
    }
}
