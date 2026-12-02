//! Ordered, durable Code sessions. Project IO never runs on the UI or command loop.

mod agent_defs;
mod approvals;
mod board_key;
mod formatter;
mod git;
mod goal;
mod headless;
mod instructions;
mod project_config;
mod shadow;
mod skill_files;
mod slash;
mod store;
mod tool_output;
mod turn;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use async_channel::Sender;
use sovra_core::{
    Event,
    code::{
        CodeAnswer, CodeCommand, CodeEvent, CodeSessionSummary, MAX_PROMPT_BYTES, PermissionMode,
        ProjectFiles, RuleTarget, default_session_title, normalize_session_title,
    },
    models::ModelKey,
};

pub use headless::run_code_headless;
use store::{Book, Store};

/// The composition root chooses where Code sessions are kept and how project files
/// are read and written.
#[derive(Debug, Clone)]
pub struct CodeConfig {
    pub directory: PathBuf,
    /// Project-confined file IO; without it sessions open but the helper can't work.
    pub files: Option<Arc<dyn ProjectFiles>>,
    /// Standing instruction files outside any project, first existing one wins
    /// (`~/.config/opencode/AGENTS.md`, then `~/.claude/CLAUDE.md`).
    pub global_instructions: Vec<PathBuf>,
    /// Slash-command files for every project (`~/.config/opencode/commands`).
    pub global_commands: Option<PathBuf>,
    /// The folder holding the global `opencode.json(c)` (`~/.config/opencode`).
    pub global_config: Option<PathBuf>,
    /// Where one-click board projects are created (e.g. `~/Sovra Projects`).
    pub projects: Option<PathBuf>,
    /// Finds `OpenCode`-style skill files; without it the helper has no skills.
    pub skill_files: Option<Arc<dyn sovra_core::code::skills::SkillFiles>>,
    /// The home folder, for `~/.claude/skills` and `~/.agents/skills`.
    pub home: Option<PathBuf>,
    /// The app's own Skills page library: every skill installed there is offered too.
    pub skill_library: Option<PathBuf>,
    /// Reads `OpenCode` agent files; without it built-in agents run unchanged.
    pub agent_files: Option<Arc<dyn sovra_core::code::agent_files::AgentFiles>>,
}

/// Runtime services a Code turn needs from elsewhere in the runtime.
#[derive(Default)]
pub(crate) struct CodeServices {
    pub(crate) harnesses: Option<crate::models::HarnessSource>,
    pub(crate) commands: Option<crate::terminal::CommandHost>,
    /// Keyless web search, offered while the app-wide web search switch is on.
    pub(crate) search: Option<sovra_adk::SearchClient>,
    pub(crate) web_search_enabled: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// Connected services (MCP) the helper may use, each call gated by the rules.
    pub(crate) remote: Option<crate::mcp::RemoteTools>,
    /// What Sovra remembers, for the helper's `search_knowledge`.
    pub(crate) memory: Option<Arc<dyn sovra_core::MemoryStore>>,
}

pub(crate) struct CodeRuntime {
    commands: Sender<CodeCommand>,
    task: tokio::task::JoinHandle<()>,
}

/// What the Files pane asked for.
enum Browse {
    Folder(String),
    File(String),
    Find(String),
}

/// Which in-flight request a new one replaces.
#[derive(Clone, PartialEq, Eq, Hash)]
enum BrowseSlot {
    Folder(String),
    Find,
    File(String),
}

/// Lists, reads or searches on a blocking thread; the error text is what the pane shows.
fn browse_blocking(
    files: &dyn ProjectFiles,
    root: &str,
    session_id: String,
    what: Browse,
) -> Result<CodeEvent, String> {
    match what {
        Browse::Folder(path) => {
            let found = files.list(root, &path).map_err(|error| error.to_string())?;
            Ok(CodeEvent::Folder {
                session_id,
                path,
                entries: found.items,
                truncated: found.truncated,
            })
        }
        Browse::File(path) => {
            let text = files
                .read_text(root, &path)
                .map_err(|error| error.to_string())?;
            Ok(CodeEvent::FileOpened {
                session_id,
                path,
                text,
            })
        }
        Browse::Find(query) => {
            let needle = query.trim().to_lowercase();
            let found = if needle.is_empty() {
                sovra_core::code::Found::default()
            } else {
                files
                    .glob(root, "", &[], &|path: &str| {
                        path.to_lowercase().contains(&needle)
                    })
                    .map_err(|error| error.to_string())?
            };
            Ok(CodeEvent::FilesFound {
                session_id,
                query,
                paths: found.items,
                truncated: found.truncated,
            })
        }
    }
}

/// A git action a session asked for; each ends with a fresh status.
enum GitAction {
    Refresh,
    Commit(String),
    Switch { branch: String, create: bool },
}

/// A session's running git action.
struct GitTask {
    task: tokio::task::JoinHandle<()>,
    /// Only reading status: safe to cancel for an action the user asked for.
    refresh: bool,
}

/// Settings a new session copies from the one it was made from.
struct Template {
    title: String,
    mode: PermissionMode,
    model: Option<ModelKey>,
}

/// A name for a session, worked out from its first request while it ran.
struct Titled {
    session_id: String,
    /// The title it had when naming started; a rename since then wins.
    from: String,
    title: String,
}

/// A turn finished on its own (its task sends this as its last act).
struct Finished {
    session_id: String,
    generation: u64,
    error: Option<String>,
    undoable: bool,
}

impl CodeRuntime {
    pub(crate) fn start(
        config: Option<CodeConfig>,
        services: CodeServices,
        events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let (commands, incoming) = async_channel::unbounded();
        let (finished, done) = async_channel::unbounded();
        let (titled, named) = async_channel::unbounded();
        let (reviewed, reviews) = async_channel::bounded(16);
        let spawner = handle.clone();
        let task = handle.spawn(async move {
            let mut actor = Actor {
                spawner,
                config,
                services,
                store: None,
                approvals: None,
                book: Book::default(),
                events,
                live: HashMap::new(),
                slash: HashMap::new(),
                git: HashMap::new(),
                browse: HashMap::new(),
                finished,
                titled,
                named: std::collections::HashSet::new(),
                generation: 0,
                serial: Arc::new(AtomicU64::new(1)),
                goals: goal::Work::new(reviewed),
            };
            let mut goal_tick = tokio::time::interval(std::time::Duration::from_secs(1));
            goal_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                let command = tokio::select! {
                    command = incoming.recv() => match command {
                        Ok(command) => command,
                        Err(_) => break,
                    },
                    Ok(done) = done.recv() => {
                        actor.finished(&done).await;
                        continue;
                    }
                    Ok(named) = named.recv() => {
                        actor.titled(named).await;
                        continue;
                    }
                    Ok(reviewed) = reviews.recv() => {
                        if let Err(message) = actor.goal_reviewed(reviewed).await {
                            actor.emit(CodeEvent::Error(message)).await;
                        }
                        continue;
                    }
                    _ = goal_tick.tick(), if actor.goals.waiting() => {
                        if let Err(message) = actor.goal_tick().await {
                            actor.emit(CodeEvent::Error(message)).await;
                        }
                        continue;
                    }
                };
                let draft_session = match &command {
                    CodeCommand::SaveDraft { session_id, .. } => Some(session_id.clone()),
                    _ => None,
                };
                if let Err(message) = actor.handle(command).await {
                    actor
                        .emit(match draft_session {
                            Some(session_id) => CodeEvent::DraftFailed {
                                session_id,
                                message,
                            },
                            None => CodeEvent::Error(message),
                        })
                        .await;
                }
            }
            actor.stop_all();
        });
        Self { commands, task }
    }

    pub(crate) fn send(&self, command: CodeCommand) {
        let _ = self.commands.try_send(command);
    }

    pub(crate) async fn stop(&mut self) {
        self.commands.close();
        // Drain accepted edits before releasing the single-writer lock.
        let _ = (&mut self.task).await;
    }
}

