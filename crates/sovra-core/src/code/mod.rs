//! The developer Code tab: permission modes and rules, path confinement, checkpoints
//! and session state. Pure rules only; the runtime does the file, process and git IO,
//! and the UI renders. Unlike the rest of Sovra, the Code tab is for developers, so its
//! copy may use developer terms (diff, commit, worktree, sandbox).

pub mod acp;
pub mod agent_files;
pub mod agent_registry;
pub mod agent_talk;
mod agents;
pub mod attach;
pub mod board;
pub mod board_access;
pub mod bring_in;
pub mod builtin;
mod catastrophe;
pub mod changes;
mod checkpoints;
pub mod checks;
mod commands;
pub mod compaction;
mod config;
pub mod console;
mod devices;
mod diff;
pub mod engine;
pub mod entry;
pub mod feature;
mod formatter;
mod git;
pub mod git_map;
mod glob;
pub mod goal;
mod headless;
pub mod held;
pub mod inbox;
pub mod integration;
pub mod live_output;
pub mod mention;
mod mode;
mod model_shown;
mod models;
pub mod more;
mod output;
pub mod panes;
pub mod patch;
mod path;
mod permissions;
pub mod plain;
pub mod projects;
pub mod pull_requests;
pub mod question;
pub mod readout;
pub mod retry;
pub mod run;
pub mod ship;
pub mod skills;
pub mod start_check;
pub mod starting_point;
pub mod subagent;
pub mod tail;
pub mod terminal_agents;
pub mod text_calls;
pub mod title;
mod tools;
pub mod truncate;
mod turns;
pub mod unfinished;
pub mod usage;
pub mod visible;
pub mod webfetch;

pub use agents::{CodeAgent, default_rules, session_rules};
pub(crate) use catastrophe::secret_name;
pub use catastrophe::{Catastrophe, catastrophe};
pub use checkpoints::{Before, Checkpoint, CheckpointLog, RestoreFile};
pub use commands::{
    MAX_COMMAND_FILE_BYTES, MAX_COMMAND_NAME_CHARS, MAX_SHELL_BLOCKS, SlashCommand,
    SlashCommandSource, command_name, expand, parse_command, shell_blocks,
};
pub use config::{
    ConfigVariables, InstructionSource, MAX_CONFIG_BYTES, MAX_INSTRUCTION_SOURCE_FILES, MAX_RULES,
    Placeholder, ProjectConfig, SuggestedService, ToolOutputLimits, classify_instruction_source,
    fill, parse_config, placeholders,
};
pub use devices::{
    DEVICE_MODELS, DeviceKind, DeviceModel, DeviceTarget, MAX_ADDRESS_CHARS, device_model,
    exact_models,
};
pub use diff::{DiffLine, DiffLineKind, FileChange, MAX_DIFF_LINE_CHARS, MAX_DIFF_LINES};
pub use formatter::{
    BUILTIN_FORMATTERS, BuiltinFormatter, Detection, Formatter, FormatterConfig, FormatterOverride,
    command_line, formatters_for,
};
pub use git::{
    FileState, GitFile, GitStatus, GitWorktree, MAX_BRANCH_CHARS, MAX_COMMIT_MESSAGE_BYTES,
    MAX_REVIEW_FILES, MAX_STATUS_FILES, WORKTREES_DIR, alternative_worktree_folder,
    configured_worktree_folder, parse_name_status, sovra_worktree, valid_branch_name,
    valid_commit_message, valid_review_base, valid_worktree_root, worktree_folder,
};
pub use glob::{PathPattern, fuzzy_file_score};
pub use headless::{
    HEADLESS_FLAG, HEADLESS_USAGE, HeadlessRequest, HeadlessStep, MAX_ATTACHED_FILE_BYTES,
    attach_files, continue_session, event_session, headless_line, headless_step,
};
pub use mode::PermissionMode;
pub use model_shown::{
    CostHint, RanOn, SET_BY_PROJECT, choice_detail, choice_detail_spoken, code_model_words,
    engine_model, friendly_model_name, helper_on, helper_on_spoken, key_words, ran_on_words,
};
pub use models::{
    CodeModelChoice, code_model_choices, configured_model_key, valid_model_key, variant_thinking,
};
pub use output::{
    DEFAULT_SEARCH_LIMIT, TAIL_LINES, alternate_name, clamp_line, did_you_mean, format_glob,
    format_grep, format_listing, not_found_message, number_lines,
};
pub use path::{ProjectPath, resolve};
pub use permissions::{
    AskReason, CheckContext, Decision, DenyReason, PermissionRule, PermissionSet, RuleEffect,
    RuleTarget, ToolAction, decide, decide_carefully, proposal,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
pub use turns::{
    Activity, CallKind, CallState, CodeAnswer, CodeCall, CodeEntry, CodeTranscript, Live,
    MAX_ENTRIES, MAX_OUTPUT_CHARS, MAX_PROMPT_BYTES, MAX_REQUEST_BYTES, OutputTail, Request,
    Transcripts, UNUSED_SETTINGS, is_unused_settings_note, output_tail, unused_settings_note,
};

/// Bound text retained for an unsent turn, independently of the storage format.
pub const MAX_DRAFT_BYTES: usize = 64 * 1024;

/// A project-owned instruction file, ordered from the git root to the session folder.
/// Its content is context for the helper, never permission to bypass tool checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectInstruction {
    pub path: String,
    pub text: String,
}

pub use tools::{
    CodeToolOutcome, CodeToolRequest, DEFAULT_KNOWLEDGE_LIMIT, DEFAULT_READ_LINES, EditError,
    FolderEntry, Found, GrepMatch, MAX_KNOWLEDGE_LIMIT, MAX_LINE_CHARS, MAX_PAGE_BYTES,
    MAX_RESULTS, MAX_TEXT_BYTES, MAX_TODOS, MediaImage, ProjectAccess, ProjectFileError,
    ProjectFiles, ProjectMedia, TodoItem, TodoStatus, apply_edit, glob_patterns, is_hidden,
    is_media_path, readable, search_regex, validate_todos,
};

/// One Code session as the session sidebar lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeSessionSummary {
    pub id: String,
    pub title: String,
    /// The project folder as an absolute path.
    pub folder: String,
    pub mode: PermissionMode,
    /// `None` follows the project model, then the app's selected chat model.
    #[serde(default)]
    pub model: Option<crate::models::ModelKey>,
    #[serde(default)]
    pub draft: String,
    pub archived: bool,
    /// The board this project is built for and deployed to, if any.
    #[serde(default)]
    pub device: Option<DeviceTarget>,
    /// The programming language the person wants new code in; `None` lets the helper
    /// follow the project or choose.
    #[serde(default)]
    pub language: Option<String>,
    /// Root of the worktree Sovra created for this session, including custom paths.
    /// Older default-location worktrees are recognized from their folder names.
    #[serde(default)]
    pub worktree_root: Option<String>,
    /// For a session in its own copy of a project: the project's own folder, so every
    /// copy is known to belong together and its work can be brought back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// How much the helper thinks before each step; `ModelDefault` is Sovra's light
    /// default for coding (see `code_thinking_label`).
    #[serde(default)]
    pub thinking: crate::ai_tiers::ThinkingLevel,
    /// Who does the coding: `None` is Sovra's own helper, otherwise the id of an
    /// [`engine::CodeEngine`] installed on this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    /// The agent the developer picked for this project (`OpenCode`'s agent picker);
    /// `None` follows `default_agent`, then `build`. Plan mode always runs as `plan`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The agent's own number, for the person to tell agents apart and jump to one.
    /// Given once by [`board::number_sessions`] when the agent first appears, kept
    /// across restarts and re-sorting, and given up when it is archived. `None` for
    /// an archived session, and in a file saved before agents had numbers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    /// When the agent last did something ([`board::AgentCard::last_active`]), kept
    /// across restarts. `None` when it never has, and in a file saved before Sovra
    /// kept this: nothing there says when it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_active: Option<crate::Timestamp>,
    /// The overall goal it shares with other agents, when it was started under one
    /// ([`feature::Feature`]). `None` for an agent started by itself, and in a file
    /// saved before features existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feature: Option<feature::Feature>,
}

/// The thinking levels a Code project offers, deepest last. The model's own default
/// is not offered: for coding Sovra treats it as "think a little", which keeps every
/// step to seconds, and anyone who wants more picks it here.
pub const CODE_THINKING_LEVELS: [crate::ai_tiers::ThinkingLevel; 5] = [
    crate::ai_tiers::ThinkingLevel::Off,
    crate::ai_tiers::ThinkingLevel::Low,
    crate::ai_tiers::ThinkingLevel::Medium,
    crate::ai_tiers::ThinkingLevel::High,
    crate::ai_tiers::ThinkingLevel::Max,
];

/// The level a project's setting means for coding: the light level stands in for the
/// model's default.
pub fn code_thinking(level: crate::ai_tiers::ThinkingLevel) -> crate::ai_tiers::ThinkingLevel {
    match level {
        crate::ai_tiers::ThinkingLevel::ModelDefault => crate::ai_tiers::ThinkingLevel::Low,
        other => other,
    }
}

/// A project's thinking level in plain words, for the chip and the picker.
pub fn code_thinking_label(level: crate::ai_tiers::ThinkingLevel) -> &'static str {
    match code_thinking(level) {
        crate::ai_tiers::ThinkingLevel::ModelDefault | crate::ai_tiers::ThinkingLevel::Low => {
            "Think a little"
        }
        crate::ai_tiers::ThinkingLevel::Off => "No thinking",
        crate::ai_tiers::ThinkingLevel::Medium => "Think",
        crate::ai_tiers::ThinkingLevel::High => "Think hard",
        crate::ai_tiers::ThinkingLevel::Max => "Think deeply",
    }
}

/// The chip above the box: the model and how much it thinks. A model the catalog
/// says cannot reason reads "No thinking" whatever level the project chose, since
/// nothing is sent for it (`thinks` is true when the model is unknown).
#[must_use]
pub fn code_setup_label(
    model_name: &str,
    level: crate::ai_tiers::ThinkingLevel,
    thinks: bool,
) -> String {
    let how = if thinks {
        code_thinking_label(level)
    } else {
        "No thinking"
    };
    format!("{model_name} · {how}")
}

