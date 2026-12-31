//! A session that is a coding program's own terminal interface: Claude Code, Codex
//! and the others, running as they do in the person's terminal, in a terminal Sovra
//! holds. This starts the program, types into it, and tells the page where it stands.
//! What its screen means is decided in `sovra_core::code::terminal_state`.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use sovra_core::code::console::{AGENT, KeyModes, paste_bytes};
use sovra_core::code::terminal_state::{self, Signals, TerminalState};
use sovra_core::code::{Surface, engine as engines};

use super::{Actor, CodeEvent, Report, console, engine};

/// How often a running program is looked at.
const LOOK: Duration = Duration::from_millis(500);
/// The size a program starts with before the page has said how much room it has.
pub(super) const START_SIZE: (u16, u16) = (120, 36);

/// One program that runs as a session.
pub(super) struct TerminalRun {
    /// What it was first asked, for the line that says what it works on.
    request: String,
    /// When it was started.
    started_ms: u64,
    /// How many bells had rung when the person last typed into it.
    bells_answered: u32,
    /// What the page was told last, so it is told again only when that changes.
    said: Option<(TerminalState, String)>,
    looking: tokio::task::AbortHandle,
}

impl Drop for TerminalRun {
    fn drop(&mut self) {
        self.looking.abort();
    }
}

/// How a program is started.
pub(super) enum Begin {
    /// For the first time, with what the person asked and the model they chose.
    First {
        prompt: String,
        model: Option<String>,
    },
    /// Again, on the conversation it had in this folder.
    CarryOn,
}

impl Actor {
    /// Whether `session_id` is a program's own terminal.
    pub(super) fn is_terminal(&self, session_id: &str) -> bool {
        self.book
            .sessions
            .iter()
            .any(|session| session.id == session_id && session.surface == Surface::Terminal)
    }

    /// Starts the session's program in its terminal and begins watching it.
    pub(super) async fn run_terminal(
        &mut self,
        session_id: &str,
        begin: Begin,
        (cols, rows): (u16, u16),
    ) -> Result<(), String> {
        let session = self.book.sessions[self.index(session_id)?].clone();
        let id = session
            .engine
            .as_deref()
            .ok_or("This session has no program of its own to run.")?;
        let known = engines::engine(id).ok_or("Choose a helper from the list.")?;
        let (words, request) = match begin {
            Begin::First { prompt, model } => (
                engines::tui_command(id, Some(&prompt), model.as_deref(), None),
                prompt,
            ),
            Begin::CarryOn => (engines::tui_continue(id, None), String::new()),
        };
        let mut words = words
            .ok_or_else(|| {
                format!(
                    "{} has no screen of its own that Sovra can run.",
                    known.name
                )
            })?
            .into_iter();
        let name = words.next().unwrap_or_default();
        let reach = self.reach();
        let path = engine::search_path(reach.environment.as_ref(), reach.home.as_deref()).await;
        let wanted = name.clone();
        let program = tokio::task::spawn_blocking(move || {
            let program = crate::mcp::resolve_program(&wanted, path.as_ref());
            Path::new(&program).is_file().then_some(program)
        })
        .await
        .ok()
        .flatten()
        .ok_or_else(|| {
            format!(
                "{} is not installed on this computer: the command “{name}” was not found.",
                known.name
            )
        })?;
        let variables = match &reach.environment {
            Some(environment) => environment.variables().await,
            None => Vec::new(),
        };
        // Its own terminal is not one of the four a session may open beside it.
        sovra_core::code::console::may_open(0, self.consoles.len())?;
        let opened = console::Console::run(
            console::Program {
                command: program,
                args: words.map(OsString::from).collect(),
                variables,
                heading: None,
                // The watcher reads how it ended from the terminal itself.
                after: Box::new(|_| {}),
            },
            Path::new(&session.folder),
            cols,
            rows,
            session_id.to_owned(),
            AGENT,
            None,
            self.events.clone(),
            &self.spawner,
        )?;
        let screen = opened.screen();
        if let Some(previous) = self.consoles.insert((session_id.to_owned(), AGENT), opened) {
            previous.close().await;
        }
        let reports = self.reports.clone();
        let watched = session_id.to_owned();
        let looking = self
            .spawner
            .spawn(async move {
                loop {
                    tokio::time::sleep(LOOK).await;
                    let look = Report::TerminalLook {
                        session_id: watched.clone(),
                    };
                    if reports.send(look).await.is_err() {
                        return;
                    }
                }
            })
            .abort_handle();
        self.terminal_runs.insert(
            session_id.to_owned(),
            TerminalRun {
                request,
                started_ms: console::now_ms(),
                bells_answered: 0,
                said: None,
                looking,
            },
        );
        self.emit(CodeEvent::Console {
            session_id: session_id.to_owned(),
            console: AGENT,
            screen: Some(screen),
        })
        .await;
        self.terminal_look(session_id).await;
        Ok(())
    }