impl Drop for CodeRuntime {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// One open session's helper and its running turn, if any.
struct Live {
    shared: Arc<turn::Shared>,
    access: Arc<turn::Access>,
    /// The helper and the model it was built for; rebuilt when the model changes.
    /// The helper for this model and thinking level; either changing rebuilds it.
    helper: Option<(
        Option<ModelKey>,
        sovra_core::ai_tiers::ThinkingLevel,
        sovra_adk::CodeHelper,
    )>,
    run: Option<Running>,
}

struct Running {
    generation: u64,
    task: tokio::task::JoinHandle<()>,
}

struct Actor {
    /// Turns are owned tasks on the runtime, aborted on Stop and shutdown.
    spawner: tokio::runtime::Handle,
    config: Option<CodeConfig>,
    services: CodeServices,
    store: Option<Store>,
    approvals: Option<approvals::Approvals>,
    book: Book,
    events: Sender<Event>,
    live: HashMap<String, Live>,
    /// Slash commands found for each open session's folder.
    slash: HashMap<String, Vec<sovra_core::code::SlashCommand>>,
    /// At most one git action per session, so two never fight over the index lock.
    git: HashMap<String, GitTask>,
    /// The Files pane's requests per session, keyed by what they ask for: a newer
    /// request for the same folder, file or search replaces an older still running,
    /// while listings of different folders and reads run side by side, so refreshing
    /// the whole tree after a turn never cancels its own root listing.
    browse: HashMap<(String, BrowseSlot), tokio::task::JoinHandle<()>>,
    finished: Sender<Finished>,
    titled: Sender<Titled>,
    /// Sessions already named from a request this run, so a failed attempt isn't
    /// repeated every turn.
    named: std::collections::HashSet<String>,
    generation: u64,
    serial: Arc<AtomicU64>,
    goals: goal::Work,
}

impl Drop for Actor {
    fn drop(&mut self) {
        self.stop_all();
    }
}

impl Actor {
    async fn emit(&self, event: CodeEvent) {
        let _ = self.events.send(Event::Code(event)).await;
    }

    async fn initialize(&mut self) -> Result<(), String> {
        if self.store.is_some() {
            return Ok(());
        }
        let directory = self
            .config
            .as_ref()
            .ok_or("Code session storage is unavailable. Restart Sovra to open a project.")?
            .directory
            .clone();
        let approvals_directory = directory.clone();
        let (store, mut book) = tokio::task::spawn_blocking(move || Store::open(directory))
            .await
            .map_err(|_| "Could not start Code session storage.")??;
        // Never restore an elevation before the session's real sandbox is active.
        for session in &mut book.sessions {
            session.mode = session.mode.effective(false);
        }
        let mut recovered = false;
        for goal in book.goals.values_mut() {
            if goal.status == sovra_core::code::goal::GoalStatus::Active {
                *goal =
                    goal.pause("Sovra restarted while the goal was active. Resume to continue.");
                recovered = true;
            }
        }
        if recovered {
            store.save(&book).await?;
        }
        self.book = book;
        self.store = Some(store);
        // Saved approvals are a convenience: a broken file is logged, not fatal.
        let approvals =
            tokio::task::spawn_blocking(move || approvals::Approvals::load(&approvals_directory))
                .await
                .map_err(|_| "Could not read saved approvals.".to_owned())?;
        match approvals {
            Ok(approvals) => self.approvals = Some(approvals),
            Err(message) => tracing::warn!(%message, "saved approvals unavailable"),
        }
        Ok(())
    }

    /// Finds the session's slash commands and tells the tab about them.
    async fn load_slash(&mut self, session: &CodeSessionSummary) {
        let folder = PathBuf::from(&session.folder);
        let root = instructions::project_root(&folder);
        let global = self
            .config
            .as_ref()
            .and_then(|config| config.global_commands.clone());
        let commands = slash::discover(folder, root, global).await;
        self.slash.insert(session.id.clone(), commands.clone());
        self.emit(CodeEvent::SlashCommandsLoaded {
            session_id: session.id.clone(),
            commands,
        })
        .await;
    }

    /// Expands a slash command and sends it as the next request. Shell blocks run only
    /// when the session's rules would run them without asking; otherwise their text
    /// stays in the prompt with a note, so nothing runs behind the person's back.
    async fn run_slash(
        &mut self,
        session_id: String,
        name: &str,
        arguments: &str,
    ) -> Result<(), String> {
        if name == "goal" {
            return self.goal_command(session_id, arguments.to_owned()).await;
        }
        let session = self.book.sessions[self.index(&session_id)?].clone();
        let command = self
            .slash
            .get(&session_id)
            .and_then(|commands| commands.iter().find(|command| command.name == name))
            .cloned()
            .ok_or_else(|| format!("There is no /{name} command in this project."))?;
        let folder = PathBuf::from(&session.folder);
        // The session's live rules (with saved approvals) decide what may run.
        self.live(&session).await?;
        let mut outputs = Vec::new();
        for block in sovra_core::code::shell_blocks(&command.template) {
            let Some(action) = (sovra_core::code::CodeToolRequest::Command {
                command: block.clone(),
                description: String::new(),
                timeout_secs: 0,
                background: false,
                workdir: String::new(),
            })
            .action(&session.folder) else {
                continue;
            };
            let context = sovra_core::code::CheckContext {
                mode: session.mode,
                sandboxed: false,
                os: sovra_core::terminal::HostOs::current(),
            };
            let allowed = self.live.get(&session_id).is_some_and(|live| {
                live.shared.decision(&action, context) == sovra_core::code::Decision::Allow
            });
            outputs.push(if allowed {
                match slash::run_block(&folder, &block).await {
                    Ok(output) => output,
                    Err(message) => format!("({message})"),
                }
            } else {
                format!("`{block}` (not run: this session asks before such commands)")
            });
        }
        let prompt = sovra_core::code::expand(&command.template, arguments, &outputs);
        self.send(session_id, prompt).await
    }

    fn globals(&self) -> Vec<PathBuf> {
        self.config
            .as_ref()
            .map(|config| config.global_instructions.clone())
            .unwrap_or_default()
    }

    async fn save(&mut self, next: Book) -> Result<(), String> {
        let store = self
            .store
            .as_ref()
            .ok_or("Code session storage is unavailable.")?;
        store.save(&next).await?;
        self.book = next;
        Ok(())
    }

    fn index(&self, id: &str) -> Result<usize, String> {
        self.book
            .sessions
            .iter()
            .position(|session| session.id == id)
            .ok_or_else(|| {
                "This Code session no longer exists. Reload the session list.".to_owned()
            })
    }