/// One line on what a level costs and gives, for the picker.
pub fn code_thinking_hint(level: crate::ai_tiers::ThinkingLevel) -> &'static str {
    match code_thinking(level) {
        crate::ai_tiers::ThinkingLevel::ModelDefault | crate::ai_tiers::ThinkingLevel::Low => {
            "fast; good for most coding"
        }
        crate::ai_tiers::ThinkingLevel::Off => "fastest; simple edits",
        crate::ai_tiers::ThinkingLevel::Medium => "slower; trickier changes",
        crate::ai_tiers::ThinkingLevel::High => "slow; plans and hard bugs",
        crate::ai_tiers::ThinkingLevel::Max => "slowest; the hardest problems",
    }
}

/// Languages the start page offers; any other is typed into the request.
pub const LANGUAGES: &[&str] = &[
    "Python",
    "JavaScript",
    "TypeScript",
    "Rust",
    "Go",
    "Java",
    "C#",
    "C",
    "C++",
    "Swift",
    "Kotlin",
    "Ruby",
    "PHP",
    "Dart",
    "Shell",
    "HTML & CSS",
    "SQL",
    "MicroPython",
    "Arduino C++",
];

/// A language choice is one short line; blank means no preference.
pub fn normalize_language(text: &str) -> Result<Option<String>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if text.chars().count() > 40 || text.chars().any(char::is_control) {
        return Err("Use a language name of up to 40 characters.".to_owned());
    }
    Ok(Some(text.to_owned()))
}

/// A session name is one readable line, bounded independently of UTF-8 byte size.
pub fn normalize_session_title(title: &str) -> Option<String> {
    let title = title.trim();
    (!title.is_empty() && title.chars().count() <= 200 && !title.chars().any(char::is_control))
        .then(|| title.to_owned())
}

/// What an agent is called before its first request names it. Not its project's
/// name: the project is shown beside it, and two new agents there would look like
/// the project itself.
pub const NEW_AGENT_TITLE: &str = "New session";

impl CodeSessionSummary {
    fn for_display(&self, sandboxed: bool) -> Self {
        let mut session = self.clone();
        session.mode = self.mode.effective(sandboxed);
        let shown = title::display(&self.title);
        if shown != session.title {
            shown.clone_into(&mut session.title);
        }
        session
    }
}

/// Folder names may contain line breaks or exceed the session-name limit.
pub fn default_session_title(folder_name: &str) -> String {
    let title: String = folder_name
        .trim()
        .chars()
        .take(200)
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    normalize_session_title(&title).unwrap_or_else(|| "Project".to_owned())
}

/// What a new agent needs to begin; see [`CodeCommand::StartAgent`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentStart {
    /// Permission to create the named folder after a specific choice.
    pub create_folder: bool,
    /// The project folder.
    pub folder: String,
    /// What it should do, sent as its first request.
    pub prompt: String,
    /// What the person wants to call it; without one its request names it.
    pub name: Option<String>,
    /// Who does the work; `None` is Sovra's own helper.
    pub engine: Option<String>,
    pub mode: PermissionMode,
    /// Work in a copy of the project, so agents side by side never touch each
    /// other's files.
    pub own_copy: bool,
    /// With `own_copy`, what to do when the folder has no starting point to copy
    /// from yet. Ignored without it.
    pub starting_point: starting_point::StartingPoint,
    /// The overall goal it works toward with other agents, in the person's words;
    /// `prompt` is its own part. An empty id joins the feature with the same goal
    /// in this project, or starts a new one ([`feature::joins`]).
    pub feature: Option<feature::Feature>,
}

impl AgentStart {
    /// What the session is called from the start: the person's name for it, else a
    /// short title made from its request, or from the goal its request sets. Another
    /// company's tool has no goals, so there the words count as they were typed.
    pub fn title(&self) -> String {
        self.name
            .as_deref()
            .and_then(normalize_session_title)
            .unwrap_or_else(|| {
                if self.engine.is_none() {
                    goal::start_title(&self.prompt)
                } else {
                    board::title_for(&self.prompt)
                }
            })
    }
}

