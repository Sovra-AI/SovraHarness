//! Ordered, durable Code sessions. Project IO never runs on the UI or command loop.

mod agent_defs;
mod agents;
mod approvals;
mod board_key;
mod console;
mod engine;
mod events;
mod formatter;
mod git;
mod goal;
mod headless;
mod instructions;
mod integration;
mod knowledge;
mod leftovers;
mod live_output;
mod mention;
mod neighbours;
mod patch;
mod preview;
mod project_config;
mod project_links;
mod projects;
pub(crate) mod saving;
mod shadow;
mod sign_ins;
mod skill_files;
mod slash;
mod store;
mod terminal_agent;
mod terminal_agents;
#[cfg(target_os = "linux")]
pub use terminal_agents::run_terminal_hook;
mod tool_output;
mod turn;
mod unfinished;
mod unsent;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use async_channel::Sender;
use sovra_core::{
    Event,
    code::{
        CodeAnswer, CodeCommand, CodeEvent, CodeSessionSummary, MAX_PROMPT_BYTES, PermissionMode,
        ProjectFiles, RuleTarget, default_session_title,
        held::HeldSetting,
        inbox::Delivery,
        live_output::{LiveCommand, RunPlan},
        normalize_session_title,
    },
    models::ModelKey,
};

use events::Events;
pub use headless::run_code_headless;
pub(crate) use knowledge::Knowledge;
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
    /// Startup environment captured by the app; Debug output redacts values.
    pub variables: Arc<sovra_core::code::ConfigVariables>,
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
    pub(crate) project_commands: Option<Sender<sovra_core::Command>>,
    pub(crate) results: Option<crate::artifacts::ArtifactRuntime>,
    pub(crate) harnesses: Option<crate::models::HarnessSource>,
    pub(crate) commands: Option<crate::terminal::CommandHost>,
    /// Keyless web search, offered while the app-wide web search switch is on.
    pub(crate) search: Option<sovra_adk::SearchClient>,
    pub(crate) web_search_enabled: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// Connected services (MCP) the helper may use, each call gated by the rules.
    pub(crate) remote: Option<crate::mcp::RemoteTools>,
    /// What Sovra remembers, searched the way chat searches it. Sovra's own
    /// helper calls it as `search_knowledge`; another engine reaches the same
    /// search through a tool server the actor opens for it.
    pub(crate) knowledge: Option<Knowledge>,
    /// Sovra has a window, so agents that were interrupted are told about at once
    /// rather than when the Code page is first opened. Never in a headless run.
    pub(crate) show_unfinished: bool,
    /// Shared local-encryption cipher protecting persisted Code sessions & transcripts.
    pub(crate) vault: sovra_core::SharedVaultCipher,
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
    GitMap,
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
            let trimmed = query.trim();
            let mut found = if trimmed.is_empty() {
                sovra_core::code::Found::default()
            } else {
                files
                    .glob(root, "", &[], &|path: &str| {
                        sovra_core::code::fuzzy_file_score(path, trimmed).is_some()
                    })
                    .map_err(|error| error.to_string())?
            };
            found.items.sort_by(|a, b| {
                let sa = sovra_core::code::fuzzy_file_score(a, trimmed).unwrap_or(i64::MIN);
                let sb = sovra_core::code::fuzzy_file_score(b, trimmed).unwrap_or(i64::MIN);
                sb.cmp(&sa).then_with(|| a.cmp(b))
            });
            Ok(CodeEvent::FilesFound {
                session_id,
                query,
                paths: found.items,
                truncated: found.truncated,
            })
        }
    }
}

/// What to do about a board's sign-in.
enum BoardStep {
    Check,
    /// The person confirmed the identity with this fingerprint.
    Trust(String),
    AddKey(sovra_core::models::ModelSecret),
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
    /// The session's own folder is being removed: no request may start in it.
    removing: bool,
}

/// Settings a new session copies from the one it was made from.
struct Template {
    title: String,
    mode: PermissionMode,
    model: Option<ModelKey>,
    /// How much it thinks; `None` starts at the default.
    thinking: Option<sovra_core::ai_tiers::ThinkingLevel>,
    language: Option<String>,
    worktree_root: Option<String>,
    project: Option<String>,
    engine: Option<String>,
    /// The overall goal a new agent shares with others; a copy of a session has none.
    feature: Option<sovra_core::code::feature::Feature>,
    surface: sovra_core::code::Surface,
}

/// A name for a session, worked out from its first request while it ran.
struct Titled {
    session_id: String,
    /// The title it had when naming started; a rename since then wins.
    from: String,
    title: String,
}

/// A turn finished on its own (its task sends this as its last act), or its
/// stop did (see [`Actor::begin_stop`]).
struct Finished {
    session_id: String,
    generation: u64,
    error: Option<String>,
}

/// Slow work a session asked for, done in an owned task and handed back here so
/// the actor keeps reading commands for every other session meanwhile.
enum Report {
    /// A slash command's shell blocks ran; `prompt` is the expanded request.
    Slash {
        session_id: String,
        generation: u64,
        prompt: String,
        /// The words typed after the command; the rest is the command's own.
        typed: String,
    },
    WorktreeMade {
        session_id: String,
        source: Box<CodeSessionSummary>,
        branch: String,
        result: Result<git::CreatedWorktree, String>,
    },
    /// A `!command` finished (or couldn't start).
    Shell {
        session_id: String,
        generation: u64,
        call: Box<sovra_core::code::CodeCall>,
        command: String,
        output: Result<String, String>,
    },
    /// The copy of the project for a new agent is ready, or couldn't be made.
    AgentCopyMade {
        start: Box<sovra_core::code::AgentStart>,
        alike: Option<sovra_core::code::goal::Alike>,
        result: Result<git::CreatedWorktree, git::CopyError>,
    },
    /// A helper offers no sign-in of its own: its login command runs in a terminal.
    /// Time to look at a program that runs as a session again.
    TerminalLook { session_id: String },
    SignInTerminal {
        engine: &'static sovra_core::code::engine::CodeEngine,
        press: sign_ins::Press,
        program: std::ffi::OsString,
        args: &'static [&'static str],
        variables: Vec<(std::ffi::OsString, std::ffi::OsString)>,
        cols: u16,
        rows: u16,
    },
    /// A sign-in came to an end, one way or the other: `sign_in` is where it stands.
    SignInEnded {
        engine: &'static str,
        press: sign_ins::Press,
        sign_in: Option<sovra_core::code::engine::EngineSignIn>,
    },
    /// Something was learnt about a helper's account away from any sign-in. The
    /// actor decides whether it is shown ([`sign_ins::SignIns`]).
    AccountHeard {
        engine: &'static str,
        heard: AccountHeard,
    },
    /// A new agent cannot have its own copy as things stand; nothing was started.
    AgentCopyRefused {
        start: Box<sovra_core::code::AgentStart>,
        answer: agents::NoCopyYet,
    },
    /// One agent writes to another; the answer goes back to the writer.
    AgentMessage {
        from: String,
        to: String,
        message: String,
        reply: tokio::sync::oneshot::Sender<Result<String, String>>,
    },
    /// A session is about to be given a group's notes; the answer says whether it may.
    NotesWanted {
        session_id: String,
        from: sovra_core::chat_group::FromGroup,
        reply: tokio::sync::oneshot::Sender<bool>,
    },
    WorktreeRemoved {
        session_id: String,
        result: Result<(), String>,
    },
    /// What Run starts was looked at again and is ready to start, or why it isn't.
    PageReady {
        session_id: String,
        number: u64,
        size: (u16, u16),
        /// The terminal of an earlier start, whose place this one takes.
        console: Option<u32>,
        ready: Result<ReadyPage, String>,
    },
    /// The prompts of the session's connected services, as slash commands.
    ServicePrompts {
        session_id: String,
        prompts: Vec<(
            String,
            sovra_core::mcp::ServicePrompt,
            sovra_core::code::SlashCommand,
        )>,
    },
}

/// A web project about to start.
enum ReadyPage {
    /// A command for a terminal of the session, with the person's own settings.
    Command {
        command: String,
        folder: PathBuf,
        variables: Vec<(std::ffi::OsString, std::ffi::OsString)>,
    },
    /// Sovra serves the folder itself, and already does.
    Served(live_output::Served),
}

/// What was learnt about a helper's account.
enum AccountHeard {
    /// A routine look asked it: `None` when it opened an empty conversation.
    Looked(Option<sovra_core::code::engine::EngineSignIn>),
    /// A real request ended; `refused` when it was turned away for sign-in.
    Request { refused: bool },
}

/// Keeps the list of helpers true to what a helper just said: a request it refused
/// because nobody is signed in marks it so, and one it took clears the mark.
fn note_sign_in(
    reports: &Sender<Report>,
    engine: &'static sovra_core::code::engine::CodeEngine,
    error: Option<&str>,
) {
    let refused = match error {
        None => false,
        Some(message) if message == engine.sign_in_hint => true,
        // Any other failure says nothing about the account.
        Some(_) => return,
    };
    let _ = reports.try_send(Report::AccountHeard {
        engine: engine.id,
        heard: AccountHeard::Request { refused },
    });
}

/// How a helper's own login command came to an end.
#[derive(Clone, Copy)]
struct LoginEnd {
    /// The command said it succeeded.
    worked: bool,
    /// The person closed its terminal before it ended.
    closed: bool,
    /// Whether the helper's own word on being signed in is taken. Not when it
    /// refused real work while agreeing to open an empty conversation.
    ask_helper: bool,
}

/// Where a helper's sign-in stands once its login command has ended. The helper
/// itself is asked; when it gives no clear answer, or its answer is doubted, the
/// command's own word is taken. A command that ended badly by itself is said to
/// have failed, so the person is not left with nothing but the same button.
async fn sign_in_after(
    engine: &'static sovra_core::code::engine::CodeEngine,
    reach: &engine::Reach,
    end: LoginEnd,
) -> Option<sovra_core::code::engine::EngineSignIn> {
    use sovra_core::code::engine::EngineSignIn;
    let account = if end.ask_helper {
        engine::account(engine, reach, true).await
    } else {
        engine::Account::Unknown
    };
    match account {
        engine::Account::SignedIn => None,
        engine::Account::Unknown if end.worked => None,
        engine::Account::SignedOut | engine::Account::Unknown if end.closed => {
            Some(EngineSignIn::Needed)
        }
        engine::Account::SignedOut | engine::Account::Unknown => Some(EngineSignIn::Failed(
            sovra_core::code::engine::SIGN_IN_ENDED_EARLY.to_owned(),
        )),
    }
}

/// Asks one helper whether somebody is signed in and tells the actor. Nothing is
/// said when nothing was learnt: what is shown stays as it is.
async fn look_at_account(
    engine: &'static sovra_core::code::engine::CodeEngine,
    reach: engine::Reach,
    reports: Sender<Report>,
) {
    let sign_in = match engine::account(engine, &reach, false).await {
        engine::Account::SignedIn => None,
        engine::Account::SignedOut => Some(sovra_core::code::engine::EngineSignIn::Needed),
        engine::Account::Unknown => return,
    };
    let _ = reports.try_send(Report::AccountHeard {
        engine: engine.id,
        heard: AccountHeard::Looked(sign_in),
    });
}

/// The session whose turn a command needs settled first. While that turn is being
/// stopped the command waits for it, exactly as it did when the actor itself
/// waited; commands for every other session carry on.
fn waits_for_stop(command: &CodeCommand) -> Option<&str> {
    match command {
        CodeCommand::Send { session_id, .. }
        | CodeCommand::Shell { session_id, .. }
        | CodeCommand::Queue { session_id, .. }
        | CodeCommand::SendQueued { session_id, .. }
        | CodeCommand::Goal { session_id, .. }
        | CodeCommand::Deploy { session_id }
        | CodeCommand::Run { session_id }
        | CodeCommand::RunSlash { session_id, .. }
        | CodeCommand::Compact { session_id }
        | CodeCommand::CarryOn { session_id }
        | CodeCommand::LeaveIt { session_id }
        | CodeCommand::StopLeftovers { session_id, .. }
        | CodeCommand::Undo { session_id }
        | CodeCommand::Redo { session_id }
        | CodeCommand::Fork { session_id, .. }
        | CodeCommand::RevertTo { session_id, .. }
        | CodeCommand::RevertToEntry { session_id, .. }
        | CodeCommand::Archive { session_id }
        | CodeCommand::Resume { session_id }
        | CodeCommand::NewWorktree { session_id, .. }
        | CodeCommand::BringIn { session_id, .. }
        | CodeCommand::FitToProject { session_id }
        | CodeCommand::RemoveWorktree { session_id } => Some(session_id),
        CodeCommand::Load
        | CodeCommand::ListProjects
        | CodeCommand::OpenLinked { .. }
        | CodeCommand::ChooseProject { .. }
        | CodeCommand::HideProject { .. }
        | CodeCommand::ShowAllProjects
        | CodeCommand::OpenTyped { .. }
        | CodeCommand::StartAgent(_)
        // A new agent of its own: the one it was asked from may go on working.
        | CodeCommand::SeparateGoal { .. }
        // Each agent it names takes it as it stands. One being stopped has no turn
        // to read it in: `tell_agent` keeps its share until the stop has ended and
        // starts it again then, like any agent that is not working.
        | CodeCommand::TellAgents { .. }
        | CodeCommand::Seen { .. }
        | CodeCommand::Peek { .. }
        | CodeCommand::Open { .. }
        | CodeCommand::SuggestFolder { .. }
        | CodeCommand::Rename { .. }
        | CodeCommand::SetMode { .. }
        | CodeCommand::SetLanguage { .. }
        | CodeCommand::SetThinking { .. }
        | CodeCommand::SetModel { .. }
        | CodeCommand::SetAgent { .. }
        | CodeCommand::ListAgents { .. }
        | CodeCommand::SetEngine { .. }
        | CodeCommand::SetEngineOption { .. }
        | CodeCommand::FindEngines
        | CodeCommand::CheckEngines
        | CodeCommand::SignInEngine { .. }
        | CodeCommand::CancelSignIn { .. }
        | CodeCommand::InstallEngine { .. }
        | CodeCommand::SaveDraft { .. }
        | CodeCommand::Stop { .. }
        | CodeCommand::Answer { .. }
        | CodeCommand::SetDevice { .. }
        | CodeCommand::NewBoardProject { .. }
        | CodeCommand::Integrate(_)
        | CodeCommand::RefreshTerminalAgents
        | CodeCommand::ViewTerminalSession { .. }
        | CodeCommand::MessageTerminalSession { .. }
        | CodeCommand::NameTerminalSession { .. }
        | CodeCommand::TerminalDecision { .. }
        | CodeCommand::TerminalSetup { .. }
        | CodeCommand::GitMap { .. }
        | CodeCommand::GitRefresh { .. }
        // A git action of its own, which refuses while an agent works in the folder.
        | CodeCommand::SaveProjectChanges { .. }
        | CodeCommand::GitCommit { .. }
        | CodeCommand::GitSwitch { .. }
        | CodeCommand::ForgetApprovals { .. }
        | CodeCommand::CheckBoardAccess { .. }
        | CodeCommand::TrustBoard { .. }
        | CodeCommand::AddBoardKey { .. }
        | CodeCommand::AnswerQuestion { .. }
        | CodeCommand::ListFolder { .. }
        | CodeCommand::OpenFile { .. }
        | CodeCommand::CloseFile { .. }
        | CodeCommand::SaveFile { .. }
        | CodeCommand::ExportConversation { .. }
        | CodeCommand::ExportJson { .. }
        | CodeCommand::Import { .. }
        | CodeCommand::Attach { .. }
        | CodeCommand::Unattach { .. }
        | CodeCommand::ChooseNext { .. }
        | CodeCommand::Review { .. }
        | CodeCommand::ConsoleOpen { .. }
        | CodeCommand::ConsoleInput { .. }
        | CodeCommand::ConsoleResize { .. }
        | CodeCommand::ConsoleScroll { .. }
        | CodeCommand::ConsoleClose { .. }
        // A program of its own in a terminal; no helper is involved.
        | CodeCommand::Live(_)
        | CodeCommand::Unqueue { .. }
        | CodeCommand::FindFiles { .. } => None,
    }
}

/// A model key as one word, to tell whether a held choice is the one in use.
fn model_words(key: &ModelKey) -> String {
    format!("{}/{}", key.connection_id, key.model_id)
}

/// Tells another helper the choices made for it while it worked, oldest first,
/// and shows its list as it stands afterwards.
async fn tell_held(engine: &engine::EngineSession, shared: &turn::Shared, events: &Events) {
    let choices = shared.take_held_engine();
    if choices.is_empty() {
        return;
    }
    let session_id = shared.session_id.clone();
    for (option, value) in choices {
        let event = match engine.set_option(&option, &value).await {
            // An engine that confirms without repeating its choices keeps the list
            // already shown.
            Ok(options) if options.is_empty() => continue,
            Ok(options) => CodeEvent::EngineOptions {
                session_id: session_id.clone(),
                options,
            },
            Err(message) => CodeEvent::Error(message),
        };
        let _ = events.try_send(Event::Code(event));
    }
    let _ = events.try_send(Event::Code(CodeEvent::ChoicesHeld {
        session_id,
        held: shared.held(),
    }));
}

/// Records the folder as the turn left it, for "Revert to here". Only a turn that
/// has its "before" picture gets one, and never while its background commands
/// are still writing.
async fn capture_after(shared: &turn::Shared, data: &Path) {
    let turn = *shared
        .turn
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let after = if shared.tree_before(turn).is_some() && shared.running_jobs() == 0 {
        match shadow::Shadow::new(data, Path::new(&shared.root))
            .snapshot()
            .await
        {
            Ok(tree) => Some(tree),
            Err(error) => {
                tracing::warn!(%error, "snapshot after turn failed; revert disabled for this turn");
                None
            }
        }
    } else {
        None
    };
    shared.record_completed_tree(after);
}

/// How long Sovra's end waits for those pictures, once everything else is saved: short
/// enough that the other services can still stop within the one limit on stopping.
const LAST_SNAPSHOTS: std::time::Duration =
    std::time::Duration::from_secs(if cfg!(test) { 5 } else { 15 });

/// How many conversations are saved side by side when Sovra closes.
const SAVED_AT_ONCE: usize = 4;

/// Starts the record of a turn (`unfinished`). The turn after an interruption carries
/// over what may have happened.
fn begin_record(events: &Events, start: &unfinished::Start<'_>) {
    if let Some(interrupted) = events.begin_record(start) {
        tracing::info!(
            session = %start.shared.session_id,
            unsure = interrupted.risk() != sovra_core::code::unfinished::Risk::NothingSeen,
            "a turn follows an interrupted one"
        );
    }
}

/// The first request after an interruption: what the agent is told before it, and
/// what it is told of programs the dead run left.
#[derive(Debug, Clone)]
struct AfterInterruption {
    doubt: sovra_core::code::unfinished::Interrupted,
    leftovers: sovra_core::code::unfinished::Leftovers,
    /// The person pressed Carry on rather than writing something.
    carry_on: bool,
}

impl AfterInterruption {
    /// What the agent is sent. `remembers` is whether it still has its own memory of
    /// the interrupted request. In Auto nothing asks, so the agent is not told it will.
    fn prompt(&self, remembers: bool, mode: PermissionMode, request: &str) -> String {
        let asks = mode != PermissionMode::Auto;
        if self.carry_on {
            self.doubt.carry_on_prompt(remembers, asks, &self.leftovers)
        } else {
            self.doubt
                .with_request(remembers, asks, &self.leftovers, request)
        }
    }

    /// Whether every change must ask in this request.
    fn careful(&self, remembers: bool) -> bool {
        self.doubt.risk_for(remembers) != sovra_core::code::unfinished::Risk::NothingSeen
    }

    /// Whether Sovra's own helper still has the interrupted request: its conversation
    /// was saved with all of it.
    fn own_helper_remembers(&self) -> bool {
        matches!(&self.doubt, sovra_core::code::unfinished::Interrupted::Known(record)
            if record.history == sovra_core::code::unfinished::History::Complete)
    }

    /// Whether an engine that did (`reopened`) or did not reopen its conversation
    /// still has the interrupted request.
    fn engine_remembers(&self, reopened: bool) -> bool {
        reopened
            && matches!(&self.doubt, sovra_core::code::unfinished::Interrupted::Known(record)
                if record.history == sovra_core::code::unfinished::History::WithEngine)
    }
}