    async fn handle(&mut self, command: CodeCommand) -> Result<(), String> {
        self.initialize().await?;
        match command {
            CodeCommand::Load => {
                self.emit(CodeEvent::Loaded {
                    sessions: self.book.sessions.clone(),
                    sandboxed: false,
                })
                .await;
                for session in self.book.goals.keys() {
                    self.emit_goal(session).await;
                }
            }
            CodeCommand::Open { folder } => {
                let folder = self.expand_home(folder);
                // A new project is a folder that doesn't exist yet: make it, don't refuse.
                tokio::fs::create_dir_all(&folder)
                    .await
                    .map_err(|error| format!("Couldn't create the folder {folder}: {error}"))?;
                self.open(folder, None).await?;
            }
            CodeCommand::NewBoardProject {
                model,
                address,
                exact,
            } => {
                self.new_board_project(&model, address, exact).await?;
            }
            CodeCommand::Resume { session_id } => self.resume(&session_id).await?,
            CodeCommand::Rename { session_id, title } => {
                let title = normalize_session_title(&title)
                    .ok_or("Use a session name of 1–200 characters on one line.")?;
                let index = self.index(&session_id)?;
                let mut next = self.book.clone();
                next.sessions[index].title.clone_from(&title);
                self.save(next).await?;
                self.emit(CodeEvent::Renamed { session_id, title }).await;
            }
            CodeCommand::SetMode { session_id, mode } => {
                if !mode.available(false) {
                    return Err(
                        "Bypass permissions requires an active OS sandbox. Choose another mode."
                            .into(),
                    );
                }
                let index = self.index(&session_id)?;
                if self.book.sessions[index].archived {
                    return Err("Resume this session before changing its permissions.".into());
                }
                self.set_mode(session_id, mode).await?;
            }
            CodeCommand::SetLanguage {
                session_id,
                language,
            } => {
                let language = match language {
                    Some(text) => sovra_core::code::normalize_language(&text)?,
                    None => None,
                };
                let index = self.index(&session_id)?;
                let mut next = self.book.clone();
                next.sessions[index].language.clone_from(&language);
                self.save(next).await?;
                self.emit(CodeEvent::LanguageChanged {
                    session_id,
                    language,
                })
                .await;
            }
            CodeCommand::SetThinking { session_id, level } => {
                let index = self.index(&session_id)?;
                let mut next = self.book.clone();
                next.sessions[index].thinking = level;
                self.save(next).await?;
                self.emit(CodeEvent::ThinkingChanged { session_id, level })
                    .await;
            }
            CodeCommand::Archive { session_id } => self.archive(session_id).await?,
            CodeCommand::SetModel { session_id, model } => {
                if model
                    .as_ref()
                    .is_some_and(|key| !sovra_core::code::valid_model_key(key))
                {
                    return Err("Choose a model from a configured connection.".into());
                }
                let index = self.index(&session_id)?;
                if self.book.sessions[index].archived {
                    return Err("Resume this session before changing its model.".into());
                }
                let mut next = self.book.clone();
                next.sessions[index].model.clone_from(&model);
                self.save(next).await?;
                self.emit(CodeEvent::ModelChanged { session_id, model })
                    .await;
            }
            CodeCommand::SaveDraft { session_id, draft } => {
                if draft.len() > sovra_core::code::MAX_DRAFT_BYTES {
                    return Err("This draft is over 64 KiB. Shorten it to save; your text is still in the editor.".into());
                }
                let index = self.index(&session_id)?;
                let mut next = self.book.clone();
                next.sessions[index].draft.clone_from(&draft);
                self.save(next).await?;
                self.emit(CodeEvent::DraftSaved { session_id, draft }).await;
            }
            CodeCommand::Send { session_id, prompt } => {
                if let Some(input) = sovra_core::code::goal::slash_input(&prompt) {
                    self.goal_command(session_id, input.to_owned()).await?;
                } else {
                    self.send(session_id, prompt).await?;
                }
            }
            CodeCommand::Goal { session_id, input } => self.goal_command(session_id, input).await?,
            CodeCommand::Stop { session_id } => {
                let paused = self.pause_goal(&session_id, "Stopped by the user").await;
                self.stop_turn(&session_id, Some("Stopped.")).await;
                paused?;
            }
            CodeCommand::Answer {
                session_id,
                call_id,
                answer,
            } => {
                if answer == CodeAnswer::AllowEdits {
                    let current = self.book.sessions[self.index(&session_id)?].mode;
                    if matches!(current, PermissionMode::Manual | PermissionMode::Plan) {
                        self.set_mode(session_id.clone(), PermissionMode::AcceptEdits)
                            .await?;
                    }
                }
                let always = answer == CodeAnswer::AllowAlways;
                let Some(proposal) = self
                    .live
                    .get(&session_id)
                    .and_then(|live| live.shared.answer(&call_id, answer))
                    .map(|answered| answered.proposal)
                else {
                    return Err("That request is no longer waiting for an answer.".into());
                };
                if always && let Some(target) = proposal {
                    self.save_approval(&session_id, target).await?;
                }
            }
            CodeCommand::Undo { session_id } => {
                self.pause_goal(&session_id, "Paused because you requested undo.")
                    .await?;
                self.undo(&session_id).await?;
            }
            CodeCommand::SetDevice { session_id, device } => {
                if let Some(device) = &device {
                    device.validate()?;
                }
                let index = self.index(&session_id)?;
                let mut next = self.book.clone();
                next.sessions[index].device.clone_from(&device);
                self.save(next).await?;
                self.emit(CodeEvent::DeviceChanged { session_id, device })
                    .await;
            }
            CodeCommand::Deploy { session_id } => {
                let session = self.book.sessions[self.index(&session_id)?].clone();
                let device = session
                    .device
                    .ok_or("Choose the board to deploy to first.")?;
                device.validate()?;
                let shown = format!("Deploy to {}", device.name());
                self.send_shown(
                    session_id,
                    device.deploy_request(&session.title),
                    Some(shown),
                )
                .await?;
            }
            CodeCommand::GitRefresh { session_id } => {
                self.index(&session_id)?;
                self.start_git(&session_id, GitAction::Refresh);
            }
            CodeCommand::GitCommit {
                session_id,
                message,
            } => {
                self.git_action(session_id, GitAction::Commit(message))
                    .await?;
            }
            CodeCommand::GitSwitch {
                session_id,
                branch,
                create,
            } => {
                self.git_action(session_id, GitAction::Switch { branch, create })
                    .await?;
            }
            CodeCommand::NewWorktree { session_id, branch } => {
                self.new_worktree(session_id, branch).await?;
            }
            CodeCommand::RemoveWorktree { session_id } => {
                self.remove_worktree(session_id).await?;
            }
            CodeCommand::RunSlash {
                session_id,
                name,
                arguments,
            } => self.run_slash(session_id, &name, &arguments).await?,
            CodeCommand::RevertTo { session_id, turn } => {
                self.pause_goal(
                    &session_id,
                    "Paused because you requested an earlier version.",
                )
                .await?;
                self.revert_to(&session_id, turn).await?;
            }
            CodeCommand::ForgetApprovals { session_id } => {
                let folder = self.book.sessions[self.index(&session_id)?].folder.clone();
                if let Some(approvals) = self.approvals.as_mut() {
                    approvals.clear(&folder)?;
                }
                if let Some(live) = self.live.get(&session_id) {
                    live.shared.forget_approvals();
                }
                self.emit(CodeEvent::ApprovalsCleared { session_id }).await;
            }
            CodeCommand::CheckBoardAccess { address } => self.board_access(address, None).await,
            CodeCommand::AddBoardKey { address, password } => {
                self.board_access(address, Some(password)).await;
            }
            CodeCommand::Compact { session_id } => {
                let live = self
                    .live
                    .get(&session_id)
                    .ok_or("Open this session and send a request first.")?;
                if live.run.is_some() {
                    return Err("Wait for the helper to finish, then try again.".into());
                }
                let (_, _, helper) = live
                    .helper
                    .clone()
                    .ok_or("There is nothing to summarise yet. Send a request first.")?;
                if self
                    .book
                    .goals
                    .get(&session_id)
                    .is_some_and(|goal| goal.status == sovra_core::code::goal::GoalStatus::Active)
                {
                    return self.compact_goal(&session_id).await;
                }
                let events = self.events.clone();
                self.spawner.spawn(async move {
                    let text = match helper.compact().await {
                        Ok(()) => {
                            helper.take_compacted_notice();
                            sovra_core::code::compaction::COMPACTED_NOTICE.to_owned()
                        }
                        Err(message) => message,
                    };
                    let _ = events
                        .send(Event::Code(CodeEvent::Notice { session_id, text }))
                        .await;
                });
            }
            CodeCommand::AnswerQuestion {
                session_id,
                call_id,
                reply,
            } => self
                .live
                .get(&session_id)
                .ok_or("That question is no longer waiting for an answer.")?
                .shared
                .answer_question(&call_id, reply)?,
            CodeCommand::ListFolder { session_id, path } => {
                self.browse(&session_id, Browse::Folder(path))?;
            }
            CodeCommand::OpenFile { session_id, path } => {
                self.browse(&session_id, Browse::File(path))?;
            }
            CodeCommand::FindFiles { session_id, query } => {
                self.browse(&session_id, Browse::Find(query))?;
            }
            CodeCommand::SaveFile {
                session_id,
                path,
                expected,
                text,
            } => {
                self.save_file(session_id, path, expected, text).await?;
            }
            CodeCommand::CloseFile { session_id, path } => {
                self.index(&session_id)?;
                self.emit(CodeEvent::FileClosed { session_id, path }).await;
            }
            CodeCommand::Run { session_id } => {
                let root = self.book.sessions[self.index(&session_id)?].folder.clone();
                let files = self
                    .config
                    .as_ref()
                    .and_then(|config| config.files.clone())
                    .ok_or("Project file access is unavailable. Restart Sovra.")?;
                let listing = tokio::task::spawn_blocking(move || files.list(&root, ""))
                    .await
                    .map_err(|_| "The file operation stopped unexpectedly.".to_owned())?
                    .map_err(|error| error.to_string())?;
                let kind = sovra_core::code::run::run_kind(&listing.items)
                    .ok_or("Nothing here to run yet. Ask the helper to start the project first.")?;
                self.send_shown(
                    session_id,
                    kind.request.to_owned(),
                    Some(kind.label.to_owned()),
                )
                .await?;
            }
        }
        Ok(())
    }