/// Requests from the Code tab to the runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeCommand {
    /// Only workspace names and keys. Does not open a session.
    ListProjects,
    /// Open the latest live session of a link. Only a folder newly chosen by
    /// the person (`add_to`) can start a workspace and add a link to Projects.
    OpenLinked {
        folder: String,
        add_to: Option<String>,
    },
    Load,
    /// Shows `folder`'s agents and hides the others'; saved, so Code opens on it
    /// next time. Answered with [`CodeEvent::Projects`].
    ChooseProject {
        folder: String,
    },
    /// Takes a project without agents on the list off the projects list. Its
    /// folder and archived agents stay. Answered with [`CodeEvent::Projects`].
    HideProject {
        folder: String,
    },
    /// **All projects**: every project's agents, each under its project; saved.
    /// Answered with [`CodeEvent::Projects`].
    ShowAllProjects,
    /// Opens `folder`, making it first when it does not exist yet (Sovra's own
    /// suggestion, a phone's new folder, or after the person agreed).
    Open {
        folder: String,
    },
    /// Opens a folder path the person typed. Refused in plain words when it is not
    /// one full path ([`projects::typed_folder_problem`]); when the folder does not
    /// exist, nothing is made: [`CodeEvent::FolderMissing`] asks the person first.
    OpenTyped {
        folder: String,
    },
    /// Asks where a new project called `name` (a
    /// [`crate::coding::project_folder_name`]) could be saved. Nothing is made: the
    /// answer is a folder that does not exist yet, for the person to accept or change.
    SuggestFolder {
        name: String,
    },
    /// Starts a new agent on a task in one go: opens `folder` (or, with `own_copy`, a
    /// fresh worktree of its project), chooses who does the work and sends the
    /// request. Answers with [`CodeEvent::Opened`], or [`CodeEvent::AgentNotStarted`].
    ///
    /// With `own_copy` in a folder that has no starting point yet, nothing starts:
    /// the answer is [`CodeEvent::StartingPointNeeded`] (ask the person, then send
    /// this again with [`starting_point::StartingPoint::Save`]) or
    /// [`CodeEvent::CopyNotPossible`].
    StartAgent(AgentStart),
    /// Says one thing to several agents at once, as the person's own message to
    /// each: an agent that is working gets it as [`CodeCommand::Send`] would give
    /// it, one that is not is started again. Each agent's own asking mode still
    /// decides what it may do; nothing here grants access. What will happen to each
    /// is [`feature::recipients`], to show before sending. Answers with
    /// [`CodeEvent::AgentsTold`].
    TellAgents {
        session_ids: Vec<String>,
        message: String,
    },
    /// The person looked at this session: its news is not news any more. Answers
    /// with [`CodeEvent::Seen`].
    Seen {
        session_id: String,
    },
    /// Puts the committed work of a session's own copy into the project it was copied
    /// from. Uncommitted changes are committed first. When the two can't be joined
    /// cleanly the project is left exactly as it was. Answers with
    /// [`CodeEvent::BroughtIn`] or [`CodeEvent::GitFailed`].
    BringIn {
        session_id: String,
    },
    /// Asks an agent in its own copy to update that copy from the project: to take
    /// in the work brought into the project since the copy was made and, when
    /// [`CodeEvent::NotBroughtIn`] said its work clashes, to fit its work to the
    /// project. Sovra writes the request ([`bring_in::fit_request`],
    /// [`bring_in::update_request`]) and starts it as [`CodeCommand::Send`] would;
    /// refused while the agent works ([`bring_in::may_ask`]). Nothing in the project
    /// folder changes.
    FitToProject {
        session_id: String,
    },
    /// Saves the project folder's unsaved changes to exactly `files` (paths from the
    /// top of the project, as [`bring_in::Blocked::Unsaved`] named them), after the
    /// person confirmed [`bring_in::save_question`], so this agent's work can be
    /// brought in after them. Refused while an agent works in the project folder
    /// itself ([`bring_in::may_save`]) or when the unsaved files are different now.
    /// Answers with [`CodeEvent::ProjectChangesSaved`] or [`CodeEvent::GitFailed`].
    SaveProjectChanges {
        session_id: String,
        files: Vec<String>,
    },
    Resume {
        session_id: String,
    },
    /// Reads what was saved for a session before Sovra last closed, without opening
    /// it: nothing changes on disk, the session is not started and the session the
    /// person is looking at stays the same. For a pane that shows an agent the
    /// person has not opened in this run. Answers with [`CodeEvent::Peeked`].
    Peek {
        session_id: String,
    },
    Rename {
        session_id: String,
        title: String,
    },
    SetMode {
        session_id: String,
        mode: PermissionMode,
    },
    /// The language new code is written in; `None` lets the helper follow the project.
    SetLanguage {
        session_id: String,
        language: Option<String>,
    },
    /// How much the helper thinks before each step in this project.
    SetThinking {
        session_id: String,
        level: crate::ai_tiers::ThinkingLevel,
    },
    SetModel {
        session_id: String,
        model: Option<crate::models::ModelKey>,
    },
    /// Picks the agent the helper runs as in this project (`None` for the
    /// project's default). Answers with [`CodeEvent::AgentChanged`].
    SetAgent {
        session_id: String,
        agent: Option<String>,
    },
    /// Reads the project's agents for the picker. Answers with
    /// [`CodeEvent::AgentsListed`].
    ListAgents {
        session_id: String,
    },
    /// Chooses who does the coding in this project (`None` for Sovra's own helper).
    /// The conversation shown stays; the newly chosen helper starts without it.
    SetEngine {
        session_id: String,
        engine: Option<String>,
    },
    /// Changes one of the engine's own choices, such as its model.
    SetEngineOption {
        session_id: String,
        option: String,
        value: String,
    },
    /// Looks for each engine's program on this computer. Answers with
    /// [`CodeEvent::EnginesFound`].
    FindEngines,
    /// Looks for each engine's program, then asks every one that is here whether
    /// somebody is signed in to it. Answers with [`CodeEvent::EnginesFound`] and one
    /// [`CodeEvent::EngineSignIn`] per engine asked. Sent when the list of helpers
    /// comes into view, not at every start: asking starts each helper's program.
    CheckEngines,
    /// Signs the person in to an engine, because they pressed **Sign in**. The
    /// engine's own sign-in is used when it offers one; otherwise the tool's own
    /// login command runs in a terminal of `cols` by `rows`
    /// ([`engine::EngineSignIn::Terminal`]). Sovra never sees the password. Answers
    /// with [`CodeEvent::EngineSignIn`]. Needs no open agent and no AI model.
    SignInEngine {
        engine: String,
        cols: u16,
        rows: u16,
    },
    /// Stops a sign-in that is under way, because the person pressed **Stop
    /// signing in**: the engine is no longer waited for and its sign-in terminal
    /// closes. Answers with [`CodeEvent::EngineSignIn`] (needs sign-in again).
    CancelSignIn {
        engine: String,
    },
    /// Installs an engine with its maker's own installer, because the person
    /// pressed **Install**. Answers with [`CodeEvent::EngineInstall`], then looks
    /// for every engine again.
    InstallEngine {
        engine: String,
    },
    SaveDraft {
        session_id: String,
        draft: String,
    },
    Archive {
        session_id: String,
    },
    /// Starts a helper turn with `prompt` in this session's folder. While a turn
    /// runs, the message is steered in before the helper's next model call
    /// ([`inbox::Delivery::Steer`]) and [`CodeEvent::Inbox`] shows it waiting.
    Send {
        session_id: String,
        prompt: String,
    },
    /// Like [`CodeCommand::Send`], but while a turn runs the message waits until
    /// the turn ends and goes out as the next request ([`inbox::Delivery::Queue`]).
    Queue {
        session_id: String,
        prompt: String,
    },
    /// `!command` in the box: runs it in the project folder without the model, as
    /// `OpenCode`'s shell mode does. The conversation shows it and its output, and
    /// the helper reads the output with the next request. A deny rule still holds.
    Shell {
        session_id: String,
        command: String,
    },
    /// Compares the project folder with its last commit (`base` `None`) or with a
    /// branch or commit, as `OpenCode`'s review view does. Answers with
    /// [`CodeEvent::Reviewed`].
    Review {
        session_id: String,
        base: Option<String>,
    },
    /// Counts what a session changed, file by file, without reading the lines: for
    /// a session in its own copy against where the copy left the project's branch,
    /// otherwise against the folder's last save. Answers with
    /// [`CodeEvent::Changes`]; when git could not say, with
    /// [`CodeEvent::ChangesUnread`] and [`CodeEvent::GitFailed`]. A page may ask as
    /// often as it likes: a read under way that is younger than
    /// [`changes::SETTLE_GAP_MS`] answers, and no second one is started.
    Changes {
        session_id: String,
    },
    /// Opens the person's shell in a session's working folder or, with a
    /// [`console::project_key`] in `session_id`, directly in a project folder.
    /// `console` is its number ([`console::FIRST`] for the
    /// first; [`console::next_number`] for another). Answers with
    /// [`CodeEvent::Console`], or an error at the limits ([`console::may_open`]).
    ConsoleOpen {
        session_id: String,
        console: u32,
        cols: u16,
        rows: u16,
    },
    /// Keys or pasted text for the terminal ([`console::key_bytes`]).
    ConsoleInput {
        session_id: String,
        console: u32,
        data: String,
    },
    ConsoleResize {
        session_id: String,
        console: u32,
        cols: u16,
        rows: u16,
    },
    /// Moves the terminal's view through its earlier output: `lines` up when
    /// positive, down when negative ([`console::scroll_to`]). Answers with
    /// [`CodeEvent::Console`]. Typing returns to the newest output.
    ConsoleScroll {
        session_id: String,
        console: u32,
        lines: i32,
    },
    /// Ends the shell and closes the terminal.
    ConsoleClose {
        session_id: String,
        console: u32,
    },
    /// Chooses the agent and model for this session's next request only, as a
    /// command file or `sovra --code-headless --agent/-m` does.
    ChooseNext {
        session_id: String,
        agent: Option<String>,
        model: Option<String>,
    },
    /// Adds a picture or file to the next request. Answers with
    /// [`CodeEvent::Attached`].
    Attach {
        session_id: String,
        attachment: attach::CodeAttachment,
    },
    /// Takes an attached item back off. Answers with [`CodeEvent::Attached`].
    Unattach {
        session_id: String,
        id: u64,
    },
    /// Takes a waiting message back out. Answers with [`CodeEvent::Inbox`].
    Unqueue {
        session_id: String,
        id: u64,
    },
    /// Sends a waiting message now: steered in at the next step while a turn runs,
    /// or as a new request when none does.
    SendQueued {
        session_id: String,
        id: u64,
    },
    /// Sets, pauses, resumes, clears or describes this session's coding goal. New
    /// words for an agent whose goal is active or paused are added to that goal
    /// ([`goal::NewObjective::Choose`]); a goal that is met is replaced.
    Goal {
        session_id: String,
        input: String,
    },
    /// Starts `objective` as a goal of its own in a new agent beside this one
    /// ([`goal::separate_start`]); this agent keeps its goal.
    SeparateGoal {
        session_id: String,
        objective: String,
    },
    /// Lets an interrupted agent go on with what it was doing, after checking what may
    /// already have happened ([`CodeEvent::Unfinished`]).
    CarryOn {
        session_id: String,
    },
    /// The person leaves an interrupted agent as it is: the offer goes, the
    /// conversation and any waiting messages stay. Answers with
    /// [`CodeEvent::Unfinished`].
    LeaveIt {
        session_id: String,
    },
    /// Stops programs an earlier run started for this agent that are still going,
    /// as told in [`CodeEvent::Leftovers`], then carries on when `carry_on`. Each is
    /// checked again first, so nothing else is ever stopped.
    StopLeftovers {
        session_id: String,
        programs: Vec<unfinished::EarlierProgram>,
        carry_on: bool,
    },
    /// Stops the running turn: waiting cards are declined and commands stopped.
    Stop {
        session_id: String,
    },
    /// Answers an approval card.
    Answer {
        session_id: String,
        call_id: String,
        answer: CodeAnswer,
    },
    /// Restores the files the latest turn changed.
    Undo {
        session_id: String,
    },
    /// Brings back the files and conversation the last "Go back" replaced, while
    /// no new request was sent since. Answers with [`CodeEvent::Redone`].
    Redo {
        session_id: String,
    },
    /// Copies the conversation into a new session of the same project: all of it,
    /// or (with `entry`, a request's absolute position) what came before that
    /// request, whose text waits in the new session's box. Files are not touched.
    Fork {
        session_id: String,
        entry: Option<usize>,
    },
    /// Saves the conversation as a JSON file in the project that
    /// [`CodeCommand::Import`] can open. Answers like `ExportConversation`.
    ExportJson {
        session_id: String,
    },
    /// Opens a conversation file from the project (`path`, project-relative) as a
    /// new session of the same project.
    Import {
        session_id: String,
        path: String,
    },
    /// Chooses the board this session builds for (`None` for this computer only).
    SetDevice {
        session_id: String,
        device: Option<DeviceTarget>,
    },
    /// Copies the project to the session's board and starts it, as a helper turn.
    Deploy {
        session_id: String,
    },
    /// One click from the board picker: a fresh project folder for this board,
    /// opened as a session with the board already chosen.
    NewBoardProject {
        model: String,
        /// The board's address when the person typed one; otherwise the model's usual.
        address: Option<String>,
        /// The exact model ([`crate::raspberry_pi::Board`] id) when the person chose one.
        exact: Option<String>,
    },
    RefreshTerminalAgents,
    ViewTerminalSession {
        agent: Option<String>,
    },
    MessageTerminalSession {
        agent: String,
        text: terminal_agents::Message,
    },
    /// Keeps the person's own name for a session of another program.
    NameTerminalSession {
        agent: String,
        name: terminal_agents::Name,
    },
    TerminalSetup {
        provider: terminal_agents::Provider,
        enable: bool,
    },
    TerminalDecision {
        agent: String,
        request: String,
        allow: bool,
    },
    Integrate(Box<integration::Request>),
    /// List branches and worktrees of a known project, without changing Git.
    GitMap {
        project: String,
        request: u64,
    },
    /// Re-reads the git status of the session's folder.
    GitRefresh {
        session_id: String,
    },
    /// Stages every change in the session's repository and commits it.
    GitCommit {
        session_id: String,
        message: String,
    },
    /// Takes a session's work to `target` ([`ship::Target`]): the runtime reads
    /// where the work stands, runs the steps of [`ship::plan`] one after another
    /// and stops at the first that fails. `message` is what **Save changes** saves
    /// under, when the plan saves. Sent only by the owner's own press: a push and
    /// a pull request send work away from this computer, and nothing else ever
    /// starts them. Each step answers with [`CodeEvent::Shipping`].
    Ship {
        session_id: String,
        target: ship::Target,
        message: String,
    },
    /// Looks at the pull requests Sovra opened for sessions of `project` now, and
    /// while `on` again every [`pull_requests::WATCH_BUSY_MS`] while a check runs
    /// and every [`pull_requests::WATCH_QUIET_MS`] otherwise. The page showing
    /// them sends `on: false` when it is left. Answers with
    /// [`CodeEvent::PullRequests`].
    WatchPullRequests {
        project: String,
        on: bool,
    },
    /// Merges pull request `number`, which Sovra opened for a session of
    /// `project`, with the connected GitHub account. Sent only by the owner's own
    /// press; refused unless the pull request was last read with every check
    /// passed. Answers with [`CodeEvent::Shipping`] for [`ship::Step::Merge`] and
    /// [`CodeEvent::PullRequests`].
    MergePullRequest {
        project: String,
        number: u64,
    },
    /// Checks out `branch` in the session's repository, creating it from HEAD when
    /// `create` is set.
    GitSwitch {
        session_id: String,
        branch: String,
        create: bool,
    },
    /// Creates `branch` in a new worktree under [`WORKTREES_DIR`] and opens a session
    /// there, so two tasks can run side by side without touching each other's files.
    NewWorktree {
        session_id: String,
        branch: String,
    },
    /// Removes the session's Sovra-made worktree folder, keeping its branch, and
    /// archives the session. git refuses while the worktree has uncommitted changes.
    RemoveWorktree {
        session_id: String,
    },
    /// Runs a slash command from the session's command files: fills its template with
    /// `arguments`, runs its shell blocks, and sends the result as the next request.
    RunSlash {
        session_id: String,
        name: String,
        arguments: String,
    },
    /// Puts the project folder back as it was just before request `turn` (1-based)
    /// started, from the snapshot taken then. Answers with [`CodeEvent::Undone`].
    RevertTo {
        session_id: String,
        turn: u32,
    },
    /// Like [`CodeCommand::RevertTo`], for the request whose prompt is at `entry`
    /// (absolute) in the conversation: "Go back to here" on a message.
    RevertToEntry {
        session_id: String,
        entry: usize,
    },
    /// Forgets every "Always allow this" saved for the session's project.
    ForgetApprovals {
        session_id: String,
    },
    /// Checks whether this computer's SSH key reaches a board (`user@address`), as
    /// Deploy will. Answers with [`CodeEvent::BoardAccess`].
    CheckBoardAccess {
        address: String,
    },
    /// The person confirmed a board this computer had never met
    /// (`BoardAccess::ConfirmIdentity`). Its identity is recorded only if the
    /// board still answers with this `fingerprint`; then the check runs again.
    TrustBoard {
        address: String,
        fingerprint: String,
    },
    /// Adds this computer's SSH key to a board with its password, once, as
    /// `ssh-copy-id` does. The password is never stored or sent back.
    AddBoardKey {
        address: String,
        password: crate::models::ModelSecret,
    },
    /// Summarises the session's conversation now, as compaction does on its own near
    /// the model's limit. Answers with a [`CodeEvent::Notice`].
    Compact {
        session_id: String,
    },
    /// Answers (or dismisses) the helper's question card.
    AnswerQuestion {
        session_id: String,
        call_id: String,
        reply: question::QuestionReply,
    },
    /// Lists one project folder for the Files pane; `path` is project-relative and
    /// `/`-separated, empty for the project folder itself. Answers with
    /// [`CodeEvent::Folder`] or [`CodeEvent::FileFailed`].
    ListFolder {
        session_id: String,
        path: String,
    },
    /// Reads a project file into an editor tab. Answers with [`CodeEvent::FileOpened`]
    /// or [`CodeEvent::FileFailed`].
    OpenFile {
        session_id: String,
        path: String,
    },
    /// Closes a file tab. Answers with [`CodeEvent::FileClosed`].
    CloseFile {
        session_id: String,
        path: String,
    },
    /// Starts the project the way its manifest says ([`run::run_kind`]); the helper
    /// does the work as a turn shown as one line.
    Run {
        session_id: String,
    },
    /// Starts or stops a web project by itself and shows its page beside the
    /// conversation. Answers with [`CodeEvent::LiveOutput`], or an error when
    /// nothing was started.
    Live(live_output::LiveCommand),
    /// Saves an explicit editor edit without overwriting a newer file on disk.
    SaveFile {
        session_id: String,
        path: String,
        expected: String,
        text: String,
    },
    /// Finds project files whose path contains `query` (case-insensitive), skipping
    /// what git ignores. Answers with [`CodeEvent::FilesFound`].
    FindFiles {
        session_id: String,
        query: String,
    },
    /// Saves the conversation as a new Markdown file in the project
    /// ([`builtin::export_file_name`]) and opens it. Answers with
    /// [`CodeEvent::FileOpened`] or [`CodeEvent::FileFailed`].
    ExportConversation {
        session_id: String,
    },
}