    /// Looks at a running program and tells the page when where it stands, or what
    /// it works on, has changed.
    pub(super) async fn terminal_look(&mut self, session_id: &str) {
        let Some(run) = self.terminal_runs.get_mut(session_id) else {
            return;
        };
        let Some(open) = self.consoles.get(&(session_id.to_owned(), AGENT)) else {
            self.terminal_runs.remove(session_id);
            return;
        };
        let heard = open.heard();
        let state = terminal_state::fold(
            &Signals {
                started_ms: run.started_ms,
                last_output_ms: heard.last_output_ms,
                bells: heard.bells,
                bells_answered: run.bells_answered,
                ended: heard.ended,
            },
            console::now_ms(),
        );
        let working_on = terminal_state::working_on(&heard.title, &run.request);
        let now = Some((state, working_on.clone()));
        if run.said == now {
            return;
        }
        run.said = now;
        // An ended program is not looked at again; its last screen stays to be read.
        if matches!(state, TerminalState::Ended { .. }) {
            self.terminal_runs.remove(session_id);
        }
        self.emit(CodeEvent::TerminalAgent {
            session_id: session_id.to_owned(),
            state,
            working_on,
        })
        .await;
    }

    /// The person typed into the program: whatever it rang for has been seen.
    pub(super) fn terminal_answered(&mut self, session_id: &str) {
        if let Some(run) = self.terminal_runs.get_mut(session_id)
            && let Some(open) = self.consoles.get(&(session_id.to_owned(), AGENT))
        {
            run.bells_answered = open.heard().bells;
        }
    }

    /// Types a message into the program and presses Enter, as the person would.
    pub(super) fn tell_terminal(&mut self, session_id: &str, message: &str) -> Result<(), String> {
        let open = self
            .consoles
            .get(&(session_id.to_owned(), AGENT))
            .filter(|_| self.terminal_runs.contains_key(session_id))
            .ok_or("This program is not running. Press Resume to carry on with it.")?;
        // Marked as a paste where the program asked for that, so a message of
        // several lines arrives as one message.
        let modes = KeyModes {
            bracketed_paste: open.heard().bracketed_paste,
            ..KeyModes::default()
        };
        open.input(&paste_bytes(message, modes))?;
        open.input("\r")?;
        self.terminal_answered(session_id);
        Ok(())
    }

    /// Esc: what stops a coding program in the middle of its work.
    pub(super) fn interrupt_terminal(&mut self, session_id: &str) -> Result<(), String> {
        if let Some(open) = self.consoles.get(&(session_id.to_owned(), AGENT)) {
            open.input("\u{1b}")?;
        }
        self.terminal_answered(session_id);
        Ok(())
    }

    /// The program's terminal was closed: it is no longer running.
    pub(super) async fn terminal_closed(&mut self, session_id: &str) {
        if self.terminal_runs.remove(session_id).is_some() {
            self.emit(CodeEvent::TerminalAgent {
                session_id: session_id.to_owned(),
                state: TerminalState::Ended { ok: true },
                working_on: String::new(),
            })
            .await;
        }
    }
}
