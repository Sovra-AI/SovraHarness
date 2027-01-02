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
/// A program that was to carry on and ends with an error this soon had no
/// conversation to carry on: it is started fresh instead.
const NOTHING_TO_CARRY_ON_MS: u64 = 8_000;
/// How long after a message its Enter is typed.
const ENTER_AFTER: Duration = Duration::from_millis(150);
/// A program draws its screen again when its terminal changes size, and shows what
/// the person types. For this long after either, a changed screen is not work.
const REDRAWN_MS: u64 = 1_500;
/// The size a program starts with before the page has said how much room it has.
pub(super) const START_SIZE: (u16, u16) = (120, 36);

/// Said when something would start a conversation beside the program.
pub(super) const ASK_IN_ITS_SCREEN: &str =
    "This session runs a program in its own screen. Ask for it there.";

/// One program that runs as a session.
pub(super) struct TerminalRun {
    /// What it was first asked, for the line that says what it works on.
    request: String,
    /// When it was started.
    started_ms: u64,
    /// What its screen showed when it was last looked at, and when that last
    /// changed. A program that waits may still redraw the same screen (one of
    /// them does, every few seconds): only a screen that changed is work.
    shows: Option<u64>,
    changed_ms: Option<u64>,
    /// When its terminal last changed size or the person last typed into it:
    /// the screen changes then without the program doing any work.
    resized_ms: Option<u64>,
    /// How many bells had rung when the person last typed into it.
    bells_answered: u32,
    /// It was started to carry on an earlier conversation.
    carried_on: bool,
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
    /// Again, with nothing to carry on.
    Fresh,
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
        let carried_on = matches!(begin, Begin::CarryOn);
        let (words, request) = match begin {
            Begin::First { prompt, model } => (
                engines::tui_command(id, Some(&prompt), model.as_deref(), None),
                prompt,
            ),
            Begin::CarryOn => (engines::tui_continue(id, None), String::new()),
            Begin::Fresh => (engines::tui_command(id, None, None, None), String::new()),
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
        // Read each time the program starts. Off until the settings have been read.
        let web_search = (self.services.web_search_enabled.as_ref())
            .is_some_and(|on| on.load(std::sync::atomic::Ordering::Relaxed));
        let web_off = if web_search {
            &[]
        } else {
            engines::tui_web_off(id).unwrap_or_default()
        };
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
                args: (web_off.iter().map(OsString::from))
                    .chain(words.map(OsString::from))
                    .collect(),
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
                shows: None,
                changed_ms: None,
                resized_ms: None,
                bells_answered: 0,
                carried_on,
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
        if heard.shows != run.shows {
            let now = console::now_ms();
            let redrawn = run
                .resized_ms
                .is_some_and(|resized| now.saturating_sub(resized) < REDRAWN_MS);
            run.shows = heard.shows;
            // Its first screen counts even when the page sized it straight away.
            if !redrawn || run.changed_ms.is_none() {
                run.changed_ms = Some(now);
            }
        }
        let state = terminal_state::fold(
            &Signals {
                started_ms: run.started_ms,
                last_output_ms: run.changed_ms,
                bells: heard.bells,
                bells_answered: run.bells_answered,
                ended: heard.ended,
            },
            console::now_ms(),
        );
        if state == (TerminalState::Ended { ok: false })
            && run.carried_on
            && console::now_ms().saturating_sub(run.started_ms) < NOTHING_TO_CARRY_ON_MS
        {
            let screen = open.screen();
            let size = (
                screen.cols,
                u16::try_from(screen.rows.len()).unwrap_or(START_SIZE.1),
            );
            if let Err(message) = Box::pin(self.run_terminal(session_id, Begin::Fresh, size)).await
            {
                self.emit(CodeEvent::Error(message)).await;
            }
            return;
        }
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

    /// The program's terminal was given another size.
    pub(super) fn terminal_resized(&mut self, session_id: &str) {
        if let Some(run) = self.terminal_runs.get_mut(session_id) {
            run.resized_ms = Some(console::now_ms());
        }
    }

    /// The person typed into the program: whatever it rang for has been seen.
    pub(super) fn terminal_answered(&mut self, session_id: &str) {
        if let Some(run) = self.terminal_runs.get_mut(session_id)
            && let Some(open) = self.consoles.get(&(session_id.to_owned(), AGENT))
        {
            run.bells_answered = open.heard().bells;
            // What the person types shows on the screen: that is not work.
            run.resized_ms = Some(console::now_ms());
        }
    }

    /// Types a message into the program and presses Enter, as the person would.
    pub(super) fn tell_terminal(&mut self, session_id: &str, message: &str) -> Result<(), String> {
        // Several programs run what follows as a command, without asking. The message
        // may come from a paired phone, which runs no commands on this computer.
        if message.trim_start().starts_with('!') {
            return Err(
                "A message that starts with ! could run a command. Type it in the program's own terminal on the computer."
                    .into(),
            );
        }
        let (open, run) = (self.consoles.get(&(session_id.to_owned(), AGENT)))
            .zip(self.terminal_runs.get(session_id))
            .ok_or("This program is not running. Press Resume to carry on with it.")?;
        // It rang since the person last typed in it, so it may be asking whether it
        // may do something: Enter would take the answer it has highlighted.
        if run.bells_answered < open.heard().bells {
            return Err(terminal_state::ANSWER_IT_FIRST.into());
        }
        // Marked as a paste where the program asked for that, so a message of
        // several lines arrives as one message.
        let modes = KeyModes {
            bracketed_paste: open.heard().bracketed_paste,
            ..KeyModes::default()
        };
        open.input(&paste_bytes(message, modes))?;
        open.input_after("\r", ENTER_AFTER, &self.spawner);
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
