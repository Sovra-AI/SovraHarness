//! Many agents side by side: starting one in a single step (in its own copy of the
//! project when asked), carrying messages between them, and bringing a copy's work
//! back into the project. What is allowed is decided in `sovra_core::code::agent_talk`
//! and `sovra_core::code::board`; this does the git, the sessions and the delivery.

use std::path::{Path, PathBuf};

use sovra_core::code::agent_talk;
use sovra_core::code::board::{self, AgentState};
use sovra_core::code::bring_in::{self, Blocked};
use sovra_core::code::feature::{self, Feature, Reach, Reached};
use sovra_core::code::goal::Alike;
use sovra_core::code::starting_point::{NoCopy, StartingPoint};
use sovra_core::code::{AgentStart, CodeSessionSummary, PermissionMode, inbox::Delivery};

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
    /// `alike` gives it the model, thinking and language of the agent it was asked
    /// from (a separate goal); `None` follows the project's.
    pub(super) async fn start_agent(
        &mut self,
        mut start: AgentStart,
        alike: Option<Alike>,
    ) -> Result<(), String> {
        if self.updating(&start.folder) {
            return Err(
                "Git is updating this project. Wait for it to finish, then try again.".into(),
            );
        }
        if start.prompt.trim().is_empty() {
            return Err("Describe what you'd like the session to do.".into());
        }
        if start.prompt.len() > MAX_PROMPT_BYTES {
            return Err("This request is over 64 KiB. Shorten it and try again.".into());
        }
        if start.folder.trim().is_empty() {
            return Err("Choose the project it should work on.".into());
        }
        if self.book.sessions.len() >= store::MAX_SESSIONS {
            return Err(store::FULL.into());
        }
        if let Some(id) = &start.engine {
            sovra_core::code::engine::engine(id).ok_or("Choose a helper from the list.")?;
        }
        let home = self
            .config
            .as_ref()
            .and_then(|config| config.home.as_deref())
            .and_then(Path::to_str);
        if let Some(reason) = sovra_core::code::projects::typed_folder_problem(&start.folder, home)
        {
            return Err(reason.to_owned());
        }
        start.folder = self.expand_home(start.folder.trim().to_owned());
        if !Path::new(&start.folder).is_absolute() {
            return Err("Choose a folder on this computer.".into());
        }
        if !tokio::fs::try_exists(&start.folder)
            .await
            .map_err(|error| format!("Couldn't check the folder: {error}"))?
        {
            if !start.create_folder {
                if start.starting_point == StartingPoint::Never {
                    return Err(
                        "That project folder could not be found. Choose another folder.".into(),
                    );
                }
                self.emit(CodeEvent::AgentFolderMissing { start }).await;
                return Ok(());
            }
            tokio::fs::create_dir_all(&start.folder)
                .await
                .map_err(|error| format!("Couldn't create the folder {}: {error}", start.folder))?;
        }
        start.create_folder = false;
        if !start.own_copy {
            let folder = start.folder.clone();
            return self.open_agent(start, alike, folder, None, None).await;
        }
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
                    alike,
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
                    title: start.title(),
                    message: NoCopy::NothingSaved.words(),
                }
            }
            (NoCopyYet::No(reason), StartingPoint::Never) => CodeEvent::AgentNotStarted {
                title: start.title(),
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
        alike: Option<Alike>,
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
            .open_agent(start, alike, folder, Some(root.clone()), Some(project))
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
                    tracing::warn!(%error, "unused session copy was kept");
                }
            });
        }
        result
    }

    async fn open_agent(
        &mut self,
        start: AgentStart,
        alike: Option<Alike>,
        folder: String,
        worktree_root: Option<String>,
        project: Option<String>,
    ) -> Result<(), String> {
        let before = self.book.sessions.first().map(|session| session.id.clone());
        let feature = match &start.feature {
            Some(wanted) => {
                self.feature_for(wanted, &folder, project.as_deref())
                    .await?
            }
            None => None,
        };
        // A first request that is `/goal <objective>` starts that goal, as it does
        // typed in the agent's own box. Another company's tool has no goals: it
        // gets the words as they were typed.
        let objective = start
            .engine
            .is_none()
            .then(|| sovra_core::code::goal::start_objective(&start.prompt))
            .flatten();
        self.open_session(
            folder,
            None,
            Some(Template {
                title: start.title(),
                mode: start.mode,
                model: alike.as_ref().and_then(|alike| alike.model.clone()),
                thinking: alike.as_ref().map(|alike| alike.thinking),
                language: alike.and_then(|alike| alike.language),
                worktree_root,
                project,
                engine: start.engine,
                feature,
            }),
        )
        .await?;
        let session = self.book.sessions[0].clone();
        debug_assert_ne!(before.as_deref(), Some(session.id.as_str()));
        self.talk_budget.person_spoke(&session.id);
        let goal = objective.is_some();
        let sent = match objective {
            Some(objective) => self.goal_command(session.id.clone(), objective).await,
            None => self.send(session.id.clone(), start.prompt.clone()).await,
        };
        let Err(message) = sent else {
            return Ok(());
        };
        // The session is there and its request is not lost: a goal that was saved
        // waits paused, with the reason and Resume beside it. Its words back in the
        // box would be taken for a second goal. Any other request waits in the box.
        if !(goal && self.book.goals.contains_key(&session.id)) {
            self.keep_draft(&session, start.prompt).await?;
        }
        Err(message)
    }

    /// The feature a new agent is saved with: the one it names, the one an open
    /// agent of its project already has under the same goal, or a new one.
    async fn feature_for(
        &self,
        wanted: &Feature,
        folder: &str,
        project: Option<&str>,
    ) -> Result<Option<Feature>, String> {
        let Some(mut feature) = wanted.cleaned() else {
            return Ok(None);
        };
        if !feature.id.is_empty() {
            return Ok(Some(feature));
        }
        // Sessions hold resolved paths, and the project is recognised by the same.
        let project = match project {
            Some(project) => project.to_owned(),
            None => tokio::fs::canonicalize(folder).await.map_or_else(
                |_| folder.to_owned(),
                |path| path.to_string_lossy().into_owned(),
            ),
        };
        let project = self
            .book
            .sessions
            .iter()
            .find(|session| session.folder == project)
            .map_or(project, board::project_of);
        // Joining takes the goal as it was first worded, so every agent on it is
        // told the same words.
        if let Some(known) = feature::joins(&self.book.sessions, &project, &feature.goal) {
            return Ok(Some(known.clone()));
        }
        feature.id = crate::private_storage::random_secret()?
            .chars()
            .take(16)
            .collect();
        Ok(Some(feature))
    }

    /// Says one thing to several agents, as the person's own message to each, and
    /// reports what became of it for each. One agent that cannot take it does not
    /// keep it from the others.
    pub(super) async fn tell_agents(
        &mut self,
        session_ids: &[String],
        message: String,
    ) -> Result<(), String> {
        let ids = feature::check(session_ids, &message)?;
        if message.len() > MAX_PROMPT_BYTES {
            return Err("This message is over 64 KiB. Shorten it and send again.".into());
        }
        let mut reached = Vec::with_capacity(ids.len());
        for session_id in ids {
            let result = self.tell_agent(&session_id, &message).await;
            reached.push(Reached { session_id, result });
        }
        self.emit(CodeEvent::AgentsTold { message, reached }).await;
        Ok(())
    }

    /// One agent's share of [`Self::tell_agents`]: what [`CodeCommand::Send`] does
    /// with the same words, so its own asking mode decides what follows.
    async fn tell_agent(&mut self, session_id: &str, message: &str) -> Result<Reach, String> {
        let session = self.book.sessions[self.index(session_id)?].clone();
        if session.archived {
            return Err("This session was archived. Resume it first.".into());
        }
        // One that is being stopped, or whose turn is over and being saved, has no
        // turn left to read it in: a message put in its box now would be held
        // there unsent. It is sent once that has ended and starts the agent again,
        // as the person's own message in that moment is.
        if let Some(run) = self
            .live
            .get_mut(session_id)
            .and_then(|live| live.run.as_mut())
            .filter(|run| run.settling())
        {
            run.deferred
                .push(sovra_core::code::CodeCommand::TellAgents {
                    session_ids: vec![session_id.to_owned()],
                    message: message.to_owned(),
                });
            return Ok(Reach::StartsAgain);
        }
        let busy = self.busy(session_id);
        let reach = self
            .events
            .with_board(|board| board.get(session_id).map(|card| Reach::of(card, busy)))
            .ok_or("This session is no longer open.")?;
        self.talk_budget.person_spoke(session_id);
        if busy {
            self.enqueue(session_id, message, Delivery::Steer).await?;
            return Ok(reach);
        }
        // What is attached in this agent's box was not attached to these words: it
        // stays there for the person's next message to it.
        let kept = self.attached.remove(session_id);
        let sent = self.send(session_id.to_owned(), message.to_owned()).await;
        if let Some(kept) = kept {
            self.attached.insert(session_id.to_owned(), kept);
        }
        sent.map(|()| reach)
    }

    /// Tells Sovra's own helpers that are in the middle of a turn that `new` has
    /// started on their project: each once per newcomer, with its next step, and
    /// counted so a crowd of new agents cannot fill a turn with notes. Another
    /// company's tool learns of it with its next request, as every agent does.
    pub(super) fn note_joined(&mut self, new: &str) {
        let working: Vec<String> = self
            .live
            .iter()
            .filter(|(id, live)| id.as_str() != new && live.run.is_some())
            .map(|(id, _)| id.clone())
            .collect();
        for id in working {
            let own_helper = self
                .book
                .sessions
                .iter()
                .any(|session| session.id == id && session.engine.is_none());
            if !own_helper || self.joined_told.contains(&(id.clone(), new.to_owned())) {
                continue;
            }
            let Some(note) = self
                .events
                .with_board(|board| agent_talk::joined(board, &id, new))
            else {
                continue;
            };
            if !self.talk_budget.note(&id) {
                continue;
            }
            self.joined_told.insert((id.clone(), new.to_owned()));
            if let Some(live) = self.live.get(&id) {
                live.shared.push_note(note);
            }
        }
    }

    /// Rebuild checkout labels after restart, even for agents whose conversation
    /// stays closed. Read shared project folders once. Copies need a per-agent
    /// report of work left to bring in, including forks using the same copy.
    pub(super) fn look_at_copies(&mut self) {
        if std::mem::replace(&mut self.copies_looked_at, true) {
            return;
        }
        let mut folders = std::collections::BTreeSet::new();
        let agents: Vec<_> = self
            .book
            .sessions
            .iter()
            .filter(|session| !session.archived)
            .filter_map(|session| {
                let project = board::project_of(session);
                (project != session.folder || folders.insert(&session.folder)).then(|| {
                    (
                        session.id.clone(),
                        PathBuf::from(&session.folder),
                        PathBuf::from(project),
                    )
                })
            })
            .collect();
        if agents.is_empty() {
            return;
        }
        let events = self.events.clone();
        self.spawner.spawn(async move {
            for (session_id, folder, project) in agents {
                let status = match git::checkout_status(&folder).await {
                    Ok(status) => status,
                    Err(error) => {
                        tracing::debug!(%error, "a session's folder could not be read");
                        continue;
                    }
                };
                if project != folder
                    && let Some(copy) = &status
                {
                    match git::copy_changes(&folder, &project, MAX_COPY_FILES, copy).await {
                        Ok(files) => {
                            let _ = events
                                .send(Event::Code(CodeEvent::CopyChanges {
                                    session_id: session_id.clone(),
                                    files,
                                }))
                                .await;
                        }
                        Err(error) => tracing::debug!(%error, "a session's copy could not be read"),
                    }
                    tell_behind(&events, vec![(session_id.clone(), folder)], &project).await;
                }
                // A refresh from opening or working in the folder wins over this
                // initial read, which may have started before the later change.
                if events.with_board(|board| {
                    board
                        .get(&session_id)
                        .is_some_and(|card| card.saved_point.is_none() && !card.archived)
                }) {
                    let _ = events
                        .send(Event::Code(CodeEvent::Git { session_id, status }))
                        .await;
                }
            }
        });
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
        // made without asking either. An Auto agent never waits on the person: they
        // chose to have it run every step without asking.
        let from_auto = self
            .index(from)
            .is_ok_and(|index| self.book.sessions[index].mode == PermissionMode::Auto);
        let hold = !from_auto
            && (mode(from)? < mode(&target.id)?
                || self
                    .live
                    .get(from)
                    .is_some_and(|live| live.shared.careful()));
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
                    "{} wrote to this session. The message waits for you to send it on, because this session may do more without asking.",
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

    /// One at a time in a project: two merges into the same folder would trip over
    /// each other, and the second could not tell whose half-done merge it met.
    pub(super) fn project_git_busy(&self, session_id: &str, project: &str) -> bool {
        self.book.sessions.iter().any(|other| {
            other.id != session_id
                && board::project_of(other) == project
                && self
                    .git
                    .get(&other.id)
                    .is_some_and(|running| !running.task.is_finished() && !running.refresh)
        })
    }

    /// Sends an agent in its own copy Sovra's fixed request to update that copy from
    /// the project, and to fit its work to it when its work clashed. Started as the
    /// person's own message is ([`CodeCommand::Send`]), shown as one plain line.
    pub(super) async fn fit_to_project(&mut self, session_id: String) -> Result<(), String> {
        let session = self.book.sessions[self.index(&session_id)?].clone();
        let busy = self.busy(&session_id) || self.slash_runs.contains_key(&session_id);
        let clash = self.events.with_board(|board| {
            let card = board.get(&session_id);
            bring_in::may_ask(card, busy).map(|()| {
                card.and_then(|card| match &card.blocked {
                    Some(Blocked::Clash { files, .. }) => Some(files.clone()),
                    Some(Blocked::Unsaved { .. }) | None => None,
                })
            })
        })?;
        let project = board::project_of(&session);
        let base = git::project_base(Path::new(&project)).await?;
        let (prompt, shown) = match clash {
            Some(files) => (
                bring_in::fit_request(&project, &session.folder, &base, &files),
                bring_in::FIT_SHOWN,
            ),
            None => (
                bring_in::update_request(&project, &session.folder, &base),
                bring_in::UPDATE_SHOWN,
            ),
        };
        self.talk_budget.person_spoke(&session_id);
        self.send_shown(session_id, prompt, Some(shown.to_owned()))
            .await
    }

    /// Saves exactly the project files the person was shown and agreed to, so this
    /// agent's work can be brought in after them. Never while an agent works in the
    /// project folder itself.
    pub(super) async fn save_project_changes(
        &mut self,
        session_id: String,
        files: Vec<String>,
    ) -> Result<(), String> {
        let session = self.book.sessions[self.index(&session_id)?].clone();
        let project = board::project_of(&session);
        if project == session.folder {
            return Err(
                "This session works in the project itself, so its changes are there.".into(),
            );
        }
        self.events
            .with_board(|board| bring_in::may_save(board, &project))?;
        let working_there = self
            .book
            .sessions
            .iter()
            .any(|other| other.folder == project && self.busy(&other.id));
        if working_there {
            return Err(bring_in::WORKING_IN_PROJECT.into());
        }
        self.emit(CodeEvent::CopyWorkStarted {
            session_id: session_id.clone(),
        })
        .await;
        if self.git_busy(&session_id) || self.project_git_busy(&session_id, &project) {
            self.emit(CodeEvent::GitFailed {
                session_id,
                message: PROJECT_BUSY.into(),
            })
            .await;
            return Ok(());
        }
        let events = self.events.clone();
        let id = session_id.clone();
        let task = self.spawner.spawn(async move {
            let project = PathBuf::from(&project);
            let saved = async {
                let unsaved = git::unsaved_files(&project).await.map_err(|said| {
                    tracing::warn!(git = %said, "the project's unsaved files could not be read");
                    SAVE_FAILED.to_owned()
                })?;
                let files = bring_in::files_to_save(&files, &unsaved)?;
                git::save_project_changes(&project, &files)
                    .await
                    .map_err(|said| {
                        tracing::warn!(git = %said, "the project's changes could not be saved");
                        SAVE_FAILED.to_owned()
                    })
            };
            let event = match saved.await {
                Ok(files) => {
                    tell_project_status(&events, &project).await;
                    CodeEvent::ProjectChangesSaved {
                        session_id: id,
                        files,
                    }
                }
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

    /// What bringing `session`'s copy into `project` needs to know.
    pub(super) fn copy_work(&self, session: &CodeSessionSummary, project: &str) -> CopyWork {
        // The others in their own copy of this project: once this work is in, the
        // project has moved on from them.
        let others: Vec<(String, PathBuf)> = self
            .book
            .sessions
            .iter()
            .filter(|other| {
                other.id != session.id
                    && !other.archived
                    && other.folder != project
                    && board::project_of(other) == project
            })
            .map(|other| (other.id.clone(), PathBuf::from(&other.folder)))
            .collect();
        // The checkpoint keeps the whole request, not the title shortened with "…".
        let first_request = self
            .events
            .transcript(&session.id, None)
            .entries
            .iter()
            .find_map(|entry| match entry {
                sovra_core::code::CodeEntry::Prompt(text) => Some(text.clone()),
                _ => None,
            });
        CopyWork {
            session_id: session.id.clone(),
            folder: PathBuf::from(&session.folder),
            project: PathBuf::from(project),
            name: board::checkpoint_name(&session.title, first_request.as_deref()),
            title: session.title.clone(),
            others,
        }
    }

    /// Puts the work of a session's own copy into the project it came from.
    pub(super) async fn bring_in(&mut self, session_id: String) -> Result<(), String> {
        let session = self.book.sessions[self.index(&session_id)?].clone();
        let project = board::project_of(&session);
        if project == session.folder {
            return Err(
                "This session works in the project itself, so its changes are there.".into(),
            );
        }
        if self.busy(&session_id) {
            return Err(
                "Wait for this session to finish, or stop it, then bring its work in.".into(),
            );
        }
        self.emit(CodeEvent::CopyWorkStarted {
            session_id: session_id.clone(),
        })
        .await;
        if self.git_busy(&session_id) {
            self.emit(CodeEvent::GitFailed {
                session_id,
                message: "Another git action is still running for this session.".into(),
            })
            .await;
            return Ok(());
        }
        if self.project_git_busy(&session_id, &project) {
            self.emit(CodeEvent::GitFailed {
                session_id,
                message: PROJECT_BUSY.into(),
            })
            .await;
            return Ok(());
        }
        let work = self.copy_work(&session, &project);
        let events = self.events.clone();
        let task = self.spawner.spawn(async move {
            let _ = bring_in_work(&events, work).await;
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

/// One copy's work to bring into its project.
pub(super) struct CopyWork {
    pub(super) session_id: String,
    /// The copy.
    pub(super) folder: PathBuf,
    pub(super) project: PathBuf,
    /// What the saved point is called ([`board::checkpoint_name`]).
    pub(super) name: String,
    pub(super) title: String,
    /// The other copies of the project: it has moved on from them afterwards.
    pub(super) others: Vec<(String, PathBuf)>,
}

/// Brings a copy's work into its project and tells everyone how it went: the
/// fresh status, the counts, then the outcome. Returns the project's branch, or
/// why not in the words the card shows.
pub(super) async fn bring_in_work(events: &Events, work: CopyWork) -> Result<String, String> {
    let CopyWork {
        session_id: id,
        folder,
        project,
        name,
        title,
        others,
    } = work;
    let outcome = git::bring_in(&folder, &project, &name).await;
    // The fresh status first, as every git action reports (see `start_git`).
    if let Ok(status) = git::checkout_status(&folder).await {
        let _ = events
            .send(Event::Code(CodeEvent::Git {
                session_id: id.clone(),
                status,
            }))
            .await;
    }
    let (event, result) = match outcome {
        Ok(into) => {
            tell_project_status(events, &project).await;
            (
                CodeEvent::BroughtIn {
                    session_id: id.clone(),
                    into: into.clone(),
                },
                Ok(into),
            )
        }
        Err(git::NotBroughtIn::Said(message)) => (
            CodeEvent::GitFailed {
                session_id: id.clone(),
                message: message.clone(),
            },
            Err(message),
        ),
        Err(git::NotBroughtIn::Unsaved { files }) => {
            let blocked = Blocked::Unsaved { files };
            let words = blocked.words(&title);
            (
                CodeEvent::NotBroughtIn {
                    session_id: id.clone(),
                    blocked,
                },
                Err(words),
            )
        }
        Err(git::NotBroughtIn::Clash { files, branches }) => {
            let agents = events.with_board(|board| {
                bring_in::agents_on(board, &project.to_string_lossy(), &branches)
            });
            let blocked = Blocked::Clash { files, agents };
            let words = blocked.words(&title);
            (
                CodeEvent::NotBroughtIn {
                    session_id: id.clone(),
                    blocked,
                },
                Err(words),
            )
        }
    };
    // Its work is the project's now: the counts against the project say so.
    // Read before the outcome is told, so this action is over once it is
    // known and a refresh asked for then is not turned away.
    let counts = if result.is_ok() {
        super::changes::count(id, &folder, Some(&project), false).await
    } else {
        Vec::new()
    };
    for event in counts.into_iter().chain([event]) {
        let _ = events.send(Event::Code(event)).await;
    }
    if result.is_ok() {
        tell_behind(events, others, &project).await;
    }
    result
}

/// Looks up, for each agent's own copy, whether the project at `project` has saved
/// work the copy was made before, and says so for its card.
pub(super) async fn tell_behind(events: &Events, copies: Vec<(String, PathBuf)>, project: &Path) {
    for (session_id, folder) in copies {
        match git::copy_behind(&folder, project).await {
            Ok(Some(behind)) => {
                let _ = events
                    .send(Event::Code(CodeEvent::CopyBehind { session_id, behind }))
                    .await;
            }
            Ok(None) => {}
            Err(error) => tracing::debug!(%error, "a session's copy could not be compared"),
        }
    }
}

/// A successful save or bring-in changed the destination too. A single
/// read updates every project-folder card through the shared board reducer.
pub(super) async fn tell_project_status(events: &Events, project: &Path) {
    let agent = events.with_board(|board| {
        board
            .cards()
            .into_iter()
            .find(|card| Path::new(&card.folder) == project)
            .map(|card| card.id.clone())
    });
    if let Some(session_id) = agent
        && let Ok(status) = git::checkout_status(project).await
    {
        let _ = events
            .send(Event::Code(CodeEvent::Git { session_id, status }))
            .await;
    }
}

/// Said when the project's own files are being worked on by another git action.
pub(super) const PROJECT_BUSY: &str =
    "Sovra is still busy with this project's files. Try again when that has finished.";
/// Said when **Save these changes** failed; git's own words go to the log.
const SAVE_FAILED: &str = "Sovra could not save those changes, so nothing was saved. The files themselves are as they were.";

/// Files looked up per copy when Sovra starts; a card keeps no more.
pub(super) const MAX_COPY_FILES: usize = 200;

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
