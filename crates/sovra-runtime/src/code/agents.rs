//! Many agents side by side: starting one in a single step (in its own copy of the
//! project when asked), carrying messages between them, and bringing a copy's work
//! back into the project. What is allowed is decided in `sovra_core::code::agent_talk`
//! and `sovra_core::code::board`; this does the git, the sessions and the delivery.

use std::path::{Path, PathBuf};

use sovra_core::code::agent_talk;
use sovra_core::code::board::{self, AgentState};
use sovra_core::code::starting_point::{NoCopy, StartingPoint};
use sovra_core::code::{AgentStart, CodeSessionSummary, inbox::Delivery};

use super::{
    Actor, CodeEvent, Event, Events, GitTask, MAX_PROMPT_BYTES, Report, Sender, Template, git,
    store,
};

/// One agent's way to the others. Who is asking comes from here (the engine's own
/// secret, or the session Sovra's helper runs in), never from what the agent says.
#[derive(Clone)]
pub(super) struct Talk {
    pub(super) session_id: String,
    pub(super) events: Events,
    pub(super) reports: Sender<Report>,
}

impl Talk {
    pub(super) fn list(&self) -> String {
        self.events
            .with_board(|board| agent_talk::list(board, &self.session_id))
    }

    pub(super) async fn tell(&self, agent: String, message: String) -> Result<String, String> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        let gone = || "Sovra is closing.".to_owned();
        self.reports
            .send(Report::AgentMessage {
                from: self.session_id.clone(),
                to: agent,
                message,
                reply,
            })
            .await
            .map_err(|_| gone())?;
        answer.await.map_err(|_| gone())?
    }
}

impl Actor {
    /// Starts a new agent on a task. Making a copy of the project is slow, so it runs
    /// in a task and [`Self::agent_copy_made`] carries on.
    pub(super) async fn start_agent(&mut self, mut start: AgentStart) -> Result<(), String> {
        if start.prompt.trim().is_empty() {
            return Err("Describe what you'd like the agent to do.".into());
        }
        if start.prompt.len() > MAX_PROMPT_BYTES {
            return Err("This request is over 64 KiB. Shorten it and try again.".into());
        }
        if start.folder.trim().is_empty() {
            return Err("Choose the project it should work on.".into());
        }
        if self.book.sessions.len() >= store::MAX_SESSIONS {
            return Err(
                "Sovra keeps as many agents as it can hold already. Archive one you have finished with, then start this one."
                    .into(),
            );
        }
        if let Some(id) = &start.engine {
            sovra_core::code::engine::engine(id).ok_or("Choose a helper from the list.")?;
        }
        start.folder = self.expand_home(start.folder.trim().to_owned());
        if !start.own_copy {
            tokio::fs::create_dir_all(&start.folder)
                .await
                .map_err(|error| format!("Couldn't create the folder {}: {error}", start.folder))?;
            let folder = start.folder.clone();
            return self.open_agent(start, folder, None, None).await;
        }
        // A project that is new today has no folder yet; it gets one, and a starting
        // point when the person agrees.
        tokio::fs::create_dir_all(&start.folder)
            .await
            .map_err(|error| format!("Couldn't create the folder {}: {error}", start.folder))?;
        // Sessions hold resolved paths; the project is recognised by the same one.
        let source = tokio::fs::canonicalize(&start.folder)
            .await
            .map_err(|_| format!("{} could not be found.", start.folder))?;
        start.folder = source.to_string_lossy().into_owned();
        let (_, loaded) = self.configured_instructions(&source).await?;
        let home = self.config.as_ref().and_then(|config| config.home.clone());
        let reports = self.reports.clone();
        let events = self.events.clone();
        self.spawner.spawn(async move {
            let report = match copy_for(&source, &start, home.as_deref(), &events).await {
                Ok(()) => Report::AgentCopyMade {
                    result: git::new_agent_copy(
                        &source,
                        &board::branch_for(&start.prompt),
                        loaded.config.worktree_directory.as_deref(),
                        home.as_deref(),
                    )
                    .await,
                    start: Box::new(start),
                },
                Err(answer) => Report::AgentCopyRefused {
                    start: Box::new(start),
                    answer,
                },
            };
            let _ = reports.send(report).await;
        });
        Ok(())
    }