    async fn save_file(
        &self,
        session_id: String,
        path: String,
        expected: String,
        text: String,
    ) -> Result<(), String> {
        let session = &self.book.sessions[self.index(&session_id)?];
        if session.archived {
            return Err("Resume the project before saving a file.".into());
        }
        let root = session.folder.clone();
        let files = self
            .config
            .as_ref()
            .and_then(|config| config.files.clone())
            .ok_or("Project files are unavailable.")?;
        let target = path.clone();
        let result = tokio::task::spawn_blocking(move || {
            files
                .save_text(&root, &target, &expected, &text)
                .map_err(|error| error.to_string())?;
            Ok::<String, String>(text)
        })
        .await
        .map_err(|_| "The save stopped unexpectedly.".to_owned())
        .and_then(|result| result);
        self.emit(match result {
            Ok(text) => CodeEvent::FileSaved {
                session_id,
                path,
                text,
            },
            Err(message) => CodeEvent::FileFailed {
                session_id,
                path,
                message,
            },
        })
        .await;
        Ok(())
    }

    /// Answers the Files pane off the runtime thread; only the newest request per
    /// session runs, so quick clicks never queue stale listings.
    fn browse(&mut self, session_id: &str, what: Browse) -> Result<(), String> {
        let root = self.book.sessions[self.index(session_id)?].folder.clone();
        let files = self
            .config
            .as_ref()
            .and_then(|config| config.files.clone())
            .ok_or("Project file access is unavailable. Restart Sovra.")?;
        let slot = match &what {
            Browse::Folder(path) => BrowseSlot::Folder(path.clone()),
            Browse::Find(_) => BrowseSlot::Find,
            Browse::File(path) => BrowseSlot::File(path.clone()),
        };
        if let Some(previous) = self.browse.remove(&(session_id.to_owned(), slot.clone())) {
            previous.abort();
        }
        let events = self.events.clone();
        let id = session_id.to_owned();
        let task = self.spawner.spawn(async move {
            let path = match &what {
                Browse::Folder(path) | Browse::File(path) => path.clone(),
                Browse::Find(query) => query.clone(),
            };
            let session_id = id.clone();
            let work = tokio::task::spawn_blocking(move || {
                browse_blocking(files.as_ref(), &root, id, what)
            });
            let event = match work.await {
                Ok(Ok(event)) => event,
                Ok(Err(message)) => CodeEvent::FileFailed {
                    session_id,
                    path,
                    message,
                },
                Err(_) => CodeEvent::FileFailed {
                    session_id,
                    path,
                    message: "The file operation stopped unexpectedly.".to_owned(),
                },
            };
            let _ = events.send(Event::Code(event)).await;
        });
        self.browse.insert((session_id.to_owned(), slot), task);
        Ok(())
    }

    async fn archive(&mut self, session_id: String) -> Result<(), String> {
        self.pause_goal(
            &session_id,
            "The project was archived. Open it and resume the goal to continue.",
        )
        .await?;
        self.stop_turn(&session_id, None).await;
        self.live.remove(&session_id);
        self.browse.retain(|(session, _), browse| {
            if *session == session_id {
                browse.abort();
            }
            *session != session_id
        });
        let index = self.index(&session_id)?;
        let mut next = self.book.clone();
        next.sessions[index].archived = true;
        self.save(next).await?;
        self.emit(CodeEvent::Archived { session_id }).await;
        Ok(())
    }

    /// Removes a Sovra-made worktree and archives its session; on refusal (uncommitted
    /// changes) the session stays open and the reason is shown.
    async fn remove_worktree(&mut self, session_id: String) -> Result<(), String> {
        let folder = PathBuf::from(&self.book.sessions[self.index(&session_id)?].folder);
        if self.git_busy(&session_id) {
            self.emit(CodeEvent::GitFailed {
                session_id,
                message: "Another git action is still running for this session.".into(),
            })
            .await;
            return Ok(());
        }
        // Commands of a running turn may hold files in the folder.
        self.stop_turn(&session_id, None).await;
        match git::remove_worktree(&folder).await {
            Ok(()) => self.archive(session_id).await,
            Err(message) => {
                self.emit(CodeEvent::GitFailed {
                    session_id,
                    message,
                })
                .await;
                Ok(())
            }
        }
    }