/// Runtime notifications for the Code tab. Mutations acknowledge durable saves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeEvent {
    /// Number of retained delegations per saved session, available before
    /// opening the full conversations or reading their recent messages.
    SubagentCounts(BTreeMap<String, usize>),
    /// Which project is in front and which were taken off the list, as saved.
    Projects(projects::ProjectChoice),
    TerminalAgents(std::sync::Arc<terminal_agents::Snapshot>),
    Integration(std::sync::Arc<integration::Report>),
    /// The newest requested project overview. It belongs to a folder, not an agent.
    GitMap(std::sync::Arc<git_map::Report>),
    /// A typed folder does not exist. `folder` is the full path, `~` expanded, to
    /// show the person before [`CodeCommand::Open`] makes it.
    FolderMissing {
        folder: String,
    },
    /// Observed goal state, including startup recovery and an explicit save-failure pause.
    GoalChanged {
        session_id: String,
        goal: Option<goal::GoalState>,
    },
    /// A user command succeeded, with any mutation saved durably. Automatic reviews never acknowledge.
    GoalAccepted {
        session_id: String,
        input: String,
    },
    Loaded {
        sessions: Vec<CodeSessionSummary>,
        /// Whether the OS sandbox is active on this computer.
        sandboxed: bool,
    },
    Opened(CodeSessionSummary),
    /// A [`CodeCommand::StartAgent`] came to nothing, or left a session whose first
    /// request could not go out (it waits in the box).
    AgentNotStarted {
        title: String,
        message: String,
    },
    /// The folder is missing. The request is held until creation is confirmed.
    AgentFolderMissing {
        start: AgentStart,
    },
    /// A [`CodeCommand::StartAgent`] wants its own copy of a folder that has no
    /// starting point yet. Nothing was saved and nothing started. Ask
    /// [`starting_point::question`] with `files`; on yes send `start` again with
    /// [`starting_point::StartingPoint::Save`].
    StartingPointNeeded {
        start: AgentStart,
        /// How many files the starting point would hold.
        files: usize,
        /// How many files that look private ([`starting_point::PRIVATE`]) would
        /// be left out of it.
        private: usize,
    },
    /// A [`CodeCommand::StartAgent`] wanted its own copy and cannot have one.
    /// Nothing started. `reason` says why in plain words and what to do; `start`
    /// is what was asked, so it can be sent again without the copy.
    CopyNotPossible {
        start: AgentStart,
        reason: String,
    },
    /// A starting point was saved for `folder`: agents can have their own copy of
    /// it from now on, and nobody is asked again.
    StartingPointSaved {
        folder: String,
        files: usize,
    },
    /// Sovra stopped while this agent was working, and this is what it knows of it.
    /// `None` once the agent works again or the person chose [`CodeCommand::LeaveIt`].
    Unfinished {
        session_id: String,
        interrupted: Option<unfinished::Interrupted>,
    },
    /// What is known of programs an earlier run started for this interrupted agent.
    /// Told with each offer, again just before it carries on, and after
    /// [`CodeCommand::StopLeftovers`].
    Leftovers {
        session_id: String,
        leftovers: unfinished::Leftovers,
    },
    /// The person has looked at this session since it last had news.
    Seen {
        session_id: String,
    },
    /// The answer to [`CodeCommand::TellAgents`]: what became of the message for
    /// each agent it was meant for, in the order they were given.
    AgentsTold {
        message: String,
        reached: Vec<feature::Reached>,
    },
    /// The files in a session's own copy that the project does not have yet,
    /// relative to the session's folder in it: looked up when Sovra starts, so agents that finished
    /// before it closed are still known to have changed them.
    CopyChanges {
        session_id: String,
        files: Vec<String>,
    },
    /// The work of a session's own copy is in the project now, on its branch `into`
    /// (kept for paired phones and logs; the person is told without it).
    BroughtIn {
        session_id: String,
        into: String,
    },
    /// [`CodeCommand::BringIn`] stopped on something the person can settle. Nothing
    /// in the project changed.
    NotBroughtIn {
        session_id: String,
        blocked: bring_in::Blocked,
    },
    /// Whether a session's own copy was made before work the project has now.
    CopyBehind {
        session_id: String,
        behind: bool,
    },
    /// [`CodeCommand::SaveProjectChanges`] saved this many files in the project.
    ProjectChangesSaved {
        session_id: String,
        files: usize,
    },
    /// [`CodeCommand::BringIn`] or [`CodeCommand::SaveProjectChanges`] was accepted
    /// and runs now: what the card said about the last try is old news. Its outcome
    /// follows as another event.
    CopyWorkStarted {
        session_id: String,
    },
    /// The answer to [`CodeCommand::SuggestFolder`]: a full path, not on disk yet,
    /// where the new project `name` could be saved.
    FolderSuggested {
        name: String,
        folder: String,
    },
    /// A saved conversation restored after a process restart or archive.
    ConversationRestored {
        session_id: String,
        transcript: CodeTranscript,
    },
    /// The answer to [`CodeCommand::Peek`]. `transcript` is the saved conversation
    /// of a session that has not been started in this run; `None` when there is
    /// nothing more to load (nothing was saved, or the session is already running
    /// and its conversation has been arriving as events). `error` says why a saved
    /// conversation could not be read. Never changes which session is open.
    Peeked {
        session_id: String,
        transcript: Option<CodeTranscript>,
        error: Option<String>,
    },
    Renamed {
        session_id: String,
        title: String,
    },
    InstructionsLoaded {
        session_id: String,
        files: Vec<ProjectInstruction>,
    },
    ModeChanged {
        session_id: String,
        mode: PermissionMode,
    },
    LanguageChanged {
        session_id: String,
        language: Option<String>,
    },
    ThinkingChanged {
        session_id: String,
        level: crate::ai_tiers::ThinkingLevel,
    },
    ModelChanged {
        session_id: String,
        model: Option<crate::models::ModelKey>,
    },
    /// What Sovra's own helper's request runs on, as it starts; also told for each
    /// agent when Code opens, from what its last request ran on.
    ModelInUse {
        session_id: String,
        on: RanOn,
    },
    AgentChanged {
        session_id: String,
        agent: Option<String>,
    },
    /// What a terminal shows now. A shell that ended by itself
    /// sends a last screen with `ended` set; `None` once the terminal is closed,
    /// its agent is archived or Sovra stops.
    Console {
        session_id: String,
        console: u32,
        screen: Option<console::ConsoleScreen>,
    },
    /// What Run would start by itself, and how the session's page is doing. Always
    /// the whole of it.
    LiveOutput {
        session_id: String,
        live: live_output::LiveOutput,
    },
    /// A paired phone asked for work here, so nobody may be sitting at the window: a
    /// page that starts now does not open by itself.
    AskedByPhone,
    /// A paired phone chose this session, which opens next: the window shows it as if
    /// it was chosen there, unless what is in front has to be left at the computer.
    OpenedByPhone {
        session_id: String,
    },
    /// The services the project's `opencode.json` lists under `mcp.servers`, for the
    /// person to add under Connections.
    SuggestedServices {
        session_id: String,
        services: Vec<SuggestedService>,
    },
    /// Every changed file against `base` (the last commit when `None`), each with
    /// its changes; `more` files did not fit.
    Reviewed {
        session_id: String,
        base: Option<String>,
        files: Vec<FileChange>,
        more: usize,
    },
    /// What a session changed, as numbers ([`changes::SessionChanges`]): asked for
    /// with [`CodeCommand::Changes`], and sent by itself when the session's turn
    /// ends, after its work is saved or brought into the project, and while a
    /// turn runs after a step changed a file (at most once every
    /// [`changes::SETTLE_GAP_MS`]).
    Changes {
        session_id: String,
        against: changes::Against,
        files: Vec<changes::FileStat>,
        /// Changed files that did not fit.
        more: usize,
        /// Changed files with work that is not saved.
        unsaved: usize,
    },
    /// The session's changes could not be counted just now, so what was known
    /// before may no longer be true: the session is back to not looked at yet.
    ChangesUnread {
        session_id: String,
    },
    /// What the next request carries, in the order attached.
    Attached {
        session_id: String,
        items: Vec<attach::AttachedItem>,
    },
    /// What the last "Go back" replaced is back: `files` were restored.
    Redone {
        session_id: String,
        files: usize,
    },
    /// Whether `/redo` has something to bring back in this session.
    RedoAvailable {
        session_id: String,
        available: bool,
    },
    /// The agents the developer can pick in this project, the default first.
    AgentsListed {
        session_id: String,
        agents: Vec<agent_registry::AgentSummary>,
    },
    EngineChanged {
        session_id: String,
        engine: Option<String>,
    },
    /// The choices the session's engine offers for itself; empty once it has none
    /// (Sovra's own helper, or an engine that was just chosen and has not started).
    EngineOptions {
        session_id: String,
        options: Vec<engine::EngineOption>,
    },
    /// Choices made while the helper works that take hold when its current step
    /// ends ([`held`]); empty once none waits.
    ChoicesHeld {
        session_id: String,
        held: held::HeldChoices,
    },
    /// The engines whose program is on this computer, by id.
    EnginesFound {
        engines: Vec<String>,
    },
    /// Settings in the person's own `OpenCode` file that Sovra does not use, in
    /// plain words naming the file. Told once a run; shown beside Sovra's own
    /// helper's settings, not in any conversation.
    UnusedSettings {
        text: String,
    },
    /// Where signing in to an engine stands; `None` once somebody is signed in.
    EngineSignIn {
        engine: String,
        sign_in: Option<engine::EngineSignIn>,
    },
    /// Where installing an engine stands; `None` once it is installed.
    EngineInstall {
        engine: String,
        install: Option<engine::EngineInstall>,
    },
    DraftSaved {
        session_id: String,
        draft: String,
    },
    DraftFailed {
        session_id: String,
        message: String,
    },
    Archived {
        session_id: String,
    },
    TurnStarted {
        session_id: String,
        prompt: String,
    },
    /// Owned session work that uses the model without adding a user message.
    CompactionStarted {
        session_id: String,
    },
    /// A completed background result wakes the existing request without inventing
    /// another user message or resetting its undo boundary.
    ContinuationStarted {
        session_id: String,
    },
    /// All admitted model work and commands have finished, including delivery of
    /// background results. Headless callers may exit after this acknowledgement.
    SessionIdle {
        session_id: String,
    },
    /// A turn's tokens and cost, added to the session's totals.
    Usage {
        session_id: String,
        turn: usage::TurnUsage,
    },
    /// The messages waiting for this session's helper, oldest first.
    Inbox {
        session_id: String,
        messages: Vec<inbox::QueuedMessage>,
    },
    /// A waiting message reached the helper mid-turn: it shows in the conversation
    /// where the helper read it.
    Steered {
        session_id: String,
        prompt: String,
    },
    /// Streamed reply text; `thinking` marks reasoning shown only on request.
    Delta {
        session_id: String,
        thinking: bool,
        text: String,
    },
    /// The model is sending something that cannot be shown yet (a file change or
    /// command being spelled out), so the helper is preparing a step, not stalled.
    Preparing {
        session_id: String,
    },
    /// A tool call appeared or changed state.
    Call {
        session_id: String,
        call: CodeCall,
    },
    Todos {
        session_id: String,
        items: Vec<TodoItem>,
    },
    TurnEnded {
        session_id: String,
        /// Safe to show; `None` when the turn finished normally.
        error: Option<String>,
        /// Whether Undo can restore files this turn changed.
        undoable: bool,
    },
    Undone {
        session_id: String,
        files: usize,
    },
    DeviceChanged {
        session_id: String,
        device: Option<DeviceTarget>,
    },
    /// The git status of a session's folder; `None` when it is not in a repository.
    Git {
        session_id: String,
        status: Option<GitStatus>,
    },
    Committed {
        session_id: String,
        /// The new commit's hash.
        commit: String,
    },
    /// One step of [`CodeCommand::Ship`] or [`CodeCommand::MergePullRequest`]
    /// started, finished or failed. A failure ends the plan: no later step runs.
    Shipping {
        session_id: String,
        step: ship::Step,
        state: ship::ShipState,
    },
    /// The pull requests Sovra opened for sessions of `project`, as just read,
    /// each with the session that opened it. `problem` says why GitHub could not
    /// be asked, in words for the person; `list` is then what was known before.
    PullRequests {
        project: String,
        list: Vec<pull_requests::PullRequest>,
        problem: Option<String>,
    },
    /// A git action for this session failed; safe to show.
    GitFailed {
        session_id: String,
        message: String,
    },
    /// "Always allow this" saved a rule for the session's project.
    ApprovalSaved {
        session_id: String,
        rule: PermissionRule,
    },
    /// The project's saved approvals were forgotten.
    ApprovalsCleared {
        session_id: String,
    },
    /// The slash commands defined by files for this session's project.
    SlashCommandsLoaded {
        session_id: String,
        commands: Vec<SlashCommand>,
    },
    /// A one-line note for the conversation: a retry ("Attempt 2 – retrying in 4s"),
    /// older messages summarised, the session renamed from its first request.
    Notice {
        session_id: String,
        text: String,
    },
    /// The helper's question card opened (`Some`) or closed (`None`).
    Question {
        session_id: String,
        call_id: String,
        questions: Option<Vec<question::QuestionPrompt>>,
    },
    Error(String),
    /// Where a board's sign-in stands, by its `user@address`.
    BoardAccess {
        address: String,
        access: board_access::BoardAccess,
    },
    /// One project folder's entries, for the Files pane.
    Folder {
        session_id: String,
        path: String,
        entries: Vec<FolderEntry>,
        /// More entries than [`MAX_RESULTS`] exist; only the first are listed.
        truncated: bool,
    },
    /// A project file's text, for a read-only tab.
    FileOpened {
        session_id: String,
        path: String,
        text: String,
    },
    FileClosed {
        session_id: String,
        path: String,
    },
    FileSaved {
        session_id: String,
        path: String,
        text: String,
    },
    /// Files whose path contains the query.
    FilesFound {
        session_id: String,
        query: String,
        paths: Vec<String>,
        truncated: bool,
    },
    /// A folder couldn't be listed or a file couldn't be read.
    FileFailed {
        session_id: String,
        path: String,
        message: String,
    },
}