    /// A new agent could not have its own copy, or the person has to be asked first.
    /// Nothing was started.
    pub(super) async fn agent_copy_refused(&mut self, start: AgentStart, answer: NoCopyYet) {
        let event = match (answer, start.starting_point) {
            (NoCopyYet::Ask { files, private }, StartingPoint::Ask) => {
                CodeEvent::StartingPointNeeded {
                    start,
                    files,
                    private,
                }
            }
            // Nobody can be asked from a phone: it is told like any start that failed.
            (NoCopyYet::Ask { .. }, StartingPoint::Never | StartingPoint::Save) => {
                CodeEvent::AgentNotStarted {
                    title: board::title_for(&start.prompt),
                    message: NoCopy::NothingSaved.words(),
                }
            }
            (NoCopyYet::No(reason), StartingPoint::Never) => CodeEvent::AgentNotStarted {
                title: board::title_for(&start.prompt),
                message: reason,
            },
            (NoCopyYet::No(reason), StartingPoint::Ask | StartingPoint::Save) => {
                CodeEvent::CopyNotPossible { start, reason }
            }
        };
        self.emit(event).await;
    }

    pub(super) async fn agent_copy_made(
        &mut self,
        start: AgentStart,
        result: Result<git::CreatedWorktree, git::CopyError>,
    ) -> Result<(), String> {
        let created = result.map_err(|error| error.words())?;
        // A copy of a copy still belongs to the first project.
        let project = self
            .book
            .sessions
            .iter()
            .find(|session| session.folder == start.folder)
            .map_or_else(|| start.folder.clone(), board::project_of);
        let folder = created.folder.to_string_lossy().into_owned();
        let root = created.root.to_string_lossy().into_owned();
        let result = self
            .open_agent(start, folder, Some(root.clone()), Some(project))
            .await;
        if result.is_err()
            && !self
                .book
                .sessions
                .iter()
                .any(|session| session.worktree_root.as_deref() == Some(&root))
        {
            // Nothing was opened in it; a copy nobody can see would only use disk.
            self.spawner.spawn(async move {
                if let Err(error) = git::remove_owned_worktree(&created.folder, Some(&root)).await {
                    tracing::warn!(%error, "unused agent copy was kept");
                }
            });
        }
        result
    }

    async fn open_agent(
        &mut self,
        start: AgentStart,
        folder: String,
        worktree_root: Option<String>,
        project: Option<String>,
    ) -> Result<(), String> {
        let before = self.book.sessions.first().map(|session| session.id.clone());
        self.open_session(
            folder,
            None,
            Some(Template {
                title: board::title_for(&start.prompt),
                mode: start.mode,
                model: None,
                worktree_root,
                project,
                engine: start.engine,
            }),
        )
        .await?;
        let session = self.book.sessions[0].clone();
        debug_assert_ne!(before.as_deref(), Some(session.id.as_str()));
        self.talk_budget.person_spoke(&session.id);
        let Err(message) = self.send(session.id.clone(), start.prompt.clone()).await else {
            return Ok(());
        };
        // The session is there and its request is not lost: it waits in the box.
        self.keep_draft(&session, start.prompt).await?;
        Err(message)
    }

    async fn keep_draft(
        &mut self,
        session: &CodeSessionSummary,
        draft: String,
    ) -> Result<(), String> {
        let index = self.index(&session.id)?;
        let mut next = self.book.clone();
        next.sessions[index].draft.clone_from(&draft);
        self.save(next).await?;
        self.emit(CodeEvent::DraftSaved {
            session_id: session.id.clone(),
            draft,
        })
        .await;
        Ok(())
    }

    /// Carries a message from one agent to another, or says why not. The answer goes
    /// to the sending agent.
    pub(super) async fn agent_message(
        &mut self,
        from: &str,
        to: &str,
        message: &str,
    ) -> Result<String, String> {
        let (sender, target) = self.events.with_board(|board| {
            let sender = board
                .get(from)
                .cloned()
                .ok_or("This session is no longer open.")?;
            Ok::<_, String>((sender, agent_talk::find(board, from, to)?.clone()))
        })?;
        let mode = |id: &str| {
            self.index(id)
                .map(|index| self.book.sessions[index].mode.freedom())
        };
        // An agent asking before every change after an interruption may not get one
        // made without asking either.
        let hold = mode(from)? < mode(&target.id)?
            || self
                .live
                .get(from)
                .is_some_and(|live| live.shared.careful());
        if self.paused_background.contains(&target.id) {
            return Err(
                "The person stopped that agent. Only they can start it again; tell them instead."
                    .into(),
            );
        }
        let busy = self.busy(&target.id);
        self.talk_budget
            .send(from, &target.id, message, !busy && !hold)?;
        let letter = agent_talk::letter(&sender, message);
        if hold {
            // An agent that must ask may not get its work done by one that needn't.
            let session = self.book.sessions[self.index(&target.id)?].clone();
            let (_, loaded) = self
                .configured_instructions(Path::new(&session.folder))
                .await?;
            self.live(&session, &loaded.config).await?;
            self.enqueue(&target.id, &letter, Delivery::Held).await?;
            self.emit(CodeEvent::Notice {
                session_id: target.id,
                text: format!(
                    "{} wrote to this agent. The message waits for you to send it on, because this agent may do more without asking.",
                    sender.title
                ),
            })
            .await;
            return Ok("Held for the person to pass on, because that agent may do more without asking than you may.".into());
        }
        if busy {
            // Never steered into the turn: a steered message reaches the model as
            // "the developer sent", and an agent must not speak with the person's voice.
            self.enqueue(&target.id, &letter, Delivery::Queue).await?;
            return Ok("Delivered. It will read this when its current turn ends.".into());
        }
        let shown = agent_talk::shown(&letter);
        self.send_shown(target.id, letter, shown).await?;
        Ok(if target.state == AgentState::Working {
            "Delivered.".into()
        } else {
            "Delivered. It had finished, so this starts it again.".into()
        })
    }