    /// Remembers an "Always allow this" answer for the session's project, in memory
    /// for the running session and on disk for the next run.
    async fn save_approval(&mut self, session_id: &str, target: RuleTarget) -> Result<(), String> {
        let folder = self.book.sessions[self.index(session_id)?].folder.clone();
        if let Some(live) = self.live.get(session_id) {
            live.shared.approve(target.clone());
        }
        let Some(approvals) = self.approvals.as_mut() else {
            return Err(
                "Saved approvals are unavailable, so this one applies to this run only.".into(),
            );
        };
        if let Some(rule) = approvals.approve(&folder, target)? {
            self.emit(CodeEvent::ApprovalSaved {
                session_id: session_id.to_owned(),
                rule,
            })
            .await;
        }
        Ok(())
    }

    /// Starts a user's git action, or says why it has to wait.
    async fn git_action(&mut self, session_id: String, action: GitAction) -> Result<(), String> {
        self.index(&session_id)?;
        if !self.start_git(&session_id, action) {
            self.emit(CodeEvent::GitFailed {
                session_id,
                message: "Another git action is still running for this session.".into(),
            })
            .await;
        }
        Ok(())
    }

    /// Whether a user's git action must wait. A running status refresh is cancelled
    /// instead, since every action ends with a fresh status anyway.
    fn git_busy(&mut self, session_id: &str) -> bool {
        let Some(running) = self.git.get(session_id) else {
            return false;
        };
        if running.task.is_finished() {
            return false;
        }
        if running.refresh {
            running.task.abort();
            return false;
        }
        true
    }

    /// Runs `action` in the session's folder, then reports its fresh status. Returns
    /// false when another git action for the session is still running; a skipped
    /// refresh is harmless because the running action refreshes when it ends.
    fn start_git(&mut self, session_id: &str, action: GitAction) -> bool {
        let refresh = matches!(action, GitAction::Refresh);
        let busy = if refresh {
            self.git
                .get(session_id)
                .is_some_and(|git| !git.task.is_finished())
        } else {
            self.git_busy(session_id)
        };
        if busy {
            return false;
        }
        let Some(session) = self.book.sessions.iter().find(|s| s.id == session_id) else {
            return false;
        };
        let folder = PathBuf::from(&session.folder);
        let session_id = session_id.to_owned();
        let events = self.events.clone();
        let id = session_id.clone();
        let task = self.spawner.spawn(async move {
            let outcome = match action {
                GitAction::Refresh => Ok(None),
                GitAction::Commit(message) => git::commit(&folder, &message).await.map(Some),
                GitAction::Switch { branch, create } => {
                    git::switch(&folder, &branch, create).await.map(|()| None)
                }
            };
            // Status first: it clears an old failure, which the outcome may then replace.
            let mut report = vec![match git::status(&folder).await {
                Ok(status) => CodeEvent::Git {
                    session_id: id.clone(),
                    status,
                },
                Err(message) => CodeEvent::GitFailed {
                    session_id: id.clone(),
                    message,
                },
            }];
            report.extend(match outcome {
                Ok(Some(commit)) => Some(CodeEvent::Committed {
                    session_id: id,
                    commit,
                }),
                Ok(None) => None,
                Err(message) => Some(CodeEvent::GitFailed {
                    session_id: id,
                    message,
                }),
            });
            for event in report {
                let _ = events.send(Event::Code(event)).await;
            }
        });
        self.git.insert(session_id, GitTask { task, refresh });
        true
    }

    /// Creates a branch in a new worktree and opens a session there that starts with
    /// this session's mode and model.
    async fn new_worktree(&mut self, session_id: String, branch: String) -> Result<(), String> {
        let source = self.book.sessions[self.index(&session_id)?].clone();
        if self.git_busy(&session_id) {
            self.emit(CodeEvent::GitFailed {
                session_id,
                message: "Another git action is still running for this session.".into(),
            })
            .await;
            return Ok(());
        }
        match git::new_worktree(Path::new(&source.folder), &branch).await {
            Ok(folder) => {
                let title = default_session_title(&format!("{} · {}", source.title, branch.trim()));
                self.open_session(
                    folder.to_string_lossy().into_owned(),
                    source.device,
                    Some(Template {
                        title,
                        mode: source.mode,
                        model: source.model,
                    }),
                )
                .await?;
            }
            Err(message) => {
                self.emit(CodeEvent::GitFailed {
                    session_id,
                    message,
                })
                .await;
            }
        }
        Ok(())
    }

    async fn set_mode(&mut self, session_id: String, mode: PermissionMode) -> Result<(), String> {
        let index = self.index(&session_id)?;
        let mut next = self.book.clone();
        next.sessions[index].mode = mode;
        self.save(next).await?;
        if let Some(live) = self.live.get(&session_id) {
            live.shared.set_mode(mode);
        }
        self.emit(CodeEvent::ModeChanged { session_id, mode }).await;
        Ok(())
    }

    /// A typed path may start with `~`; the home folder comes from the composition root.
    fn expand_home(&self, folder: String) -> String {
        let home = self
            .config
            .as_ref()
            .and_then(|config| config.home.as_deref());
        match (folder.strip_prefix("~/"), home) {
            (Some(rest), Some(home)) => home.join(rest).to_string_lossy().into_owned(),
            (None, Some(home)) if folder == "~" => home.to_string_lossy().into_owned(),
            _ => folder,
        }
    }

    /// The session's live state, created on first use.
    async fn live(&mut self, session: &CodeSessionSummary) -> Result<&mut Live, String> {
        if !self.live.contains_key(&session.id) {
            let files = self
                .config
                .as_ref()
                .and_then(|config| config.files.clone())
                .ok_or("Project file access is unavailable. Restart Sovra.")?;
            let shared = Arc::new(turn::Shared::new(
                &session.id,
                &session.folder,
                session.mode,
            ));
            // Configured rules come first; saved approvals sit beside them.
            let folder = PathBuf::from(&session.folder);
            let loaded = project_config::load(
                folder.clone(),
                instructions::project_root(&folder),
                self.config.as_ref().and_then(|c| c.global_config.clone()),
            )
            .await;
            for problem in &loaded.problems {
                tracing::warn!(%problem, "project config skipped");
            }
            let formatters = Arc::new(formatter::Formatters::new(
                loaded.config.formatter.clone().unwrap_or_default(),
            ));
            shared.set_rules(loaded.config.permissions, loaded.config.default_agent);
            if let Some(approvals) = &self.approvals {
                for rule in approvals.for_project(&session.folder) {
                    shared.approve(rule.target);
                }
            }
            let output = self
                .config
                .as_ref()
                .map(|config| Arc::new(tool_output::ToolOutput::new(&config.directory)));
            if let Some(output) = &output {
                output.clean_up().await;
            }
            let access = Arc::new(turn::Access {
                shared: Arc::clone(&shared),
                files,
                commands: self.services.commands.clone(),
                events: self.events.clone(),
                serial: Arc::clone(&self.serial),
                skills: std::sync::Mutex::new(Vec::new()),
                skill_files: self.config.as_ref().and_then(|c| c.skill_files.clone()),
                formatters,
                web: sovra_adk::HttpWebFetch::new()
                    .map_err(|error| tracing::warn!(%error, "web fetch unavailable"))
                    .ok()
                    .map(|web| Arc::new(web) as Arc<dyn sovra_adk::WebFetchTransport>),
                output: output.clone(),
                remote: self
                    .services
                    .remote
                    .as_ref()
                    .map(crate::mcp::RemoteTools::caller),
                memory: self.services.memory.clone(),
                spawner: self.spawner.clone(),
                in_background: std::sync::Mutex::new(std::collections::HashSet::new()),
                agent: None,
                harness: std::sync::Mutex::new(None),
            });
            self.live.insert(
                session.id.clone(),
                Live {
                    shared,
                    access,
                    helper: None,
                    run: None,
                },
            );
        }
        self.live
            .get_mut(&session.id)
            .ok_or_else(|| "This Code session is unavailable.".to_owned())
    }