/// What the Code tab knows about one session's repository.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionGit {
    /// `None` until the first status arrives, and when the folder is not a repository.
    pub status: Option<GitStatus>,
    /// Whether a status has arrived at all, so "not a repository" can be told apart
    /// from "not checked yet".
    pub checked: bool,
    pub last_commit: Option<String>,
    pub error: Option<String>,
}

/// The Code tab's sessions, folded from [`CodeEvent`]s.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodeState {
    /// Most recently opened first.
    pub sessions: Vec<CodeSessionSummary>,
    pub active: Option<String>,
    pub sandboxed: bool,
    pub loaded: bool,
    pub error: Option<String>,
    /// The last message said to several agents, and what became of it for each
    /// ([`CodeEvent::AgentsTold`]).
    pub told: Option<(String, Vec<feature::Reached>)>,
    pub instructions: BTreeMap<String, Vec<ProjectInstruction>>,
    pub draft_errors: BTreeMap<String, String>,
    pub transcripts: Transcripts,
    /// Sparse. Provider and session lists never scan transcripts while rendering.
    pub subagent_counts: BTreeMap<String, usize>,
    pub goals: BTreeMap<String, goal::GoalState>,
    pub git: BTreeMap<String, SessionGit>,
    pub git_map: Option<std::sync::Arc<git_map::Report>>,
    /// Rules saved with "Always allow this" during this run, per session.
    pub approvals: BTreeMap<String, Vec<PermissionRule>>,
    /// Slash commands from files, per session.
    pub slash_commands: BTreeMap<String, Vec<SlashCommand>>,
    /// The question card waiting for an answer, per session: its call id and questions.
    pub questions: BTreeMap<String, (String, Vec<question::QuestionPrompt>)>,
    /// What the Files pane and the file tabs show, per session.
    pub files: BTreeMap<String, SessionFiles>,
    /// Boards being set up for Deploy, by `user@address`.
    pub board_access: BTreeMap<String, board_access::BoardAccess>,
    /// Engines whose program is on this computer; `None` until Sovra has looked.
    pub engines_found: Option<Vec<String>>,
    /// See [`CodeEvent::UnusedSettings`].
    pub unused_settings: Option<String>,
    /// Engines being installed, or whose install failed, by id.
    pub engine_installs: BTreeMap<String, engine::EngineInstall>,
    /// Engines nobody is signed in to, and how signing in stands, by id.
    pub engine_sign_ins: BTreeMap<String, engine::EngineSignIn>,
    /// The choices each session's engine offers for itself.
    pub engine_options: BTreeMap<String, Vec<engine::EngineOption>>,
    /// Choices waiting for an agent's current step to end, by session.
    pub held: BTreeMap<String, held::HeldChoices>,
    /// Messages typed while the helper works, by session.
    pub inbox: BTreeMap<String, Vec<inbox::QueuedMessage>>,
    /// The agents each session's picker offers, from its last listing.
    pub agents: BTreeMap<String, Vec<agent_registry::AgentSummary>>,
    /// Sessions where `/redo` can bring back what "Go back" replaced.
    pub redo: std::collections::BTreeSet<String>,
    /// What each session's next request carries.
    pub attached: BTreeMap<String, Vec<attach::AttachedItem>>,
    /// Open terminals by session, project or sign-in key, then by number.
    pub consoles: BTreeMap<String, BTreeMap<u32, console::ConsoleScreen>>,
    /// What Run starts by itself and the page it opened, per session.
    pub live: BTreeMap<String, live_output::LiveOutput>,
    /// Services each session's project suggests.
    pub suggested_services: BTreeMap<String, Vec<SuggestedService>>,
    /// Each session's last review: what it was compared with, the files, and how
    /// many more did not fit.
    pub reviews: BTreeMap<String, (Option<String>, Vec<FileChange>, usize)>,
    /// What each session changed, as last counted. No entry means Sovra has not
    /// looked yet, which is not the same as nothing having changed
    /// ([`changes::SessionChanges::none_changed`]).
    pub changes: BTreeMap<String, changes::SessionChanges>,
    /// How each session's last [`CodeCommand::Ship`] stands: the step running now,
    /// or the one it stopped at and why. No entry once it went through.
    pub shipping: BTreeMap<String, ship::Progress>,
    /// The pull requests Sovra opened, by project, as last read.
    pub pull_requests: BTreeMap<String, pull_requests::Watched>,
    /// Every agent at a glance, and which ones are waiting for the person.
    pub board: board::AgentBoard,
    /// The last things each agent wrote and did, as plain text, for every session
    /// and not only the open one.
    pub tails: BTreeMap<String, tail::LiveTail>,
    /// The time the next event is folded at; whoever owns the state sets it, so the
    /// reducer reads no clock.
    pub clock: crate::Timestamp,
    /// The project in front and the ones taken off the list ([`projects`]).
    pub projects: projects::ProjectChoice,
}