/// Saves the conversation of a turn that is over, and drops the record of it only once
/// that is done. Returns how the turn ended, with what went wrong saving it.
async fn finish_save(
    events: &Events,
    session_id: &str,
    error: Option<String>,
    stopped: bool,
    save: Result<saving::Save, String>,
) -> Option<String> {
    events.finishing(session_id).await;
    let saved = match save {
        Ok(save) => save.write().await.map(drop),
        Err(message) => Err(message),
    };
    match saved {
        Ok(()) => {
            let outcome = match (&error, stopped) {
                (_, true) => unfinished::Outcome::Stopped,
                (Some(_), false) => unfinished::Outcome::Failed,
                (None, false) => unfinished::Outcome::Done,
            };
            events.turn_over(session_id, outcome).await;
            error
        }
        Err(message) => {
            tracing::warn!(%message, "a finished turn was not saved");
            // The turn is over all the same: it is not offered as cut short.
            events
                .turn_over(session_id, unfinished::Outcome::Unsaved)
                .await;
            Some(match error {
                Some(error) => format!("{error}\n{message}"),
                None => message,
            })
        }
    }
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
        let (background, wakes) = async_channel::unbounded();
        let (reports, reported) = async_channel::unbounded();
        let (installed, installs) = async_channel::unbounded();
        let spawner = handle.clone();
        let task = handle.spawn(async move {
            // Another coding engine searches what Sovra remembers and reaches the other
            // agents through this server; without it the engine still codes.
            let events = Events::from(events);
            let knowledge_server = knowledge::Server::start(
                services.knowledge.clone(),
                events.clone(),
                reports.clone(),
                &spawner,
            )
            .await
            .map_err(|error| tracing::warn!(%error, "engine tool server unavailable"))
            .ok();
            let spawner_records = spawner.spawn(events.clone().keep_records());
            let pages = live_output::Keeper::start(events.pages.clone(), events.clone(), &spawner);
            let (terminal, terminal_news) = terminal_agents::Monitor::new(config.as_ref());
            let mut actor = Actor {
                terminal,
                spawner,
                config,
                services,
                knowledge_server,
                installing: HashSet::new(),
                sign_ins: sign_ins::SignIns::default(),
                installed,
                store: None,
                approvals: None,
                projects: None,
                book: Book::default(),
                worked_save: None,
                records: spawner_records,
                events,
                talk_budget: sovra_core::code::agent_talk::Budget::default(),
                briefed: neighbours::Briefed::default(),
                joined_told: HashSet::new(),
                copies_looked_at: false,
                unsent: unsent::Unsent::default(),
                live: HashMap::new(),
                slash: HashMap::new(),
                integrating: None,
                git: HashMap::new(),
                browse: HashMap::new(),
                slash_runs: HashMap::new(),
                next_request: HashMap::new(),
                carrying: HashSet::new(),
                redo: HashMap::new(),
                attached: HashMap::new(),
                consoles: HashMap::new(),
                terminal_runs: HashMap::new(),
                pages,
                service_prompts: HashMap::new(),
                shell_runs: HashSet::new(),
                reports,
                finished,
                background,
                pending_background: HashSet::new(),
                paused_background: HashSet::new(),
                titled,
                named: HashSet::new(),
                told_unused_settings: false,
                generation: 0,
                serial: Arc::new(AtomicU64::new(1)),
                goals: goal::Work::new(reviewed),
            };
            let mut terminal_tick = tokio::time::interval(std::time::Duration::from_secs(5));
            terminal_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut goal_tick = tokio::time::interval(std::time::Duration::from_secs(1));
            goal_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut save_tick = tokio::time::interval(saving::LOOK);
            save_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let events = actor.events.clone();
            actor.show_unfinished().await;
            loop {
                actor.save_worked().await;
                actor.save_due().await;
                let command = tokio::select! {
                    command = incoming.recv() => match command {
                        Ok(command) => command,
                        Err(_) => break,
                    },
                    _ = terminal_tick.tick() => {
                        actor.scan_terminals(false);
                        continue;
                    }
                    Ok(change) = terminal_news.recv() => {
                        actor.terminal_update(change).await;
                        continue;
                    }
                    Ok(done) = done.recv() => {
                        Box::pin(actor.finished(done)).await;
                        continue;
                    }
                    _ = save_tick.tick(), if actor.turns_to_save() => continue,
                    // Saved at the top of the loop, also while an agent waits.
                    () = events.news() => continue,
                    Ok(session_id) = wakes.recv() => {
                        actor.pending_background.insert(session_id.clone());
                        actor.continue_background(&session_id).await;
                        actor.report_idle(&session_id).await;
                        continue;
                    }
                    Ok(named) = named.recv() => {
                        actor.titled(named).await;
                        continue;
                    }
                    Ok(report) = reported.recv() => {
                        actor.reported(report).await;
                        continue;
                    }
                    Ok(engine) = installs.recv() => {
                        actor.installing.remove(engine);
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
                let refresh = matches!(
                    command,
                    CodeCommand::Load
                        | CodeCommand::ChooseProject { .. }
                        | CodeCommand::RefreshTerminalAgents
                );
                // Terminal keystrokes and resizes can arrive in bursts. Only
                // commands that change which projects are open need a rescan.
                let follow = refresh
                    || matches!(
                        command,
                        CodeCommand::ListProjects
                            | CodeCommand::OpenLinked { .. }
                            | CodeCommand::Open { .. }
                            | CodeCommand::OpenTyped { .. }
                            | CodeCommand::StartAgent(_)
                            | CodeCommand::HideProject { .. }
                            | CodeCommand::ShowAllProjects
                            | CodeCommand::Archive { .. }
                            | CodeCommand::Resume { .. }
                            | CodeCommand::NewWorktree { .. }
                            | CodeCommand::RemoveWorktree { .. }
                    );
                // A start now carries more, which took this future past the size
                // that is kept on the stack.
                Box::pin(actor.dispatch(command)).await;
                if follow {
                    actor.follow_terminal_projects(refresh).await;
                }
            }
            actor.stop_all().await;
            actor.save_worked().await;
            actor.worked_saved().await;
        });
        Self { commands, task }
    }

    /// For a paired phone, whose requests arrive outside the window's commands.
    pub(crate) fn sender(&self) -> Sender<CodeCommand> {
        self.commands.clone()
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
    pending_history: Option<sovra_adk::CodeHistory>,
    /// Another coding engine's running program for this project, once a request
    /// has started it. The request's own task fills this in; choosing another
    /// helper empties it, which stops the program.
    engine: Arc<std::sync::Mutex<Option<Arc<engine::EngineSession>>>>,
    saves: Saves,
    run: Option<Running>,
    idle_reported: bool,
}

impl Live {
    fn engine_session(&self) -> Option<Arc<engine::EngineSession>> {
        self.engine
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// How a conversation is being saved while its agent works.
#[derive(Default)]
struct Saves {
    order: saving::Order,
    /// At most one at a time.
    task:
        Option<tokio::task::JoinHandle<(Result<std::time::Duration, String>, std::time::Duration)>>,
    /// When the last one began in this turn, and how long the last one took.
    last: Option<std::time::Instant>,
    took: std::time::Duration,
}

/// A turn that is over and whose conversation is being saved by the run's task.
struct Ending {
    /// Why it ended, without what saving it has to say.
    error: Option<String>,
    undoable: bool,
    /// It ended because it was stopped.
    stopped: bool,
    /// Stop was pressed meanwhile, so nothing may follow by itself.
    halted: bool,
}

struct Running {
    generation: u64,
    task: tokio::task::JoinHandle<()>,
    /// A manual summary does not extend the preceding turn's file ownership.
    capture_files: bool,
    /// Stop was asked for: `task` now waits for the turn to wind down and takes
    /// its last snapshot, then reports [`Finished`].
    stopping: bool,
    /// What its helper remembered before the turn, for saving during it.
    before: Option<Arc<sovra_adk::CodeHistory>>,
    /// Set once the turn is over: `task` now saves the conversation, then reports
    /// [`Finished`] a second time.
    ending: Option<Ending>,
    /// Commands for this session that arrived while it was stopping or being saved,
    /// in order.
    deferred: Vec<CodeCommand>,
}

impl Running {
    /// On its way out, so commands for the session wait for the end.
    fn settling(&self) -> bool {
        self.stopping || self.ending.is_some()
    }
}

struct Actor {
    terminal: terminal_agents::Monitor,
    /// Turns are owned tasks on the runtime, aborted on Stop and shutdown.
    spawner: tokio::runtime::Handle,
    config: Option<CodeConfig>,
    services: CodeServices,
    /// Open for as long as the actor lives, so engines keep their knowledge.
    knowledge_server: Option<knowledge::Server>,
    /// Engines whose installer is running, so a second press does not start a
    /// second one; each task says here when it has ended.
    installing: HashSet<&'static str>,
    /// Sign-ins under way and helpers that refused real work for want of one.
    sign_ins: sign_ins::SignIns,
    installed: Sender<&'static str>,
    store: Option<Store>,
    approvals: Option<approvals::Approvals>,
    /// Which project Code shows, saved across restarts.
    projects: Option<projects::SavedProjects>,
    book: Book,
    /// Writes when agents last worked, away from the actor.
    worked_save: Option<tokio::task::JoinHandle<Result<(), String>>>,
    /// Writes what each agent is in the middle of.
    records: tokio::task::JoinHandle<()>,
    events: Events,
    /// How much agents wrote to each other since the person last spoke to them.
    talk_budget: sovra_core::code::agent_talk::Budget,
    /// What each agent was last told about the others on its project.
    briefed: neighbours::Briefed,
    /// Which helper was told mid-turn that which agent joined: once each.
    joined_told: HashSet<(String, String)>,
    /// The agents' own copies were looked at for work not yet in their projects.
    copies_looked_at: bool,
    /// A typed message refused before sending, kept as its agent's draft.
    unsent: unsent::Unsent,
    live: HashMap<String, Live>,
    /// Slash commands found for each open session's folder.
    slash: HashMap<String, Vec<sovra_core::code::SlashCommand>>,
    /// At most one git action per session, so two never fight over the index lock.
    git: HashMap<String, GitTask>,
    integrating: Option<integration::Job>,
    /// The Files pane's requests per session, keyed by what they ask for: a newer
    /// request for the same folder, file or search replaces an older still running,
    /// while listings of different folders and reads run side by side, so refreshing
    /// the whole tree after a turn never cancels its own root listing.
    browse: HashMap<(String, BrowseSlot), tokio::task::JoinHandle<()>>,
    /// A slash command whose shell blocks are running, per session, numbered so a
    /// stopped one's late answer is ignored.
    slash_runs: HashMap<String, (u64, tokio::task::JoinHandle<()>)>,
    /// Sessions whose `slash_runs` entry is a `!command` showing as a running turn.
    shell_runs: HashSet<String>,
    /// What a command file chose for the request it sends next (its `agent`,
    /// `model`, `subagent`), per session; taken by that request.
    next_request: HashMap<String, RequestChoice>,
    /// Sessions whose next request is the person's Carry on.
    carrying: HashSet<String>,
    /// What the last "Go back" replaced, per session, until a new request is sent.
    redo: HashMap<String, Redo>,
    /// Pictures and files waiting for each session's next request.
    attached: HashMap<String, Vec<Attached>>,
    /// Open terminals by session, project or sign-in key and terminal number.
    /// Dropping one ends its shell.
    consoles: HashMap<(String, u32), console::Console>,
    /// The programs that run as sessions, each in its session's terminal `AGENT`.
    terminal_runs: HashMap<String, terminal_agent::TerminalRun>,
    /// The page of each session's running project.
    pages: live_output::Keeper,
    /// Each session's service prompts by command name: the service and the prompt.
    service_prompts: HashMap<String, Vec<(String, String, sovra_core::mcp::ServicePrompt)>>,
    reports: Sender<Report>,
    finished: Sender<Finished>,
    background: Sender<String>,
    pending_background: HashSet<String>,
    paused_background: HashSet<String>,
    titled: Sender<Titled>,
    /// Sessions already named from a request this run, so a failed attempt isn't
    /// repeated every turn.
    named: HashSet<String>,
    /// Whether the person's own `OpenCode` file's unused settings were said this run.
    told_unused_settings: bool,
    generation: u64,
    serial: Arc<AtomicU64>,
    goals: goal::Work,
}

impl Drop for Actor {
    /// The task was dropped without its orderly shutdown (which saves each
    /// session): nothing can be awaited here, so only release what it owns.
    fn drop(&mut self) {
        // Each record stays as last written: that is what they are for.
        self.records.abort();
        self.events.records.close();
        if let Some(job) = self.integrating.take() {
            job.task.abort();
        }
        self.goals.stop_all();
        for (_, git) in self.git.drain() {
            git.task.abort();
        }
        for (_, browse) in self.browse.drain() {
            browse.abort();
        }
        for (_, (_, slash)) in self.slash_runs.drain() {
            slash.abort();
        }
        // Every terminal's shell ends with Sovra.
        self.consoles.clear();
        for (_, live) in self.live.drain() {
            live.shared.stop_jobs();
            live.shared.decline_all();
            if let Some(run) = live.run {
                run.task.abort();
            }
            if let Some(save) = live.saves.task {
                save.abort();
            }
        }
    }
}

impl Actor {
    /// Ends this agent's terminals (every terminal for `None`) and says so once
    /// for each, so whoever counts open terminals never keeps one that is gone.
    async fn end_consoles(&mut self, session_id: Option<&str>) {
        let mut ending: Vec<(String, u32)> = self
            .consoles
            .keys()
            .filter(|(id, _)| session_id.is_none_or(|wanted| wanted == id))
            .cloned()
            .collect();
        ending.sort();
        self.terminal_runs
            .retain(|id, _| session_id.is_some_and(|ending| ending != id));
        // All shells can handle their hangups together. Keep the notifications
        // in order even when one process takes longer to exit.
        let closing = ending
            .iter()
            .filter_map(|key| self.consoles.remove(key))
            .map(console::Console::close);
        futures::future::join_all(closing).await;
        for (session_id, console) in ending {
            self.emit(CodeEvent::Console {
                session_id,
                console,
                screen: None,
            })
            .await;
        }
    }

    async fn emit(&self, event: CodeEvent) {
        let _ = self.events.send(Event::Code(event)).await;
    }

    /// Runs one command and shows its error. A command that needs a session's
    /// turn settled waits while that turn is being stopped.
    async fn dispatch(&mut self, command: CodeCommand) {
        if let Some(run) = waits_for_stop(&command)
            .and_then(|session_id| self.live.get_mut(session_id))
            .and_then(|live| live.run.as_mut())
            .filter(|run| run.settling())
        {
            run.deferred.push(command);
            return;
        }
        let draft_session = match &command {
            CodeCommand::SaveDraft { session_id, .. } => Some(session_id.clone()),
            _ => None,
        };
        let listing = matches!(command, CodeCommand::ListProjects);
        // On the heap: what the commands wait for together is too large for the stack.
        if let Err(message) = Box::pin(self.handle(command)).await {
            if listing {
                let result = sovra_core::projects::ProjectEvent::CodingProjects(Err(message));
                let _ = self.events.send(Event::Projects(result)).await;
                return;
            }
            self.emit(match draft_session {
                Some(session_id) => CodeEvent::DraftFailed {
                    session_id,
                    message,
                },
                None => CodeEvent::Error(message),
            })
            .await;
        }
    }

    /// Slow work handed back by its task.
    async fn reported(&mut self, report: Report) {
        match report {
            Report::PageReady {
                session_id,
                number,
                size,
                console,
                ready,
            } => {
                if let Err(message) = self
                    .page_ready(&session_id, number, size, console, ready)
                    .await
                {
                    self.pages.pages().called_off(&session_id, number);
                    self.emit(CodeEvent::Error(message)).await;
                }
            }
            Report::ServicePrompts {
                session_id,
                prompts,
            } => {
                let Some(commands) = self.slash.get_mut(&session_id) else {
                    return;
                };
                commands.retain(|command| {
                    command.source != sovra_core::code::SlashCommandSource::Service
                });
                let mut kept = Vec::new();
                for (service_id, prompt, command) in prompts {
                    if !commands.iter().any(|known| known.name == command.name) {
                        commands.push(command.clone());
                        kept.push((command.name, service_id, prompt));
                    }
                }
                let commands = commands.clone();
                self.service_prompts.insert(session_id.clone(), kept);
                self.emit(CodeEvent::SlashCommandsLoaded {
                    session_id,
                    commands,
                })
                .await;
            }
            Report::Slash {
                session_id,
                generation,
                prompt,
                typed,
            } => {
                if self
                    .slash_runs
                    .get(&session_id)
                    .is_none_or(|(current, _)| *current != generation)
                {
                    return;
                }
                self.slash_runs.remove(&session_id);
                if let Err(message) = self.send_command(session_id, prompt, typed).await {
                    self.emit(CodeEvent::Error(message)).await;
                }
            }
            Report::Shell {
                session_id,
                generation,
                call,
                command,
                output,
            } => {
                if self
                    .slash_runs
                    .get(&session_id)
                    .is_none_or(|(current, _)| *current != generation)
                {
                    return;
                }
                self.slash_runs.remove(&session_id);
                self.shell_runs.remove(&session_id);
                self.shell_finished(&session_id, *call, &command, output)
                    .await;
            }
            Report::WorktreeMade {
                session_id,
                source,
                branch,
                result,
            } => {
                if let Err(message) = self
                    .worktree_made(session_id, *source, &branch, result)
                    .await
                {
                    self.emit(CodeEvent::Error(message)).await;
                }
            }
            Report::AgentCopyMade {
                start,
                alike,
                result,
            } => {
                let title = sovra_core::code::goal::start_title(&start.prompt);
                if let Err(message) = self.agent_copy_made(*start, alike, result).await {
                    self.emit(CodeEvent::AgentNotStarted { title, message })
                        .await;
                }
            }
            Report::TerminalLook { session_id } => self.terminal_look(&session_id).await,
            Report::SignInTerminal {
                engine,
                press,
                program,
                args,
                variables,
                cols,
                rows,
            } => {
                // One the person stopped in the meantime opens nothing.
                if self.sign_ins.current(engine.id, press) {
                    self.sign_in_terminal(engine, press, program, args, variables, cols, rows)
                        .await;
                }
            }
            Report::SignInEnded {
                engine,
                press,
                sign_in,
            } => {
                if self.sign_ins.ended(engine, press, sign_in.is_none()) {
                    self.emit(CodeEvent::EngineSignIn {
                        engine: engine.to_owned(),
                        sign_in,
                    })
                    .await;
                }
            }
            Report::AccountHeard { engine, heard } => {
                let show = match heard {
                    AccountHeard::Looked(sign_in) => self.sign_ins.checked(engine, sign_in),
                    AccountHeard::Request { refused } => self.sign_ins.request(engine, refused),
                };
                if let sign_ins::Show::Stands(sign_in) = show {
                    self.emit(CodeEvent::EngineSignIn {
                        engine: engine.to_owned(),
                        sign_in,
                    })
                    .await;
                }
            }
            Report::AgentCopyRefused { start, answer } => {
                self.agent_copy_refused(*start, answer).await;
            }
            Report::AgentMessage {
                from,
                to,
                message,
                reply,
            } => {
                let _ = reply.send(self.agent_message(&from, &to, &message).await);
            }
            Report::NotesWanted {
                session_id,
                from,
                reply,
            } => {
                let _ = reply.send(self.takes_notes(&session_id, from).await);
            }
            Report::WorktreeRemoved { session_id, result } => {
                let outcome = match result {
                    Ok(()) => self.archive(session_id).await,
                    Err(message) => {
                        self.emit(CodeEvent::GitFailed {
                            session_id,
                            message,
                        })
                        .await;
                        Ok(())
                    }
                };
                if let Err(message) = outcome {
                    self.emit(CodeEvent::Error(message)).await;
                }
            }
        }
    }

    /// Stops a slash command whose shell blocks are still running.
    fn cancel_slash(&mut self, session_id: &str) {
        self.next_request.remove(session_id);
        if let Some((_, task)) = self.slash_runs.remove(session_id) {
            task.abort();
        }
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
        let projects_directory = directory.clone();
        let names_directory = directory.clone();
        let vault = self.services.vault.clone();
        let (store, mut book) =
            tokio::task::spawn_blocking(move || Store::open_with_vault(directory, vault))
                .await
                .map_err(|_| "Could not start Code session storage.")??;
        // Never restore an elevation before the session's real sandbox is active.
        for session in &mut book.sessions {
            session.mode = session.mode.effective(false);
        }
        let mut recovered = false;
        for goal in book.goals.values_mut() {
            if goal.status == sovra_core::code::goal::GoalStatus::Active {
                *goal = goal.pause(sovra_core::code::goal::PAUSED_BY_RESTART);
                recovered = true;
            }
        }
        // Sessions saved before agents had numbers get theirs now, oldest first.
        let numbered = sovra_core::code::board::number_sessions(&mut book.sessions);
        if recovered || numbered {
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
        // So is the project Code opens on: without it Code opens on the latest one.
        let projects =
            tokio::task::spawn_blocking(move || projects::SavedProjects::load(&projects_directory))
                .await
                .map_err(|_| "Could not read saved projects.".to_owned())?;
        match projects {
            Ok(projects) => self.projects = Some(projects),
            Err(message) => {
                tracing::warn!(%message, "saved projects unavailable");
                self.projects = Some(projects::SavedProjects::temporary());
            }
        }
        let names = tokio::task::spawn_blocking(move || {
            terminal_agents::SessionNames::load(&names_directory)
        })
        .await
        .map_err(|_| "Could not read the names of sessions.".to_owned())?;
        self.terminal.names = names.unwrap_or_else(|message| {
            tracing::warn!(%message, "names of sessions unavailable");
            terminal_agents::SessionNames::default()
        });
        self.load_unfinished().await;
        Ok(())
    }

    /// Reads what agents were in the middle of when Sovra last stopped, and brings
    /// their saved conversations up to it. Nothing here stops the sessions from opening.
    async fn load_unfinished(&mut self) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let run = crate::private_storage::random_secret()
            .ok()
            .and_then(|secret| sovra_core::code::unfinished::RunId::new(&secret));
        self.events.records.open(store.clone(), run);
        let reader = store.clone();
        let found = tokio::task::spawn_blocking(move || reader.unfinished())
            .await
            .unwrap_or_default();
        for (id, record) in found {
            // One of an agent this book doesn't know is left where it is.
            let Ok(index) = self.index(&id) else {
                continue;
            };
            match record {
                Ok(record) => {
                    let session = self.book.sessions[index].clone();
                    self.settle_unfinished(&store, session, record).await;
                }
                Err(message) => {
                    tracing::warn!(%message, "a note about unfinished work can't be read");
                    self.events.records.keep_interrupted(&id, Err(message));
                }
            }
        }
    }

    async fn settle_unfinished(
        &self,
        store: &Store,
        session: CodeSessionSummary,
        record: sovra_core::code::unfinished::Unfinished,
    ) {
        let id = session.id.clone();
        let saved = match store.conversation(&session).await {
            Ok(saved) => saved.unwrap_or_else(|| store::Conversation::empty(&session)),
            Err(message) => {
                // Opening the agent says this in full. What is known stays known.
                tracing::warn!(%message, "an interrupted conversation can't be read");
                self.events.records.keep_interrupted(&id, Ok(record));
                return;
            }
        };
        if let Some(mut record) = record.still_holds(saved.turn, saved.transcript.running) {
            let mut conversation = saved;
            let saved = if conversation.rejoin(&record) {
                store.save_conversation(session, conversation).await
            } else {
                Ok(())
            };
            match saved {
                // They are in the conversation now.
                Ok(()) => record.notices.clear(),
                Err(message) => {
                    tracing::warn!(%message, "an interrupted conversation was not brought up to date");
                }
            }
            self.events.records.keep_interrupted(&id, Ok(record));
        }
        self.events.write_record_or_warn(&id).await;
    }

    /// With a window, tells at start which agents were interrupted. Nothing is started,
    /// and without such an agent not even the storage is opened.
    async fn show_unfinished(&mut self) {
        let Some(directory) = self
            .config
            .as_ref()
            .filter(|_| self.services.show_unfinished)
            .map(|config| config.directory.clone())
        else {
            return;
        };
        let any = tokio::task::spawn_blocking(move || store::any_unfinished(&directory)).await;
        if !any.unwrap_or(false) {
            return;
        }
        match self.initialize().await {
            Ok(()) => self.tell_sessions().await,
            Err(message) => {
                tracing::warn!(%message, "interrupted agents are shown once Code is opened");
            }
        }
    }

    /// Changes which project Code shows, saves it and says so. Without saved
    /// projects (a broken file) the choice is only the window's, until a restart.
    async fn change_projects(
        &mut self,
        change: impl FnOnce(&mut sovra_core::code::projects::ProjectChoice) -> bool,
    ) -> Result<(), String> {
        let Some(saved) = self.projects.as_mut() else {
            return Ok(());
        };
        if saved.update(change)? {
            let choice = saved.choice.clone();
            self.emit(CodeEvent::Projects(choice)).await;
        }
        Ok(())
    }

    /// An agent opened: its project is the one in front from now on. Failing to
    /// save that is not a reason to fail opening it.
    async fn follow_project(&mut self, session: &CodeSessionSummary) {
        if let Err(message) = self.change_projects(|choice| choice.follow(session)).await {
            tracing::warn!(%message, "the project in front was not saved");
        }
    }

    async fn tell_sessions(&self) {
        // First, so the agent Code reopens is one of the project in front.
        if let Some(projects) = &self.projects {
            self.emit(CodeEvent::Projects(projects.choice.clone()))
                .await;
        }
        self.emit(CodeEvent::Loaded {
            sessions: self.book.sessions.clone(),
            sandboxed: false,
        })
        .await;
        if !self.book.subagents.is_empty() {
            self.emit(CodeEvent::SubagentCounts(self.book.subagents.clone()))
                .await;
        }
        for session in self.book.goals.keys() {
            self.emit_goal(session).await;
        }
        for (session_id, on) in &self.book.ran_on {
            self.emit(CodeEvent::ModelInUse {
                session_id: session_id.clone(),
                on: on.clone(),
            })
            .await;
        }
        self.tell_marks(&BTreeMap::new()).await;
        for session in self.book.sessions.iter().filter(|known| !known.archived) {
            self.tell_unfinished(&session.id).await;
        }
    }

    async fn tell_unfinished(&self, session_id: &str) {
        if let Some(interrupted) = self.events.records.interrupted(session_id) {
            self.emit(CodeEvent::Unfinished {
                session_id: session_id.to_owned(),
                interrupted: Some(interrupted.clone()),
            })
            .await;
            self.look_for_leftovers(session_id, &interrupted).await;
        }
    }

    /// Looks for programs the interrupted run left going (Linux), and tells.
    async fn look_for_leftovers(
        &self,
        session_id: &str,
        interrupted: &sovra_core::code::unfinished::Interrupted,
    ) -> sovra_core::code::unfinished::Leftovers {
        let (doubt, id, run) = (
            interrupted.clone(),
            session_id.to_owned(),
            self.events.records.run(),
        );
        let found = tokio::task::spawn_blocking(move || leftovers::look(&doubt, &id, run.as_ref()))
            .await
            .unwrap_or(sovra_core::code::unfinished::Leftovers::CannotTell);
        self.emit(CodeEvent::Leftovers {
            session_id: session_id.to_owned(),
            leftovers: found.clone(),
        })
        .await;
        found
    }

    /// What the agent's next request is told when it is the first after an
    /// interruption, left or not.
    async fn after_interruption(&mut self, session_id: &str) -> Option<AfterInterruption> {
        let carry_on = self.carrying.remove(session_id);
        let doubt = self.events.records.doubt(session_id)?;
        let leftovers = self.look_for_leftovers(session_id, &doubt).await;
        Some(AfterInterruption {
            doubt,
            leftovers,
            carry_on,
        })
    }

    /// The person carries on with an interrupted agent: the request goes again with
    /// what may already have happened, and every change asks.
    async fn carry_on(&mut self, session_id: &str) -> Result<(), String> {
        let index = self.index(session_id)?;
        if self.book.sessions[index].archived {
            return Err("Resume this session before carrying on.".into());
        }
        if self
            .live
            .get(session_id)
            .is_some_and(|live| live.run.is_some())
        {
            return Err("The helper is already working.".into());
        }
        let Some(interrupted) = self.events.records.interrupted(session_id) else {
            return Err(
                "There is nothing to carry on here. Write a message to tell the helper what to do next."
                    .into(),
            );
        };
        // A goal paused only because Sovra stopped goes on with the request.
        if let Some(goal) = self.book.goals.get(session_id)
            && goal.status == sovra_core::code::goal::GoalStatus::Paused
            && goal.reason.as_deref() == Some(sovra_core::code::goal::PAUSED_BY_RESTART)
        {
            let resumed = goal.resume()?;
            self.persist_goal(session_id, resumed).await?;
        }
        // The request may be another agent's: what the person named is kept beside it.
        let (request, typed) = match &interrupted {
            sovra_core::code::unfinished::Interrupted::Known(record) => (
                record.request.clone(),
                sovra_core::code::skills::naming(&record.named),
            ),
            sovra_core::code::unfinished::Interrupted::Unreadable(_) => (
                sovra_core::code::unfinished::CARRY_ON.to_owned(),
                String::new(),
            ),
        };
        let meant = match &interrupted {
            sovra_core::code::unfinished::Interrupted::Known(record) => record.queued.clone(),
            sovra_core::code::unfinished::Interrupted::Unreadable(_) => Vec::new(),
        };
        self.carrying.insert(session_id.to_owned());
        let sent = self
            .send_request(
                session_id.to_owned(),
                request,
                Some(sovra_core::code::unfinished::CARRY_ON_SHOWN.to_owned()),
                typed,
                false,
            )
            .await;
        self.carrying.remove(session_id);
        sent?;
        // Messages that waited go as they were meant to, after this request.
        if let Some(live) = self.live.get(session_id)
            && live.shared.with_inbox(|inbox| inbox.release(&meant))
        {
            self.emit(live.shared.inbox_event()).await;
        }
        Ok(())
    }

    /// Stops programs the interrupted run left going, as the person was shown them,
    /// then says what is left and carries on when asked to.
    async fn stop_leftovers(
        &mut self,
        session_id: &str,
        programs: Vec<sovra_core::code::unfinished::EarlierProgram>,
        carry_on: bool,
    ) -> Result<(), String> {
        self.index(session_id)?;
        if programs.len() > sovra_core::code::unfinished::MAX_EARLIER_PROGRAMS {
            return Err("Choose fewer programs to stop.".into());
        }
        let Some(doubt) = self.events.records.doubt(session_id) else {
            return Err("There is nothing left from an earlier run here.".into());
        };
        let run = self.events.records.run();
        let stopped = leftovers::stop(&doubt, session_id, run.as_ref(), programs).await;
        self.look_for_leftovers(session_id, &doubt).await;
        stopped?;
        if carry_on {
            self.carry_on(session_id).await?;
        }
        Ok(())
    }

    /// The person leaves an interrupted agent as it is.
    async fn leave_it(&self, session_id: &str) -> Result<(), String> {
        self.index(session_id)?;
        self.events.records.dismiss(session_id);
        self.events.write_record(session_id).await?;
        self.emit(CodeEvent::Unfinished {
            session_id: session_id.to_owned(),
            interrupted: None,
        })
        .await;
        Ok(())
    }

    /// The person archived the agent or went back to an earlier request, so an
    /// interrupted turn is no longer offered.
    async fn put_behind(&self, session_id: &str) {
        let offered = self.events.records.interrupted(session_id).is_some();
        if let Some(live) = self.live.get(session_id) {
            let turn = *turn::lock(&live.shared.turn);
            self.events.records.put_behind(session_id, turn);
        } else {
            self.events.records.dismiss(session_id);
        }
        self.events.write_record_or_warn(session_id).await;
        if offered {
            self.emit(CodeEvent::Unfinished {
                session_id: session_id.to_owned(),
                interrupted: None,
            })
            .await;
        }
    }

    /// The `commands` of the project's opencode.json files; none when they can't
    /// be read (the request itself reports why).
    async fn configured_commands(
        &self,
        folder: &Path,
        root: &Path,
    ) -> (
        Vec<sovra_core::code::SlashCommand>,
        Vec<sovra_core::code::SuggestedService>,
    ) {
        let loaded = project_config::load(
            folder.to_path_buf(),
            root.to_path_buf(),
            self.config.as_ref().and_then(|c| c.global_config.clone()),
            self.config.as_ref().and_then(|c| c.home.clone()),
            self.config
                .as_ref()
                .map(|c| Arc::clone(&c.variables))
                .unwrap_or_default(),
        )
        .await;
        (loaded.config.commands, loaded.config.mcp_servers)
    }

    /// Asks each connected service this session may use for its prompts, off the
    /// actor (a service can be slow), and adds them as `/<service>:<prompt>`.
    fn list_service_prompts(&self, session_id: &str) {
        let Some(remote) = self.services.remote.as_ref() else {
            return;
        };
        let mut services: Vec<(String, String)> = Vec::new();
        for offer in remote.offers_for(session_id) {
            if !services.iter().any(|(id, _)| *id == offer.service_id) {
                services.push((offer.service_id, offer.service_name));
            }
        }
        if services.is_empty() {
            return;
        }
        let caller = remote.caller();
        let reports = self.reports.clone();
        let session_id = session_id.to_owned();
        drop(self.spawner.spawn(async move {
            let mut prompts = Vec::new();
            for (service_id, service_name) in services {
                let asked = caller.request(sovra_core::mcp::RemoteRequest {
                    service_id: service_id.clone(),
                    session_id: session_id.clone(),
                    request: sovra_core::mcp::ServiceRequest::ListPrompts,
                });
                let Ok(Ok(reply)) = tokio::time::timeout(PROMPT_LIST_DEADLINE, asked).await else {
                    continue;
                };
                for prompt in reply.prompts {
                    let command = sovra_core::code::SlashCommand {
                        name: sovra_core::mcp::prompt_command(&service_name, &prompt.name),
                        description: if prompt.description.is_empty() {
                            format!("A prompt from {service_name}")
                        } else {
                            format!("{} · {service_name}", prompt.description)
                        },
                        agent: None,
                        model: None,
                        subagent: false,
                        template: service_id.clone(),
                        source: sovra_core::code::SlashCommandSource::Service,
                    };
                    prompts.push((service_id.clone(), prompt, command));
                }
            }
            if !prompts.is_empty() {
                let _ = reports
                    .send(Report::ServicePrompts {
                        session_id,
                        prompts,
                    })
                    .await;
            }
        }));
    }

    /// Finds the session's slash commands and tells the tab about them.
    async fn load_slash(&mut self, session: &CodeSessionSummary) {
        let folder = PathBuf::from(&session.folder);
        let root = instructions::project_root(&folder);
        let global = self
            .config
            .as_ref()
            .and_then(|config| config.global_commands.clone());
        let (configured, services) = self.configured_commands(&folder, &root).await;
        self.emit(CodeEvent::SuggestedServices {
            session_id: session.id.clone(),
            services,
        })
        .await;
        let mut commands = slash::discover(folder, root, global).await;
        // `commands` from opencode.json, unless a command file has that name.
        for command in configured {
            if !commands.iter().any(|known| known.name == command.name) {
                commands.push(command);
            }
        }
        self.slash.insert(session.id.clone(), commands.clone());
        self.emit(CodeEvent::SlashCommandsLoaded {
            session_id: session.id.clone(),
            commands,
        })
        .await;
        // The Agent picker's choices come with the other per-project lists.
        if let Err(message) = self.list_agents(session.id.clone()).await {
            tracing::warn!(%message, "agents not listed");
        }
        self.list_service_prompts(&session.id);
    }

    /// Expands a slash command and sends it as the next request.
    /// Its `agent` and `model` apply to that request only, as `OpenCode` runs a
    /// command; `subagent: true` hands the request to that agent (`general` when
    /// it names none). Shell blocks run only
    /// when the session's rules would run them without asking; otherwise their text
    /// stays in the prompt with a note, so nothing runs behind the person's back.
    async fn run_slash(
        &mut self,
        session_id: String,
        name: &str,
        arguments: &str,
    ) -> Result<(), String> {
        // A typed `/name words` is a message: refused before anything in it runs.
        self.can_carry_attachments(&session_id, format!("/{name} {arguments}").trim_end())?;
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
        if command.source == sovra_core::code::SlashCommandSource::Service {
            return self.run_service_prompt(session_id, name, arguments);
        }
        let choice = RequestChoice::for_command(&command);
        let folder = PathBuf::from(&session.folder);
        // The session's live rules (with saved approvals) decide what may run.
        let (_, loaded) = self.configured_instructions(&folder).await?;
        self.live(&session, &loaded.config).await?;
        if self.slash_runs.contains_key(&session_id)
            || self
                .live
                .get(&session_id)
                .is_some_and(|live| live.run.is_some())
        {
            return Err("The helper is still working. Stop it or wait for it to finish.".into());
        }
        if choice == RequestChoice::default() {
            self.next_request.remove(&session_id);
        } else {
            self.next_request.insert(session_id.clone(), choice);
        }
        // Each block: `Ok(command to run)` or `Err(what the prompt says instead)`.
        let mut blocks = Vec::new();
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
            blocks.push(if allowed {
                Ok(block)
            } else {
                Err(format!(
                    "`{block}` (not run: this session asks before such commands)"
                ))
            });
        }
        if !blocks.iter().any(Result::is_ok) {
            let outputs: Vec<String> = blocks.into_iter().filter_map(Result::err).collect();
            let prompt = sovra_core::code::expand(&command.template, arguments, &outputs);
            return self
                .send_command(session_id, prompt, arguments.to_owned())
                .await;
        }
        // The blocks run in a task of their own (each may take half a minute), so
        // Stop, approvals and every other session are served meanwhile.
        self.generation += 1;
        let generation = self.generation;
        let reports = self.reports.clone();
        let (template, arguments, id) =
            (command.template, arguments.to_owned(), session_id.clone());
        let mark = leftovers::mark(self.events.records.run().as_ref(), &session_id);
        let task = self.spawner.spawn(async move {
            let mut outputs = Vec::with_capacity(blocks.len());
            for block in blocks {
                outputs.push(match block {
                    Ok(block) => match slash::run_block(&folder, &block, mark.clone()).await {
                        Ok(output) => output,
                        Err(message) => format!("({message})"),
                    },
                    Err(not_run) => not_run,
                });
            }
            let prompt = sovra_core::code::expand(&template, &arguments, &outputs);
            let _ = reports
                .send(Report::Slash {
                    session_id: id,
                    generation,
                    prompt,
                    typed: arguments,
                })
                .await;
        });
        self.slash_runs.insert(session_id, (generation, task));
        Ok(())
    }

    /// `/<service>:<prompt> words`: the service fills its prompt with the words, and
    /// the text it returns is sent as the next request.
    fn run_service_prompt(
        &mut self,
        session_id: String,
        name: &str,
        arguments: &str,
    ) -> Result<(), String> {
        let (service_id, prompt) = self
            .service_prompts
            .get(&session_id)
            .and_then(|prompts| prompts.iter().find(|(command, _, _)| command == name))
            .map(|(_, service_id, prompt)| (service_id.clone(), prompt.clone()))
            .ok_or_else(|| format!("There is no /{name} command in this project."))?;
        let filled = sovra_core::mcp::prompt_arguments(&prompt, arguments)?;
        let caller = self
            .services
            .remote
            .as_ref()
            .ok_or("Connected services aren't available.")?
            .caller();
        if self.slash_runs.contains_key(&session_id)
            || self
                .live
                .get(&session_id)
                .is_some_and(|live| live.run.is_some())
        {
            return Err("The helper is still working. Stop it or wait for it to finish.".into());
        }
        self.generation += 1;
        let generation = self.generation;
        let reports = self.reports.clone();
        let events = self.events.clone();
        let id = session_id.clone();
        let typed = arguments.to_owned();
        let task = self.spawner.spawn(async move {
            let reply = caller
                .request(sovra_core::mcp::RemoteRequest {
                    service_id,
                    session_id: id.clone(),
                    request: sovra_core::mcp::ServiceRequest::GetPrompt {
                        name: prompt.name.clone(),
                        arguments: filled,
                    },
                })
                .await;
            match reply {
                Ok(reply) if !reply.text.trim().is_empty() => {
                    let _ = reports
                        .send(Report::Slash {
                            session_id: id,
                            generation,
                            prompt: reply.text,
                            typed,
                        })
                        .await;
                }
                Ok(_) => {
                    let _ = events
                        .send(Event::Code(CodeEvent::Error(
                            "The service returned an empty prompt.".to_owned(),
                        )))
                        .await;
                }
                Err(message) => {
                    let _ = events.send(Event::Code(CodeEvent::Error(message))).await;
                }
            }
        });
        self.slash_runs.insert(session_id, (generation, task));
        Ok(())
    }

    fn globals(&self) -> Vec<PathBuf> {
        self.config
            .as_ref()
            .map(|config| config.global_instructions.clone())
            .unwrap_or_default()
    }

    async fn save(&mut self, mut next: Book) -> Result<(), String> {
        let store = self
            .store
            .as_ref()
            .ok_or("Code session storage is unavailable.")?
            .clone();
        self.worked_saved().await;
        self.events
            .with_state(|state| next.subagents.clone_from(&state.subagent_counts));
        store.save(&next).await?;
        self.book = next;
        Ok(())
    }

    /// Keeps when each agent last worked, so the Agents page still knows after a
    /// restart. Failing to is no reason to disturb anyone's work: the agent then says
    /// nothing about the time.
    ///
    /// Written away from the actor, so a slow disk does not hold up an answer.
    async fn save_worked(&mut self) {
        if self
            .worked_save
            .as_ref()
            .is_some_and(|save| !save.is_finished())
        {
            return; // It rings when it is done, and this runs again.
        }
        self.worked_saved().await;
        let mut changed = false;
        for (id, at) in self.events.take_worked() {
            if let Ok(index) = self.index(&id) {
                self.book.sessions[index].last_active = Some(at);
                changed = true;
            }
        }
        if changed && let Some(store) = self.store.clone() {
            self.events
                .with_state(|state| self.book.subagents.clone_from(&state.subagent_counts));
            let (book, events) = (self.book.clone(), self.events.clone());
            self.worked_save = Some(self.spawner.spawn(async move {
                let saved = store.save(&book).await;
                events.ring();
                saved
            }));
        }
    }

    /// Waits for what [`Self::save_worked`] is writing, so two never overlap.
    async fn worked_saved(&mut self) {
        if let Some(save) = self.worked_save.take()
            && let Ok(Err(message)) = save.await
        {
            tracing::warn!(%message, "could not save when an agent last worked");
        }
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
            CodeCommand::ListProjects => self.list_projects().await,
            CodeCommand::OpenLinked { folder, add_to } => self.open_linked(folder, add_to).await?,
            CodeCommand::Load => {
                self.tell_sessions().await;
                self.find_engines();
                self.look_at_copies();
            }
            CodeCommand::ChooseProject { folder } => {
                self.change_projects(|choice| choice.choose(&folder))
                    .await?;
            }
            CodeCommand::HideProject { folder } => {
                self.change_projects(|choice| choice.hide(&folder)).await?;
            }
            CodeCommand::ShowAllProjects => {
                self.change_projects(sovra_core::code::projects::ProjectChoice::show_everything)
                    .await?;
            }
            CodeCommand::OpenTyped { folder } => self.open_typed(folder).await?,
            CodeCommand::CarryOn { session_id } => self.carry_on(&session_id).await?,
            CodeCommand::StopLeftovers {
                session_id,
                programs,
                carry_on,
            } => self.stop_leftovers(&session_id, programs, carry_on).await?,
            CodeCommand::LeaveIt { session_id } => self.leave_it(&session_id).await?,
            CodeCommand::Open { folder } => {
                let folder = self.expand_home(folder);
                // A new project is a folder that doesn't exist yet: make it, don't refuse.
                tokio::fs::create_dir_all(&folder)
                    .await
                    .map_err(|error| format!("Couldn't create the folder {folder}: {error}"))?;
                self.open(folder, None).await?;
            }
            CodeCommand::StartAgent(start) => {
                let title = sovra_core::code::goal::start_title(&start.prompt);
                if let Err(message) = self.start_agent(start, None).await {
                    self.emit(CodeEvent::AgentNotStarted { title, message })
                        .await;
                }
            }
            CodeCommand::SeparateGoal {
                session_id,
                objective,
            } => self.separate_goal(&session_id, &objective).await?,
            CodeCommand::TellAgents {
                session_ids,
                message,
            } => self.tell_agents(&session_ids, message).await?,
            CodeCommand::Seen { session_id } => self.emit(CodeEvent::Seen { session_id }).await,
            CodeCommand::BringIn {
                session_id,
                include,
            } => self.bring_in(session_id, include).await?,
            CodeCommand::FitToProject { session_id } => self.fit_to_project(session_id).await?,
            CodeCommand::SaveProjectChanges {
                session_id,
                files,
                secret,
            } => {
                self.save_project_changes(session_id, files, secret).await?;
            }
            CodeCommand::SuggestFolder { name } => self.suggest_folder(name).await,
            CodeCommand::NewBoardProject {
                model,
                address,
                exact,
            } => {
                self.new_board_project(&model, address, exact).await?;
            }
            CodeCommand::Resume { session_id } => self.resume(&session_id).await?,
            CodeCommand::Peek { session_id } => self.peek(session_id).await?,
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
                let before = self.book.sessions[index].thinking;
                let mut next = self.book.clone();
                next.sessions[index].thinking = level;
                self.save(next).await?;
                self.hold_while_working(
                    &session_id,
                    HeldSetting::Thinking,
                    format!("{level:?}"),
                    sovra_core::code::code_thinking_label(level).to_owned(),
                    Some(format!("{before:?}")),
                )
                .await;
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
                let before = self.book.sessions[index].model.as_ref().map(model_words);
                let mut next = self.book.clone();
                next.sessions[index].model.clone_from(&model);
                self.save(next).await?;
                // Words, never an id; the window names it from the catalog.
                let shown = model.as_ref().map_or_else(
                    || "Same as chat".to_owned(),
                    |key| sovra_core::code::friendly_model_name("", &key.model_id),
                );
                self.hold_while_working(
                    &session_id,
                    HeldSetting::Model,
                    model.as_ref().map(model_words).unwrap_or_default(),
                    shown,
                    Some(before.unwrap_or_default()),
                )
                .await;
                self.emit(CodeEvent::ModelChanged { session_id, model })
                    .await;
            }
            CodeCommand::SetAgent { session_id, agent } => {
                self.set_agent(session_id, agent).await?;
            }
            CodeCommand::ListAgents { session_id } => self.list_agents(session_id).await?,
            CodeCommand::SetEngine { session_id, engine } => {
                self.set_engine(session_id, engine).await?;
            }
            CodeCommand::SetEngineOption {
                session_id,
                option,
                value,
            } => self.set_engine_option(&session_id, option, value)?,
            CodeCommand::FindEngines => self.find_engines(),
            CodeCommand::CheckEngines => self.check_engines(),
            CodeCommand::SignInEngine { engine, cols, rows } => {
                self.sign_in_engine(&engine, cols, rows)?;
            }
            CodeCommand::CancelSignIn { engine } => self.cancel_sign_in(&engine).await?,
            CodeCommand::InstallEngine { engine } => self.install_engine(&engine)?,
            CodeCommand::SaveDraft { session_id, draft } => {
                // The box empties itself on Send; a refused message stays the draft.
                let draft = self.unsent.draft(&session_id, draft);
                if draft.len() > sovra_core::code::MAX_DRAFT_BYTES {
                    return Err("This draft is over 64 KiB. Shorten it to save; your text is still in the editor.".into());
                }
                let index = self.index(&session_id)?;
                let mut next = self.book.clone();
                next.sessions[index].draft.clone_from(&draft);
                self.save(next).await?;
                self.emit(CodeEvent::DraftSaved { session_id, draft }).await;
            }
            // A program keeps its own list of what to do next, so both are typed in.
            CodeCommand::Send { session_id, prompt }
            | CodeCommand::Queue { session_id, prompt }
                if self.is_terminal(&session_id) =>
            {
                if let Err(refusal) = self.tell_terminal(&session_id, &prompt) {
                    self.unsent.refused(&session_id, &prompt);
                    return Err(refusal);
                }
                self.unsent.forget(&session_id);
            }
            CodeCommand::Send { session_id, prompt } => {
                self.can_carry_attachments(&session_id, &prompt)?;
                self.talk_budget.person_spoke(&session_id);
                if let Some(input) = sovra_core::code::goal::slash_input(&prompt) {
                    // The same rule as the goal's own controls: a phone or a typed
                    // message gets the reason, never a goal another tool ignores.
                    self.own_helper_only(&session_id, "Goals work")?;
                    self.goal_command(session_id, input.to_owned()).await?;
                } else if self.busy(&session_id) {
                    self.enqueue(&session_id, &prompt, Delivery::Steer).await?;
                } else {
                    self.send(session_id, prompt).await?;
                }
            }
            CodeCommand::Queue { session_id, prompt } => {
                self.can_carry_attachments(&session_id, &prompt)?;
                self.talk_budget.person_spoke(&session_id);
                if self.busy(&session_id) {
                    self.enqueue(&session_id, &prompt, Delivery::Queue).await?;
                } else {
                    self.send(session_id, prompt).await?;
                }
            }
            CodeCommand::Unqueue { session_id, id } => {
                if let Some(live) = self.live.get(&session_id) {
                    live.shared.with_inbox(|inbox| inbox.remove(id));
                    let event = live.shared.inbox_event();
                    self.emit(event).await;
                }
            }
            CodeCommand::SendQueued { session_id, id } => {
                let busy = self.busy(&session_id);
                let Some(live) = self.live.get(&session_id) else {
                    return Err("Open this session first.".into());
                };
                let now = if busy {
                    live.shared.with_inbox(|inbox| inbox.steer(id));
                    None
                } else {
                    live.shared.with_inbox(|inbox| inbox.take(id))
                };
                let event = live.shared.inbox_event();
                self.emit(event).await;
                if let Some(prompt) = now {
                    self.send_out(session_id, prompt).await?;
                }
            }
            CodeCommand::Goal { session_id, input } => {
                self.own_helper_only(&session_id, "Goals work")?;
                self.goal_command(session_id, input).await?;
            }
            CodeCommand::Stop { session_id } if self.is_terminal(&session_id) => {
                self.interrupt_terminal(&session_id)?;
            }
            CodeCommand::Stop { session_id } => {
                self.paused_background.insert(session_id.clone());
                let paused = self.pause_goal(&session_id, "Stopped by the user").await;
                self.settle_turn(&session_id, None).await;
                // A stopped `!command` ends its turn here; its task is gone.
                if self.shell_runs.remove(&session_id) {
                    self.emit(CodeEvent::TurnEnded {
                        session_id: session_id.clone(),
                        error: Some(sovra_core::code::board::STOPPED.into()),
                        undoable: false,
                    })
                    .await;
                }
                paused?;
            }
            CodeCommand::Shell {
                session_id,
                command,
            } => self.shell(session_id, command).await?,
            CodeCommand::Answer {
                session_id,
                call_id,
                answer,
            } => {
                let edits = answer == CodeAnswer::AllowEdits;
                let always = answer == CodeAnswer::AllowAlways;
                // Answered before the mode changes: the new mode lets other waiting
                // steps run at once, and would take this one from its card too.
                let Some(proposal) = self
                    .live
                    .get(&session_id)
                    .and_then(|live| live.shared.answer(&call_id, answer))
                    .map(|answered| answered.proposal)
                else {
                    return Err("That request is no longer waiting for an answer.".into());
                };
                if edits {
                    let current = self.book.sessions[self.index(&session_id)?].mode;
                    if matches!(current, PermissionMode::Manual | PermissionMode::Plan) {
                        self.set_mode(session_id.clone(), PermissionMode::AcceptEdits)
                            .await?;
                    }
                }
                if always && let Some(target) = proposal {
                    self.save_approval(&session_id, target).await?;
                }
            }
            CodeCommand::Undo { session_id } => {
                self.pause_goal(&session_id, "Paused because you requested undo.")
                    .await?;
                self.forget_redo(&session_id).await;
                self.undo(&session_id).await?;
            }
            CodeCommand::Redo { session_id } => {
                self.pause_goal(&session_id, "Paused because you requested redo.")
                    .await?;
                self.redo(&session_id).await?;
            }
            CodeCommand::Fork { session_id, entry } => self.fork(&session_id, entry).await?,
            CodeCommand::Import { session_id, path } => self.import(&session_id, &path).await?,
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
                self.attachments_fit(&session_id)?;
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
                    String::new(),
                )
                .await?;
            }
            // The search itself follows every command that can change what it finds.
            CodeCommand::RefreshTerminalAgents => self.look_for_sessions_again().await,
            CodeCommand::NameTerminalSession { agent, name } => {
                self.terminal.name_session(&agent, &name)?;
                self.publish_terminals().await;
            }
            CodeCommand::ViewTerminalSession { agent } => {
                self.watch_session(agent.as_deref());
                self.publish_terminals().await;
            }
            CodeCommand::MessageTerminalSession { agent, text } => {
                self.message_session(&agent, text.0)?;
                self.publish_terminals().await;
            }
            #[cfg(target_os = "linux")]
            CodeCommand::TerminalSetup { provider, enable } => {
                self.terminal.configure(provider, enable)?;
            }
            #[cfg(not(target_os = "linux"))]
            CodeCommand::TerminalSetup { .. } => return Err(terminal_agents::NO_HOOKS.into()),
            CodeCommand::TerminalDecision {
                agent,
                request,
                allow,
            } => {
                self.terminal.decide(&agent, &request, allow)?;
                self.publish_terminals().await;
            }
            CodeCommand::Integrate(request) => self.integrate(*request),
            CodeCommand::GitMap { project, request } => self.git_map(project, request),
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
            // Before the command file runs anything of its own.
            CodeCommand::RunSlash { session_id, .. } if self.is_terminal(&session_id) => {
                return Err(terminal_agent::ASK_IN_ITS_SCREEN.into());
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
            CodeCommand::RevertToEntry { session_id, entry } => {
                let turn = self
                    .live
                    .get(&session_id)
                    .and_then(|live| live.shared.turn_at(entry))
                    .ok_or("That message has no saved point to go back to.")?;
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
            CodeCommand::CheckBoardAccess { address } => {
                self.board_access(address, BoardStep::Check).await;
            }
            CodeCommand::TrustBoard {
                address,
                fingerprint,
            } => {
                self.board_access(address, BoardStep::Trust(fingerprint))
                    .await;
            }
            CodeCommand::AddBoardKey { address, password } => {
                self.board_access(address, BoardStep::AddKey(password))
                    .await;
            }
            CodeCommand::Compact { session_id } => {
                self.own_helper_only(&session_id, "Summarising the conversation works")?;
                if self
                    .live
                    .get(&session_id)
                    .is_some_and(|live| live.run.is_some())
                {
                    return Err("Wait for the helper to finish, then try again.".into());
                }
                let session = self.book.sessions[self.index(&session_id)?].clone();
                let (_, loaded) = self
                    .configured_instructions(Path::new(&session.folder))
                    .await?;
                let model = self.session_model(&session, &loaded.config).await?;
                if self.live.get(&session_id).is_some_and(|live| {
                    live.pending_history.is_some()
                        || live.helper.as_ref().is_some_and(|(current, thinking, _)| {
                            *current != model || *thinking != session.thinking
                        })
                }) {
                    let source = self
                        .services
                        .harnesses
                        .as_ref()
                        .ok_or("No AI model is set up yet. Add one in Models.")?;
                    let harness = source.harness(model.clone(), session.thinking).await?;
                    let hooks = retry_hooks(&self.events, &session_id);
                    let live = self
                        .live
                        .get_mut(&session_id)
                        .ok_or("This Code session is unavailable.")?;
                    live.access.set_harness(harness.clone());
                    let mut helper = match &live.helper {
                        Some((_, _, previous)) => previous.with_harness(harness),
                        None => harness.code_helper(&session_id, live.access.clone()),
                    }
                    .with_retries(hooks);
                    if let Some(history) = &live.pending_history {
                        helper = helper.with_history(history.clone()).await?;
                    }
                    live.pending_history = None;
                    live.helper = Some((model, session.thinking, helper));
                }
                let live = self
                    .live
                    .get_mut(&session_id)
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
                let finished = self.finished.clone();
                self.generation += 1;
                let generation = self.generation;
                let _ = events
                    .send(Event::Code(CodeEvent::CompactionStarted {
                        session_id: session_id.clone(),
                    }))
                    .await;
                let task = self.spawner.spawn(async move {
                    let error = match helper.compact().await {
                        Ok(()) => {
                            helper.take_compacted_notice();
                            let _ = events
                                .send(Event::Code(CodeEvent::Notice {
                                    session_id: session_id.clone(),
                                    text: sovra_core::code::compaction::COMPACTED_NOTICE.to_owned(),
                                }))
                                .await;
                            None
                        }
                        Err(message) => Some(message),
                    };
                    let _ = finished
                        .send(Finished {
                            session_id,
                            generation,
                            error,
                        })
                        .await;
                });
                live.run = Some(Running {
                    generation,
                    task,
                    capture_files: false,
                    stopping: false,
                    before: None,
                    ending: None,
                    deferred: Vec::new(),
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
            CodeCommand::ExportConversation { session_id } => {
                self.export_conversation(session_id).await?;
            }
            CodeCommand::ExportJson { session_id } => {
                self.export_json(session_id).await?;
            }
            CodeCommand::Attach {
                session_id,
                attachment,
            } => self.attach(session_id, attachment).await?,
            CodeCommand::ConsoleOpen {
                session_id,
                console,
                cols,
                rows,
            } => {
                let key = (session_id, console);
                let screen = if let Some(open) = self.consoles.get(&key) {
                    open.screen()
                } else if console == sovra_core::code::console::AGENT {
                    // A session's own program: opening it again carries it on.
                    if !self.is_terminal(&key.0) {
                        return Err("This session has no program of its own to run.".into());
                    }
                    return self
                        .run_terminal(&key.0, terminal_agent::Begin::CarryOn, (cols, rows))
                        .await;
                } else {
                    let for_agent = self
                        .consoles
                        .keys()
                        .filter(|(id, number)| {
                            *id == key.0 && *number != sovra_core::code::console::AGENT
                        })
                        .count();
                    sovra_core::code::console::may_open(for_agent, self.consoles.len())?;
                    let folder =
                        if let Some(project) = sovra_core::code::console::project_folder(&key.0) {
                            self.known_project(project)
                                .map(PathBuf::from)
                                .filter(|path| path.is_absolute())
                                .ok_or("Choose a project before opening a terminal.")?
                        } else {
                            PathBuf::from(&self.book.sessions[self.index(&key.0)?].folder)
                        };
                    // Only a session has a page; a project's terminal is nobody's.
                    let listener = sovra_core::code::console::project_folder(&key.0)
                        .is_none()
                        .then(|| self.pages.pages().overhear(&key.0));
                    let open = console::Console::open(
                        folder,
                        cols,
                        rows,
                        key.0.clone(),
                        console,
                        listener,
                        self.events.clone(),
                        &self.spawner,
                    )
                    .await?;
                    let screen = open.screen();
                    self.consoles.insert(key.clone(), open);
                    screen
                };
                self.emit(CodeEvent::Console {
                    session_id: key.0,
                    console,
                    screen: Some(screen),
                })
                .await;
            }
            CodeCommand::ConsoleInput {
                session_id,
                console,
                data,
            } => {
                self.pages.pages().typed(&session_id, console, &data);
                self.consoles
                    .get(&(session_id.clone(), console))
                    .ok_or("Open the terminal first.")?
                    .input(&data)?;
                if console == sovra_core::code::console::AGENT {
                    self.terminal_answered(&session_id);
                }
            }
            CodeCommand::ConsoleResize {
                session_id,
                console,
                cols,
                rows,
            } => {
                let key = (session_id, console);
                if console == sovra_core::code::console::AGENT {
                    self.terminal_resized(&key.0);
                }
                if let Some(open) = self.consoles.get(&key) {
                    open.resize(cols, rows)?;
                    // An idle program need not print anything after a resize.
                    self.emit(CodeEvent::Console {
                        session_id: key.0,
                        console,
                        screen: Some(open.screen()),
                    })
                    .await;
                }
            }
            CodeCommand::ConsoleScroll {
                session_id,
                console,
                lines,
            } => {
                let key = (session_id, console);
                if let Some(open) = self.consoles.get(&key) {
                    let screen = open.scroll(lines);
                    self.emit(CodeEvent::Console {
                        session_id: key.0,
                        console,
                        screen: Some(screen),
                    })
                    .await;
                }
            }
            CodeCommand::ConsoleClose {
                session_id,
                console,
            } => {
                self.pages.pages().closed(&session_id, console);
                if console == sovra_core::code::console::AGENT {
                    self.terminal_closed(&session_id).await;
                }
                // Always acknowledge the request, even if the terminal has closed.
                if let Some(open) = self.consoles.remove(&(session_id.clone(), console)) {
                    open.close().await;
                    // A sign-in closed halfway needs a fresh status check.
                    // One that ended by itself has said so already.
                    if let Some(engine) =
                        sovra_core::code::engine::sign_in_terminal_engine(&session_id)
                        && let Some(press) = self.sign_ins.under_way(engine.id)
                    {
                        self.sign_in_checked(engine, press);
                    }
                }
                self.emit(CodeEvent::Console {
                    session_id,
                    console,
                    screen: None,
                })
                .await;
            }
            CodeCommand::Review { session_id, base } => {
                let folder = PathBuf::from(&self.book.sessions[self.index(&session_id)?].folder);
                let events = self.events.clone();
                // Reading many files takes a moment: off the actor, like git status.
                drop(self.spawner.spawn(async move {
                    let event = match git::review(&folder, base.as_deref()).await {
                        Ok((files, more)) => CodeEvent::Reviewed {
                            session_id,
                            base,
                            files,
                            more,
                        },
                        Err(message) => CodeEvent::GitFailed {
                            session_id,
                            message,
                        },
                    };
                    let _ = events.send(Event::Code(event)).await;
                }));
            }
            CodeCommand::ChooseNext {
                session_id,
                agent,
                model,
            } => {
                self.index(&session_id)?;
                if agent
                    .as_deref()
                    .is_some_and(|id| !sovra_core::code::agent_registry::valid_agent_id(id))
                {
                    return Err("Choose an agent from the list.".into());
                }
                if let Some(reference) = &model {
                    sovra_core::code::variant_thinking(reference)?;
                }
                let choice = RequestChoice {
                    agent,
                    model,
                    handoff: None,
                };
                if choice == RequestChoice::default() {
                    self.next_request.remove(&session_id);
                } else {
                    self.next_request.insert(session_id, choice);
                }
            }
            CodeCommand::Unattach { session_id, id } => {
                if let Some(list) = self.attached.get_mut(&session_id) {
                    list.retain(|attached| attached.item.id != id);
                }
                self.emit_attached(&session_id).await;
            }
            CodeCommand::CloseFile { session_id, path } => {
                self.index(&session_id)?;
                self.emit(CodeEvent::FileClosed { session_id, path }).await;
            }
            CodeCommand::Live(command) => match command {
                LiveCommand::Start {
                    session_id,
                    plan,
                    cols,
                    rows,
                } => self.start_page(session_id, plan, (cols, rows))?,
                LiveCommand::Stop { session_id } => self.stop_page(&session_id).await,
            },
            CodeCommand::Run { session_id } => {
                self.attachments_fit(&session_id)?;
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
                    String::new(),
                )
                .await?;
            }
        }
        Ok(())
    }

    /// Starts a web project after the person read `plan` on the button. It is worked
    /// out again first: nothing is started that was not read.
    fn start_page(
        &mut self,
        session_id: String,
        plan: RunPlan,
        size: (u16, u16),
    ) -> Result<(), String> {
        let session = &self.book.sessions[self.index(&session_id)?];
        if session.archived {
            return Err("Open the project again before running it.".into());
        }
        if session.device.is_some() {
            return Err("This project runs on a board. Ask the helper to run it.".into());
        }
        let folder = session.folder.clone();
        let files = self
            .config
            .as_ref()
            .and_then(|config| config.files.clone())
            .ok_or("Project file access is unavailable. Restart Sovra.")?;
        let pages = self.pages.pages().clone();
        if pages.busy(&session_id) {
            return Ok(());
        }
        let console = pages.ended_console(&session_id);
        let number = pages.begin(&session_id, plan.command());
        let environment = self.reach().environment;
        let reports = self.reports.clone();
        let spawner = self.spawner.clone();
        self.spawner.spawn(async move {
            let root = folder.clone();
            let now = tokio::task::spawn_blocking(move || {
                live_output::plan_of(files.as_ref(), &root)
            })
            .await
            .unwrap_or_default();
            pages.plan(&session_id, now.clone());
            let folder = PathBuf::from(folder);
            let ready = if let Some(now) = now.filter(|now| plan.covers(now)) {
                pages.runs(&session_id, number, now.command());
                match now {
                    RunPlan::Page => live_output::Served::start(&folder, &spawner)
                        .await
                        .map(ReadyPage::Served),
                    RunPlan::Script(script) => {
                        let mut variables = match environment {
                            Some(environment) => environment.variables().await,
                            None => Vec::new(),
                        };
                        // The page opens in Sovra, not in a browser window as well.
                        variables.push(("BROWSER".into(), "none".into()));
                        Ok(ReadyPage::Command {
                            command: script.command,
                            folder,
                            variables,
                        })
                    }
                }
            } else {
                Err("This project has changed since Run was shown. Check what Run starts now, then press it again.".to_owned())
            };
            let _ = reports
                .send(Report::PageReady {
                    session_id,
                    number,
                    size,
                    console,
                    ready,
                })
                .await;
        });
        Ok(())
    }

    /// Puts a web project that is ready to start in a terminal of its session.
    async fn page_ready(
        &mut self,
        session_id: &str,
        number: u64,
        (cols, rows): (u16, u16),
        console: Option<u32>,
        ready: Result<ReadyPage, String>,
    ) -> Result<(), String> {
        let pages = self.pages.pages().clone();
        // Stop, or archiving the session, came first.
        if !pages.wanted(session_id, number) {
            return Ok(());
        }
        let (command, folder, variables) = match ready? {
            ReadyPage::Served(served) => {
                pages.serving(session_id, number, served);
                return Ok(());
            }
            ReadyPage::Command {
                command,
                folder,
                variables,
            } => (command, folder, variables),
        };
        let open: Vec<u32> = self
            .consoles
            .keys()
            .filter(|(id, _)| id == session_id)
            .map(|(_, console)| *console)
            .collect();
        let replaced = console.filter(|console| open.contains(console));
        let console = if let Some(console) = replaced {
            console
        } else {
            sovra_core::code::console::may_open(open.len(), self.consoles.len())?;
            sovra_core::code::console::next_number(open)
        };
        let listener = pages.listen(session_id, number);
        let ended = listener.clone();
        let (program, args) = live_output::shell(&command);
        let opened = console::Console::run(
            console::Program {
                command: program,
                args,
                variables,
                heading: Some(command),
                after: Box::new(move |worked| ended.ended(worked)),
            },
            &folder,
            cols,
            rows,
            session_id.to_owned(),
            console,
            Some(listener),
            self.events.clone(),
            &self.spawner,
        )?;
        pages.in_console(session_id, number, console);
        let screen = opened.screen();
        if let Some(previous) = self
            .consoles
            .insert((session_id.to_owned(), console), opened)
        {
            previous.close().await;
        }
        self.emit(CodeEvent::Console {
            session_id: session_id.to_owned(),
            console,
            screen: Some(screen),
        })
        .await;
        Ok(())
    }

    /// Ends what Run started in a session, with its terminal and everything in it.
    async fn stop_page(&mut self, session_id: &str) {
        let Some(console) = self.pages.pages().stop(session_id) else {
            return;
        };
        if let Some(open) = self.consoles.remove(&(session_id.to_owned(), console)) {
            open.close().await;
        }
        self.emit(CodeEvent::Console {
            session_id: session_id.to_owned(),
            console,
            screen: None,
        })
        .await;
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

    /// Writes the conversation to a new Markdown file in the project and opens it.
    /// An existing file is never replaced: the name gets `-2`, `-3`… instead.
    async fn export_conversation(&self, session_id: String) -> Result<(), String> {
        let session = &self.book.sessions[self.index(&session_id)?];
        let root = session.folder.clone();
        let markdown = sovra_core::code::builtin::transcript_markdown(
            &session.title,
            &self.events.transcript(&session_id, None),
        );
        let base = sovra_core::code::builtin::export_file_name(&session.title);
        let files = self
            .config
            .as_ref()
            .and_then(|config| config.files.clone())
            .ok_or("Project files are unavailable.")?;
        let result = tokio::task::spawn_blocking(move || {
            let stem = base.trim_end_matches(".md").to_owned();
            let mut last = String::from("No free file name for the conversation.");
            for attempt in 1..=9 {
                let name = if attempt == 1 {
                    base.clone()
                } else {
                    format!("{stem}-{attempt}.md")
                };
                match files.write_text_checked(&root, &name, None, &markdown, false) {
                    Ok(_) => return Ok((name, markdown)),
                    Err(error) => last = error.to_string(),
                }
            }
            Err(last)
        })
        .await
        .map_err(|_| "The export stopped unexpectedly.".to_owned())
        .and_then(|result| result);
        self.emit(match result {
            Ok((path, text)) => CodeEvent::FileOpened {
                session_id,
                path,
                text,
            },
            Err(message) => CodeEvent::FileFailed {
                session_id,
                path: String::new(),
                message,
            },
        })
        .await;
        Ok(())
    }

    /// The Terminal and Git tabs can open a project with no sessions. Resolve
    /// their requests to a folder Code knows, never an arbitrary supplied path.
    fn known_project(&self, project: &str) -> Option<String> {
        self.projects
            .iter()
            .flat_map(|saved| saved.choice.chosen.iter().chain(&saved.choice.known))
            .find(|folder| sovra_core::code::projects::same(folder, project))
            .cloned()
            .or_else(|| {
                self.book
                    .sessions
                    .iter()
                    .map(sovra_core::code::board::project_of)
                    .find(|folder| sovra_core::code::projects::same(folder, project))
            })
    }

    /// There is one Git tab. A new request replaces the old one even if the
    /// project changed, and exits with the other folder readers on shutdown.
    fn git_map(&mut self, project: String, request: u64) {
        let key = (String::new(), BrowseSlot::GitMap);
        if let Some(previous) = self.browse.remove(&key) {
            previous.abort();
        }
        let known = self.known_project(&project);
        let checkouts: Vec<_> = self
            .book
            .sessions
            .iter()
            .filter(|session| !session.archived)
            .map(|session| {
                session
                    .worktree_root
                    .as_ref()
                    .unwrap_or(&session.folder)
                    .clone()
            })
            .collect();
        let events = self.events.clone();
        let task = self.spawner.spawn(async move {
            let result = if let Some(known) = known {
                git::overview(Path::new(&known), &checkouts).await
            } else {
                Err("Open the project folder before checking Git.".to_owned())
            };
            let report = sovra_core::code::git_map::Report {
                project,
                request,
                result,
            };
            let _ = events
                .send(Event::Code(CodeEvent::GitMap(Arc::new(report))))
                .await;
        });
        self.browse.insert(key, task);
    }

    /// Answers the Files pane off the runtime thread; only the newest request per
    /// session runs, so quick clicks never queue stale listings.
    fn browse(&mut self, session_id: &str, what: Browse) -> Result<(), String> {
        let session = &self.book.sessions[self.index(session_id)?];
        let root = session.folder.clone();
        // Run asks the helper when a project runs on a board.
        let board = session.device.is_some();
        let pages = self.pages.pages().clone();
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
        // One finished handle per path ever opened would otherwise stay until the
        // session is archived.
        self.browse.retain(|_, task| !task.is_finished());
        let events = self.events.clone();
        let id = session_id.to_owned();
        let task = self.spawner.spawn(async move {
            let path = match &what {
                Browse::Folder(path) | Browse::File(path) => path.clone(),
                Browse::Find(query) => query.clone(),
            };
            let session_id = id.clone();
            let work = tokio::task::spawn_blocking(move || {
                // The project folder's own listing is what the Run button is made from.
                if matches!(&what, Browse::Folder(path) if path.is_empty()) {
                    let plan = (!board).then(|| live_output::plan_of(files.as_ref(), &root));
                    pages.plan(&id, plan.flatten());
                }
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
        self.pages.pages().forget(&session_id);
        self.end_consoles(Some(&session_id)).await;
        self.pause_goal(
            &session_id,
            "The project was archived. Open it and resume the goal to continue.",
        )
        .await?;
        if let Some(live) = self.live.get(&session_id) {
            live.shared.stop_jobs();
        }
        let again = CodeCommand::Archive {
            session_id: session_id.clone(),
        };
        if self.settle_turn(&session_id, Some(again)).await {
            return Ok(());
        }
        // Keep the live history available for retry if storage is unavailable.
        self.persist(&session_id, None).await?;
        self.put_behind(&session_id).await;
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
        // Its number is free for the next agent.
        sovra_core::code::board::number_sessions(&mut next.sessions);
        self.save(next).await?;
        self.briefed.forget(&session_id);
        self.unsent.forget(&session_id);
        self.emit(CodeEvent::Archived { session_id }).await;
        Ok(())
    }

    /// Removes a Sovra-made worktree and archives its session; on refusal (uncommitted
    /// changes) the session stays open and the reason is shown.
    async fn remove_worktree(&mut self, session_id: String) -> Result<(), String> {
        let session = self.book.sessions[self.index(&session_id)?].clone();
        let folder = PathBuf::from(&session.folder);
        if self.git_busy(&session_id) {
            self.emit(CodeEvent::GitFailed {
                session_id,
                message: "Another git action is still running for this session.".into(),
            })
            .await;
            return Ok(());
        }
        // Commands of a running turn may hold files in the folder.
        let again = CodeCommand::RemoveWorktree {
            session_id: session_id.clone(),
        };
        if self.settle_turn(&session_id, Some(again)).await {
            return Ok(());
        }
        if let Some(live) = self.live.get(&session_id) {
            live.shared.cancel_jobs().await;
        }
        // So does a project that Run started there.
        self.stop_page(&session_id).await;
        // git may take minutes on a big tree: it runs in a task of its own and
        // the session is archived when it reports back.
        let reports = self.reports.clone();
        let (id, root) = (session_id.clone(), session.worktree_root);
        let task = self.spawner.spawn(async move {
            let result = git::remove_owned_worktree(&folder, root.as_deref()).await;
            let _ = reports
                .send(Report::WorktreeRemoved {
                    session_id: id,
                    result,
                })
                .await;
        });
        self.git.insert(
            session_id,
            GitTask {
                task,
                refresh: false,
                removing: true,
            },
        );
        Ok(())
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
        if self.integration_busy(session_id) {
            return true;
        }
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
        // An agent in its own copy: whether the project has moved on since, so its
        // card can offer to update the copy.
        let project = sovra_core::code::board::project_of(session);
        let project = (project != session.folder).then(|| PathBuf::from(project));
        let session_id = session_id.to_owned();
        let events = self.events.clone();
        let id = session_id.clone();
        let task = self.spawner.spawn(async move {
            if let Some(project) = &project {
                agents::tell_behind(&events, vec![(id.clone(), folder.clone())], project).await;
            }
            let outcome = match action {
                GitAction::Refresh => Ok(None),
                GitAction::Commit(message) => git::commit(&folder, &message).await.map(Some),
                GitAction::Switch { branch, create } => {
                    git::switch(&folder, &branch, create).await.map(|()| None)
                }
            };
            // Status first: it clears an old failure, which the outcome may then replace.
            let status = git::checkout_status(&folder).await;
            let copy_files = match (&project, &status) {
                (Some(project), Ok(Some(copy))) => {
                    match git::copy_changes(&folder, project, agents::MAX_COPY_FILES, copy).await {
                        Ok(files) => Some(files),
                        Err(error) => {
                            tracing::debug!(%error, "a session's copy could not be read");
                            None
                        }
                    }
                }
                _ => None,
            };
            let mut report = vec![match status {
                Ok(status) => CodeEvent::Git {
                    session_id: id.clone(),
                    status,
                },
                Err(message) => CodeEvent::GitFailed {
                    session_id: id.clone(),
                    message,
                },
            }];
            if let Some(files) = copy_files {
                report.push(CodeEvent::CopyChanges {
                    session_id: id.clone(),
                    files,
                });
            }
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
        self.git.insert(
            session_id,
            GitTask {
                task,
                refresh,
                removing: false,
            },
        );
        true
    }

    /// Creates a branch in a new worktree and opens a session there that starts with
    /// this session's mode and model.
    async fn new_worktree(&mut self, session_id: String, branch: String) -> Result<(), String> {
        if self.book.sessions.len() >= store::MAX_SESSIONS {
            return Err(store::FULL.into());
        }
        let source = self.book.sessions[self.index(&session_id)?].clone();
        if self.git_busy(&session_id) {
            self.emit(CodeEvent::GitFailed {
                session_id,
                message: "Another git action is still running for this session.".into(),
            })
            .await;
            return Ok(());
        }
        let (_, loaded) = self
            .configured_instructions(Path::new(&source.folder))
            .await?;
        let home = self.config.as_ref().and_then(|config| config.home.clone());
        // git writes a whole checkout: it runs in a task of its own and the new
        // session opens when it reports back.
        let reports = self.reports.clone();
        let directory = loaded.config.worktree_directory;
        let id = session_id.clone();
        let task = self.spawner.spawn(async move {
            let result = git::new_worktree_at(
                Path::new(&source.folder),
                &branch,
                directory.as_deref(),
                home.as_deref(),
            )
            .await;
            let _ = reports
                .send(Report::WorktreeMade {
                    session_id: id,
                    source: Box::new(source),
                    branch,
                    result,
                })
                .await;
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

    /// Opens the session for a worktree git just made, or says why there is none.
    async fn worktree_made(
        &mut self,
        session_id: String,
        source: CodeSessionSummary,
        branch: &str,
        result: Result<git::CreatedWorktree, String>,
    ) -> Result<(), String> {
        let created = match result {
            Ok(created) => created,
            Err(message) => {
                self.emit(CodeEvent::GitFailed {
                    session_id,
                    message,
                })
                .await;
                return Ok(());
            }
        };
        let project = Some(sovra_core::code::board::project_of(&source));
        let title = default_session_title(&format!("{} · {}", source.title, branch.trim()));
        let result = self
            .open_session(
                created.folder.to_string_lossy().into_owned(),
                source.device,
                Some(Template {
                    title,
                    mode: source.mode,
                    model: source.model,
                    thinking: None,
                    language: None,
                    worktree_root: Some(created.root.to_string_lossy().into_owned()),
                    project,
                    engine: source.engine,
                    feature: None,
                    surface: sovra_core::code::Surface::Transcript,
                }),
            )
            .await;
        let Err(message) = result else {
            return Ok(());
        };
        // Tidying up is git again; its outcome is said when it is known.
        let events = self.events.clone();
        self.spawner.spawn(async move {
            let cleanup =
                git::remove_owned_worktree(&created.folder, Some(&created.root.to_string_lossy()))
                    .await;
            let text = match cleanup {
                Ok(()) => format!(
                    "The worktree could not be opened: {message} The new worktree was removed; its new branch remains."
                ),
                Err(cleanup) => format!(
                    "The worktree at {} could not be opened: {message} It was preserved because cleanup failed: {cleanup}",
                    created.folder.display()
                ),
            };
            let _ = events.send(Event::Code(CodeEvent::Error(text))).await;
        });
        Ok(())
    }

    async fn set_mode(&mut self, session_id: String, mode: PermissionMode) -> Result<(), String> {
        let index = self.index(&session_id)?;
        let session = &self.book.sessions[index];
        let helper = session
            .engine
            .as_deref()
            .and_then(sovra_core::code::engine::engine);
        if self.busy(&session_id)
            && let Some(engine) = helper
            && !engine.can_change_mode_live(session.mode, mode)
        {
            let current = session.mode;
            self.emit(CodeEvent::ModeChanged {
                session_id,
                mode: current,
            })
            .await;
            return Err(format!(
                "Wait for {} to finish or stop it before switching into or out of Plan only.",
                engine.name
            ));
        }
        let mut next = self.book.clone();
        next.sessions[index].mode = mode;
        self.save(next).await?;
        let mut answered = 0;
        if let Some(live) = self.live.get(&session_id) {
            answered = live.shared.set_mode(mode);
            // Another helper at work hears of it now: its own mode decides whether
            // it asks Sovra at all. One that is not working hears it with its next
            // request.
            if live.run.is_some()
                && helper.is_none_or(|known| known.required_mode(mode).is_none())
                && let Some(engine) = live.engine_session()
            {
                let careful = live.shared.careful();
                self.spawner.spawn(async move {
                    engine.follow_mode(mode, careful).await;
                });
            }
        }
        if answered > 0 {
            // A waiting question never just vanishes: the conversation says why it went.
            self.emit(CodeEvent::Notice {
                session_id: session_id.clone(),
                text: sovra_core::code::plain::allowed_by_mode(mode),
            })
            .await;
        }
        self.emit(CodeEvent::ModeChanged { session_id, mode }).await;
        Ok(())
    }

    /// A typed path may start with `~`; the home folder comes from the composition root.
    /// A folder path the person typed: one full path, and an existing folder. A
    /// missing one is not made here; the page asks first and then sends `Open`.
    async fn open_typed(&mut self, folder: String) -> Result<(), String> {
        let home = self
            .config
            .as_ref()
            .and_then(|config| config.home.as_deref())
            .map(|home| home.to_string_lossy().into_owned());
        if let Some(problem) =
            sovra_core::code::projects::typed_folder_problem(&folder, home.as_deref())
        {
            return Err(problem.to_owned());
        }
        let folder = self.expand_home(folder.trim().to_owned());
        if !Path::new(&folder).is_absolute() {
            return Err("Choose a folder on this computer.".into());
        }
        match tokio::fs::metadata(&folder).await {
            Ok(metadata) if metadata.is_dir() => self.open(folder, None).await,
            Ok(_) => Err(format!(
                "{folder} is a file, not a folder. Type the path of a folder."
            )),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.emit(CodeEvent::FolderMissing { folder }).await;
                Ok(())
            }
            Err(error) => Err(format!("Couldn't open the folder {folder}: {error}")),
        }
    }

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
    async fn live(
        &mut self,
        session: &CodeSessionSummary,
        config: &sovra_core::code::ProjectConfig,
    ) -> Result<&mut Live, String> {
        if !self.live.contains_key(&session.id) {
            let saved = self
                .store
                .as_ref()
                .ok_or("Code session storage is unavailable.")?
                .conversation(session)
                .await?;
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
            shared.set_wake(self.background.clone());
            let formatters = Arc::new(
                formatter::Formatters::new(config.formatter.clone().unwrap_or_default())
                    .with_environment(
                        self.services
                            .commands
                            .as_ref()
                            .map(crate::terminal::CommandHost::environment),
                    ),
            );
            if let Some(approvals) = &self.approvals {
                for rule in approvals.for_project(&session.folder) {
                    shared.approve(rule.target);
                }
            }
            let output = self.config.as_ref().map(|config| {
                Arc::new(tool_output::ToolOutput::new(&config.directory, &session.id))
            });
            if let Some(output) = &output {
                output.clean_up().await;
            }
            let talk = agents::Talk {
                session_id: session.id.clone(),
                events: self.events.clone(),
                reports: self.reports.clone(),
            };
            let access = Arc::new(turn::Access {
                shared: Arc::clone(&shared),
                files,
                commands: self.services.commands.clone(),
                events: self.events.clone(),
                serial: Arc::clone(&self.serial),
                skills: std::sync::Mutex::new(Vec::new()),
                skill_files: self.config.as_ref().and_then(|c| c.skill_files.clone()),
                search: self.services.search.clone(),
                web_enabled: self
                    .services
                    .web_search_enabled
                    .clone()
                    .unwrap_or_else(|| Arc::new(std::sync::atomic::AtomicBool::new(false))),
                formatters,
                web: sovra_adk::HttpWebFetch::new(crate::dns::lookup())
                    .map_err(|error| tracing::warn!(%error, "web fetch unavailable"))
                    .ok()
                    .map(|web| Arc::new(web) as Arc<dyn sovra_adk::WebFetchTransport>),
                output: output.clone(),
                remote: self
                    .services
                    .remote
                    .as_ref()
                    .map(crate::mcp::RemoteTools::caller),
                knowledge: (self.services.knowledge.as_ref()).map(|knowledge| {
                    let folder = sovra_core::code::board::project_of(session);
                    knowledge.for_session(folder, talk.clone())
                }),
                talk: Some(talk),
                spawner: self.spawner.clone(),
                in_background: std::sync::Mutex::new(HashSet::new()),
                agent: None,
                models: self.services.harnesses.clone(),
                harness: std::sync::Mutex::new(None),
            });
            let pending_history = if let Some(mut saved) = saved {
                saved.transcript.recover();
                shared.restore(&saved);
                self.serial
                    .fetch_max(saved.next_call, std::sync::atomic::Ordering::Relaxed);
                self.emit(CodeEvent::ConversationRestored {
                    session_id: session.id.clone(),
                    transcript: saved.transcript,
                })
                .await;
                saved.history
            } else {
                None
            };
            // Until a request ends well after an interruption, every change asks;
            // what the agent remembers is known only when its request starts.
            if let Some(doubt) = self.events.records.doubt(&session.id) {
                shared.set_careful(
                    doubt.risk_for(false) != sovra_core::code::unfinished::Risk::NothingSeen,
                );
            }
            // What waited when Sovra stopped waits again, until the person says so.
            let queued = self.events.records.queued(&session.id);
            if !queued.is_empty() {
                shared.with_inbox(|inbox| inbox.put_back(queued));
                self.emit(shared.inbox_event()).await;
            }
            self.live.insert(
                session.id.clone(),
                Live {
                    shared,
                    access,
                    helper: None,
                    pending_history,
                    engine: Arc::default(),
                    saves: Saves::default(),
                    run: None,
                    idle_reported: true,
                },
            );
        }
        let live = self
            .live
            .get_mut(&session.id)
            .ok_or_else(|| "This Code session is unavailable.".to_owned())?;
        live.shared
            .set_rules(config.permissions.clone(), config.default_agent.clone());
        live.shared.snapshots.store(
            config.snapshots.unwrap_or(true),
            std::sync::atomic::Ordering::Relaxed,
        );
        live.access
            .formatters
            .replace(config.formatter.clone().unwrap_or_default());
        Ok(live)
    }

    /// Runs a `!command` the developer typed, in a task of its own.
    async fn shell(&mut self, session_id: String, command: String) -> Result<(), String> {
        let command = command.trim().to_owned();
        if command.is_empty() {
            return Err("Type a command after the !.".into());
        }
        let index = self.index(&session_id)?;
        let session = self.book.sessions[index].clone();
        if session.archived {
            return Err("Resume this session before running a command.".into());
        }
        let folder = PathBuf::from(&session.folder);
        let (_, loaded) = self.configured_instructions(&folder).await?;
        self.live(&session, &loaded.config).await?;
        if self.busy(&session_id) {
            return Err("The helper is still working. Stop it or wait for it to finish.".into());
        }
        // Typing it is the approval; a deny rule still holds. Auto's catastrophic list
        // guards against an agent's mistakes, not the person's own command.
        let request = sovra_core::code::CodeToolRequest::Command {
            command: command.clone(),
            description: String::new(),
            timeout_secs: 0,
            background: false,
            workdir: String::new(),
        };
        let context = sovra_core::code::CheckContext {
            mode: session.mode,
            sandboxed: false,
            os: sovra_core::terminal::HostOs::current(),
        };
        if let Some(live) = self.live.get(&session_id)
            && request.actions(&session.folder).iter().any(|action| {
                matches!(
                    live.shared.decision(action, context),
                    sovra_core::code::Decision::Deny(
                        sovra_core::code::DenyReason::Rule | sovra_core::code::DenyReason::PlanMode
                    )
                )
            })
        {
            return Err(format!("This project's rules don't allow `{command}`."));
        }
        self.generation += 1;
        let generation = self.generation;
        self.emit(CodeEvent::TurnStarted {
            session_id: session_id.clone(),
            prompt: format!("!{command}"),
        })
        .await;
        let call = sovra_core::code::CodeCall {
            request: None,
            call_id: format!("shell-{generation}"),
            kind: sovra_core::code::CallKind::Command,
            summary: format!("Run {command}"),
            state: sovra_core::code::CallState::Running,
            note: None,
            output: String::new(),
            change: None,
            more_changes: Vec::new(),
        };
        self.emit(CodeEvent::Call {
            session_id: session_id.clone(),
            call: call.clone(),
        })
        .await;
        let reports = self.reports.clone();
        let id = session_id.clone();
        let mark = leftovers::mark(self.events.records.run().as_ref(), &session_id);
        let task = self.spawner.spawn(async move {
            let output = slash::run_block(&folder, &command, mark).await;
            let _ = reports
                .send(Report::Shell {
                    session_id: id,
                    generation,
                    call: Box::new(call),
                    command,
                    output,
                })
                .await;
        });
        self.slash_runs
            .insert(session_id.clone(), (generation, task));
        self.shell_runs.insert(session_id.clone());
        self.save_aside(&session_id).await;
        Ok(())
    }

    /// Shows a `!command`'s output and keeps it for the helper's next request.
    async fn shell_finished(
        &mut self,
        session_id: &str,
        mut call: sovra_core::code::CodeCall,
        command: &str,
        output: Result<String, String>,
    ) {
        let (state, text) = match output {
            Ok(text) => (sovra_core::code::CallState::Done, text),
            Err(message) => (sovra_core::code::CallState::Failed, message),
        };
        call.state = state;
        call.output = sovra_core::code::output_tail(&text);
        self.emit(CodeEvent::Call {
            session_id: session_id.to_owned(),
            call,
        })
        .await;
        if let Some(live) = self.live.get(session_id) {
            live.shared.push_notice(format!(
                "The developer ran `{command}` in the project folder themselves. Output:\n{text}"
            ));
        }
        self.emit(CodeEvent::TurnEnded {
            session_id: session_id.to_owned(),
            error: None,
            undoable: false,
        })
        .await;
        self.save_aside(session_id).await;
    }

    /// Whether the session's helper is working (or about to), so a message waits.
    fn busy(&self, session_id: &str) -> bool {
        self.slash_runs.contains_key(session_id)
            || self
                .live
                .get(session_id)
                .is_some_and(|live| live.run.is_some())
    }

    async fn enqueue(
        &mut self,
        session_id: &str,
        prompt: &str,
        delivery: Delivery,
    ) -> Result<(), String> {
        if prompt.trim().is_empty() {
            return Err("Describe what you'd like the helper to do.".into());
        }
        if prompt.len() > MAX_PROMPT_BYTES {
            return Err("This message is over 64 KiB. Shorten it and send again.".into());
        }
        let live = self
            .live
            .get(session_id)
            .ok_or("Open this session first.")?;
        if live
            .shared
            .with_inbox(|inbox| inbox.push(prompt, delivery))
            .is_none()
        {
            return Err(Self::box_full());
        }
        let event = live.shared.inbox_event();
        self.emit(event).await;
        Ok(())
    }

    /// Whether [`Self::enqueue`] can take one more message for this session. Only the
    /// actor adds to a box, so the answer holds until it adds the next one; changes
    /// that go with a message check this first and make none of them when it cannot.
    fn room_to_wait(&self, session_id: &str) -> Result<(), String> {
        let live = self
            .live
            .get(session_id)
            .ok_or("Open this session first.")?;
        if live
            .shared
            .with_inbox(|inbox| inbox.messages().len() >= sovra_core::code::inbox::MAX_WAITING)
        {
            return Err(Self::box_full());
        }
        Ok(())
    }

    fn box_full() -> String {
        format!(
            "{} messages are already waiting. Remove one or wait for the helper.",
            sovra_core::code::inbox::MAX_WAITING
        )
    }

    /// A turn that was stopped or failed keeps what was typed meanwhile, but a
    /// steered message must not slip into whatever request comes next.
    async fn hold_inbox(&mut self, session_id: &str) {
        if let Some(live) = self.live.get(session_id)
            && live.shared.with_inbox(sovra_core::code::inbox::Inbox::hold)
        {
            let event = live.shared.inbox_event();
            self.emit(event).await;
        }
    }

    /// Sends the oldest waiting message once a turn ended on its own. Returns
    /// whether a new turn started.
    async fn send_waiting(&mut self, session_id: &str) -> bool {
        let Some(live) = self.live.get(session_id) else {
            return false;
        };
        let Some(prompt) = live
            .shared
            .with_inbox(sovra_core::code::inbox::Inbox::take_next)
        else {
            return false;
        };
        self.events.records.sending(session_id, &prompt);
        let event = live.shared.inbox_event();
        self.emit(event).await;
        match self.send_out(session_id.to_owned(), prompt).await {
            Ok(()) => true,
            Err(message) => {
                self.emit(CodeEvent::Error(message)).await;
                false
            }
        }
    }

    /// Sends a message that waited. One from another agent is shown as that agent's
    /// words, not the person's.
    async fn send_out(&mut self, session_id: String, prompt: String) -> Result<(), String> {
        match sovra_core::code::agent_talk::shown(&prompt) {
            Some(shown) => {
                self.send_shown(session_id, prompt, Some(shown), String::new())
                    .await
            }
            None => self.send(session_id, prompt).await,
        }
    }

    /// Sends what the person typed.
    async fn send(&mut self, session_id: String, prompt: String) -> Result<(), String> {
        let typed = prompt.clone();
        self.send_command(session_id, prompt, typed).await
    }

    /// Sends a request the person asked for of which they typed only `typed`: the rest
    /// comes from a command file or a connected service.
    async fn send_command(
        &mut self,
        session_id: String,
        prompt: String,
        typed: String,
    ) -> Result<(), String> {
        if self.slash_runs.contains_key(&session_id)
            || self
                .live
                .get(&session_id)
                .is_some_and(|live| live.run.is_some())
        {
            return Err("The helper is still working. Stop it or wait for it to finish.".into());
        }
        let result = self
            .send_shown(session_id.clone(), prompt, None, typed)
            .await;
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
    /// the request is not the person's words, so it never names the session. `typed` is
    /// what of it the person did type: only that can start a skill kept for them.
    async fn send_shown(
        &mut self,
        session_id: String,
        prompt: String,
        shown: Option<String>,
        typed: String,
    ) -> Result<(), String> {
        // An agent that had not worked since Sovra started is new to the others.
        let known = self
            .events
            .with_board(|board| board.get(&session_id).is_some_and(|card| card.active));
        let id = session_id.clone();
        // Boxed: this sits inside every future that sends a waiting message.
        let result = Box::pin(self.send_request(session_id, prompt, shown, typed, false)).await;
        if result.is_ok() && !known {
            self.note_joined(&id);
        }
        result
    }

    /// The model for the next request: the agent's own `model` when it names one
    /// that a connection in Models serves, then the session's, then the project's.
    /// The text says why an agent's model was passed over.
    async fn request_model(
        &self,
        session: &CodeSessionSummary,
        config: &sovra_core::code::ProjectConfig,
        agent: Option<&sovra_core::code::agent_registry::ResolvedAgent>,
        command_model: Option<&str>,
    ) -> Result<
        (
            Option<ModelKey>,
            Option<String>,
            Option<sovra_core::ai_tiers::ThinkingLevel>,
        ),
        String,
    > {
        let mut passed_over = None;
        let variant =
            |reference: &str| sovra_core::code::variant_thinking(reference).ok().flatten();
        if let Some(reference) = command_model {
            let resolved = match &self.services.harnesses {
                Some(source) => source.configured_code_model(reference.to_owned()).await,
                None => Err("No connection in Models serves it.".to_owned()),
            };
            match resolved {
                Ok(key) => return Ok((Some(key), None, variant(reference))),
                Err(error) => {
                    passed_over = Some(format!(
                        "This command asks for {reference}, which isn't available ({error})."
                    ));
                }
            }
        }
        if let Some((agent, model)) =
            agent.and_then(|agent| agent.model.as_ref().map(|model| (agent, model)))
        {
            let reference = sovra_core::code::agent_registry::model_text(model);
            let resolved = match &self.services.harnesses {
                Some(source) => source.configured_code_model(reference.clone()).await,
                None => Err("No connection in Models serves it.".to_owned()),
            };
            match resolved {
                Ok(key) => return Ok((Some(key), passed_over, variant(&reference))),
                Err(error) => {
                    passed_over.get_or_insert(format!(
                        "The {} agent asks for {reference}, which isn't available ({error}), so this project's model is used.",
                        agent.name
                    ));
                }
            }
        }
        // The project's own `model#variant` applies only while the session follows it.
        let configured = session
            .model
            .is_none()
            .then(|| config.model.as_deref().and_then(variant))
            .flatten();
        Ok((
            self.session_model(session, config).await?,
            passed_over,
            configured,
        ))
    }

    /// Notes which model this request runs on, kept with the sessions (written
    /// with the next save) so its card can name it after a restart. The event
    /// that tells the window goes out once the turn has started.
    fn note_model_in_use(&mut self, session_id: &str, model: Option<&ModelKey>) -> CodeEvent {
        let on = sovra_core::code::RanOn::from_request(model);
        if self.book.ran_on.get(session_id) != Some(&on) {
            self.book.ran_on.insert(session_id.to_owned(), on.clone());
        }
        CodeEvent::ModelInUse {
            session_id: session_id.to_owned(),
            on,
        }
    }

    async fn session_model(
        &self,
        session: &CodeSessionSummary,
        config: &sovra_core::code::ProjectConfig,
    ) -> Result<Option<ModelKey>, String> {
        if let Some(model) = &session.model {
            return Ok(Some(model.clone()));
        }
        let Some(reference) = &config.model else {
            return Ok(None);
        };
        let source = self
            .services
            .harnesses
            .as_ref()
            .ok_or("The configured Code model needs a connection in Models.")?;
        source
            .configured_code_model(reference.clone())
            .await
            .map(Some)
    }

    /// `automatic` continues after background work finished: nobody typed it, so it
    /// neither names the session nor starts a new undo point. `typed`: see
    /// [`Self::send_shown`].
    async fn send_request(
        &mut self,
        session_id: String,
        prompt: String,
        shown: Option<String>,
        typed: String,
        automatic: bool,
    ) -> Result<(), String> {
        if self.integration_busy(&session_id) {
            return Err(
                "Git is updating this project. Wait for it to finish, then send again.".into(),
            );
        }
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
        // Whatever asked for it: a helper in a conversation would work in the same
        // folder as the program, with no page that shows it or stops it.
        if session.surface == sovra_core::code::Surface::Terminal {
            return Err(terminal_agent::ASK_IN_ITS_SCREEN.into());
        }
        let choice = if automatic {
            RequestChoice::default()
        } else {
            self.next_request.remove(&session_id).unwrap_or_default()
        };
        if !automatic {
            // A new request starts a new future: what Go back replaced is gone.
            self.forget_redo(&session_id).await;
        }
        if self
            .live
            .get(&session_id)
            .is_some_and(|live| live.run.is_some())
        {
            return Err("The helper is still working. Stop it or wait for it to finish.".into());
        }
        // Every helper's agent is named from its first request the same way, at
        // once; the name it shows is what Sovra's own helper may better.
        let naming_from = self
            .name_from_request(&session_id, &prompt, shown.as_deref(), automatic)
            .await;
        self.goals.cancel_review(&session_id).await;
        let folder = PathBuf::from(&session.folder);
        let root = {
            let folder = folder.clone();
            tokio::task::spawn_blocking(move || instructions::project_root(&folder))
                .await
                .map_err(|_| "Project discovery stopped unexpectedly.")?
        };
        // These independent reads have a fixed concurrency bound and stay owned
        // by this preparation future. Their results are folded in a stable order.
        let (standing, extra, agents) = tokio::join!(
            instructions::load(session.folder.clone(), self.globals()),
            self.configured_instructions(&folder),
            agent_defs::read(
                self.config.as_ref().and_then(|c| c.agent_files.clone()),
                self.config.as_ref().and_then(|c| c.global_config.clone()),
                root.clone(),
                folder.clone(),
            ),
        );
        let (extra, loaded) = extra?;
        // The config's `skills` folders are known only once it is read.
        let found = skill_files::discover(
            self.config.as_ref().and_then(|c| c.skill_files.clone()),
            skill_files::Places {
                home: self.config.as_ref().and_then(|c| c.home.clone()),
                config: self.config.as_ref().and_then(|c| c.global_config.clone()),
                library: self.config.as_ref().and_then(|c| c.skill_library.clone()),
                extra: loaded.config.skills.clone(),
            },
            root,
            folder.clone(),
            prompt.clone(),
            typed,
        )
        .await;
        // Agent files first, then the config's `agents` entries.
        let mut agents = agents;
        agents.extend(loaded.config.agents.iter().cloned());
        if let Some(chosen) = session
            .engine
            .as_deref()
            .and_then(sovra_core::code::engine::engine)
        {
            // Another engine reads the project's own instruction files itself.
            return self
                .send_engine(
                    session,
                    &loaded.config,
                    chosen,
                    prompt,
                    shown,
                    automatic,
                    naming_from,
                )
                .await;
        }
        let registry = sovra_core::code::agent_registry::AgentRegistry::resolve(agents.clone());
        let session_agent = registry
            .session_agent(
                session.mode,
                choice.agent.as_deref().or(session.agent.as_deref()),
                loaded.config.default_agent.as_deref(),
            )
            .cloned();
        let (model, passed_over, variant) = self
            .request_model(
                &session,
                &loaded.config,
                session_agent.as_ref(),
                choice.model.as_deref(),
            )
            .await?;
        // A `#variant` on the chosen model sets how much it thinks for this request.
        let thinking = variant.unwrap_or(session.thinking);
        let in_use = self.note_model_in_use(&session_id, model.as_ref());
        let compaction = loaded.config.compaction;
        if let Some(text) = passed_over {
            self.emit(CodeEvent::Notice {
                session_id: session_id.clone(),
                text,
            })
            .await;
        }
        self.tell_unused_settings(&session_id, &loaded).await;
        let mut instructions = standing?.files;
        instructions.extend(extra);
        let harnesses = self.services.harnesses.clone();
        if self
            .git
            .get(&session_id)
            .is_some_and(|git| git.removing && !git.task.is_finished())
        {
            return Err("This worktree is being removed.".into());
        }
        // Where snapshots are kept. They are taken inside the turn's own task (a
        // big folder takes a while), never while the actor waits.
        let snapshots = self.config.as_ref().map(|config| config.directory.clone());
        let snapshot_before = !automatic && loaded.config.snapshots != Some(false);
        let live = self.live(&session, &loaded.config).await?;
        live.shared.set_mode(session.mode);
        live.shared
            .set_chosen(choice.agent.clone().or_else(|| session.agent.clone()));
        let helper = match &live.helper {
            Some((current, current_thinking, helper))
                if *current == model && *current_thinking == thinking =>
            {
                helper.clone()
            }
            _ => {
                let harness = match harnesses {
                    Some(source) => source.harness(model.clone(), thinking).await,
                    None => Err("No AI model is set up yet. Add one in Models.".to_owned()),
                };
                let harness = match harness {
                    Ok(harness) => harness,
                    Err(message) => {
                        self.emit(if automatic {
                            CodeEvent::ContinuationStarted {
                                session_id: session_id.clone(),
                            }
                        } else {
                            CodeEvent::TurnStarted {
                                session_id: session_id.clone(),
                                prompt: shown.unwrap_or(prompt),
                            }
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
                let live = self.live(&session, &loaded.config).await?;
                let access = Arc::clone(&live.access) as Arc<dyn sovra_core::code::ProjectAccess>;
                live.access.set_harness(harness.clone());
                let helper = match &live.helper {
                    Some((_, _, previous)) => previous.with_harness(harness),
                    None => harness.code_helper(&session_id, access),
                }
                .with_retries(hooks);
                let helper = match &live.pending_history {
                    Some(history) => helper.with_history(history.clone()).await?,
                    None => helper,
                };
                live.pending_history = None;
                live.helper = Some((model, thinking, helper.clone()));
                helper
            }
        };
        if !automatic {
            self.paused_background.remove(&session_id);
        }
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
        let before = Arc::new(helper.history().await?);
        let rewind =
            (!automatic).then(|| (before.mark(), self.events.transcript(&session_id, None)));
        // Pictures and files attached in the box go with a typed request only. Carry
        // on repeats an earlier request, which they were not attached to: they stay
        // in the box, in sight, for the person's next message. (Another program is
        // never handed them at all; see `send_engine`.)
        let carried = if automatic || self.carrying.contains(&session_id) {
            Vec::new()
        } else {
            self.attached.remove(&session_id).unwrap_or_default()
        };
        let after = self.after_interruption(&session_id).await;
        let others = neighbours::for_helper(self.briefed.next(&self.events, &session_id).as_ref());
        let mut preview = self.turn_preview();
        let live = self.live(&session, &loaded.config).await?;
        // The turn whose "before" picture the task takes; a continuation after
        // background work belongs to the turn already open.
        let mut before_turn = None;
        if let Some((mark, transcript)) = rewind {
            let turn = live.shared.begin_turn();
            live.shared.remember_rewind(mark, &transcript);
            before_turn = snapshot_before.then_some(turn);
        }
        let shared = Arc::clone(&live.shared);
        let folder = session.folder.clone();
        live.shared.set_agent_files(agents);
        // Subagents get the project's instructions, not this agent's own prompt.
        live.shared.set_instructions(instructions.clone());
        if let Some((id, prompt)) = live.shared.agent_prompt() {
            // Project content, like AGENTS.md: it can't grant permissions.
            instructions.push(sovra_core::code::ProjectInstruction {
                path: format!("Agent file for {id}"),
                text: prompt,
            });
        }
        if let Some(output) = &live.access.output {
            output.set_limits(loaded.config.tool_output);
        }
        helper.set_compaction(compaction);
        let skill_guidance = live.access.set_skills(found.skills);
        let mut attached = live.access.attach_mentions(&prompt).await;
        let mut images = Vec::new();
        let mut names = Vec::new();
        for item in carried.iter().cloned() {
            names.push(item.item.name.clone());
            match item.payload {
                Payload::Image(image) => images.push(image),
                Payload::Text(text) => attached.push(sovra_core::code::mention::file_block(
                    &item.item.name,
                    &text,
                )),
            }
        }
        let shown = match sovra_core::code::attach::shown_line(&names) {
            Some(line) => Some(format!(
                "{}\n\n{line}",
                shown.clone().unwrap_or_else(|| prompt.clone())
            )),
            None => shown,
        };
        if let Some(agent) = &choice.handoff {
            attached.push(sovra_core::code::mention::agent_block(agent));
        }
        // Results of background commands that finished since the last turn come first,
        // as OpenCode's `<background-result>` notices do.
        let notices = live.shared.take_notices();
        // This request carries its own note about the other agents.
        live.shared.take_notes();
        let told = match &after {
            Some(after) => {
                let remembers = after.own_helper_remembers();
                live.shared.set_careful(after.careful(remembers));
                after.prompt(remembers, session.mode, &prompt)
            }
            None => prompt.clone(),
        };
        let turn = sovra_adk::CodeTurn {
            goal: active_goal,
            prompt: turn::with_notices(
                // The note about the other agents is made anew for every request,
                // so the record of this one keeps the results alone. It is only
                // text before the request: what the first request after an
                // interruption is told, and that its changes ask, is settled above.
                &neighbours::after(notices.clone(), others),
                skill_files::with_mentioned(
                    &skill_files::with_mentioned(&told, &found.mentioned),
                    &attached,
                ),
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
            agents: live.access.subagent_guidance(),
            max_steps: session_agent.as_ref().and_then(|agent| agent.steps),
            tools_off: false,
            images,
        };
        if !carried.is_empty() {
            let _ = events
                .send(Event::Code(CodeEvent::Attached {
                    session_id: session_id.clone(),
                    items: Vec::new(),
                }))
                .await;
        }
        let started = if automatic {
            CodeEvent::ContinuationStarted {
                session_id: session_id.clone(),
            }
        } else {
            CodeEvent::TurnStarted {
                session_id: session_id.clone(),
                prompt: shown.clone().unwrap_or_else(|| prompt.clone()),
            }
        };
        let asked = prompt;
        begin_record(
            &events,
            &unfinished::Start {
                shared: &shared,
                serial: &live.access.serial,
                request: &asked,
                shown: shown.as_deref(),
                named: &found.named,
                notices: &notices,
                history: sovra_core::code::unfinished::History::BeforeTurn,
                automatic,
            },
        );
        let _ = events.send(Event::Code(started)).await;
        // After it started: a request that never starts ran on nothing.
        let _ = events.send(Event::Code(in_use)).await;
        let task_session = session_id.clone();
        let task = spawner.spawn(async move {
            // On disk before the helper can do anything.
            events.write_record_or_warn(&task_session).await;
            // A whole-folder snapshot before the turn, so "Revert to here" can undo
            // whatever the turn changes, including through commands.
            if let (Some(turn), Some(data)) = (before_turn, &snapshots) {
                match shadow::Shadow::new(data, Path::new(&folder))
                    .snapshot()
                    .await
                {
                    Ok(tree) => shared.record_tree_at(turn, tree),
                    Err(error) => tracing::warn!(%error, "snapshot before turn failed"),
                }
            }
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
                let result = preview::during(
                    &mut preview, &shared, &events, Box::pin(helper.run_turn(&turn, &deltas)),
                ).await;
                deltas.close();
                result
            };
            let (result, ()) = tokio::join!(run, forward);
            let used = helper.turn_usage();
            if used.usage != sovra_core::code::usage::Usage::default() {
                let _ = events
                    .send(Event::Code(CodeEvent::Usage {
                        session_id: task_session.clone(),
                        turn: used,
                    }))
                    .await;
            }
            // Near the context limit: summarise now so the next request has room, as
            // OpenCode compacts at its buffer.
            if result.is_ok()
                && helper.needs_compaction_with(compaction)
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
            if let Some(data) = &snapshots {
                capture_after(&shared, data).await;
                if result.is_ok() && let Some(preview) = &mut preview {
                    preview.after_commands(&shared, &events, data).await;
                }
            }
            let _ = finished
                .send(Finished {
                    session_id: task_session,
                    generation,
                    error: result.err(),
                })
                .await;
        });
        live.run = Some(Running {
            generation,
            task,
            capture_files: true,
            stopping: false,
            before: Some(before),
            ending: None,
            deferred: Vec::new(),
        });
        live.idle_reported = false;
        live.saves.last = None;
        self.events.save_later(&session_id, true);
        // A session Sovra named from this request is named better by the model, as
        // OpenCode names sessions, while the helper works.
        if let Some(from) = naming_from {
            let titled = self.titled.clone();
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

    /// Names a session still called what Sovra called it from its first request
    /// ([`sovra_core::code::board::title_for`]), once this run. Returns the name it
    /// now has, which a better one may replace; `None` when the person named it, or
    /// nobody typed this request.
    async fn name_from_request(
        &mut self,
        session_id: &str,
        prompt: &str,
        shown: Option<&str>,
        automatic: bool,
    ) -> Option<String> {
        if automatic || shown.is_some() {
            return None;
        }
        let index = self.index(session_id).ok()?;
        let session = &self.book.sessions[index];
        if !sovra_core::code::title::named_by_sovra(&session.title, &session.folder, prompt)
            || !self.named.insert(session_id.to_owned())
        {
            return None;
        }
        let title = sovra_core::code::board::title_for(prompt);
        if session.title != title {
            let from = session.title.clone();
            self.titled(Titled {
                session_id: session_id.to_owned(),
                from,
                title: title.clone(),
            })
            .await;
        }
        let index = self.index(session_id).ok()?;
        (self.book.sessions[index].title == title).then_some(title)
    }

    /// Says which `OpenCode` settings Sovra does not use. A project's own file is
    /// about that project, so its conversation says it. The person's own file is the
    /// same for every project, so it is said once a run, beside the helper's
    /// settings under More, never as the first thing in each conversation.
    async fn tell_unused_settings(&mut self, session_id: &str, loaded: &project_config::Loaded) {
        let home = self.config.as_ref().and_then(|config| config.home.clone());
        let (own, project) = loaded.unused_notes(home.as_deref());
        if let Some(text) = project {
            self.emit(CodeEvent::Notice {
                session_id: session_id.to_owned(),
                text,
            })
            .await;
        }
        if let Some(text) = own
            && !self.told_unused_settings
        {
            self.told_unused_settings = true;
            self.emit(CodeEvent::UnusedSettings { text }).await;
        }
    }

    /// Renames a session from its first request, unless it was renamed meanwhile.
    /// Checks a board's SSH sign-in, or adds this computer's key to it with its
    /// password, off the actor; the answer arrives as [`CodeEvent::BoardAccess`].
    async fn board_access(&mut self, address: String, step: BoardStep) {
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
        let pending = match step {
            BoardStep::AddKey(_) => BoardAccess::Adding,
            BoardStep::Check | BoardStep::Trust(_) => BoardAccess::Checking,
        };
        self.emit(CodeEvent::BoardAccess {
            address: address.clone(),
            access: pending,
        })
        .await;
        let events = self.events.clone();
        self.spawner.spawn(async move {
            let access = match step {
                BoardStep::AddKey(password) => board_key::add_key(&home, &address, &password).await,
                BoardStep::Trust(fingerprint) => {
                    board_key::trust(&home, &address, &fingerprint).await
                }
                BoardStep::Check => board_key::check(&home, &address).await,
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

    /// Saves the conversation now. `ending` is told only after, but saved already.
    async fn persist(&self, session_id: &str, ending: Option<&CodeEvent>) -> Result<(), String> {
        if !self.live.contains_key(session_id) {
            return Ok(());
        }
        let mut save = self.save_of(session_id, self.idle_history(session_id))?;
        save.ending = ending.cloned();
        save.write().await.map(drop)
    }

    /// Where the model's own history is while no turn runs.
    fn idle_history(&self, session_id: &str) -> saving::History {
        match self.live.get(session_id) {
            Some(Live {
                helper: Some((_, _, helper)),
                ..
            }) => saving::History::Helper(Box::new(helper.clone())),
            live => saving::History::Kept(
                live.and_then(|live| live.pending_history.clone())
                    .map(Arc::new),
            ),
        }
    }

    /// The next save of a conversation, newer than every one before it.
    fn save_of(&self, session_id: &str, history: saving::History) -> Result<saving::Save, String> {
        let live = self
            .live
            .get(session_id)
            .ok_or("This Code session is unavailable.")?;
        let session = self.book.sessions[self.index(session_id)?].clone();
        let store = self
            .store
            .clone()
            .ok_or("Code session storage is unavailable.")?;
        self.events.saving(session_id);
        Ok(saving::Save::new(
            &live.saves.order,
            store,
            session,
            self.events.clone(),
            Arc::clone(&live.shared),
            Arc::clone(&self.serial),
            history,
        ))
    }

    /// Saves the conversation of an agent that is not in a turn, without waiting.
    async fn save_aside(&mut self, session_id: &str) {
        // Read now: a turn may begin before the save is written.
        let history = match self.idle_history(session_id) {
            saving::History::Helper(helper) => match helper.history().await {
                Ok(history) => Some(Arc::new(history)),
                Err(message) => {
                    tracing::warn!(%message, "a conversation was not saved");
                    return;
                }
            },
            saving::History::Kept(history) => history,
        };
        let Ok(save) = self.save_of(session_id, saving::History::Kept(history)) else {
            return;
        };
        let events = self.events.clone();
        self.spawner.spawn(async move {
            if let Err(message) = save.write().await {
                let _ = events.try_send(Event::Code(CodeEvent::Error(message)));
            }
        });
    }

    /// Whether an agent works whose conversation is saved meanwhile.
    fn turns_to_save(&self) -> bool {
        self.live.values().any(|live| {
            live.run
                .as_ref()
                .is_some_and(|run| run.capture_files && !run.settling())
        })
    }

    /// Saves the conversations of working agents that are due, away from the actor.
    async fn save_due(&mut self) {
        let mut due = Vec::new();
        for (id, live) in &mut self.live {
            if let Some(task) = live.saves.task.take_if(|task| task.is_finished()) {
                match task.await {
                    Ok((Ok(took), _)) => live.saves.took = took,
                    Ok((Err(message), elapsed)) => {
                        // Tried again when it is next due, each time after a longer
                        // wait; the save at the end of the turn says so if that fails
                        // too.
                        tracing::warn!(%message, "a working agent's conversation was not saved");
                        live.saves.took = saving::failed(live.saves.took, elapsed);
                        self.events.save_later(id, false);
                    }
                    Err(error) => tracing::warn!(%error, "a save stopped unexpectedly"),
                }
            }
            let Some(run) = live
                .run
                .as_ref()
                .filter(|run| run.capture_files && !run.settling())
            else {
                continue;
            };
            let Some(soon) = self.events.unsaved(id) else {
                continue;
            };
            if live.saves.task.is_none()
                && live
                    .saves
                    .last
                    .is_none_or(|last| last.elapsed() >= saving::gap(soon, live.saves.took))
            {
                due.push((id.clone(), run.before.clone()));
            }
        }
        for (id, before) in due {
            let Ok(save) = self.save_of(&id, saving::History::Kept(before)) else {
                continue;
            };
            if let Some(live) = self.live.get_mut(&id) {
                live.saves.last = Some(std::time::Instant::now());
                live.saves.task = Some(self.spawner.spawn(save.write_timed()));
            }
        }
    }

    fn can_undo(&self, session_id: &str) -> bool {
        self.live.get(session_id).is_some_and(|live| {
            live.shared.undoable()
                || (live.engine_session().is_some() && live.shared.snapshot_changed())
        })
    }

    /// The turn's own task (or its stop) is done and has taken its last snapshot: the
    /// run now saves the conversation away from the actor and reports [`Finished`]
    /// again. Until then the session is still at work.
    fn begin_ending(&mut self, done: Finished) {
        let undoable = self.can_undo(&done.session_id);
        let save = self
            .save_of(&done.session_id, self.idle_history(&done.session_id))
            .map(|mut save| {
                save.ending = Some(CodeEvent::TurnEnded {
                    session_id: done.session_id.clone(),
                    error: done.error.clone(),
                    undoable,
                });
                save
            });
        let Some(run) = self
            .live
            .get_mut(&done.session_id)
            .and_then(|live| live.run.as_mut())
        else {
            return;
        };
        run.ending = Some(Ending {
            error: done.error.clone(),
            undoable,
            stopped: run.stopping,
            halted: false,
        });
        let (events, finished) = (self.events.clone(), self.finished.clone());
        let stopped = run.stopping;
        run.task = self.spawner.spawn(async move {
            let (session_id, generation) = (done.session_id, done.generation);
            let error = finish_save(&events, &session_id, done.error, stopped, save).await;
            let _ = finished
                .send(Finished {
                    session_id,
                    generation,
                    error,
                })
                .await;
        });
    }

    async fn save_turn_results(&self, session_id: &str) {
        let (Some(library), Some(config), Some(live)) = (
            &self.services.results,
            &self.config,
            self.live.get(session_id),
        ) else {
            return;
        };
        let Some(files) = config.files.clone() else {
            return;
        };
        let root = live.shared.root.clone();
        let mut paths = preview::changed_paths(&live.shared, &config.directory).await;
        if paths.is_empty() {
            return;
        }
        let previous = library.site_paths(session_id).await;
        if paths.iter().any(|path| {
            previous.contains(path)
                || (previous.contains("index.html")
                    && Path::new(path).extension().is_some_and(|ext| {
                        ["css", "js", "mjs"]
                            .iter()
                            .any(|suffix| ext.eq_ignore_ascii_case(suffix))
                    }))
        }) {
            paths.extend(previous);
        }
        paths.sort();
        paths.dedup();
        let packaged = tokio::task::spawn_blocking(move || {
            let mut workspace = sovra_core::CodeWorkspace::default();
            for path in paths {
                if sovra_core::code::is_hidden(&path)
                    || !matches!(
                        Path::new(&path)
                            .extension()
                            .and_then(|ext| ext.to_str())
                            .map(str::to_ascii_lowercase)
                            .as_deref(),
                        Some(
                            "html"
                                | "htm"
                                | "css"
                                | "js"
                                | "mjs"
                                | "svg"
                                | "md"
                                | "csv"
                                | "txt"
                                | "json"
                                | "py"
                                | "rs"
                                | "mmd"
                                | "jsx"
                                | "tsx"
                                | "ts"
                        )
                    )
                {
                    continue;
                }
                if let Ok(text) = files.read_text(&root, &path) {
                    workspace.write(&path, &text)?;
                }
            }
            if workspace.is_empty() {
                Ok(Vec::new())
            } else {
                let paths = workspace.list();
                let title = match paths.as_slice() {
                    [path] => path.as_str(),
                    _ => "Project result",
                };
                sovra_core::package_code(&workspace, title)
            }
        })
        .await;
        let results = match packaged {
            Ok(Ok(results)) => results,
            Ok(Err(error)) => {
                self.emit(CodeEvent::Notice {
                    session_id: session_id.into(),
                    text: format!("Your files are in the project. The phone preview couldn't be prepared. {error}"),
                }).await;
                return;
            }
            Err(error) => {
                tracing::warn!(%error, "Code result collection was interrupted");
                return;
            }
        };
        // The main page should be the first result a phone offers.
        for result in results.into_iter().rev() {
            let draft = sovra_core::artifacts::ArtifactDraft {
                title: result.title,
                kind: result.kind,
                language: result.language,
                content: result.content,
                source: sovra_core::artifacts::ArtifactSource {
                    session_id: session_id.into(),
                    author: "Sovra".into(),
                    from_group: (self.book.notes_from.get(session_id)).map(|from| Box::new(*from)),
                    ..Default::default()
                },
            };
            if let Err(error) = library.save_code_result(draft).await {
                tracing::warn!(%error, "could not save a Code result for the paired phone");
                self.emit(CodeEvent::Notice {
                    session_id: session_id.into(),
                    text: "Your files are in the project. Sovra couldn't save a copy to open from your phone.".into(),
                }).await;
                break;
            }
        }
    }

    async fn finished(&mut self, done: Finished) {
        let Some(live) = self.live.get_mut(&done.session_id) else {
            return;
        };
        let Some(run) = live.run.take_if(|run| run.generation == done.generation) else {
            return;
        };
        let Some(ending) = run.ending else {
            let results = done.error.is_none() && run.capture_files && !run.stopping;
            live.run = Some(run);
            if results {
                self.save_turn_results(&done.session_id).await;
            }
            self.begin_ending(done);
            return;
        };
        self.emit(CodeEvent::TurnEnded {
            session_id: done.session_id.clone(),
            error: done.error,
            undoable: ending.undoable,
        })
        .await;
        // Sovra's own helper reads its model and thinking at its next request.
        let applied = self
            .live
            .get(&done.session_id)
            .and_then(|live| live.shared.own_helper_held_applied());
        if let Some(held) = applied {
            self.emit(CodeEvent::ChoicesHeld {
                session_id: done.session_id.clone(),
                held,
            })
            .await;
        }
        if ending.error.is_some() || ending.halted {
            self.hold_inbox(&done.session_id).await;
        }
        if ending.error.is_some() {
            // The note that went with this request may not have arrived.
            self.briefed.again(&done.session_id);
        }
        if !ending.stopped {
            self.after_turn(&done.session_id, &ending).await;
        }
        // What was asked of this session while it stopped or was saved, in order.
        for command in run.deferred {
            Box::pin(self.dispatch(command)).await;
        }
    }

    /// What follows a turn that ended by itself.
    async fn after_turn(&mut self, session_id: &str, ending: &Ending) {
        self.start_git(session_id, GitAction::Refresh);
        if ending.halted {
            self.report_idle(session_id).await;
            return;
        }
        // What was queued meanwhile goes first; the goal and background results
        // carry on after it.
        if ending.error.is_none() && self.send_waiting(session_id).await {
            return;
        }
        if let Err(message) = self
            .goal_after_turn(session_id, ending.error.as_deref())
            .await
        {
            self.emit(CodeEvent::Error(message)).await;
        }
        self.continue_background(session_id).await;
        self.report_idle(session_id).await;
    }

    async fn report_idle(&mut self, session_id: &str) {
        if let Some(live) = self.live.get_mut(session_id)
            && !live.idle_reported
            && live.run.is_none()
            && live.shared.running_jobs() == 0
            && !live.shared.has_notices()
        {
            live.idle_reported = true;
            self.emit(CodeEvent::SessionIdle {
                session_id: session_id.to_owned(),
            })
            .await;
        }
    }

    /// A result waits behind active work. Stop suppresses automatic continuation,
    /// while keeping the result available to the next explicit request.
    async fn continue_background(&mut self, session_id: &str) {
        if !self.pending_background.contains(session_id) {
            return;
        }
        let Some(live) = self.live.get(session_id) else {
            self.pending_background.remove(session_id);
            return;
        };
        if live.run.is_some() {
            return;
        }
        if !live.shared.has_notices() {
            self.pending_background.remove(session_id);
            return;
        }
        // The results are kept whether or not a turn can start with them.
        self.save_aside(session_id).await;
        if self.paused_background.contains(session_id) {
            return;
        }
        self.pending_background.remove(session_id);
        if let Err(message) = self
            .send_request(
                session_id.to_owned(),
                "Continue the current task using the completed background command results.".into(),
                None,
                String::new(),
                true,
            )
            .await
        {
            self.emit(CodeEvent::Error(format!(
                "Could not continue after background work: {message}"
            )))
            .await;
        }
    }

    /// Stops the session's turn without holding up the actor: the turn is
    /// cancelled here, and a task of its own waits for it to wind down, takes the
    /// last snapshot and reports [`Finished`], which saves the conversation and
    /// says the turn ended. Returns whether a turn is (now) stopping; `false`
    /// means there was none.
    fn begin_stop(&mut self, session_id: &str, notice: &str) -> bool {
        self.cancel_slash(session_id);
        let Some(live) = self.live.get_mut(session_id) else {
            return false;
        };
        live.shared.decline_all();
        let Some(run) = live.run.take() else {
            return false;
        };
        if run.settling() {
            // It is over already; what is being saved is let finish.
            live.run = Some(Running {
                ending: run.ending.map(|ending| Ending {
                    halted: true,
                    ..ending
                }),
                ..run
            });
            return true;
        }
        self.events.records.stopped(session_id);
        run.task.abort();
        self.generation += 1;
        let generation = self.generation;
        let shared = Arc::clone(&live.shared);
        let data = self
            .config
            .as_ref()
            .filter(|_| run.capture_files)
            .map(|config| config.directory.clone());
        let finished = self.finished.clone();
        let (turn, id, notice) = (run.task, session_id.to_owned(), notice.to_owned());
        let task = self.spawner.spawn(async move {
            // Wait for cancellation before snapshotting SDK messages and file
            // checkpoints: nothing of the turn writes after this.
            let _ = turn.await;
            if let Some(data) = &data {
                capture_after(&shared, data).await;
            }
            let _ = finished
                .send(Finished {
                    session_id: id,
                    generation,
                    error: Some(notice),
                })
                .await;
        });
        live.run = Some(Running {
            generation,
            task,
            capture_files: run.capture_files,
            stopping: true,
            before: None,
            ending: None,
            deferred: Vec::new(),
        });
        true
    }

    /// Stops the session's turn, or saves it when none runs. A command that must
    /// follow the stop is put behind it and `true` is returned: it runs again,
    /// in order, once the turn has ended.
    async fn settle_turn(&mut self, session_id: &str, after: Option<CodeCommand>) -> bool {
        if self.begin_stop(session_id, sovra_core::code::board::STOPPED) {
            if let Some(after) = after
                && let Some(run) = self
                    .live
                    .get_mut(session_id)
                    .and_then(|live| live.run.as_mut())
            {
                run.deferred.push(after);
            }
            return true;
        }
        if let Err(message) = self.persist(session_id, None).await {
            self.emit(CodeEvent::Error(message)).await;
        }
        false
    }

    /// Shutdown only: waits for the turn that [`Self::stop_all`] has cancelled, saves
    /// the conversation and says the turn ended.
    async fn stop_turn(&self, session_id: String, run: Option<Running>) {
        // First, so that closing takes nothing from it even if it runs out of time.
        self.events.write_record_or_warn(&session_id).await;
        let Some(run) = run else {
            match self.persist(&session_id, None).await {
                // Its helper remembers whatever the last turn did.
                Ok(()) => self.events.remembered(&session_id).await,
                Err(message) => self.emit(CodeEvent::Error(message)).await,
            }
            return;
        };
        let _ = run.task.await;
        if let Some(ending) = run.ending {
            // Its task has saved it, or said in the log why not.
            self.emit(CodeEvent::TurnEnded {
                session_id,
                error: ending.error,
                undoable: ending.undoable,
            })
            .await;
            return;
        }
        let undoable = self.can_undo(&session_id);
        let ended = |error| CodeEvent::TurnEnded {
            session_id: session_id.clone(),
            error: Some(error),
            undoable,
        };
        let notice = sovra_core::code::board::STOPPED_BY_CLOSING.to_owned();
        let event = match self
            .persist(&session_id, Some(&ended(notice.clone())))
            .await
        {
            Ok(()) if run.stopping => {
                self.events
                    .turn_over(&session_id, unfinished::Outcome::Stopped)
                    .await;
                ended(notice)
            }
            Ok(()) => {
                self.events.remembered(&session_id).await;
                ended(notice)
            }
            Err(message) => ended(format!("{notice}\n{message}")),
        };
        self.emit(event).await;
    }

    async fn stop_all(&mut self) {
        if let Some(job) = self.integrating.take() {
            if !job.writing {
                job.task.abort();
            }
            let _ = job.task.await;
        }
        self.end_consoles(None).await;
        self.goals.stop_all();
        for (_, git) in self.git.drain() {
            git.task.abort();
        }
        for (_, browse) in self.browse.drain() {
            browse.abort();
        }
        for (_, (_, slash)) in self.slash_runs.drain() {
            slash.abort();
        }
        // Stopping has a limit, so in this order: every agent stops, every conversation
        // is saved, and the time left goes to the snapshots "Revert to here" uses.
        // What each was doing is noted before it is stopped, so it can be carried on.
        let mut ending = Vec::new();
        let mut without_snapshot = Vec::new();
        for (id, live) in &mut self.live {
            let run = live.run.take();
            if run.as_ref().is_none_or(|run| !run.settling()) {
                self.events.close_record(id);
            }
            live.shared.stop_jobs();
            live.shared.decline_all();
            if let Some(run) = run.as_ref().filter(|run| run.ending.is_none()) {
                run.task.abort();
                if run.capture_files {
                    without_snapshot.push(id.clone());
                }
            }
            ending.push((id.clone(), run));
        }
        // Agents that were working first, a few at a time.
        ending.sort_by_key(|(_, run)| run.is_none());
        futures::StreamExt::for_each_concurrent(
            futures::stream::iter(ending),
            SAVED_AT_ONCE,
            |(id, run)| self.stop_turn(id, run),
        )
        .await;
        let snapshots = async {
            for session in without_snapshot {
                if let (Some(live), Some(config)) = (self.live.get(&session), &self.config) {
                    capture_after(&live.shared, &config.directory).await;
                    if let Err(message) = self.persist(&session, None).await {
                        tracing::warn!(%message, "the last snapshot was not saved");
                    }
                }
            }
        };
        if tokio::time::timeout(LAST_SNAPSHOTS, snapshots)
            .await
            .is_err()
        {
            tracing::warn!("closing without the last snapshot of every folder");
        }
    }

    /// Restores only the recorded turn spans after stopping owned background work.
    async fn revert_to(&mut self, session_id: &str, turn: u32) -> Result<(), String> {
        let session = self.book.sessions[self.index(session_id)?].clone();
        let live = self
            .live
            .get(session_id)
            .ok_or("There's nothing to revert in this session yet.")?;
        if live.run.is_some() {
            return Err("Stop the helper before reverting.".into());
        }
        self.paused_background.insert(session_id.to_owned());
        live.shared.cancel_jobs().await;
        let spans = live.shared.restore_spans(turn)?;
        let point = live.shared.rewind_point(turn).ok_or(
            "That older request has no saved conversation boundary. Its files were preserved.",
        )?;
        let original_transcript = self.events.transcript(session_id, None);
        let transcript = original_transcript.rewound(point.cursor, point.todos.clone())?;
        let original_history = match &live.helper {
            Some((_, _, helper)) => helper.history().await?,
            None => live
                .pending_history
                .clone()
                .ok_or("The saved model history is unavailable.")?,
        };
        let original = live
            .shared
            .saved(Some(original_history.clone()), original_transcript);
        let original_helper = live.helper.clone();
        let original_pending = live.pending_history.clone();
        let history = original_history.rewound(&point.history)?;
        // Construct a fresh helper before touching files; a restore failure cannot
        // leave the original model service partly truncated.
        let helper = match &live.helper {
            Some((model, thinking, helper)) => Some((
                model.clone(),
                *thinking,
                helper.clone().with_history(history.clone()).await?,
            )),
            None => None,
        };
        let data = self
            .config
            .as_ref()
            .map(|config| config.directory.clone())
            .ok_or("Snapshots are unavailable.")?;
        let shadow = shadow::Shadow::new(&data, Path::new(&session.folder));
        let restored = shadow.restore_spans(&spans).await?;
        live.shared.finish_rewind(&point);
        let live = self
            .live
            .get_mut(session_id)
            .ok_or("The session closed during revert.")?;
        live.pending_history = helper.is_none().then_some(history);
        live.helper = helper;
        let restored_conversation = CodeEvent::ConversationRestored {
            session_id: session_id.to_owned(),
            transcript,
        };
        if let Err(message) = self.persist(session_id, Some(&restored_conversation)).await {
            let reverse = spans
                .into_iter()
                .rev()
                .map(|(before, after)| (after, before))
                .collect::<Vec<_>>();
            let rollback = shadow.restore_spans(&reverse).await;
            if let Some(live) = self.live.get_mut(session_id) {
                live.shared.restore(&original);
                live.helper = original_helper;
                live.pending_history = original_pending;
            }
            // A directory fsync can fail after the atomic rename succeeded, so
            // also restore the durable conversation instead of assuming it stayed old.
            let storage = self.persist(session_id, None).await;
            if let Err(storage) = storage {
                return Err(format!(
                    "The rewind could not be saved: {message} The previous conversation was restored in memory, but its saved file could not be confirmed: {storage}. File recovery: {}",
                    match rollback {
                        Ok(_) => "restored the previous files".to_owned(),
                        Err(error) => error,
                    }
                ));
            }
            return Err(match rollback {
                Ok(_) => format!(
                    "The rewind could not be saved; the previous files and conversation were restored. {message}"
                ),
                Err(error) => format!(
                    "The rewind could not be saved: {message} The conversation was preserved, but restoring the previous files failed: {error}"
                ),
            });
        }
        self.put_behind(session_id).await;
        self.pending_background.remove(session_id);
        self.redo
            .insert(session_id.to_owned(), Redo { original, spans });
        self.emit(restored_conversation).await;
        self.emit(CodeEvent::Undone {
            session_id: session_id.to_owned(),
            files: restored.len(),
        })
        .await;
        self.emit(CodeEvent::RedoAvailable {
            session_id: session_id.to_owned(),
            available: true,
        })
        .await;
        Ok(())
    }

    /// Reads a picked file or takes a pasted picture for the next request.
    async fn attach(
        &mut self,
        session_id: String,
        attachment: sovra_core::code::attach::CodeAttachment,
    ) -> Result<(), String> {
        use sovra_core::code::attach::{self, CodeAttachment};
        self.index(&session_id)?;
        let already = self.attached.get(&session_id).map_or(0, Vec::len);
        let (name, payload) = match attachment {
            CodeAttachment::Image {
                name,
                mime_type,
                data,
            } => {
                attach::check(already, true, data.len(), &name)?;
                if !mime_type.starts_with("image/") {
                    return Err("Only pictures can be pasted as attachments.".into());
                }
                (
                    name,
                    Payload::Image(sovra_core::code::MediaImage { mime_type, data }),
                )
            }
            CodeAttachment::File { path } => {
                tokio::task::spawn_blocking(move || read_attachment(&path, already))
                    .await
                    .map_err(|_| "Reading the file stopped unexpectedly.".to_owned())??
            }
        };
        let bytes = match &payload {
            Payload::Image(image) => image.data.len(),
            Payload::Text(text) => text.len(),
        };
        let id = self
            .serial
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let item = attach::AttachedItem {
            id,
            name,
            picture: matches!(payload, Payload::Image(_)),
            bytes,
        };
        self.attached
            .entry(session_id.clone())
            .or_default()
            .push(Attached { item, payload });
        self.emit_attached(&session_id).await;
        Ok(())
    }

    /// Refuses a typed message whose pictures or files cannot be passed on to the
    /// agent's helper, before anything is sent or queued. The attachments stay
    /// attached and the words are kept as the draft: nothing is dropped unseen.
    fn can_carry_attachments(&mut self, session_id: &str, prompt: &str) -> Result<(), String> {
        if let Err(refusal) = self.attachments_fit(session_id) {
            self.unsent.refused(session_id, prompt);
            return Err(refusal);
        }
        self.unsent.forget(session_id);
        Ok(())
    }

    /// Whether what is attached in the box can go to the agent's helper with the
    /// next request. Asked alone for a request of Sovra's own (Run, Deploy), which
    /// has no typed words to keep.
    fn attachments_fit(&self, session_id: &str) -> Result<(), String> {
        let engine = self
            .book
            .sessions
            .iter()
            .find(|session| session.id == session_id)
            .and_then(|session| session.engine.as_deref());
        let items: Vec<_> = self
            .attached
            .get(session_id)
            .into_iter()
            .flatten()
            .map(|attached| attached.item.clone())
            .collect();
        sovra_core::code::attach::engine_refusal(engine, &items).map_or(Ok(()), Err)
    }

    async fn emit_attached(&self, session_id: &str) {
        let items = self
            .attached
            .get(session_id)
            .map(|list| list.iter().map(|attached| attached.item.clone()).collect())
            .unwrap_or_default();
        self.emit(CodeEvent::Attached {
            session_id: session_id.to_owned(),
            items,
        })
        .await;
    }

    async fn forget_redo(&mut self, session_id: &str) {
        if self.redo.remove(session_id).is_some() {
            self.emit(CodeEvent::RedoAvailable {
                session_id: session_id.to_owned(),
                available: false,
            })
            .await;
        }
    }

    /// Puts back the files and conversation the last "Go back" replaced, as
    /// `OpenCode`'s `/redo` does after `/undo`.
    async fn redo(&mut self, session_id: &str) -> Result<(), String> {
        let session = self.book.sessions[self.index(session_id)?].clone();
        let live = self
            .live
            .get(session_id)
            .ok_or("There's nothing to redo in this session.")?;
        if live.run.is_some() {
            return Err("Stop the helper before redoing.".into());
        }
        let point = self
            .redo
            .remove(session_id)
            .ok_or("There's nothing to redo. Redo brings back what Go back took away, until you send a new request.")?;
        live.shared.cancel_jobs().await;
        let data = self
            .config
            .as_ref()
            .map(|config| config.directory.clone())
            .ok_or("Snapshots are unavailable.")?;
        let shadow = shadow::Shadow::new(&data, Path::new(&session.folder));
        // Each span forward again: from the folder as Go back left it to as it was.
        let forward: Vec<(String, String)> = point
            .spans
            .iter()
            .rev()
            .map(|(before, after)| (after.clone(), before.clone()))
            .collect();
        let helper = match (&live.helper, &point.original.history) {
            (Some((model, thinking, helper)), Some(history)) => Some((
                model.clone(),
                *thinking,
                helper.clone().with_history(history.clone()).await?,
            )),
            _ => None,
        };
        let restored = shadow.restore_spans(&forward).await?;
        live.shared.restore(&point.original);
        let live = self
            .live
            .get_mut(session_id)
            .ok_or("The session closed during redo.")?;
        if let Some(helper) = helper {
            live.helper = Some(helper);
            live.pending_history = None;
        } else {
            live.helper = None;
            live.pending_history.clone_from(&point.original.history);
        }
        let conversation = CodeEvent::ConversationRestored {
            session_id: session_id.to_owned(),
            transcript: point.original.transcript.clone(),
        };
        self.persist(session_id, Some(&conversation)).await?;
        self.put_behind(session_id).await;
        self.emit(conversation).await;
        self.emit(CodeEvent::Redone {
            session_id: session_id.to_owned(),
            files: restored.len(),
        })
        .await;
        Ok(())
    }

    /// Copies the conversation into a new session of the same folder, as
    /// `OpenCode`'s fork does: all of it, or what came before the request at
    /// `entry`, whose words wait in the new session's box. No file changes.
    async fn fork(&mut self, session_id: &str, entry: Option<usize>) -> Result<(), String> {
        let session = self.book.sessions[self.index(session_id)?].clone();
        let (_, loaded) = self
            .configured_instructions(Path::new(&session.folder))
            .await?;
        let transcript = self.events.transcript(session_id, None);
        let next_call = self.serial.load(std::sync::atomic::Ordering::Relaxed);
        let live = self.live(&session, &loaded.config).await?;
        if live.run.is_some() {
            return Err("Wait for the helper to finish, then fork.".into());
        }
        if live.engine_session().is_some() {
            return Err("Forking works with Sovra's own helper.".into());
        }
        let history = match &live.helper {
            Some((_, _, helper)) => Some(helper.history().await?),
            None => live.pending_history.clone(),
        };
        let mut copy = live.shared.saved(history, transcript);
        copy.next_call = next_call;
        copy.engine_session = None;
        copy.notices.clear();
        copy.transcript.running = false;
        let mut draft = None;
        if let Some(entry) = entry {
            let turn = live
                .shared
                .turn_at(entry)
                .ok_or("That message has no saved point to fork from.")?;
            let point = live
                .shared
                .rewind_point(turn)
                .ok_or("That message has no saved point to fork from.")?;
            draft = entry
                .checked_sub(copy.transcript.removed_entries)
                .and_then(|index| copy.transcript.entries.get(index))
                .and_then(|entry| match entry {
                    sovra_core::code::CodeEntry::Prompt(text) => Some(text.clone()),
                    _ => None,
                });
            copy.transcript = copy.transcript.rewound(point.cursor, point.todos.clone())?;
            copy.history = copy
                .history
                .map(|history| history.rewound(&point.history))
                .transpose()?;
            copy.checkpoints.truncate(point.turn);
            copy.trees.retain(|(t, _)| *t < point.turn);
            copy.after_trees.retain(|(t, _)| *t < point.turn);
            copy.rewind_points.retain(|p| p.turn < point.turn);
            copy.shown_instructions
                .clone_from(&point.shown_instructions);
            copy.turn = point.turn - 1;
        }
        let title = forked_title(&session.title, "fork");
        self.open_session(
            session.folder.clone(),
            session.device.clone(),
            Some(Template {
                title,
                mode: session.mode,
                model: session.model.clone(),
                thinking: None,
                language: None,
                worktree_root: session.worktree_root.clone(),
                project: session.project.clone(),
                engine: None,
                feature: None,
                surface: sovra_core::code::Surface::Transcript,
            }),
        )
        .await?;
        let mut fresh = self.book.sessions[0].clone();
        fresh.thinking = session.thinking;
        fresh.language.clone_from(&session.language);
        fresh.agent.clone_from(&session.agent);
        fresh.draft = draft.clone().unwrap_or_default();
        let mut next = self.book.clone();
        next.sessions[0] = fresh.clone();
        let before = next.notes_from.clone();
        // The copy holds what the conversation holds, whatever its project is for now.
        if let Some(held) = before.get(&session.id) {
            next.notes_from.insert(fresh.id.clone(), *held);
        }
        self.save(next).await?;
        self.tell_marks(&before).await;
        self.save_copy(&fresh, copy).await?;
        if let Some(draft) = draft {
            self.emit(CodeEvent::DraftSaved {
                session_id: fresh.id.clone(),
                draft,
            })
            .await;
        }
        Ok(())
    }

    /// Saves `copy` as `session`'s conversation and shows it.
    async fn save_copy(
        &self,
        session: &CodeSessionSummary,
        mut copy: store::Conversation,
    ) -> Result<(), String> {
        copy.session_id.clone_from(&session.id);
        copy.folder.clone_from(&session.folder);
        let transcript = copy.transcript.clone();
        self.store
            .as_ref()
            .ok_or("Code session storage is unavailable.")?
            .save_conversation(session.clone(), copy)
            .await?;
        self.emit(CodeEvent::ConversationRestored {
            session_id: session.id.clone(),
            transcript,
        })
        .await;
        Ok(())
    }

    /// `/export json`: the conversation and the model's history as a file in the
    /// project, for `/import` here or on another computer.
    async fn export_json(&self, session_id: String) -> Result<(), String> {
        let session = self.book.sessions[self.index(&session_id)?].clone();
        let history = match self.live.get(&session_id) {
            Some(live) => match &live.helper {
                Some((_, _, helper)) => Some(helper.history().await?),
                None => live.pending_history.clone(),
            },
            None => None,
        };
        let file = SessionFile {
            format: sovra_core::code::builtin::SESSION_FILE_FORMAT.to_owned(),
            version: 1,
            title: session.title.clone(),
            transcript: self.events.transcript(&session_id, None),
            history,
        };
        let text = serde_json::to_string_pretty(&file)
            .map_err(|_| "The conversation could not be written as JSON.".to_owned())?;
        let base = sovra_core::code::builtin::export_json_file_name(&session.title);
        self.write_new_file(session_id, session.folder, base, text)
            .await
    }

    /// Writes `text` to a new project file named `base` (or `-2`, `-3`… when it is
    /// taken) and opens it; never replaces a file.
    async fn write_new_file(
        &self,
        session_id: String,
        root: String,
        base: String,
        text: String,
    ) -> Result<(), String> {
        let files = self
            .config
            .as_ref()
            .and_then(|config| config.files.clone())
            .ok_or("Project files are unavailable.")?;
        let result = tokio::task::spawn_blocking(move || {
            let (stem, extension) = base.rsplit_once('.').unwrap_or((base.as_str(), ""));
            let mut last = String::from("No free file name for the conversation.");
            for attempt in 1..=9 {
                let name = if attempt == 1 {
                    base.clone()
                } else {
                    format!("{stem}-{attempt}.{extension}")
                };
                match files.write_text_checked(&root, &name, None, &text, false) {
                    Ok(_) => return Ok((name, text)),
                    Err(error) => last = error.to_string(),
                }
            }
            Err(last)
        })
        .await
        .map_err(|_| "The export stopped unexpectedly.".to_owned())
        .and_then(|result| result);
        self.emit(match result {
            Ok((path, text)) => CodeEvent::FileOpened {
                session_id,
                path,
                text,
            },
            Err(message) => CodeEvent::FileFailed {
                session_id,
                path: String::new(),
                message,
            },
        })
        .await;
        Ok(())
    }

    /// `/import <file>`: a conversation saved with `/export json`, opened as a new
    /// session of this project. Its earlier requests can't be gone back to, since
    /// the folder snapshots stayed where it was made.
    async fn import(&mut self, session_id: &str, path: &str) -> Result<(), String> {
        let path = path.trim().trim_matches(['"', '\'']);
        if path.is_empty() {
            return Err("Type the file to open after /import, such as /import garden-site-conversation.json.".into());
        }
        let session = self.book.sessions[self.index(session_id)?].clone();
        let sovra_core::code::ProjectPath::Inside(relative) =
            sovra_core::code::resolve(&session.folder, path)
        else {
            return Err("Choose a file inside this project.".into());
        };
        let files = self
            .config
            .as_ref()
            .and_then(|config| config.files.clone())
            .ok_or("Project files are unavailable.")?;
        let root = session.folder.clone();
        let text = tokio::task::spawn_blocking(move || files.read_text(&root, &relative))
            .await
            .map_err(|_| "Reading the file stopped unexpectedly.".to_owned())?
            .map_err(|error| format!("{path} could not be read: {error}"))?;
        let file: SessionFile = serde_json::from_str(&text)
            .map_err(|_| format!("{path} isn't a conversation saved with /export json."))?;
        if file.format != sovra_core::code::builtin::SESSION_FILE_FORMAT || file.version != 1 {
            return Err(format!(
                "{path} isn't a conversation saved with /export json."
            ));
        }
        if let Some(history) = &file.history {
            history.validate()?;
        }
        let mut transcript = file.transcript;
        transcript.running = false;
        let title = forked_title(
            normalize_session_title(&file.title)
                .as_deref()
                .unwrap_or("Conversation"),
            "imported",
        );
        self.open_session(
            session.folder.clone(),
            session.device.clone(),
            Some(Template {
                title,
                mode: session.mode,
                model: session.model.clone(),
                thinking: None,
                language: None,
                worktree_root: session.worktree_root.clone(),
                project: session.project.clone(),
                engine: None,
                feature: None,
                surface: sovra_core::code::Surface::Transcript,
            }),
        )
        .await?;
        let fresh = self.book.sessions[0].clone();
        let copy = store::Conversation {
            transcript,
            history: file.history,
            ..store::Conversation::empty(&fresh)
        };
        self.save_copy(&fresh, copy).await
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
            // Another engine edits files itself, so its request is undone from the
            // folder snapshots taken around it.
            if live.engine_session().is_some() && live.shared.snapshot_changed() {
                return self.undo_from_snapshot(session_id).await;
            }
            return Err("The last turn didn't change any files.".into());
        }
        live.shared.cancel_jobs().await;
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
        self.persist(session_id, None).await
    }

    /// Refuses what only Sovra's own helper can do, which keeps the conversation
    /// itself; another engine keeps its own.
    fn own_helper_only(&self, session_id: &str, what: &str) -> Result<(), String> {
        let session = &self.book.sessions[self.index(session_id)?];
        match session
            .engine
            .as_deref()
            .and_then(sovra_core::code::engine::engine)
        {
            Some(engine) => Err(format!(
                "{what} only with Sovra's own helper. This project uses {}. Choose Sovra as its helper first.",
                engine.name
            )),
            None => Ok(()),
        }
    }

    /// Looks for each engine's program off the actor; the answer arrives as
    /// [`CodeEvent::EnginesFound`].
    fn find_engines(&self) {
        let environment = self
            .services
            .commands
            .as_ref()
            .map(crate::terminal::CommandHost::environment);
        let events = self.events.clone();
        let home = self.config.as_ref().and_then(|config| config.home.clone());
        self.spawner.spawn(async move {
            let engines = engine::found(environment.as_ref(), home.as_deref()).await;
            let _ = events.try_send(Event::Code(CodeEvent::EnginesFound { engines }));
        });
    }

    /// What starting a helper outside any project needs.
    fn reach(&self) -> engine::Reach {
        engine::Reach {
            environment: self
                .services
                .commands
                .as_ref()
                .map(crate::terminal::CommandHost::environment),
            home: self.config.as_ref().and_then(|config| config.home.clone()),
            spawner: self.spawner.clone(),
            version: env!("CARGO_PKG_VERSION"),
        }
    }

    /// Looks for each engine's program, then asks every one that is here (and need
    /// not be fetched first) whether somebody is signed in. Off the actor; what is
    /// found comes back to it ([`Report::AccountHeard`]), so an answer that took a
    /// while cannot undo a sign-in the person started in the meantime.
    fn check_engines(&self) {
        let reach = self.reach();
        let events = self.events.clone();
        let reports = self.reports.clone();
        let busy = self.sign_ins.busy();
        self.spawner.spawn(async move {
            let found = engine::found(reach.environment.as_ref(), reach.home.as_deref()).await;
            let _ = events.try_send(Event::Code(CodeEvent::EnginesFound {
                engines: found.clone(),
            }));
            let asked = sovra_core::code::engine::ENGINES
                .iter()
                // A sign-in that is under way says how it ended by itself.
                .filter(|engine| {
                    found.iter().any(|id| id == engine.id) && !busy.contains(&engine.id)
                })
                .map(|engine| look_at_account(engine, reach.clone(), reports.clone()));
            futures::future::join_all(asked).await;
        });
    }

    /// Signs the person in to a helper off the actor, because they pressed **Sign
    /// in**: through the helper itself when it offers that, otherwise by its own
    /// login command in a terminal ([`Self::sign_in_terminal`]).
    fn sign_in_engine(&mut self, engine: &str, cols: u16, rows: u16) -> Result<(), String> {
        use sovra_core::code::engine::EngineSignIn;
        let engine =
            sovra_core::code::engine::engine(engine).ok_or("Choose a helper from the list.")?;
        let Some(press) = self.sign_ins.begin(engine.id) else {
            return Ok(());
        };
        // A helper that refused real work is not asked whether it is signed in:
        // it would open an empty conversation and the press would do nothing.
        let probe_first = !self.sign_ins.was_refused(engine.id);
        let reach = self.reach();
        let reports = self.reports.clone();
        let _ = self.events.try_send(Event::Code(CodeEvent::EngineSignIn {
            engine: engine.id.to_owned(),
            sign_in: Some(EngineSignIn::Working),
        }));
        let task = self.spawner.spawn(async move {
            let report = match engine::sign_in(engine, &reach, probe_first).await {
                engine::SignIn::Done => Report::SignInEnded {
                    engine: engine.id,
                    press,
                    sign_in: None,
                },
                engine::SignIn::Walkthrough => Report::SignInEnded {
                    engine: engine.id,
                    press,
                    sign_in: Some(EngineSignIn::Walkthrough),
                },
                engine::SignIn::Terminal {
                    program,
                    args,
                    variables,
                } => Report::SignInTerminal {
                    engine,
                    press,
                    program,
                    args,
                    variables,
                    cols,
                    rows,
                },
            };
            let _ = reports.send(report).await;
        });
        self.sign_ins.asking(engine.id, press, task.abort_handle());
        Ok(())
    }

    /// Stops a sign-in, because the person pressed **Stop signing in**: the helper
    /// is no longer waited for and its terminal, if one is open, goes. The helper
    /// reads "needs sign-in" again; the next look at the helpers corrects that if
    /// somebody was signed in after all.
    async fn cancel_sign_in(&mut self, engine: &str) -> Result<(), String> {
        let engine =
            sovra_core::code::engine::engine(engine).ok_or("Choose a helper from the list.")?;
        if !self.sign_ins.cancel(engine.id) {
            return Ok(());
        }
        let session_id = sovra_core::code::engine::sign_in_terminal(engine.id);
        let key = (session_id.clone(), sovra_core::code::console::FIRST);
        if let Some(open) = self.consoles.remove(&key) {
            open.close().await;
            self.emit(CodeEvent::Console {
                session_id,
                console: sovra_core::code::console::FIRST,
                screen: None,
            })
            .await;
        }
        self.emit(CodeEvent::EngineSignIn {
            engine: engine.id.to_owned(),
            sign_in: Some(sovra_core::code::engine::EngineSignIn::Needed),
        })
        .await;
        Ok(())
    }

    /// Runs a helper's own login command in a terminal the page shows. What is typed
    /// there goes to that program only; Sovra keeps none of it.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is a distinct part of one login command and its terminal"
    )]
    async fn sign_in_terminal(
        &mut self,
        engine: &'static sovra_core::code::engine::CodeEngine,
        press: sign_ins::Press,
        program: std::ffi::OsString,
        args: &'static [&'static str],
        variables: Vec<(std::ffi::OsString, std::ffi::OsString)>,
        cols: u16,
        rows: u16,
    ) {
        use sovra_core::code::engine::EngineSignIn;
        let session_id = sovra_core::code::engine::sign_in_terminal(engine.id);
        let key = (session_id.clone(), sovra_core::code::console::FIRST);
        let folder = self
            .config
            .as_ref()
            .and_then(|config| config.home.clone())
            .unwrap_or_else(std::env::temp_dir);
        let (reach, reports) = (self.reach(), self.reports.clone());
        let spawner = self.spawner.clone();
        let ask_helper = !self.sign_ins.was_refused(engine.id);
        let after = Box::new(move |worked: bool| {
            // Called from the terminal's own task once the program has ended.
            spawner.spawn(async move {
                let end = LoginEnd {
                    worked,
                    closed: false,
                    ask_helper,
                };
                let sign_in = sign_in_after(engine, &reach, end).await;
                let _ = reports
                    .send(Report::SignInEnded {
                        engine: engine.id,
                        press,
                        sign_in,
                    })
                    .await;
            });
        });
        let opened = match sovra_core::code::console::may_open(0, self.consoles.len()) {
            Ok(()) => console::Console::run(
                console::Program {
                    command: program,
                    args: args.iter().map(std::ffi::OsString::from).collect(),
                    variables,
                    heading: None,
                    after,
                },
                &folder,
                cols,
                rows,
                session_id.clone(),
                sovra_core::code::console::FIRST,
                None,
                self.events.clone(),
                &self.spawner,
            ),
            Err(full) => Err(full.to_owned()),
        };
        let sign_in = match opened {
            Ok(open) => {
                let screen = open.screen();
                // A terminal left from an earlier try is replaced, never kept beside.
                if let Some(previous) = self.consoles.insert(key, open) {
                    previous.close().await;
                }
                self.emit(CodeEvent::Console {
                    session_id,
                    console: sovra_core::code::console::FIRST,
                    screen: Some(screen),
                })
                .await;
                EngineSignIn::Terminal {
                    command: engine.login_words().unwrap_or_default(),
                }
            }
            Err(why) => {
                self.sign_ins.ended(engine.id, press, false);
                EngineSignIn::Failed(why)
            }
        };
        self.emit(CodeEvent::EngineSignIn {
            engine: engine.id.to_owned(),
            sign_in: Some(sign_in),
        })
        .await;
    }

    /// Asks a helper how its sign-in stands after the person closed its terminal,
    /// and says so.
    fn sign_in_checked(
        &self,
        engine: &'static sovra_core::code::engine::CodeEngine,
        press: sign_ins::Press,
    ) {
        let (reach, reports) = (self.reach(), self.reports.clone());
        let end = LoginEnd {
            worked: false,
            closed: true,
            ask_helper: !self.sign_ins.was_refused(engine.id),
        };
        self.spawner.spawn(async move {
            let sign_in = sign_in_after(engine, &reach, end).await;
            let _ = reports
                .send(Report::SignInEnded {
                    engine: engine.id,
                    press,
                    sign_in,
                })
                .await;
        });
    }

    /// Runs an engine's own installer off the actor, because the person pressed
    /// **Install**. Says it started, then how it ended, then looks for every engine
    /// again so the picker shows it without a restart.
    fn install_engine(&mut self, engine: &str) -> Result<(), String> {
        let engine =
            sovra_core::code::engine::engine(engine).ok_or("Choose a helper from the list.")?;
        let command = engine.installer_for(cfg!(windows)).ok_or_else(|| {
            format!(
                "Sovra can't install {0} by itself on this computer. Open Plugins, choose {0}, and press Set up {0}.",
                engine.name
            )
        })?;
        if !self.installing.insert(engine.id) {
            return Ok(());
        }
        let environment = self
            .services
            .commands
            .as_ref()
            .map(crate::terminal::CommandHost::environment);
        let home = self.config.as_ref().and_then(|config| config.home.clone());
        let events = self.events.clone();
        let installed = self.installed.clone();
        let (reach, reports) = (self.reach(), self.reports.clone());
        let _ = events.try_send(Event::Code(CodeEvent::EngineInstall {
            engine: engine.id.to_owned(),
            install: Some(sovra_core::code::engine::EngineInstall::Installing),
        }));
        self.spawner.spawn(async move {
            let install = engine::install(command, environment.as_ref(), home.as_deref())
                .await
                .err()
                .map(sovra_core::code::engine::EngineInstall::Failed);
            let worked = install.is_none();
            if worked {
                // A helper that is new here has nobody signed in, as a rule: it is
                // asked before its row is shown, so the row never reads Ready first.
                look_at_account(engine, reach, reports).await;
            }
            let engines = engine::found(environment.as_ref(), home.as_deref()).await;
            let _ = events.try_send(Event::Code(CodeEvent::EnginesFound { engines }));
            let _ = events.try_send(Event::Code(CodeEvent::EngineInstall {
                engine: engine.id.to_owned(),
                install,
            }));
            let _ = installed.send(engine.id).await;
        });
        Ok(())
    }

    /// The developer's pick of agent for this project; `None` follows the default.
    async fn set_agent(&mut self, session_id: String, agent: Option<String>) -> Result<(), String> {
        let agent = agent
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty());
        if agent
            .as_deref()
            .is_some_and(|id| !sovra_core::code::agent_registry::valid_agent_id(id))
        {
            return Err("Choose an agent from the list.".into());
        }
        let index = self.index(&session_id)?;
        if self.book.sessions[index].archived {
            return Err("Resume this session before changing its agent.".into());
        }
        let mut next = self.book.clone();
        next.sessions[index].agent.clone_from(&agent);
        self.save(next).await?;
        if let Some(live) = self.live.get(&session_id) {
            live.shared.set_chosen(agent.clone());
        }
        self.emit(CodeEvent::AgentChanged { session_id, agent })
            .await;
        Ok(())
    }

    /// Reads the project's agent files and config for the picker.
    async fn list_agents(&mut self, session_id: String) -> Result<(), String> {
        let index = self.index(&session_id)?;
        let folder = PathBuf::from(&self.book.sessions[index].folder);
        let root = {
            let folder = folder.clone();
            tokio::task::spawn_blocking(move || instructions::project_root(&folder))
                .await
                .map_err(|_| "Project discovery stopped unexpectedly.")?
        };
        let (agents, loaded) = tokio::join!(
            agent_defs::read(
                self.config.as_ref().and_then(|c| c.agent_files.clone()),
                self.config.as_ref().and_then(|c| c.global_config.clone()),
                root.clone(),
                folder.clone(),
            ),
            project_config::load(
                folder,
                root,
                self.config.as_ref().and_then(|c| c.global_config.clone()),
                self.config.as_ref().and_then(|c| c.home.clone()),
                self.config
                    .as_ref()
                    .map(|c| Arc::clone(&c.variables))
                    .unwrap_or_default(),
            ),
        );
        let mut agents = agents;
        agents.extend(loaded.config.agents.iter().cloned());
        let registry = sovra_core::code::agent_registry::AgentRegistry::resolve(agents);
        let agents = registry
            .selectable(loaded.config.default_agent.as_deref())
            .into_iter()
            .map(sovra_core::code::agent_registry::ResolvedAgent::summary)
            .collect();
        self.emit(CodeEvent::AgentsListed { session_id, agents })
            .await;
        Ok(())
    }

    async fn set_engine(
        &mut self,
        session_id: String,
        engine: Option<String>,
    ) -> Result<(), String> {
        let engine = match engine {
            Some(id) => Some(
                sovra_core::code::engine::engine(&id)
                    .ok_or("Choose a helper from the list.")?
                    .id
                    .to_owned(),
            ),
            None => None,
        };
        let index = self.index(&session_id)?;
        if self.book.sessions[index].archived {
            return Err("Resume this session before changing its helper.".into());
        }
        if self
            .live
            .get(&session_id)
            .is_some_and(|live| live.run.is_some())
        {
            return Err("Stop the helper before choosing another.".into());
        }
        if engine.is_some() && self.book.goals.contains_key(&session_id) {
            return Err(
                "Clear this project's goal first: goals work only with Sovra's own helper.".into(),
            );
        }
        let mut next = self.book.clone();
        next.sessions[index].engine.clone_from(&engine);
        self.save(next).await?;
        if let Some(live) = self.live.get(&session_id) {
            // Stops the previous engine's program. Its conversation stays saved
            // with the project, to reopen if that helper is chosen again.
            live.engine
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
        }
        self.emit(CodeEvent::EngineChanged { session_id, engine })
            .await;
        Ok(())
    }

    /// Notes a choice for Sovra's own helper made while it works: saved already,
    /// it takes hold at the next request, and until then its control says so.
    async fn hold_while_working(
        &mut self,
        session_id: &str,
        setting: HeldSetting,
        value: String,
        shown: String,
        in_use: Option<String>,
    ) {
        let Some(live) = self.live.get(session_id) else {
            return;
        };
        let held = if live.run.is_some() {
            live.shared.hold(setting, value, shown, in_use)
        } else {
            match live.shared.forget_held(&setting) {
                Some(held) => held,
                None => return,
            }
        };
        self.emit(CodeEvent::ChoicesHeld {
            session_id: session_id.to_owned(),
            held,
        })
        .await;
    }

    /// Changes one of the engine's own choices off the actor.
    fn set_engine_option(
        &mut self,
        session_id: &str,
        option: String,
        value: String,
    ) -> Result<(), String> {
        let live = self
            .live
            .get(session_id)
            .ok_or("Send a first request, then this helper's choices appear.")?;
        let setting = HeldSetting::Engine(option.clone());
        if live.run.is_some() {
            // Not changed under a request that is running: it takes hold when the
            // current step ends, before the next request. Its list names it.
            let held = live.shared.hold(setting, value.clone(), value, None);
            let _ = self.events.try_send(Event::Code(CodeEvent::ChoicesHeld {
                session_id: session_id.to_owned(),
                held,
            }));
            return Ok(());
        }
        if let Some(held) = live.shared.forget_held(&setting) {
            let _ = self.events.try_send(Event::Code(CodeEvent::ChoicesHeld {
                session_id: session_id.to_owned(),
                held,
            }));
        }
        let engine = live
            .engine_session()
            .ok_or("Send a first request, then this helper's choices appear.")?;
        let events = self.events.clone();
        let session_id = session_id.to_owned();
        self.spawner.spawn(async move {
            let event = match engine.set_option(&option, &value).await {
                // An engine that confirms without repeating its choices keeps the
                // list already shown.
                Ok(options) if options.is_empty() => return,
                Ok(options) => CodeEvent::EngineOptions {
                    session_id,
                    options,
                },
                Err(message) => CodeEvent::Error(message),
            };
            let _ = events.try_send(Event::Code(event));
        });
        Ok(())
    }

    /// Puts the folder back as the latest request found it, from its snapshots.
    async fn undo_from_snapshot(&mut self, session_id: &str) -> Result<(), String> {
        let session = self.book.sessions[self.index(session_id)?].clone();
        let live = self
            .live
            .get(session_id)
            .ok_or("There's nothing to undo in this session yet.")?;
        let turn = *live
            .shared
            .turn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let spans = live.shared.restore_spans(turn)?;
        let data = self
            .config
            .as_ref()
            .map(|config| config.directory.clone())
            .ok_or("Snapshots are unavailable.")?;
        let restored = shadow::Shadow::new(&data, Path::new(&session.folder))
            .restore_spans(&spans)
            .await?;
        live.shared.forget_current_snapshot();
        self.emit(CodeEvent::Undone {
            session_id: session_id.to_owned(),
            files: restored.len(),
        })
        .await;
        self.persist(session_id, None).await
    }

    /// Starts a request on another coding engine. Everything the Code page shows
    /// comes from the same events as Sovra's own helper; the request's task starts
    /// the engine's program on first use and keeps it for the next request.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is a distinct part of one request: where, who, what and how it was named"
    )]
    async fn send_engine(
        &mut self,
        session: CodeSessionSummary,
        config: &sovra_core::code::ProjectConfig,
        chosen: &'static sovra_core::code::engine::CodeEngine,
        prompt: String,
        shown: Option<String>,
        automatic: bool,
        naming_from: Option<String>,
    ) -> Result<(), String> {
        let session_id = session.id.clone();
        if self
            .git
            .get(&session_id)
            .is_some_and(|git| git.removing && !git.task.is_finished())
        {
            return Err("This worktree is being removed.".into());
        }
        let snapshots = self.config.as_ref().map(|config| config.directory.clone());
        let snapshot_before = !automatic && config.snapshots != Some(false);
        let commands = self.services.commands.as_ref();
        let environment = commands.map(crate::terminal::CommandHost::environment);
        let os = commands.map_or_else(
            sovra_core::terminal::HostOs::current,
            crate::terminal::CommandHost::os,
        );
        let servers: Vec<_> = self
            .knowledge_server
            .iter()
            .filter_map(|server| {
                server.tool_for(&session_id, &sovra_core::code::board::project_of(&session))
            })
            .collect();
        let remembers = !servers.is_empty() && self.services.knowledge.is_some();
        let others = self.briefed.next(&self.events, &session_id);
        let home = self.config.as_ref().and_then(|config| config.home.clone());
        let earlier = self.events.transcript(&session_id, None);
        if !automatic {
            self.paused_background.remove(&session_id);
        }
        self.generation += 1;
        let generation = self.generation;
        let first_request = naming_from.as_ref().map(|_| prompt.clone());
        let (events, finished, titled, spawner) = (
            self.events.clone(),
            self.finished.clone(),
            self.titled.clone(),
            self.spawner.clone(),
        );
        let reports = self.reports.clone();
        let after = self.after_interruption(&session_id).await;
        let mark = leftovers::mark(self.events.records.run().as_ref(), &session_id);
        let mut preview = self.turn_preview();
        let live = self.live(&session, config).await?;
        live.shared.set_mode(session.mode);
        let before_turn = if automatic {
            None
        } else {
            let turn = live.shared.begin_turn();
            snapshot_before.then_some(turn)
        };
        let shared = Arc::clone(&live.shared);
        let slot = Arc::clone(&live.engine);
        // What Sovra's own helper knew, when it worked here before.
        let before = match &live.helper {
            Some((_, _, helper)) => Some(Arc::new(helper.history().await?)),
            None => live.pending_history.clone().map(Arc::new),
        };
        let notices = live.shared.take_notices();
        let request = prompt.clone();
        let task_notices = notices.clone();
        begin_record(
            &events,
            &unfinished::Start {
                shared: &shared,
                serial: &live.access.serial,
                request: &prompt,
                shown: shown.as_deref(),
                // It finds its skills itself: Sovra started none for it.
                named: &[],
                notices: &notices,
                history: sovra_core::code::unfinished::History::WithEngine,
                automatic,
            },
        );
        let started = if automatic {
            CodeEvent::ContinuationStarted {
                session_id: session_id.clone(),
            }
        } else {
            CodeEvent::TurnStarted {
                session_id: session_id.clone(),
                prompt: shown.unwrap_or(prompt),
            }
        };
        let _ = events.try_send(Event::Code(started));
        let task_spawner = spawner.clone();
        let task = spawner.spawn(async move {
            // On disk before the engine can do anything.
            events.write_record_or_warn(&session.id).await;
            let lock_slot = || {
                slot.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
            };
            if let (Some(turn), Some(data)) = (before_turn, &snapshots) {
                match shadow::Shadow::new(data, Path::new(&session.folder))
                    .snapshot()
                    .await
                {
                    Ok(tree) => shared.record_tree_at(turn, tree),
                    Err(error) => tracing::warn!(%error, "snapshot before turn failed"),
                }
            }
            let mut without_key = shared
                .engine_without_key
                .load(std::sync::atomic::Ordering::Relaxed);
            let (named, names) = async_channel::unbounded();
            let result = loop {
                // A program that has ended is started again, not written to.
                let running = engine::running(&slot, chosen);
                let (engine, joined, lost) = if let Some(engine) = running {
                    (engine, false, false)
                } else {
                    let resume = shared
                        .engine_session
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .clone()
                        .filter(|(id, _)| id == chosen.id)
                        .map(|(_, session)| session);
                    let start = engine::EngineSession::start(engine::Start {
                        engine: chosen,
                        folder: &session.folder,
                        environment: environment.as_ref(),
                        resume: resume.as_deref(),
                        servers: &servers,
                        spawner: &task_spawner,
                        version: env!("CARGO_PKG_VERSION"),
                        home: home.as_deref(),
                        without_key,
                        mark: mark.clone(),
                    })
                    .await;
                    match start {
                        Ok((started, options)) => {
                            let started = Arc::new(started);
                            *lock_slot() = Some(Arc::clone(&started));
                            *shared
                                .engine_session
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                                Some((chosen.id.to_owned(), started.session.clone()));
                            events.engine_opened(&session.id);
                            let _ = events.try_send(Event::Code(CodeEvent::EngineOptions {
                                session_id: session.id.clone(),
                                options,
                            }));
                            let joined = !started.resumed;
                            (started, joined, joined && resume.is_some())
                        }
                        Err(message) => {
                            note_sign_in(&reports, chosen, Some(&message));
                            let _ = finished
                                .send(Finished {
                                    session_id: session.id.clone(),
                                    generation,
                                    error: Some(message),
                                })
                                .await;
                            return;
                        }
                    }
                };
                if lost {
                    let _ = events.try_send(Event::Code(CodeEvent::Notice {
                        session_id: session.id.clone(),
                        text: format!(
                            "{} couldn't reopen its earlier conversation, so it was given a short summary of it instead.",
                            chosen.name
                        ),
                    }));
                }
                // What the engine still has of an interrupted request is known only
                // now: a reopened conversation remembers it, a new one does not.
                let told = match &after {
                    Some(after) => {
                        let remembers = after.engine_remembers(!joined);
                        shared.set_careful(after.careful(remembers));
                        if !remembers
                            && let sovra_core::code::unfinished::Interrupted::Known(record) =
                                &after.doubt
                        {
                            events
                                .records
                                .doubt_more(&session.id, record.may_have_happened(false));
                        }
                        after.prompt(remembers, session.mode, &request)
                    }
                    None => request.clone(),
                };
                // What was chosen for it while its last request ran.
                tell_held(&engine, &shared, &events).await;
                let context = engine::context(
                    session.language.as_deref(),
                    session
                        .device
                        .as_ref()
                        .map(sovra_core::code::DeviceTarget::prompt_context),
                    // Only what the engine took: one that refused Sovra's tool
                    // server is not told to call its tools.
                    remembers && engine.tools,
                    neighbours::for_engine(others.as_ref(), engine.tools),
                    joined
                        .then(|| sovra_core::code::acp::recap(&earlier))
                        .flatten(),
                );
                let run = engine.run(engine::Turn {
                        shared: Arc::clone(&shared),
                        events: events.clone(),
                        mode: session.mode,
                        os,
                        context,
                        prompt: turn::with_notices(&task_notices, told),
                        named: named.clone(),
                    });
                let result = preview::during(&mut preview, &shared, &events, run).await;
                // A pay-as-you-go key in the person's shell settings wins over their
                // plan sign-in. When that key has no credit, the same request is
                // sent again without it, once, and the project keeps doing so.
                match (&result, chosen.key_variable) {
                    (Err(message), Some(key))
                        if !without_key
                            && sovra_core::code::engine::is_credit_failure(message) =>
                    {
                        without_key = true;
                        shared
                            .engine_without_key
                            .store(true, std::sync::atomic::Ordering::Relaxed);
                        lock_slot().take();
                        let _ = events.try_send(Event::Code(CodeEvent::Notice {
                            session_id: session.id.clone(),
                            text: format!(
                                "{0} said the key in {key} has no credit. Trying again with your {0} sign-in instead.",
                                chosen.name
                            ),
                        }));
                    }
                    _ => break result,
                }
            };
            // What was chosen while this request ran takes hold now, before the
            // next one.
            if let Some(engine) = engine::running(&slot, chosen) {
                tell_held(&engine, &shared, &events).await;
            }
            let mut title = None;
            while let Ok(name) = names.try_recv() {
                title = Some(name);
            }
            // Its own name for the session is taken only when it says more than
            // Sovra's short title; some helpers just repeat the request, cut off.
            if let (Some(from), Some(request), Some(title)) = (naming_from, first_request, title)
                && let Some(title) = sovra_core::code::title::better_helper_title(&title, &request)
            {
                let _ = titled
                    .send(Titled {
                        session_id: session.id.clone(),
                        from,
                        title,
                    })
                    .await;
            }
            if let Some(data) = &snapshots {
                capture_after(&shared, data).await;
                if result.is_ok() && let Some(preview) = &mut preview {
                    preview.after_commands(&shared, &events, data).await;
                }
            }
            note_sign_in(&reports, chosen, result.as_ref().err().map(String::as_str));
            let _ = finished
                .send(Finished {
                    session_id: session.id.clone(),
                    generation,
                    error: result.err(),
                })
                .await;
        });
        let live = self
            .live
            .get_mut(&session_id)
            .ok_or("This Code session is unavailable.")?;
        live.run = Some(Running {
            generation,
            task,
            capture_files: true,
            stopping: false,
            before,
            ending: None,
            deferred: Vec::new(),
        });
        live.idle_reported = false;
        live.saves.last = None;
        self.events.save_later(&session_id, true);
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

    /// Answers where a new project called `name` could be saved: the first folder of
    /// that name under the projects folder that is not on disk yet, so a suggestion
    /// never lands among someone's existing files. Nothing is made here; opening the
    /// accepted folder makes it.
    ///
    /// With no projects folder, or a name that is not one plain folder name, there is
    /// no answer and the person chooses the folder themselves.
    async fn suggest_folder(&mut self, name: String) {
        /// How many numbered names are tried before giving up on a suggestion.
        const ATTEMPTS: u32 = 1000;
        let Some(parent) = self
            .config
            .as_ref()
            .and_then(|config| config.projects.clone())
        else {
            return;
        };
        if !sovra_core::is_project_folder_name(&name) {
            tracing::warn!("ignored a new project name that is not one plain folder name");
            return;
        }
        for n in 1..=ATTEMPTS {
            let candidate = if n == 1 {
                parent.join(&name)
            } else {
                parent.join(format!("{name}-{n}"))
            };
            // Anything already there, even a broken link, is not a free place.
            if tokio::fs::symlink_metadata(&candidate).await.is_ok() {
                continue;
            }
            if let Some(folder) = candidate.to_str() {
                self.emit(CodeEvent::FolderSuggested {
                    name,
                    folder: folder.to_owned(),
                })
                .await;
            }
            return;
        }
    }

    /// Adds a session for `folder`, named after it unless `like` gives its settings.
    async fn open_session(
        &mut self,
        folder: String,
        device: Option<sovra_core::code::DeviceTarget>,
        like: Option<Template>,
    ) -> Result<(), String> {
        if self.book.sessions.len() >= store::MAX_SESSIONS {
            return Err(store::FULL.into());
        }
        let mut project = instructions::load(folder, self.globals()).await?;
        let folder_path = PathBuf::from(&project.folder);
        let (extra, loaded) = self.configured_instructions(&folder_path).await?;
        project.files.extend(extra);
        // Named from its first request; until then it is a new agent, not its project.
        let title = sovra_core::code::NEW_AGENT_TITLE.to_owned();
        let mut session = CodeSessionSummary {
            last_active: None,
            number: None,
            feature: None,
            thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
            engine: None,
            agent: None,
            id: crate::private_storage::random_secret()?,
            title,
            folder: project.folder,
            mode: PermissionMode::Manual,
            model: None,
            draft: String::new(),
            archived: false,
            device,
            language: None,
            project: None,
            worktree_root: self
                .book
                .sessions
                .iter()
                .filter_map(|saved| saved.worktree_root.as_ref())
                .find(|root| folder_path.starts_with(root))
                .cloned(),
            surface: sovra_core::code::Surface::Transcript,
        };
        if let Some(like) = like {
            session.title = like.title;
            session.mode = like.mode.effective(false);
            session.model = like.model;
            if let Some(thinking) = like.thinking {
                session.thinking = thinking;
            }
            session.language = like.language;
            session.worktree_root = like.worktree_root;
            session.project = like.project;
            session.engine = like.engine;
            session.feature = like.feature;
            session.surface = like.surface;
        }
        let group = self.group_at_start(&session).await;
        let before = self.book.notes_from.clone();
        let mut next = self.book.clone();
        next.sessions.insert(0, session);
        sovra_core::code::board::number_sessions(&mut next.sessions);
        let session = next.sessions[0].clone();
        if let Some(group) = group {
            agents::mark(&mut next, &session.id, group);
        }
        self.save(next).await?;
        self.emit(CodeEvent::Opened(session.clone())).await;
        self.tell_marks(&before).await;
        self.follow_project(&session).await;
        self.emit(CodeEvent::InstructionsLoaded {
            session_id: session.id.clone(),
            files: project.files,
        })
        .await;
        self.tell_unused_settings(&session.id, &loaded).await;
        // When the project's settings choose the model, its chip names it before the
        // first request rather than "Same as chat".
        if session.engine.is_none()
            && session.model.is_none()
            && loaded.config.model.is_some()
            && let Ok(Some(key)) = self.session_model(&session, &loaded.config).await
        {
            let event = self.note_model_in_use(&session.id, Some(&key));
            self.emit(event).await;
        }
        self.start_git(&session.id, GitAction::Refresh);
        self.load_slash(&session).await;
        Ok(())
    }

    /// Instruction files the project's `opencode.json` lists, in `OpenCode`'s order.
    async fn configured_instructions(
        &self,
        folder: &Path,
    ) -> Result<
        (
            Vec<sovra_core::code::ProjectInstruction>,
            project_config::Loaded,
        ),
        String,
    > {
        let folder_for_root = folder.to_path_buf();
        let root =
            tokio::task::spawn_blocking(move || instructions::project_root(&folder_for_root))
                .await
                .map_err(|_| "Project discovery stopped unexpectedly.")?;
        let loaded = project_config::load(
            folder.to_path_buf(),
            root.clone(),
            self.config.as_ref().and_then(|c| c.global_config.clone()),
            self.config.as_ref().and_then(|c| c.home.clone()),
            self.config
                .as_ref()
                .map(|c| Arc::clone(&c.variables))
                .unwrap_or_default(),
        )
        .await;
        loaded.validate()?;
        let files = instructions::configured(
            folder.to_path_buf(),
            root,
            loaded.config.instructions.clone(),
            self.config.as_ref().and_then(|c| c.home.clone()),
        )
        .await;
        Ok((files, loaded))
    }

    /// Answers with what was saved for a session, without starting it, moving it in
    /// the list or writing anything: a pane can show an agent the person has not
    /// opened in this run.
    async fn peek(&mut self, session_id: String) -> Result<(), String> {
        let session = self.book.sessions[self.index(&session_id)?].clone();
        // A session that has been started already sent its saved conversation,
        // and everything since; an archived one shows nothing until it is resumed.
        let (transcript, error) = if session.archived || self.live.contains_key(&session_id) {
            (None, None)
        } else {
            let saved = self
                .store
                .as_ref()
                .ok_or("Code session storage is unavailable.")?
                .conversation(&session)
                .await;
            match saved {
                Ok(saved) => (
                    saved.map(|mut saved| {
                        // Shown as opening it would show it: what was running
                        // when Sovra closed is marked as stopped.
                        saved.transcript.recover();
                        // A pane draws only the end. The whole conversation
                        // arrives when the agent is opened or sent a message.
                        saved
                            .transcript
                            .keep_last(sovra_core::code::tail::MAX_TAIL_ENTRIES);
                        saved.transcript
                    }),
                    None,
                ),
                // Said in that agent's pane alone; opening it reports it in full.
                Err(message) => (None, Some(message)),
            }
        };
        self.emit(CodeEvent::Peeked {
            session_id,
            transcript,
            error,
        })
        .await;
        Ok(())
    }

    async fn resume(&mut self, id: &str) -> Result<(), String> {
        let index = self.index(id)?;
        let mut session = self.book.sessions[index].clone();
        let mut project = instructions::load(session.folder.clone(), self.globals()).await?;
        let (extra, loaded) = self
            .configured_instructions(&PathBuf::from(&project.folder))
            .await?;
        project.files.extend(extra);
        if project.folder != session.folder {
            return Err(
                "The project folder now points somewhere else. Open that folder as a new session."
                    .into(),
            );
        }
        session.archived = false;
        session.mode = session.mode.effective(false);
        let before = self.book.notes_from.clone();
        // Back among the open agents of its project, which read what it writes.
        let group = match before.get(id) {
            Some(held) => Some(*held),
            None => self.group_at_start(&session).await,
        };
        let mut next = self.book.clone();
        next.sessions.remove(index);
        next.sessions.insert(0, session);
        // One that was archived gave its number up and takes the lowest free one.
        sovra_core::code::board::number_sessions(&mut next.sessions);
        let session = next.sessions[0].clone();
        if let Some(group) = group {
            agents::mark(&mut next, id, group);
        }
        self.save(next).await?;
        self.emit(CodeEvent::Opened(session.clone())).await;
        self.tell_marks(&before).await;
        self.follow_project(&session).await;
        self.emit(CodeEvent::InstructionsLoaded {
            session_id: id.to_owned(),
            files: project.files,
        })
        .await;
        self.tell_unused_settings(id, &loaded).await;
        if self
            .config
            .as_ref()
            .is_some_and(|config| config.files.is_some())
        {
            self.live(&session, &loaded.config).await?;
        }
        self.start_git(id, GitAction::Refresh);
        let session = self.book.sessions[0].clone();
        self.load_slash(&session).await;
        if self.book.goals.contains_key(id) {
            self.emit_goal(id).await;
        }
        self.tell_unfinished(id).await;
        Ok(())
    }
}

/// Waits on the runtime's timer between attempts and shows each retry in the
/// conversation ("Attempt 2 – retrying in 4s").
/// How long a connected service may take to list its prompts.
const PROMPT_LIST_DEADLINE: std::time::Duration = std::time::Duration::from_secs(15);

/// A picture or file waiting for the next request.
#[derive(Clone)]
struct Attached {
    item: sovra_core::code::attach::AttachedItem,
    payload: Payload,
}

#[derive(Clone)]
enum Payload {
    Image(sovra_core::code::MediaImage),
    Text(String),
}

/// A file the person picked: a picture, or a text file attached whole. Their own
/// choice of file, so it may live outside the project.
fn read_attachment(path: &str, already: usize) -> Result<(String, Payload), String> {
    use sovra_core::code::attach;
    let path = Path::new(path);
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("That file has no readable name.")?
        .to_owned();
    let meta = std::fs::metadata(path).map_err(|_| format!("{name} could not be found."))?;
    if !meta.is_file() {
        return Err(format!(
            "{name} is a folder. Type @ and its name to attach a project folder."
        ));
    }
    let size = usize::try_from(meta.len()).unwrap_or(usize::MAX);
    let picture = attach::image_mime(&name);
    attach::check(already, picture.is_some(), size, &name)?;
    let bytes = std::fs::read(path).map_err(|_| format!("{name} could not be read."))?;
    attach::check(already, picture.is_some(), bytes.len(), &name)?;
    match picture {
        Some(mime_type) => Ok((
            name,
            Payload::Image(sovra_core::code::MediaImage {
                mime_type: mime_type.to_owned(),
                data: bytes,
            }),
        )),
        None => String::from_utf8(bytes)
            .map(|text| (name.clone(), Payload::Text(text)))
            .map_err(|_| {
                format!("{name} isn't a picture or a text file, so it can't be attached.")
            }),
    }
}

/// What the last "Go back" replaced: the saved state before it and the folder
/// spans it restored, so `/redo` can run them forward again.
struct Redo {
    original: store::Conversation,
    spans: Vec<(String, String)>,
}

/// The file `/export json` writes and `/import` reads.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionFile {
    format: String,
    version: u32,
    title: String,
    transcript: sovra_core::code::CodeTranscript,
    #[serde(default)]
    history: Option<sovra_adk::CodeHistory>,
}

/// `Garden site (fork)`, kept within the session-name limit.
fn forked_title(title: &str, what: &str) -> String {
    let suffix = format!(" ({what})");
    let room = 200usize.saturating_sub(suffix.chars().count());
    let base: String = title.chars().take(room).collect();
    format!("{}{suffix}", base.trim_end())
}

/// A command file's choices for the one request it sends.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct RequestChoice {
    /// Runs the request as this agent instead of the project's.
    agent: Option<String>,
    /// `provider/model#variant` for this request.
    model: Option<String>,
    /// Hands the request to this subagent through the `subagent` tool.
    handoff: Option<String>,
}

impl RequestChoice {
    fn for_command(command: &sovra_core::code::SlashCommand) -> Self {
        if command.subagent {
            return Self {
                handoff: Some(
                    command
                        .agent
                        .clone()
                        .unwrap_or_else(|| sovra_core::code::CodeAgent::General.id().to_owned()),
                ),
                ..Self::default()
            };
        }
        Self {
            agent: command.agent.clone(),
            model: command.model.clone(),
            handoff: None,
        }
    }
}

fn retry_hooks(events: &Events, session_id: &str) -> sovra_adk::RetryHooks {
    let events = events.clone();
    let session_id = session_id.to_owned();
    sovra_adk::RetryHooks {
        sleep: Arc::new(|delay| -> futures::future::BoxFuture<'static, ()> {
            Box::pin(tokio::time::sleep(delay))
        }),
        on_retry: Arc::new(move |retry, _: &str| {
            tracing::info!(
                attempt = retry.attempt,
                delay_ms = retry.delay_ms,
                "Code model call retried"
            );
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