    async fn send(&mut self, session_id: String, prompt: String) -> Result<(), String> {
        if self
            .live
            .get(&session_id)
            .is_some_and(|live| live.run.is_some())
        {
            return Err("The helper is still working. Stop it or wait for it to finish.".into());
        }
        let result = self.send_shown(session_id.clone(), prompt, None).await;
        if let Err(message) = &result {
            self.pause_goal(
                &session_id,
                &format!("Could not start the coding turn: {message}"),
            )
            .await?;
        }
        result
    }

    /// Starts a turn. `shown` is what the conversation displays instead of the full
    /// request (a Deploy is a long built-in request shown as one line); it also means
    /// the request is not the person's words, so it never names the session.
    async fn send_shown(
        &mut self,
        session_id: String,
        prompt: String,
        shown: Option<String>,
    ) -> Result<(), String> {
        let prompt = prompt.trim().to_owned();
        if prompt.is_empty() {
            return Err("Describe what you'd like the helper to do.".into());
        }
        if prompt.len() > MAX_PROMPT_BYTES {
            return Err("This message is over 64 KiB. Shorten it and send again.".into());
        }
        let index = self.index(&session_id)?;
        let session = self.book.sessions[index].clone();
        if session.archived {
            return Err("Resume this session before sending.".into());
        }
        if self
            .live
            .get(&session_id)
            .is_some_and(|live| live.run.is_some())
        {
            return Err("The helper is still working. Stop it or wait for it to finish.".into());
        }
        self.goals.cancel_review(&session_id).await;
        let mut instructions = instructions::load(session.folder.clone(), self.globals())
            .await
            .map(|project| project.files)
            .unwrap_or_default();
        let folder = PathBuf::from(&session.folder);
        let agents = agent_defs::read(
            self.config.as_ref().and_then(|c| c.agent_files.clone()),
            self.config.as_ref().and_then(|c| c.global_config.clone()),
            instructions::project_root(&folder),
            folder.clone(),
        )
        .await;
        let found = skill_files::discover(
            self.config.as_ref().and_then(|c| c.skill_files.clone()),
            self.config.as_ref().and_then(|c| c.home.clone()),
            self.config.as_ref().and_then(|c| c.global_config.clone()),
            self.config.as_ref().and_then(|c| c.skill_library.clone()),
            instructions::project_root(&folder),
            folder,
            prompt.clone(),
        )
        .await;
        let harnesses = self.services.harnesses.clone();
        // A whole-folder snapshot before the turn, so "Revert to here" can undo
        // whatever the turn changes, including through commands.
        let snapshot = match self.config.as_ref().map(|config| config.directory.clone()) {
            Some(data) => shadow::Shadow::new(&data, Path::new(&session.folder))
                .snapshot()
                .await
                .map_err(|error| tracing::warn!(%error, "snapshot before turn failed"))
                .ok(),
            None => None,
        };
        let live = self.live(&session).await?;
        live.shared.set_mode(session.mode);
        if let Some(tree) = snapshot {
            live.shared.record_tree(tree);
        }
        let helper = match &live.helper {
            Some((model, thinking, helper))
                if *model == session.model && *thinking == session.thinking =>
            {
                helper.clone()
            }
            _ => {
                let harness = match harnesses {
                    Some(source) => {
                        source
                            .harness(session.model.clone(), session.thinking)
                            .await
                    }
                    None => Err("No AI model is set up yet. Add one in Models.".to_owned()),
                };
                let harness = match harness {
                    Ok(harness) => harness,
                    Err(message) => {
                        self.emit(CodeEvent::TurnStarted {
                            session_id: session_id.clone(),
                            prompt: shown.unwrap_or(prompt),
                        })
                        .await;
                        self.emit(CodeEvent::TurnEnded {
                            session_id: session_id.clone(),
                            error: Some(message.clone()),
                            undoable: false,
                        })
                        .await;
                        self.pause_goal(
                            &session_id,
                            &format!("Could not start the coding turn: {message}"),
                        )
                        .await?;
                        return Ok(());
                    }
                };
                let hooks = retry_hooks(&self.events, &session_id);
                let live = self.live(&session).await?;
                let access = Arc::clone(&live.access) as Arc<dyn sovra_core::code::ProjectAccess>;
                live.access.set_harness(harness.clone());
                let helper = harness.code_helper(&session_id, access).with_retries(hooks);
                live.helper = Some((session.model.clone(), session.thinking, helper.clone()));
                helper
            }
        };
        self.generation += 1;
        let (naming, title_prompt, title_session) =
            (helper.clone(), prompt.clone(), session_id.clone());
        let generation = self.generation;
        let events = self.events.clone();
        let finished = self.finished.clone();
        let spawner = self.spawner.clone();
        let search = self
            .services
            .web_search_enabled
            .as_ref()
            .is_some_and(|on| on.load(std::sync::atomic::Ordering::Relaxed))
            .then(|| self.services.search.clone())
            .flatten();
        let remote_tools = self
            .services
            .remote
            .as_ref()
            .map(|remote| remote.offers_for(&session_id))
            .unwrap_or_default();
        let active_goal = self
            .book
            .goals
            .get(&session_id)
            .filter(|goal| goal.status == sovra_core::code::goal::GoalStatus::Active)
            .map(|goal| goal.objective.clone());
        let live = self.live(&session).await?;
        live.shared.begin_turn();
        let shared = Arc::clone(&live.shared);
        live.shared.set_agent_files(agents);
        if let Some((id, prompt)) = live.shared.agent_prompt() {
            // Project content, like AGENTS.md: it can't grant permissions.
            instructions.push(sovra_core::code::ProjectInstruction {
                path: format!("Agent file for {id}"),
                text: prompt,
            });
        }
        let skill_guidance = live.access.set_skills(found.skills);
        // Results of background commands that finished since the last turn come first,
        // as OpenCode's `<background-result>` notices do.
        let turn = sovra_adk::CodeTurn {
            goal: active_goal,
            prompt: turn::with_notices(
                &live.shared.take_notices(),
                skill_files::with_mentioned(&prompt, &found.mentioned),
            ),
            mode: session.mode,
            instructions,
            skills: skill_guidance,
            search,
            remote_tools,
            device: session
                .device
                .as_ref()
                .map(sovra_core::code::DeviceTarget::prompt_context),
            language: session.language.clone(),
        };
        let _ = events
            .send(Event::Code(CodeEvent::TurnStarted {
                session_id: session_id.clone(),
                prompt: shown.clone().unwrap_or(prompt),
            }))
            .await;
        let task_session = session_id.clone();
        let task = spawner.spawn(async move {
            let (deltas, streamed) = async_channel::unbounded();
            let forward = {
                let events = events.clone();
                let session_id = task_session.clone();
                async move {
                    while let Ok(delta) = streamed.recv().await {
                        let (thinking, text) = match delta {
                            sovra_adk::CodeDelta::Thinking(text) => (true, text),
                            sovra_adk::CodeDelta::Text(text) => (false, text),
                            sovra_adk::CodeDelta::Preparing => {
                                let _ = events
                                    .send(Event::Code(CodeEvent::Preparing {
                                        session_id: session_id.clone(),
                                    }))
                                    .await;
                                continue;
                            }
                            sovra_adk::CodeDelta::Nudged { attempt, of, open } => {
                                // Said in the conversation, so a pause before the
                                // helper carries on is never a mystery.
                                let text = if open > 0 {
                                    format!(
                                        "The helper stopped with {open} plan {} still open; Sovra told it to carry on ({attempt} of {of}).",
                                        if open == 1 { "item" } else { "items" }
                                    )
                                } else {
                                    format!(
                                        "The helper stopped without a word; Sovra told it to carry on ({attempt} of {of})."
                                    )
                                };
                                let _ = events
                                    .send(Event::Code(CodeEvent::Notice {
                                        session_id: session_id.clone(),
                                        text,
                                    }))
                                    .await;
                                continue;
                            }
                        };
                        let _ = events
                            .send(Event::Code(CodeEvent::Delta {
                                session_id: session_id.clone(),
                                thinking,
                                text,
                            }))
                            .await;
                    }
                }
            };
            let run = async {
                let result = helper.run_turn(&turn, &deltas).await;
                deltas.close();
                result
            };
            let (result, ()) = tokio::join!(run, forward);
            // Near the context limit: summarise now so the next request has room, as
            // OpenCode compacts at its buffer.
            if result.is_ok()
                && helper.needs_compaction()
                && let Err(error) = helper.compact().await
            {
                tracing::warn!(%error, "Code session compaction failed");
            }
            if helper.take_compacted_notice() {
                let _ = events
                    .send(Event::Code(CodeEvent::Notice {
                        session_id: task_session.clone(),
                        text: sovra_core::code::compaction::COMPACTED_NOTICE.to_owned(),
                    }))
                    .await;
            }
            let _ = finished
                .send(Finished {
                    session_id: task_session,
                    generation,
                    error: result.err(),
                    undoable: shared.undoable(),
                })
                .await;
        });
        live.run = Some(Running { generation, task });
        // A session still called after its folder is named from this request, as
        // OpenCode names sessions, while the helper works.
        if shown.is_none()
            && sovra_core::code::title::is_untitled(&session.title, &session.folder)
            && self.named.insert(session_id.clone())
        {
            let titled = self.titled.clone();
            let from = session.title.clone();
            self.spawner.spawn(async move {
                if let Some(title) = naming.name_session(&title_prompt).await {
                    let _ = titled
                        .send(Titled {
                            session_id: title_session,
                            from,
                            title,
                        })
                        .await;
                }
            });
        }
        Ok(())
    }