/// At most this many file tabs stay open; the oldest closes first.
pub const MAX_OPEN_FILES: usize = 8;

/// A read-only file tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFile {
    /// Project-relative, `/`-separated.
    pub path: String,
    pub text: String,
}

/// The last find-a-file answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoundFiles {
    pub query: String,
    pub paths: Vec<String>,
    pub truncated: bool,
}

/// The Files pane and the file tabs of one session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionFiles {
    /// Listed folders by project-relative path; the project folder is `""`.
    pub folders: BTreeMap<String, Found<FolderEntry>>,
    /// Open tabs, oldest first; the last one opened is the active tab.
    pub open: Vec<OpenFile>,
    /// The tab in front, when any is open.
    pub active: Option<String>,
    pub found: Option<FoundFiles>,
    /// The last folder or file that couldn't be read, and why.
    pub error: Option<(String, String)>,
}

impl SessionFiles {
    pub fn active_file(&self) -> Option<&OpenFile> {
        let active = self.active.as_deref()?;
        self.open.iter().find(|file| file.path == active)
    }

    fn opened(&mut self, path: &str, text: &str) {
        self.open.retain(|file| file.path != path);
        self.open.push(OpenFile {
            path: path.to_owned(),
            text: text.to_owned(),
        });
        if self.open.len() > MAX_OPEN_FILES {
            self.open.remove(0);
        }
        self.active = Some(path.to_owned());
        self.error = None;
    }

    fn closed(&mut self, path: &str) {
        let Some(at) = self.open.iter().position(|file| file.path == path) else {
            return;
        };
        self.open.remove(at);
        if self.active.as_deref() == Some(path) {
            // The neighbour on the left, as editors do; else the first remaining tab.
            self.active = self
                .open
                .get(at.saturating_sub(1))
                .or_else(|| self.open.first())
                .map(|file| file.path.clone());
        }
    }
}

impl CodeState {
    /// "Who does the work": Sovra and every helper, each ready, needing sign-in or
    /// not on this computer. `None` until Sovra has looked for them. `windows` is
    /// whether this computer runs Windows, where no installer runs.
    pub fn helpers(&self, windows: bool) -> Option<Vec<engine::HelperRow>> {
        let found = self.engines_found.as_deref()?;
        Some(engine::helper_rows(
            found,
            |id| self.engine_sign_ins.contains_key(id),
            windows,
        ))
    }

    /// Whether `event` is only newer output of a terminal that is open already. A busy
    /// one says so 25 times a second. Asked before the event is folded.
    pub fn only_newer_output(&self, event: &CodeEvent) -> bool {
        let CodeEvent::Console {
            session_id,
            console,
            screen: Some(screen),
        } = event
        else {
            return false;
        };
        self.consoles
            .get(session_id)
            .and_then(|open| open.get(console))
            .is_some_and(|before| before.ended == screen.ended)
    }

    /// The project in front ([`projects::current`]).
    pub fn current_project(&self) -> Option<String> {
        projects::current(&self.sessions, &self.projects, self.active_session())
    }

    /// Whether **All projects** shows: every project's agents, each under its
    /// project.
    pub fn all_projects(&self) -> bool {
        self.projects.everything
    }

    /// The project shown alone: the one in front, or `None` under **All projects**.
    fn shown_project(&self) -> Option<String> {
        self.current_project().filter(|_| !self.all_projects())
    }

    /// Every project for the list, the one shown marked (none under **All
    /// projects**). The one in front is listed either way.
    pub fn project_entries(&self) -> Vec<projects::ProjectEntry> {
        let current = self.current_project();
        let mut list = projects::entries(
            &self.sessions,
            &self.board,
            &self.projects,
            current.as_deref(),
        );
        if self.all_projects() {
            for project in &mut list {
                project.current = false;
            }
        }
        list
    }

    /// The agents the Code page shows: the project in front's, or every
    /// project's under **All projects**.
    pub fn project_board(&self) -> board::AgentBoard {
        self.board.in_project(self.shown_project().as_deref())
    }

    fn count_subagents(&mut self, session_id: &str) {
        let Some(transcript) = self.transcripts.get(session_id) else {
            return;
        };
        let count = transcript.subagents().count();
        if count == 0 {
            self.subagent_counts.remove(session_id);
        } else {
            self.subagent_counts.insert(session_id.to_owned(), count);
        }
    }