    /// Puts the work of a session's own copy into the project it came from.
    pub(super) async fn bring_in(&mut self, session_id: String) -> Result<(), String> {
        let session = self.book.sessions[self.index(&session_id)?].clone();
        let project = board::project_of(&session);
        if project == session.folder {
            return Err("This agent works in the project itself, so its changes are there.".into());
        }
        if self.busy(&session_id) {
            return Err(
                "Wait for this agent to finish, or stop it, then bring its work in.".into(),
            );
        }
        if self.git_busy(&session_id) {
            self.emit(CodeEvent::GitFailed {
                session_id,
                message: "Another git action is still running for this session.".into(),
            })
            .await;
            return Ok(());
        }
        // One at a time in a project: two merges into the same folder would trip over
        // each other, and the second could not tell whose half-done merge it met.
        let others_at_work = self.book.sessions.iter().any(|other| {
            other.id != session_id
                && board::project_of(other) == project
                && self
                    .git
                    .get(&other.id)
                    .is_some_and(|running| !running.task.is_finished() && !running.refresh)
        });
        if others_at_work {
            self.emit(CodeEvent::GitFailed {
                session_id,
                message: "Another git action is still running in this project. Try again when it has finished.".into(),
            })
            .await;
            return Ok(());
        }
        let events = self.events.clone();
        let id = session_id.clone();
        let task = self.spawner.spawn(async move {
            let folder = PathBuf::from(&session.folder);
            let outcome = git::bring_in(&folder, Path::new(&project), &session.title).await;
            // The fresh status first, as every git action reports (see `start_git`).
            if let Ok(status) = git::status(&folder).await {
                let _ = events
                    .send(Event::Code(CodeEvent::Git {
                        session_id: id.clone(),
                        status,
                    }))
                    .await;
            }
            let event = match outcome {
                Ok(into) => CodeEvent::BroughtIn {
                    session_id: id,
                    into,
                },
                Err(message) => CodeEvent::GitFailed {
                    session_id: id,
                    message,
                },
            };
            let _ = events.send(Event::Code(event)).await;
        });
        self.git.insert(
            session_id,
            GitTask {
                task,
                refresh: false,
                removing: false,
            },
        );
        Ok(())
    }
}

/// Why a copy is not made now: the person must be asked, or it cannot be.
#[derive(Debug)]
pub(super) enum NoCopyYet {
    Ask {
        files: usize,
        /// Files that look private and would be left out.
        private: usize,
    },
    /// The reason, in words for the person.
    No(String),
}

/// Makes sure `source` has something to copy from: it has, or the person agreed to
/// save a starting point and it is saved here. Otherwise says what is in the way.
async fn copy_for(
    source: &Path,
    start: &AgentStart,
    home: Option<&Path>,
    events: &Events,
) -> Result<(), NoCopyYet> {
    let no = |error: git::CopyError| NoCopyYet::No(error.words());
    match git::copy_state(source, home).await.map_err(no)? {
        git::CopyState::Ready => Ok(()),
        git::CopyState::NeedsStartingPoint { files, private, .. } => {
            if start.starting_point != StartingPoint::Save {
                return Err(NoCopyYet::Ask { files, private });
            }
            let saved = git::save_starting_point(source, home).await.map_err(no)?;
            if let Some(files) = saved {
                let _ = events
                    .send(Event::Code(CodeEvent::StartingPointSaved {
                        folder: start.folder.clone(),
                        files,
                    }))
                    .await;
            }
            Ok(())
        }
    }
}