    /// Renames a session from its first request, unless it was renamed meanwhile.
    /// Checks a board's SSH sign-in, or adds this computer's key to it with its
    /// password, off the actor; the answer arrives as [`CodeEvent::BoardAccess`].
    async fn board_access(
        &mut self,
        address: String,
        password: Option<sovra_core::models::ModelSecret>,
    ) {
        use sovra_core::code::board_access::BoardAccess;

        let address = address.trim().to_owned();
        let Some(home) = self.config.as_ref().and_then(|config| config.home.clone()) else {
            self.emit(CodeEvent::BoardAccess {
                address,
                access: BoardAccess::Failed(
                    "Sovra couldn't find your home folder for SSH keys.".into(),
                ),
            })
            .await;
            return;
        };
        let pending = if password.is_some() {
            BoardAccess::Adding
        } else {
            BoardAccess::Checking
        };
        self.emit(CodeEvent::BoardAccess {
            address: address.clone(),
            access: pending,
        })
        .await;
        let events = self.events.clone();
        self.spawner.spawn(async move {
            let access = match password {
                Some(password) => board_key::add_key(&home, &address, &password).await,
                None => board_key::check(&home, &address).await,
            };
            let _ = events
                .send(Event::Code(CodeEvent::BoardAccess { address, access }))
                .await;
        });
    }

    async fn titled(&mut self, named: Titled) {
        let Ok(index) = self.index(&named.session_id) else {
            return;
        };
        if self.book.sessions[index].title != named.from {
            return;
        }
        let mut next = self.book.clone();
        next.sessions[index].title.clone_from(&named.title);
        if let Err(error) = self.save(next).await {
            tracing::warn!(%error, "automatic session title not saved");
            return;
        }
        self.emit(CodeEvent::Renamed {
            session_id: named.session_id,
            title: named.title,
        })
        .await;
    }

    async fn finished(&mut self, done: &Finished) {
        if let Some(live) = self.live.get_mut(&done.session_id)
            && live
                .run
                .as_ref()
                .is_some_and(|run| run.generation == done.generation)
        {
            live.run = None;
            // The turn may have edited files or run git itself.
            self.start_git(&done.session_id, GitAction::Refresh);
            // The UI may immediately send Undo or another prompt after this event.
            // Publish completion only after this actor has released the running turn.
            self.emit(CodeEvent::TurnEnded {
                session_id: done.session_id.clone(),
                error: done.error.clone(),
                undoable: done.undoable,
            })
            .await;
            if let Err(message) = self
                .goal_after_turn(&done.session_id, done.error.as_deref())
                .await
            {
                self.emit(CodeEvent::Error(message)).await;
            }
        }
    }

    /// Stops a running turn. Dropping it stops its command and declines its cards.
    async fn stop_turn(&mut self, session_id: &str, notice: Option<&str>) {
        let Some(live) = self.live.get_mut(session_id) else {
            return;
        };
        live.shared.decline_all();
        let Some(run) = live.run.take() else {
            return;
        };
        run.task.abort();
        let _ = run.task.await;
        let undoable = live.shared.undoable();
        if let Some(notice) = notice {
            self.emit(CodeEvent::TurnEnded {
                session_id: session_id.to_owned(),
                error: Some(notice.to_owned()),
                undoable,
            })
            .await;
        }
    }

    fn stop_all(&mut self) {
        self.goals.stop_all();
        for (_, git) in self.git.drain() {
            git.task.abort();
        }
        for (_, browse) in self.browse.drain() {
            browse.abort();
        }
        for live in self.live.values_mut() {
            live.shared.decline_all();
            live.shared.stop_jobs();
            if let Some(run) = live.run.take() {
                run.task.abort();
            }
        }
    }

    /// Puts the project folder back as it was just before `turn` started, from the
    /// shadow snapshot taken then. Later turns' snapshots are forgotten.
    async fn revert_to(&mut self, session_id: &str, turn: u32) -> Result<(), String> {
        let session = self.book.sessions[self.index(session_id)?].clone();
        let live = self
            .live
            .get(session_id)
            .ok_or("There's nothing to revert in this session yet.")?;
        if live.run.is_some() {
            return Err("Stop the helper before reverting.".into());
        }
        let tree = live
            .shared
            .tree_before(turn)
            .ok_or("No snapshot was kept for that request.")?;
        let data = self
            .config
            .as_ref()
            .map(|config| config.directory.clone())
            .ok_or("Snapshots are unavailable.")?;
        let restored = shadow::Shadow::new(&data, Path::new(&session.folder))
            .restore(&tree)
            .await?;
        live.shared.forget_trees_from(turn);
        self.emit(CodeEvent::Undone {
            session_id: session_id.to_owned(),
            files: restored.len(),
        })
        .await;
        Ok(())
    }