    pub fn apply(&mut self, event: &CodeEvent) {
        self.board.apply(event, self.clock);
        match event {
            CodeEvent::SubagentCounts(counts) => self.subagent_counts.clone_from(counts),
            CodeEvent::Projects(choice) => self.projects = choice.clone(),
            CodeEvent::GitMap(report) => {
                if self.git_map.as_ref().is_none_or(|current| current.request <= report.request) {
                    if let Ok(Some(repo)) = &report.result {
                        self.board.refresh_checkout_labels(&report.project, repo);
                    }
                    self.git_map = Some(report.clone());
                }
            }
            CodeEvent::BroughtIn { session_id, .. } => {
                self.git.entry(session_id.clone()).or_default().error = None;
                let said = self.board.get(session_id).map_or_else(
                    || "The changes are in the project now.".to_owned(),
                    |card| bring_in::brought_in(&card.title, &card.project),
                );
                let transcript = self.transcript(session_id);
                transcript.notice(&said);
                // Undo would put back only the agent's copy, which the project no
                // longer depends on: it is not offered after the work went in.
                transcript.undoable = false;
                self.error = None;
            }
            // The card says why, with what to do; an older failure would only
            // repeat it in other words.
            CodeEvent::NotBroughtIn { session_id, .. }
            | CodeEvent::CopyWorkStarted { session_id } => {
                self.git.entry(session_id.clone()).or_default().error = None;
            }
            CodeEvent::ProjectChangesSaved { session_id, files } => {
                self.git.entry(session_id.clone()).or_default().error = None;
                self.transcript(session_id).notice(&if *files == 1 {
                    "The project's change in 1 file is saved. This session's work can be brought in now.".to_owned()
                } else {
                    format!("The project's changes in {files} files are saved. This session's work can be brought in now.")
                });
            }
            CodeEvent::GoalChanged { session_id, goal } => {
                if self
                    .sessions
                    .iter()
                    .any(|session| session.id == *session_id)
                {
                    match goal {
                        Some(goal) => {
                            self.goals.insert(session_id.clone(), goal.clone());
                        }
                        None => {
                            self.goals.remove(session_id);
                        }
                    }
                }
            }
            CodeEvent::GoalAccepted { .. } => self.error = None,
            CodeEvent::Loaded {
                sessions,
                sandboxed,
            } => {
                self.sandboxed = *sandboxed;
                self.sessions = sessions
                    .iter()
                    .map(|session| session.for_display(*sandboxed))
                    .collect();
                self.loaded = true;
                self.tails.retain(|id, _| {
                    self.sessions
                        .iter()
                        .any(|session| session.id == *id && !session.archived)
                });
                self.goals.clear();
                self.error = None;
                self.instructions.retain(|id, _| {
                    self.sessions
                        .iter()
                        .any(|session| session.id == *id && !session.archived)
                });
                let keep = self
                    .active
                    .as_deref()
                    .is_some_and(|id| self.open_session(id).is_some());
                if !keep {
                    self.active = self.first_open_here().or_else(|| self.first_open());
                }
            }
            CodeEvent::Opened(session) => {
                // The runtime saves the same choice and says so with `Projects`.
                self.projects.follow(session);
                self.sessions.retain(|existing| existing.id != session.id);
                let session = session.for_display(self.sandboxed);
                self.active = Some(session.id.clone());
                self.sessions.insert(0, session);
                self.error = None;
            }
            CodeEvent::Renamed { session_id, title } => {
                if let Some(session) = self.sessions.iter_mut().find(|s| s.id == *session_id) {
                    session.title.clone_from(title);
                    self.error = None;
                }
            }
            CodeEvent::InstructionsLoaded { session_id, files } => {
                if self.open_session(session_id).is_some() {
                    self.instructions.insert(session_id.clone(), files.clone());
                }
            }
            CodeEvent::LanguageChanged {
                session_id,
                language,
            } => {
                if let Some(session) = self.sessions.iter_mut().find(|s| s.id == *session_id) {
                    session.language.clone_from(language);
                    self.error = None;
                }
            }
            CodeEvent::ThinkingChanged { session_id, level } => {
                if let Some(session) = self.sessions.iter_mut().find(|s| s.id == *session_id) {
                    session.thinking = *level;
                    self.error = None;
                }
            }
            CodeEvent::ModeChanged { session_id, mode } => {
                let sandboxed = self.sandboxed;
                if let Some(session) = self
                    .sessions
                    .iter_mut()
                    .find(|session| session.id == *session_id)
                {
                    session.mode = mode.effective(sandboxed);
                    self.error = None;
                }
            }
            CodeEvent::ModelChanged { session_id, model } => {
                if let Some(session) = self.sessions.iter_mut().find(|s| s.id == *session_id) {
                    session.model.clone_from(model);
                    self.error = None;
                }
            }
            CodeEvent::AgentChanged { session_id, agent } => {
                if let Some(session) = self.sessions.iter_mut().find(|s| s.id == *session_id) {
                    session.agent.clone_from(agent);
                    self.error = None;
                }
            }
            CodeEvent::AgentsListed { session_id, agents } => {
                self.agents.insert(session_id.clone(), agents.clone());
            }
            CodeEvent::RedoAvailable {
                session_id,
                available,
            } => {
                if *available {
                    self.redo.insert(session_id.clone());
                } else {
                    self.redo.remove(session_id);
                }
            }
            CodeEvent::Console {
                session_id,
                console,
                screen,
            } => match screen {
                Some(screen) => {
                    let previous = self.consoles
                        .entry(session_id.clone())
                        .or_default()
                        .insert(*console, screen.clone());
                    // A successful retry dismisses the launch error. Subsequent
                    // frames arrive in the background and must leave errors alone.
                    if previous.is_none() {
                        self.error = None;
                    }
                }
                None => {
                    if let Some(open) = self.consoles.get_mut(session_id) {
                        open.remove(console);
                        if open.is_empty() {
                            self.consoles.remove(session_id);
                        }
                    }
                }
            },
            CodeEvent::LiveOutput { session_id, live } => {
                let pressed = |live: &live_output::LiveOutput| {
                    let run = live.run.as_ref()?;
                    (run.started_by == live_output::StartedBy::Sovra).then_some(run.number)
                };
                let before = self.live.insert(session_id.clone(), live.clone());
                // A start that went through answers the one that was refused.
                let started = pressed(live);
                if started.is_some() && started != before.as_ref().and_then(pressed) {
                    self.error = None;
                }
            }
            CodeEvent::SuggestedServices {
                session_id,
                services,
            } => {
                if services.is_empty() {
                    self.suggested_services.remove(session_id);
                } else {
                    self.suggested_services
                        .insert(session_id.clone(), services.clone());
                }
            }
            CodeEvent::Reviewed {
                session_id,
                base,
                files,
                more,
            } => {
                self.reviews
                    .insert(session_id.clone(), (base.clone(), files.clone(), *more));
            }
            CodeEvent::Changes {
                session_id,
                against,
                files,
                more,
                unsaved,
            } => {
                self.changes.insert(
                    session_id.clone(),
                    changes::SessionChanges {
                        against: against.clone(),
                        files: files.clone(),
                        more: *more,
                        unsaved: *unsaved,
                    },
                );
            }
            CodeEvent::ChangesUnread { session_id } => {
                self.changes.remove(session_id);
            }
            CodeEvent::Shipping {
                session_id,
                step,
                state,
            } => {
                let progress = self.shipping.entry(session_id.clone()).or_default();
                progress.apply(*step, state);
                if progress.idle() {
                    self.shipping.remove(session_id);
                }
            }
            CodeEvent::PullRequests {
                project,
                list,
                problem,
            } => {
                let clock = self.clock;
                self.pull_requests
                    .entry(project.clone())
                    .or_default()
                    .read(list, problem.as_deref(), clock);
            }
            CodeEvent::Attached { session_id, items } => {
                if items.is_empty() {
                    self.attached.remove(session_id);
                } else {
                    self.attached.insert(session_id.clone(), items.clone());
                }
            }
            CodeEvent::Redone { session_id, .. } => {
                self.redo.remove(session_id);
                self.error = None;
            }
            CodeEvent::EngineChanged { session_id, engine } => {
                if let Some(session) = self.sessions.iter_mut().find(|s| s.id == *session_id) {
                    session.engine.clone_from(engine);
                    self.engine_options.remove(session_id);
                    self.held.remove(session_id);
                    self.error = None;
                }
            }
            CodeEvent::EngineOptions {
                session_id,
                options,
            } => {
                if options.is_empty() {
                    self.engine_options.remove(session_id);
                } else {
                    self.engine_options
                        .insert(session_id.clone(), options.clone());
                }
            }
            CodeEvent::ChoicesHeld { session_id, held } => {
                if held.is_empty() {
                    self.held.remove(session_id);
                } else {
                    self.held.insert(session_id.clone(), held.clone());
                }
            }
            CodeEvent::EnginesFound { engines } => {
                self.engines_found = Some(engines.clone());
            }
            CodeEvent::UnusedSettings { text } => {
                self.unused_settings = Some(text.clone());
            }
            CodeEvent::EngineSignIn { engine, sign_in } => match sign_in {
                Some(sign_in) => {
                    self.engine_sign_ins.insert(engine.clone(), sign_in.clone());
                }
                None => {
                    self.engine_sign_ins.remove(engine);
                }
            },
            CodeEvent::EngineInstall { engine, install } => match install {
                Some(install) => {
                    self.engine_installs.insert(engine.clone(), install.clone());
                }
                None => {
                    self.engine_installs.remove(engine);
                }
            },
            CodeEvent::DraftSaved { session_id, draft } => {
                if let Some(session) = self.sessions.iter_mut().find(|s| s.id == *session_id) {
                    session.draft.clone_from(draft);
                    self.draft_errors.remove(session_id);
                }
            }
            CodeEvent::DraftFailed {
                session_id,
                message,
            } => {
                self.draft_errors
                    .insert(session_id.clone(), message.clone());
            }
            CodeEvent::Archived { session_id } => {
                if let Some(session) = self
                    .sessions
                    .iter_mut()
                    .find(|session| session.id == *session_id)
                {
                    session.archived = true;
                    // Its number is free for the next agent.
                    session.number = None;
                    self.error = None;
                }
                self.tails.remove(session_id);
                self.changes.remove(session_id);
                self.held.remove(session_id);
                self.instructions.remove(session_id);
                self.git.remove(session_id);
                self.slash_commands.remove(session_id);
                self.questions.remove(session_id);
                self.files.remove(session_id);
                self.live.remove(session_id);
                if self.active.as_deref() == Some(session_id.as_str()) {
                    self.active = self.first_open_here().or_else(|| self.first_open());
                }
            }
            CodeEvent::ConversationRestored {
                session_id,
                transcript,
            } => {
                let mut tail = tail::LiveTail::from_transcript(transcript);
                tail.restored = true;
                self.tails.insert(session_id.clone(), tail);
                self.transcripts
                    .insert(session_id.clone(), transcript.clone());
                self.count_subagents(session_id);
                self.questions.remove(session_id);
            }
            CodeEvent::Peeked {
                session_id,
                transcript,
                error,
            } => {
                // Only an open session has a pane to fill.
                if self.open_session(session_id).is_none() {
                    return;
                }
                let known = self
                    .tails
                    .get(session_id)
                    .is_some_and(|tail| tail.restored);
                if let Some(saved) = transcript
                    && !known
                {
                    // Anything already here was said about the session before it
                    // was started (a note that its changes were brought in): it
                    // belongs after what was saved, not instead of it.
                    let merged = match self.transcripts.remove(session_id) {
                        Some(later) => saved.clone().followed_by(later),
                        None => saved.clone(),
                    };
                    self.tails
                        .insert(session_id.clone(), tail::LiveTail::from_transcript(&merged));
                    self.transcripts.insert(session_id.clone(), merged);
                    self.count_subagents(session_id);
                }
                let tail = self.tail(session_id);
                tail.restored = true;
                tail.problem.clone_from(error);
            }
            CodeEvent::TurnStarted { session_id, prompt } => {
                self.transcript(session_id).start(prompt);
                let tail = self.tail(session_id);
                // A session that runs has already been given what was saved for it.
                tail.restored = true;
                tail.message(prompt);
                self.error = None;
            }
            CodeEvent::CompactionStarted { session_id } => {
                const NOTE: &str = "Summarising older messages…";
                let transcript = self.transcript(session_id);
                transcript.running = true;
                transcript.notice(NOTE);
                let tail = self.tail(session_id);
                tail.restored = true;
                tail.note(NOTE, false);
            }
            CodeEvent::ContinuationStarted { session_id } => {
                const NOTE: &str = "Continuing after a background command finished…";
                let transcript = self.transcript(session_id);
                transcript.running = true;
                transcript.notice(NOTE);
                let tail = self.tail(session_id);
                tail.restored = true;
                tail.note(NOTE, false);
            }
            // Only what the window shows by itself depends on a phone asking.
            CodeEvent::AskedByPhone
            | CodeEvent::OpenedByPhone { .. }
            // A suggested folder fills the Start page's folder box; no project
            // changes until the person accepts a folder.
            | CodeEvent::TerminalAgents(_)
            | CodeEvent::Integration(_)
            | CodeEvent::SessionIdle { .. }
            | CodeEvent::FolderSuggested { .. }
            | CodeEvent::FolderMissing { .. }
            // The page that started the agent asks; nothing is kept here.
            | CodeEvent::AgentFolderMissing { .. } | CodeEvent::StartingPointNeeded { .. }
            | CodeEvent::StartingPointSaved { .. }
            // The board has already taken these in.
            | CodeEvent::CopyChanges { .. }
            | CodeEvent::CopyBehind { .. }
            | CodeEvent::Seen { .. }
            | CodeEvent::Unfinished { .. }
            // Only the board keeps what a request runs on.
            | CodeEvent::ModelInUse { .. }
            | CodeEvent::Leftovers { .. } => {}
            CodeEvent::Inbox {
                session_id,
                messages,
            } => {
                if messages.is_empty() {
                    self.inbox.remove(session_id);
                } else {
                    self.inbox.insert(session_id.clone(), messages.clone());
                }
            }
            CodeEvent::Usage { session_id, turn } => {
                self.transcript(session_id).usage.add_turn(turn);
            }
            CodeEvent::AgentsTold { message, reached } => {
                self.told = Some((message.clone(), reached.clone()));
            }
            CodeEvent::Steered { session_id, prompt } => {
                self.transcript(session_id).steered(prompt);
                self.tail(session_id).message(prompt);
            }
            CodeEvent::Delta {
                session_id,
                thinking,
                text,
            } => {
                self.transcript(session_id).delta(*thinking, text);
                // Thinking is shown only on request, in the conversation itself.
                if !thinking {
                    self.tail(session_id).said(text);
                }
            }
            CodeEvent::Preparing { session_id } => self.transcript(session_id).preparing(),
            CodeEvent::Call { session_id, call } => {
                self.transcript(session_id).call(call);
                self.tail(session_id).call(call);
                if call.kind == CallKind::Subagent {
                    self.count_subagents(session_id);
                }
            }
            CodeEvent::Todos { session_id, items } => {
                self.transcript(session_id).todos.clone_from(items);
            }
            CodeEvent::TurnEnded {
                session_id,
                error,
                undoable,
            } => {
                // A card can't outlive its turn.
                self.questions.remove(session_id);
                self.transcript(session_id).end(error.as_deref(), *undoable);
                self.tail(session_id).ended(error.as_deref());
                // An old subagent can fall out of the bounded transcript.
                if self.subagent_counts.contains_key(session_id) {
                    self.count_subagents(session_id);
                }
            }
            CodeEvent::Undone { session_id, files } => self.transcript(session_id).undone(*files),
            CodeEvent::Notice { session_id, text } => {
                self.transcript(session_id).notice(text);
                self.tail(session_id).note(text, false);
            }
            CodeEvent::DeviceChanged { session_id, device } => {
                if let Some(session) = self.sessions.iter_mut().find(|s| s.id == *session_id) {
                    session.device.clone_from(device);
                    self.error = None;
                }
            }
            CodeEvent::Git { session_id, status } => {
                // Other open sessions see the same files, but keep their own
                // errors and save confirmations. Don't duplicate a large status
                // for every historic conversation in a folder.
                if let Some(source) = self.board.get(session_id) {
                    for (id, other) in &mut self.git {
                        if id != session_id && self.board.get(id).is_some_and(|card|
                            projects::same(&source.folder, &card.folder)) {
                            other.status.clone_from(status);
                            other.checked = true;
                        }
                    }
                }
                let git = self.git.entry(session_id.clone()).or_default();
                git.status.clone_from(status);
                git.checked = true;
                git.error = None;
            }
            CodeEvent::Committed { session_id, commit } => {
                let git = self.git.entry(session_id.clone()).or_default();
                git.last_commit = Some(commit.clone());
                git.error = None;
            }
            CodeEvent::GitFailed {
                session_id,
                message,
            } => self.git.entry(session_id.clone()).or_default().error = Some(message.clone()),
            CodeEvent::ApprovalSaved { session_id, rule } => {
                let saved = self.approvals.entry(session_id.clone()).or_default();
                if !saved.contains(rule) {
                    saved.push(rule.clone());
                }
            }
            CodeEvent::ApprovalsCleared { session_id } => {
                self.approvals.remove(session_id);
            }
            CodeEvent::Folder {
                session_id,
                path,
                entries,
                truncated,
            } => {
                let files = self.files.entry(session_id.clone()).or_default();
                files.folders.insert(
                    path.clone(),
                    Found {
                        items: entries.clone(),
                        truncated: *truncated,
                    },
                );
                files.error = None;
            }
            CodeEvent::FileOpened {
                session_id,
                path,
                text,
            } => self
                .files
                .entry(session_id.clone())
                .or_default()
                .opened(path, text),
            CodeEvent::FileClosed { session_id, path } => {
                if let Some(files) = self.files.get_mut(session_id) {
                    files.closed(path);
                }
            }
            CodeEvent::FileSaved {
                session_id,
                path,
                text,
            } => {
                if let Some(files) = self.files.get_mut(session_id) {
                    if let Some(file) = files.open.iter_mut().find(|file| file.path == *path) {
                        file.text.clone_from(text);
                    }
                    files.error = None;
                }
            }
            CodeEvent::FilesFound {
                session_id,
                query,
                paths,
                truncated,
            } => {
                self.files.entry(session_id.clone()).or_default().found = Some(FoundFiles {
                    query: query.clone(),
                    paths: paths.clone(),
                    truncated: *truncated,
                });
            }
            CodeEvent::FileFailed {
                session_id,
                path,
                message,
            } => {
                self.files.entry(session_id.clone()).or_default().error =
                    Some((path.clone(), message.clone()));
            }
            CodeEvent::Question {
                session_id,
                call_id,
                questions,
            } => {
                self.tail(session_id).question(call_id, questions.as_deref());
                match questions {
                Some(questions) => {
                    self.questions
                        .insert(session_id.clone(), (call_id.clone(), questions.clone()));
                }
                None => {
                    if self
                        .questions
                        .get(session_id)
                        .is_some_and(|(open, _)| open == call_id)
                    {
                        self.questions.remove(session_id);
                    }
                }
                }
            }
            CodeEvent::SlashCommandsLoaded {
                session_id,
                commands,
            } => {
                self.slash_commands
                    .insert(session_id.clone(), commands.clone());
            }
            CodeEvent::BoardAccess { address, access } => {
                self.board_access
                    .insert(address.trim().to_owned(), access.clone());
            }
            CodeEvent::AgentNotStarted { message, .. }
            | CodeEvent::CopyNotPossible {
                reason: message, ..
            }
            | CodeEvent::Error(message) => {
                self.error = Some(message.clone());
            }
        }
    }

    fn transcript(&mut self, session_id: &str) -> &mut CodeTranscript {
        self.transcripts.entry_mut(session_id)
    }

    fn tail(&mut self, session_id: &str) -> &mut tail::LiveTail {
        self.tails.entry(session_id.to_owned()).or_default()
    }

    /// Whether a pane for this session should ask for its saved conversation
    /// ([`CodeCommand::Peek`]): it is open, and nothing has yet said what was saved
    /// for it. False again as soon as the answer, or the session's own start,
    /// arrives. The asker remembers that it asked, so it asks once.
    pub fn wants_peek(&self, session_id: &str) -> bool {
        self.open_session(session_id).is_some()
            && !self.tails.get(session_id).is_some_and(|tail| tail.restored)
    }

    /// The session the tab shows, when one is open.
    pub fn active_session(&self) -> Option<&CodeSessionSummary> {
        self.active.as_deref().and_then(|id| self.open_session(id))
    }

    fn open_session(&self, id: &str) -> Option<&CodeSessionSummary> {
        self.sessions
            .iter()
            .find(|session| session.id == id && !session.archived)
    }

    fn first_open(&self) -> Option<String> {
        self.sessions
            .iter()
            .find(|session| !session.archived)
            .map(|session| session.id.clone())
    }

    /// The latest agent on the list in the project in front, so reopening one
    /// never takes the person to another project.
    fn first_open_here(&self) -> Option<String> {
        let here = self.current_project()?;
        self.sessions
            .iter()
            .find(|session| !session.archived && projects::same(&board::project_of(session), &here))
            .map(|session| session.id.clone())
    }

    /// The pull request Sovra opened for a session, as last read.
    pub fn pull_request_of(&self, session_id: &str) -> Option<&pull_requests::PullRequest> {
        self.pull_requests
            .values()
            .find_map(|watched| watched.of_session(session_id))
    }

    /// The git state of the project folder a session's own copy belongs to: what
    /// any session working in that folder last read.
    fn project_git(&self, card: &board::AgentCard) -> Option<&SessionGit> {
        self.git.iter().find_map(|(id, git)| {
            self.board
                .get(id)
                .filter(|other| !other.own_copy && projects::same(&other.folder, &card.project))
                .map(|_| git)
        })
    }

    /// Where a session's work stands on its way into the project or a pull
    /// request, with the step running or failed. `message` is what **Save
    /// changes** would save under. `None` until git has been read for it.
    pub fn ship(&self, session_id: &str, message: String) -> Option<ship::Ship> {
        let card = self.board.get(session_id)?;
        let facts = ship::Facts::read(
            card,
            self.changes.get(session_id),
            self.git.get(session_id),
            self.project_git(card),
            self.pull_request_of(session_id),
        )?;
        Some(ship::Ship::new(
            facts.stage(),
            facts.place,
            self.shipping.get(session_id),
            message,
        ))
    }

    /// Whether `session_id` is an agent the page shows: of the project in front,
    /// or any under **All projects**.
    pub fn is_here(&self, session_id: &str) -> bool {
        let Some(here) = self.shown_project() else {
            return true;
        };
        self.sessions
            .iter()
            .find(|session| session.id == session_id)
            .is_some_and(|session| projects::same(&board::project_of(session), &here))
    }
}

#[cfg(test)]
mod tests;