    async fn undo(&mut self, session_id: &str) -> Result<(), String> {
        let live = self
            .live
            .get(session_id)
            .ok_or("There's nothing to undo in this session yet.")?;
        if live.run.is_some() {
            return Err("Stop the helper before undoing.".into());
        }
        if !live.shared.undoable() {
            return Err("The last turn didn't change any files.".into());
        }
        let shared = Arc::clone(&live.shared);
        let files = Arc::clone(&live.access.files);
        let restore = tokio::task::spawn_blocking(move || {
            let turn = *shared
                .turn
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let plan = shared
                .checkpoints
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .rewind_to(turn);
            for (path, before) in &plan {
                files
                    .restore(&shared.root, path, before)
                    .map_err(|error| format!("Couldn't restore {path}: {error}"))?;
            }
            shared
                .checkpoints
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .truncate(turn);
            Ok::<usize, String>(plan.len())
        })
        .await
        .map_err(|_| "Undo stopped unexpectedly.".to_owned())??;
        self.emit(CodeEvent::Undone {
            session_id: session_id.to_owned(),
            files: restore,
        })
        .await;
        Ok(())
    }

    async fn new_board_project(
        &mut self,
        model: &str,
        address: Option<String>,
        exact: Option<String>,
    ) -> Result<(), String> {
        let board = sovra_core::code::device_model(model).ok_or("Choose a board from the list.")?;
        let parent = self
            .config
            .as_ref()
            .and_then(|config| config.projects.clone())
            .ok_or("Choose Open project to pick a folder for this board.")?;
        let stem = format!(
            "{} project",
            board.name.split(" (").next().unwrap_or(board.name)
        );
        let folder = tokio::task::spawn_blocking(move || {
            std::fs::create_dir_all(&parent).map_err(|error| error.to_string())?;
            for n in 1..1000 {
                let name = if n == 1 {
                    stem.clone()
                } else {
                    format!("{stem} {n}")
                };
                let candidate = parent.join(name);
                match std::fs::create_dir(&candidate) {
                    Ok(()) => return Ok(candidate),
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(error.to_string()),
                }
            }
            Err("There are too many board projects in this folder.".to_owned())
        })
        .await
        .map_err(|_| "Couldn't create the project folder.".to_owned())?
        .map_err(|error| format!("Couldn't create the project folder: {error}"))?;
        let folder = folder
            .to_str()
            .ok_or("The project folder name must be valid UTF-8.")?
            .to_owned();
        let typed = address
            .map(|a| a.trim().to_owned())
            .filter(|a| !a.is_empty());
        let device = sovra_core::code::DeviceTarget {
            board: exact,
            model: board.id.to_owned(),
            address: typed.unwrap_or_else(|| {
                if board.kind == sovra_core::code::DeviceKind::Linux {
                    board.address_hint.to_owned()
                } else {
                    String::new()
                }
            }),
        };
        device.validate()?;
        self.open(folder, Some(device)).await
    }

    async fn open(
        &mut self,
        folder: String,
        device: Option<sovra_core::code::DeviceTarget>,
    ) -> Result<(), String> {
        self.open_session(folder, device, None).await
    }

    /// Adds a session for `folder`, named after it unless `like` gives its settings.
    async fn open_session(
        &mut self,
        folder: String,
        device: Option<sovra_core::code::DeviceTarget>,
        like: Option<Template>,
    ) -> Result<(), String> {
        if self.book.sessions.len() >= store::MAX_SESSIONS {
            return Err("The saved session limit has been reached. Your existing sessions are still available.".into());
        }
        let mut project = instructions::load(folder, self.globals()).await?;
        let folder_path = PathBuf::from(&project.folder);
        let extra = self.configured_instructions(&folder_path).await;
        project.files.extend(extra);
        let title = default_session_title(
            folder_path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Project"),
        );
        let mut session = CodeSessionSummary {
            thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
            id: crate::private_storage::random_secret()?,
            title,
            folder: project.folder,
            mode: PermissionMode::Manual,
            model: None,
            draft: String::new(),
            archived: false,
            device,
            language: None,
        };
        if let Some(like) = like {
            session.title = like.title;
            session.mode = like.mode.effective(false);
            session.model = like.model;
        }
        let mut next = self.book.clone();
        next.sessions.insert(0, session.clone());
        self.save(next).await?;
        self.emit(CodeEvent::Opened(session.clone())).await;
        self.emit(CodeEvent::InstructionsLoaded {
            session_id: session.id.clone(),
            files: project.files,
        })
        .await;
        self.start_git(&session.id, GitAction::Refresh);
        self.load_slash(&session).await;
        Ok(())
    }

    /// Instruction files the project's `opencode.json` lists, in `OpenCode`'s order.
    async fn configured_instructions(
        &self,
        folder: &Path,
    ) -> Vec<sovra_core::code::ProjectInstruction> {
        let root = instructions::project_root(folder);
        let loaded = project_config::load(
            folder.to_path_buf(),
            root.clone(),
            self.config.as_ref().and_then(|c| c.global_config.clone()),
        )
        .await;
        instructions::configured(folder.to_path_buf(), root, loaded.config.instructions).await
    }

    async fn resume(&mut self, id: &str) -> Result<(), String> {
        let index = self.index(id)?;
        let mut session = self.book.sessions[index].clone();
        let mut project = instructions::load(session.folder.clone(), self.globals()).await?;
        let extra = self
            .configured_instructions(&PathBuf::from(&project.folder))
            .await;
        project.files.extend(extra);
        if project.folder != session.folder {
            return Err(
                "The project folder now points somewhere else. Open that folder as a new session."
                    .into(),
            );
        }
        session.archived = false;
        session.mode = session.mode.effective(false);
        let mut next = self.book.clone();
        next.sessions.remove(index);
        next.sessions.insert(0, session.clone());
        self.save(next).await?;
        self.emit(CodeEvent::Opened(session)).await;
        self.emit(CodeEvent::InstructionsLoaded {
            session_id: id.to_owned(),
            files: project.files,
        })
        .await;
        self.start_git(id, GitAction::Refresh);
        let session = self.book.sessions[0].clone();
        self.load_slash(&session).await;
        if self.book.goals.contains_key(id) {
            self.emit_goal(id).await;
        }
        Ok(())
    }
}

/// Waits on the runtime's timer between attempts and shows each retry in the
/// conversation ("Attempt 2 – retrying in 4s").
fn retry_hooks(events: &Sender<Event>, session_id: &str) -> sovra_adk::RetryHooks {
    let events = events.clone();
    let session_id = session_id.to_owned();
    sovra_adk::RetryHooks {
        sleep: Arc::new(|delay| -> futures::future::BoxFuture<'static, ()> {
            Box::pin(tokio::time::sleep(delay))
        }),
        on_retry: Arc::new(move |retry, reason: &str| {
            tracing::info!(attempt = retry.attempt, delay_ms = retry.delay_ms, %reason, "Code model call retried");
            // Unbounded channel: never blocks the model call.
            let _ = events.try_send(Event::Code(CodeEvent::Notice {
                session_id: session_id.clone(),
                text: sovra_core::code::retry::status_line(retry),
            }));
        }),
    }
}

#[cfg(test)]
mod tests;
