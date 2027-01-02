//! The Code workspace: project sessions, the helper's conversation with every tool
//! call and change, approval cards, and a composer with durable drafts. Domain state
//! belongs to the shell; this view only renders it and sends commands.

mod agents;
mod attach;
mod box_size;
mod cockpit;
mod columns;
mod console;
mod files;
mod git;
mod git_map;
mod goal;
mod helpers;
mod inbox;
mod live_output;
mod names;
mod new_agent;
mod panes;
mod review;
mod rows;
mod session_list;
mod several;
mod talk_rows;
mod terminal_agents;
mod transcript;
pub(crate) mod unfinished;
mod waiting;

use sovra_core::code::engine::EngineInstall;
use sovra_core::code::entry::NewProject;
use sovra_core::code::held::{HeldChoices, HeldSetting};
use sovra_core::code::more::{self, MoreSection, mode_hint, mode_slug};
use sovra_core::code::panes::Pane;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputEvent, InputState, MoveDown, MoveUp, Textarea, TextareaState},
    searchable_list::SearchableVec,
    select::{Select, SelectEvent},
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, ClipboardItem, Context, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, KeyBinding, ListState, ParentElement as _, Render, Role,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _,
    WeakEntity, Window, div, list,
};
use gpui_kit::{assets::IconName, prelude::FluentBuilder as _};
use sovra_core::{
    Command, NavTab,
    code::{
        CodeCommand, CodeEvent, CodeModelChoice, CodeSessionSummary, CodeState, CodeTranscript,
        LANGUAGES, PermissionMode,
        engine::{
            BUILT_IN_NAME, ENGINES, EngineAbilities, EngineOption, HELPER_SKILL, HelperChoice,
            helper_choice, helper_slash_input,
        },
        readout,
    },
    models::ModelKey,
};

use crate::{
    RuntimeClient, Shell,
    design::{self, SovraStyled as _, Surface, TextRole},
    widgets::select::{Choice, Selector, selector},
};
use agents::SessionRow;

pub(crate) fn waiting_for_you(board: &sovra_core::code::board::AgentBoard) -> usize {
    board.wants_a_look() + terminal_agents::waiting(&board.terminal)
}

/// The picker's value for Sovra's own helper; every other value is an engine id.
const BUILT_IN_HELPER: &str = "sovra";
/// The least room, in points, for the nine buttons of a narrow top bar with a gap
/// between them. With less they touch and each is [`TOUCHING_BUTTON`] wide.
const NINE_BUTTONS: u16 = 326;
/// How wide a button of the narrowest top bar is, in points: nine of them fit where
/// eight of the usual width did, so the Cockpit did not cost that bar a second row.
const TOUCHING_BUTTON: u16 = 28;
/// The least room, in points, for every button of a session's top bar on one row, most
/// of them without words, and for all of them with words. Both hold with a name of
/// `NAME_ROOM` and a count of waiting sessions.
const ONE_ROW: u16 = 1_020;
const EVERY_WORD: u16 = 1_524;
/// The same with words on all but **New project** and **New session**.
const MOST_WORDS: u16 = 1_364;
/// The least room, in points, for the first of a session's two rows with the word on
/// the **Cockpit** tab. With less the tab is its icon.
const TABS_WITH_WORDS: u16 = 700;
/// What the word on the **Cockpit** tab takes. With less room than that past
/// `ONE_ROW` the tab is its icon, so a session's buttons keep to one row.
const COCKPIT_WORD: u16 = 84;
/// What **Projects** and the four tabs take on a page without a session: a word on
/// each but the Cockpit, the gaps between them and the bar's own edges.
const TABS_ROOM: u16 = 534;
/// What **New project** or **New session** adds to that row as an icon, and what
/// its words add to that.
const START_BUTTON: u16 = 40;
const START_WORDS: u16 = 118;
/// What a count of waiting sessions adds to a tab.
const COUNT_ROOM: u16 = 28;
/// What a project's name has at least on that row before it is cut.
const NAME_ROOM: u16 = 150;
/// What the project's buttons take beside its name on a row of their own.
const BESIDE_NAME: u16 = 420;
/// What a board adds: its own name and **Deploy**.
const BOARD_ROOM: u16 = 330;
const OPEN_AGENT_FIRST: &str =
    "Open a session in this project first, then choose who does the coding.";
/// Ids for the chosen helper's own choices, in the order it offers them.
const ENGINE_CHOICE_FIELDS: [(&str, &str); 2] = [
    ("code-helper-choice-1-field", "code-helper-choice-1"),
    ("code-helper-choice-2-field", "code-helper-choice-2"),
];

gpui_kit::actions!(
    code_workspace,
    [
        OpenProject,
        NewAgent,
        ShowAgents,
        ToggleSessions,
        ClosePanel,
        ToggleFiles,
        FindFile,
        CycleMode,
        SaveOpenFile,
        // In a terminal these keys are the program's, not Sovra's: see `terminal_keys`.
        TerminalEscape,
        TerminalTab,
        TerminalBackTab,
        TerminalNewLine,
        // The Agents page: go to an agent by its own number, wherever its pane is.
        GoToAgent1,
        GoToAgent2,
        GoToAgent3,
        GoToAgent4,
        GoToAgent5,
        GoToAgent6,
        GoToAgent7,
        GoToAgent8,
        GoToAgent9,
        NextAgent,
        PreviousAgent,
        NextNeedsYou,
        WriteToAgent,
        TellSeveral,
        OpenPane,
        // In a pane: read what does not fit, without a mouse.
        PaneLineUp,
        PaneLineDown,
        PanePageUp,
        PanePageDown
    ]
);

/// A shortcut with the key this computer holds for them: Cmd on a Mac, Ctrl elsewhere.
macro_rules! chord {
    ($keys:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd", $keys)
        } else {
            concat!("ctrl", $keys)
        }
    };
}

pub(crate) fn init(cx: &mut App) {
    let workspace = Some("CodeWorkspace");
    cx.bind_keys([
        KeyBinding::new(chord!("-1"), GoToAgent1, workspace),
        KeyBinding::new(chord!("-2"), GoToAgent2, workspace),
        KeyBinding::new(chord!("-3"), GoToAgent3, workspace),
        KeyBinding::new(chord!("-4"), GoToAgent4, workspace),
        KeyBinding::new(chord!("-5"), GoToAgent5, workspace),
        KeyBinding::new(chord!("-6"), GoToAgent6, workspace),
        KeyBinding::new(chord!("-7"), GoToAgent7, workspace),
        KeyBinding::new(chord!("-8"), GoToAgent8, workspace),
        KeyBinding::new(chord!("-9"), GoToAgent9, workspace),
        // Some keyboards report the bracket with Shift as a brace; both are bound.
        KeyBinding::new(chord!("-shift-]"), NextAgent, workspace),
        KeyBinding::new(chord!("-}"), NextAgent, workspace),
        KeyBinding::new(chord!("-shift-["), PreviousAgent, workspace),
        KeyBinding::new(chord!("-{"), PreviousAgent, workspace),
        KeyBinding::new(chord!("-shift-u"), NextNeedsYou, workspace),
        // A chord, not a letter: it works while a message is being typed and never
        // takes a letter out of one.
        KeyBinding::new(chord!("-shift-m"), WriteToAgent, workspace),
        KeyBinding::new(chord!("-shift-b"), TellSeveral, workspace),
        KeyBinding::new("enter", OpenPane, Some("CodeAgentPane")),
        // A message box inside the pane keeps its own arrow keys: it is nearer.
        KeyBinding::new("up", PaneLineUp, Some("CodeAgentPane")),
        KeyBinding::new("down", PaneLineDown, Some("CodeAgentPane")),
        KeyBinding::new("pageup", PanePageUp, Some("CodeAgentPane")),
        KeyBinding::new("pagedown", PanePageDown, Some("CodeAgentPane")),
        // The same for what a step in the open conversation waits for.
        KeyBinding::new("up", PaneLineUp, Some("CodeWaitingStep")),
        KeyBinding::new("down", PaneLineDown, Some("CodeWaitingStep")),
        KeyBinding::new("pageup", PanePageUp, Some("CodeWaitingStep")),
        KeyBinding::new("pagedown", PanePageDown, Some("CodeWaitingStep")),
    ]);
    cx.bind_keys([
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-shift-n"
            } else {
                "ctrl-shift-n"
            },
            NewAgent,
            Some("CodeWorkspace"),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-shift-a"
            } else {
                "ctrl-shift-a"
            },
            ShowAgents,
            Some("CodeWorkspace"),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-shift-o"
            } else {
                "ctrl-shift-o"
            },
            OpenProject,
            Some("CodeWorkspace"),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-shift-j"
            } else {
                "ctrl-shift-j"
            },
            ToggleSessions,
            Some("CodeWorkspace"),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-b"
            } else {
                "ctrl-b"
            },
            ToggleFiles,
            Some("CodeWorkspace"),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-p"
            } else {
                "ctrl-p"
            },
            FindFile,
            Some("CodeWorkspace"),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-s"
            } else {
                "ctrl-s"
            },
            SaveOpenFile,
            Some("CodeWorkspace"),
        ),
        KeyBinding::new("shift-tab", CycleMode, Some("CodeWorkspace")),
        KeyBinding::new("escape", ClosePanel, Some("CodeWorkspace")),
    ]);
    cockpit::bind_keys(cx);
    // While a terminal has the keyboard, the keys a coding program lives on go to
    // it. The terminal is nearer than the workspace, so these win over closing a
    // panel, changing the mode and moving to the next control.
    let terminal = Some(console::TERMINAL_KEYS);
    cx.bind_keys([
        KeyBinding::new("escape", TerminalEscape, terminal),
        KeyBinding::new("tab", TerminalTab, terminal),
        KeyBinding::new("shift-tab", TerminalBackTab, terminal),
        KeyBinding::new("shift-enter", TerminalNewLine, terminal),
    ]);
}

struct Draft {
    input: Entity<TextareaState>,
    _events: Subscription,
}

struct SubmittedGoal {
    input: String,
    prompt: String,
    accepted: bool,
    /// Started as the goal of a new agent beside this one: its acceptance there
    /// empties this agent's box.
    separate: bool,
}

/// Who asked for the project a command opens.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// The person: a folder they chose, a row they clicked in Projects.
    Person,
    /// The view itself, reopening the last project. Nobody chose it, so its answer
    /// never takes the person off the Start page.
    View,
}

/// A request carried over from chat.
/// Where one agent's conversation was left.
struct ReadingPlace {
    scroll: gpui_kit::ScrollHandle,
    rows: rows::Rows,
    follow: (usize, usize),
    pin: Pin,
}

/// Whether the newest line of a conversation is kept in view.
#[derive(Clone, Copy)]
struct Pin {
    /// On for a reader at the end, off once they scroll up to read.
    on: bool,
    /// Where the conversation was scrolled to on the last frame.
    last: gpui_kit::Pixels,
    /// A place to put back after coming to this conversation from another, with
    /// the frames it has held there and the frames tried. A conversation is laid
    /// out over a few frames, short at first, which would cut the place off.
    restore: Option<(gpui_kit::Pixels, u8, u8)>,
}

impl Default for Pin {
    fn default() -> Self {
        Self {
            on: true,
            last: gpui_kit::Pixels::default(),
            restore: None,
        }
    }
}

struct Carried {
    /// Empty when chat only asked to begin ("start a new project on my Pi"): the
    /// project opens ready to be told what to make.
    prompt: String,
    /// Sent as soon as a project is open, because the person already pressed Send
    /// in chat. A prefilled draft (a `/goal` from the Skills page) waits instead.
    send: bool,
    /// The board the chat said the project is for. A new project starts with it; a
    /// project that already has a board keeps its own.
    device: Option<sovra_core::code::DeviceTarget>,
    /// A press on a phone put these words here, and nobody typed them.
    by_phone: bool,
    /// Words stayed in the chat, because they can hold what a group shared.
    left_out: bool,
}

struct Snapshot {
    goal: Option<sovra_core::code::goal::GoalState>,
    /// Messages typed while the helper works, oldest first.
    inbox: Vec<sovra_core::code::inbox::QueuedMessage>,
    active: Option<CodeSessionSummary>,
    /// The open agent is one of the project in front.
    active_here: bool,
    /// The agents of the project in front only.
    rows: Vec<SessionRow>,
    terminal: std::sync::Arc<sovra_core::code::terminal_agents::Snapshot>,
    /// Every project, the one in front marked.
    projects: Vec<sovra_core::code::projects::ProjectEntry>,
    here: Option<agents::Here>,
    summary_all: String,
    external: session_list::Totals,
    families: std::rc::Rc<session_list::family::Index>,
    files: Vec<String>,
    sandboxed: bool,
    loaded: bool,
    error: Option<String>,
    draft_error: Option<String>,
    /// Helpers whose program is on this computer; `None` until Sovra has looked.
    engines_found: Option<Vec<String>>,
    /// The active project's helper's own choices.
    engine_options: Vec<EngineOption>,
    /// Where installing the active project's helper stands, if it is being installed.
    engine_install: Option<EngineInstall>,
    /// The agents the active project offers, the default first.
    agents: Vec<sovra_core::code::agent_registry::AgentSummary>,
    /// Choices for the active project waiting for its current step to end.
    held: HeldChoices,
    /// What Sovra's own helper uses, by name: its choice, else what the project's
    /// settings or the chat choose ([`sovra_core::code::code_model_words`]).
    model_words: String,
    /// What following the project or the chat means for the active agent: the
    /// first row of its Model picker.
    default_model: String,
    /// Settings in the person's own `OpenCode` file Sovra does not use.
    unused_settings: Option<String>,
}

/// What a narrow pane shows while a file is open: the file, the board's pins or the
/// conversation. Wide panes show the file or the pins beside the conversation.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Front {
    Chat,
    File,
    Pins,
}

/// How an SVG file tab shows: drawn, or as its source.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Drawing {
    Picture,
    Source,
}

/// What a tab shows for a file the helper changed: the file, or the change.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TabBody {
    File,
    Changes,
}

/// The helper's changes in the Files pane: a one-line count, or the list.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ChangesList {
    Folded,
    Shown,
}

/// What the main pane shows when a session is open.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Session,
    /// Open another folder or pick a board.
    Start,
    /// Every agent at a glance.
    Agents,
    Git,
    Terminal,
    /// Say what a new agent should do.
    New,
    /// The one session that needs the person, in front. Last, so a page that is
    /// compared by order stands as it did before the Cockpit.
    Cockpit,
}

/// What became of words given to [`CodeView::submit_as`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Submitted {
    /// A request, a queued message or a project command went to the helper.
    Sent,
    /// Sovra did what the words chose itself: a helper choice, `/goal`, a built-in
    /// command, `!command`. Nothing was said to the helper.
    Handled,
    /// Nothing happened and the words stay in the box: it was empty, the helper
    /// cannot take what is attached, its model has no key, or it is still working.
    Refused,
}

/// How much of the list of projects shows: the first few, or all after
/// **Show all projects**.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ProjectList {
    Few,
    All,
}

#[derive(Default)]
struct OpenPanels {
    instructions: bool,
    /// The name being changed, and where its box stands.
    rename: Option<names::Renaming>,
    /// More's Advanced part; closed for every agent until opened.
    advanced: bool,
    /// The list of permission modes above the message box.
    modes: ModeList,
    /// The Code project's model choices.
    models: ModeList,
    /// How many of those names are shown before "Show more models".
    model_shown: usize,
    /// The strip above the conversation, if one is open.
    strip: Strip,
}

/// The list of permission modes above the message box: shown only when asked for.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum ModeList {
    #[default]
    Closed,
    Open,
}

impl ModeList {
    fn toggled(self) -> Self {
        match self {
            Self::Closed => Self::Open,
            Self::Open => Self::Closed,
        }
    }
}

/// What the top bar's buttons can open above the conversation.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Strip {
    #[default]
    None,
    /// Name, model, thinking, language, instructions and git: behind one button.
    More,
    /// Where the project runs: a board or computer over SSH, or this computer.
    Connect,
    /// Every change against the last commit or a branch, file by file.
    Review,
}

impl Strip {
    /// Opens `strip`, or closes it when it is already open.
    fn toggle(self, strip: Self) -> Self {
        if self == strip { Self::None } else { strip }
    }
}

struct ControlRefresh {
    models: bool,
    selection: bool,
    /// The saved height of the message box may have changed.
    box_lines: bool,
}

/// The shared conversation a frame renders from; see `CodeView::session_transcript`.
struct TranscriptCache {
    session_id: String,
    /// Code revision, entry count, entries dropped from the front, running.
    stamp: (u64, usize, usize, bool),
    transcript: std::sync::Arc<CodeTranscript>,
}

pub(crate) struct CodeView {
    shell: WeakEntity<Shell>,
    width_class: design::WidthClass,
    panels: OpenPanels,
    page: Page,
    /// The Cockpit page: which session is in front, and what it keeps on screen.
    cockpit: cockpit::View,
    git_map: git_map::View,
    terminal_page: console::TerminalPage,
    /// The page of a project that runs, beside its conversation.
    live: live_output::LivePanes,
    terminals: terminal_agents::View,
    overview: session_list::View,
    /// The list of agents: `None` follows the room there is, `Some` is the person's
    /// own choice.
    rail_open: Option<bool>,
    removing: Option<agents::Removing>,
    /// The agent the person asked for that has not opened yet.
    opening: Option<String>,
    /// The session a paired phone opened, until it is here or could not be.
    phone_opened: Option<String>,
    /// The news last reported as read: the agent, and when it happened.
    seen: Option<(String, sovra_core::Timestamp)>,
    /// The agent whose **Save these changes** question is open: the project files
    /// it lists are saved only after the person answers it.
    confirm_save: Option<String>,
    /// The copy being reviewed before changing the project.
    confirm_bring: Option<String>,
    new_agent: new_agent::NewAgent,
    /// One message for several agents.
    several: several::Several,
    /// Lines the message box was dragged to; `None` lets it follow its text.
    box_lines: Option<u8>,
    /// The least and most lines the drafts were last given (see `fit_boxes`).
    box_fit: Option<(usize, usize)>,
    /// Whether the conversation's box may rest as one pill (see `rests_now`).
    box_rests: bool,
    box_drag: Option<box_size::BoxDrag>,
    box_edge_focus: gpui_kit::FocusHandle,
    /// What the panes were dragged to, and the drag in progress.
    columns: columns::Columns,
    /// The sessions whose terminal is open at the bottom, under the conversation.
    docked_terminals: BTreeSet<String>,
    /// The workspace itself, so its shortcuts work when no control in it has the keyboard.
    focus: gpui_kit::FocusHandle,
    /// The page and open panels last drawn. A change may have removed the control
    /// that had the keyboard (the message box, the terminal).
    /// `None` when Code has just been opened from another page.
    drawn: Option<(Page, Strip, Option<bool>, bool)>,
    /// **Show all projects** was pressed: the list shows every project, not only
    /// the first few.
    all_projects: ProjectList,
    pending: Option<CodeCommand>,
    retry: Option<CodeCommand>,
    notice: Option<String>,
    /// A shortcut's words that would take the place of an unsent message.
    offered: Option<crate::unsent::Offered>,
    /// A plain message above the box (a built-in command's answer), not an error.
    info: Option<String>,
    /// Which sent prompt Up/Down is showing in the box, by session (0 = the latest).
    recalled: HashMap<String, usize>,
    /// The `@word` the mention menu last looked up, by session.
    mention_query: HashMap<String, String>,
    picker: Option<Task<()>>,
    /// When each running turn started, for the elapsed time in the status.
    turn_started: HashMap<String, std::time::Instant>,
    /// When the helper last did something visible per session (a word, a step), so
    /// the status can say how long the current wait has lasted.
    last_activity: HashMap<String, std::time::Instant>,
    /// Re-renders once a second while a turn runs so the elapsed time moves.
    turn_ticker: Option<Task<()>>,
    #[cfg(test)]
    pub(crate) renders: usize,
    picking: bool,
    search: Entity<InputState>,
    title: Entity<InputState>,
    model: Entity<Selector>,
    /// The board this session deploys to, and its address.
    device: Entity<Selector>,
    address: Entity<InputState>,
    choices: Vec<CodeModelChoice>,
    refresh: ControlRefresh,
    selected: Option<String>,
    /// The Agents page's panes: which one has the keyboard, where each is scrolled.
    panes: panes::Panes,
    drafts: BTreeMap<String, Draft>,
    submitted_goals: BTreeMap<String, SubmittedGoal>,
    /// New goal words for an agent that already has a goal, waiting for the person
    /// to add them to that goal or start them apart.
    goal_choice: Option<goal::GoalChoice>,
    goal_details: BTreeSet<String>,
    session_list: ListState,
    shown_sessions: Vec<String>,
    /// Tool calls the developer opened to see their change or output.
    expanded: BTreeSet<String>,
    /// The text box open under a waiting card, and what it answers.
    reply_box: Option<transcript::ReplyBox>,
    reply: Entity<InputState>,
    /// What the Review strip compares with; empty for the last commit.
    review_base: Entity<InputState>,
    /// Files marked reviewed, by session and path, for this run of Sovra.
    reviewed: BTreeSet<(String, String)>,
    /// Where keys go while the terminal has focus.
    console_focus: gpui_kit::FocusHandle,
    /// Columns the terminal was last given.
    console_cols: u16,
    /// Options picked on question cards that are answered together, by call and question.
    picks: BTreeMap<(String, usize), BTreeSet<usize>>,
    /// Typed answers kept on such cards until they are sent, by call and question.
    typed: BTreeMap<(String, usize), String>,
    show_thinking: bool,
    scroll: gpui_kit::ScrollHandle,
    /// What is known of the open conversation's rows; see `rows`.
    rows: rows::Rows,
    /// Output boxes in the current session.
    logs: crate::follow_end::EndScrolls,
    /// Transcript length and last entry size last rendered, to follow new output.
    follow: (usize, usize),
    pin: Pin,
    /// The agent whose conversation `scroll`, `follow` and `pin` belong to.
    reading: Option<String>,
    /// Where every other agent's conversation was left, so coming back to one
    /// shows the place it was read to.
    places: HashMap<String, ReadingPlace>,
    /// Bumped by every Code event. What a frame derives from the Code state (the
    /// conversation, the files pane) is reused until this moves, so typing and
    /// the once-a-second timer do not copy the whole session again.
    /// The session and saved board address last put into the address box.
    written_address: Option<(Option<String>, String)>,
    code_revision: u64,
    transcript_cache: Option<TranscriptCache>,
    /// The terminals the last frame showed: only their output is worth a new one.
    terminals_drawn: BTreeSet<(String, u32)>,
    /// How often the conversation handle was let go; a test checks the shell
    /// does it before every Code event.
    #[cfg(test)]
    pub(crate) transcript_releases: usize,
    /// The room each waiting step in the open conversation is read in.
    waiting: std::cell::RefCell<waiting::Rooms>,
    files_cache: std::cell::RefCell<Option<(String, u64, std::rc::Rc<files::FilesView>)>>,
    /// A request carried over from chat, placed in the next open session's composer.
    carried: Option<Carried>,
    /// What a press on a phone put into each session's box. Nobody typed it.
    phone_words: crate::phone_words::PhoneWords,
    /// Who asked for the command in `pending`.
    asked: Asked,
    /// Who asked for the command in `retry`, so Retry repeats it the same way.
    retry_asked: Asked,
    /// The folder name a suggestion was asked for, for the request carried now.
    wanted_folder: Option<String>,
    /// What goes in the folder box on the next frame: a suggested folder, or
    /// nothing, to take an old suggestion out.
    folder_fill: Option<String>,
    /// The suggestion the folder box was last filled with. The box is refilled
    /// only while it still holds this, so the person's own typing is kept.
    suggested_folder: Option<String>,
    git: Entity<git::GitPanel>,
    /// The branch and the rest of git, under More's Advanced.
    git_more: Entity<git::GitPanel>,
    /// The Files pane: `None` follows the pane width (shown where a side pane fits),
    /// `Some` is the person's own choice.
    files_open: Option<bool>,
    /// Which of the two the pane shows where the editor and the conversation can't
    /// both fit.
    front: Front,
    /// Folders unfolded in the tree, by [`files::folder_key`].
    expanded_folders: BTreeSet<String>,
    find: Entity<InputState>,
    /// A typed folder path, for when the folder picker cannot open or is not wanted.
    /// Empty each time the Start page opens, so new typing never joins old text.
    folder_path: Entity<InputState>,
    /// The typed folder does not exist: its full path, while the Start page asks
    /// whether to make it.
    missing_folder: Option<String>,
    /// The session's language for new code.
    language: Entity<Selector>,
    /// How much the helper thinks in this project.
    thinking: Entity<Selector>,
    /// How much the helper asks, the same choices as the chip under the message box.
    mode: Entity<Selector>,
    /// The chat's own model by name, for "Same as chat (…)".
    chat_model: Option<String>,
    /// The agent the helper runs as in this project (`OpenCode`'s agent picker).
    agent: Entity<Selector>,
    /// Who does the coding in this project: Sovra's own helper or another one.
    helper: Entity<Selector>,
    /// The chosen helper's own choices (its model, how hard it thinks) as it offers
    /// them; `engine_options` holds the ones shown, in the same order.
    engine_choices: [Entity<Selector>; 2],
    engine_options: Vec<EngineOption>,
    /// The editor for the file in front.
    editor: Option<files::OpenEditor>,
    /// Edits not saved yet, by session and path, so switching tabs or a refreshed
    /// file never loses them.
    unsaved: BTreeMap<(String, String), files::Unsaved>,
    /// The last finished edit the middle pane followed, so it follows each one once.
    followed_call: Option<String>,
    /// The tab the middle opened on its own to follow an edit; the next edit replaces it
    /// unless the person opened the file themselves, so following never piles up tabs.
    followed_path: Option<(String, String)>,
    /// Whether the Files pane lists the helper's changes above the tree.
    changes_list: ChangesList,
    drawing: Drawing,
    tab_body: TabBody,
    /// The pin picked in the Pins view: service id, pin map id, physical pin.
    pin_selection: Option<(String, &'static str, u8)>,
    _subscriptions: Vec<Subscription>,
    /// Kept by the window that shows Code, so made again for each one.
    focus_lost: Option<Subscription>,
    /// The project whose step **Stop and switch** stopped: once it has stopped, the
    /// keyboard goes to "Who does the coding".
    switch_after_stop: Option<String>,
}

impl CodeView {
    pub(crate) fn new(
        shell: WeakEntity<Shell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find a project…"));
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Session name"));
        let model = selector(Vec::new(), window, cx);
        let device = selector(Vec::new(), window, cx);
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("Board address"));
        let git = cx.new(|cx| git::GitPanel::new(shell.clone(), git::Part::Everyday, window, cx));
        let git_more =
            cx.new(|cx| git::GitPanel::new(shell.clone(), git::Part::Advanced, window, cx));
        let find = cx.new(|cx| InputState::new(window, cx).placeholder("Find a file…"));
        let folder_path = cx.new(|cx| {
            InputState::new(window, cx).placeholder("…or type a folder path and press Enter")
        });
        let language = selector(Vec::new(), window, cx);
        let thinking = selector(Vec::new(), window, cx);
        let mode = selector(Vec::new(), window, cx);
        let agent = selector(Vec::new(), window, cx);
        let reply =
            cx.new(|cx| InputState::new(window, cx).placeholder("Type here and press Enter"));
        let review_base =
            cx.new(|cx| InputState::new(window, cx).placeholder("Last commit, or a branch name"));
        let helper = selector(Vec::new(), window, cx);
        let engine_choices = [
            selector(Vec::new(), window, cx),
            selector(Vec::new(), window, cx),
        ];
        let subscriptions = vec![
            cx.subscribe_in(&reply, window, |view, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    view.submit_reply(window, cx);
                }
            }),
            cx.subscribe(&helper, |view, _, event, cx| {
                let SelectEvent::Confirm(Some(value)) = event else {
                    return;
                };
                if let Some(session) = view.active(cx) {
                    let engine = (value != BUILT_IN_HELPER).then(|| value.clone());
                    if engine != session.engine {
                        view.send(
                            CodeCommand::SetEngine {
                                session_id: session.id,
                                engine,
                            },
                            cx,
                        );
                    }
                }
            }),
            cx.subscribe(&engine_choices[0], |view, _, event, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    view.set_engine_option(0, value.clone(), cx);
                }
            }),
            cx.subscribe(&engine_choices[1], |view, _, event, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    view.set_engine_option(1, value.clone(), cx);
                }
            }),
            cx.subscribe(&agent, |view, _, event, cx| {
                let SelectEvent::Confirm(Some(value)) = event else {
                    return;
                };
                if let Some(session) = view.active(cx) {
                    let agent = (value != DEFAULT_AGENT).then(|| value.clone());
                    if agent != session.agent {
                        view.send(
                            CodeCommand::SetAgent {
                                session_id: session.id,
                                agent,
                            },
                            cx,
                        );
                    }
                }
            }),
            cx.subscribe(&thinking, |view, _, event, cx| {
                let SelectEvent::Confirm(Some(value)) = event else {
                    return;
                };
                if let (Some(session), Some(level)) = (view.active(cx), thinking_from_value(value))
                {
                    view.send(
                        CodeCommand::SetThinking {
                            session_id: session.id,
                            level,
                        },
                        cx,
                    );
                }
            }),
            cx.subscribe(&mode, |view, _, event, cx| {
                let SelectEvent::Confirm(Some(value)) = event else {
                    return;
                };
                if let (Some(session), Some(mode)) = (view.active(cx), more::mode_from_slug(value))
                    && session.mode != mode
                {
                    view.send(
                        CodeCommand::SetMode {
                            session_id: session.id,
                            mode,
                        },
                        cx,
                    );
                }
            }),
            cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&find, |view, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    view.find_files(cx);
                }
                cx.notify();
            }),
            cx.subscribe(&folder_path, |view, _, event: &InputEvent, cx| {
                match event {
                    InputEvent::PressEnter { .. } => view.open_folder_path(cx),
                    // The question was about the path as it was; a changed one is
                    // asked about again.
                    InputEvent::Change => view.missing_folder = None,
                    _ => {}
                }
                cx.notify();
            }),
            cx.subscribe(&language, |view, _, event, cx| {
                let SelectEvent::Confirm(Some(value)) = event else {
                    return;
                };
                if let Some(session) = view.active(cx) {
                    view.send(
                        CodeCommand::SetLanguage {
                            session_id: session.id,
                            language: language_from_value(value),
                        },
                        cx,
                    );
                }
            }),
            cx.subscribe_in(&title, window, |view, _, event, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    view.save_name(cx);
                }
            }),
            cx.subscribe(&model, |view, _, event, cx| {
                let SelectEvent::Confirm(Some(value)) = event else {
                    return;
                };
                let model = view
                    .choices
                    .iter()
                    .find(|choice| model_value(&choice.key) == *value)
                    .map(|choice| choice.key.clone());
                if value != "default" && model.is_none() {
                    return;
                }
                if let Some(session) = view.active(cx) {
                    view.send(
                        CodeCommand::SetModel {
                            session_id: session.id,
                            model,
                        },
                        cx,
                    );
                }
            }),
        ];
        let device_events = vec![
            cx.subscribe_in(&device, window, |view, _, event, window, cx| {
                let SelectEvent::Confirm(Some(value)) = event else {
                    return;
                };
                let Some(session) = view.active(cx) else {
                    return;
                };
                let device = sovra_core::code::device_model(value).map(|model| {
                    // A board's usual address works out of the box; edit it if yours differs.
                    let typed = view.address.read(cx).value().trim().to_owned();
                    let keep = session.device.as_ref().is_some_and(|d| d.model == model.id);
                    let address = if keep && !typed.is_empty() {
                        typed
                    } else if model.kind == sovra_core::code::DeviceKind::Linux {
                        model.address_hint.to_owned()
                    } else {
                        String::new()
                    };
                    view.address
                        .update(cx, |input, cx| input.set_value(address.clone(), window, cx));
                    sovra_core::code::DeviceTarget {
                        board: None,
                        model: model.id.to_owned(),
                        address,
                    }
                });
                view.send(
                    CodeCommand::SetDevice {
                        session_id: session.id,
                        device,
                    },
                    cx,
                );
            }),
            cx.subscribe_in(
                &address,
                window,
                |view, input, event: &InputEvent, _, cx| {
                    if !matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        return;
                    }
                    let Some(session) = view.active(cx) else {
                        return;
                    };
                    let Some(current) = session.device else {
                        return;
                    };
                    let address = input.read(cx).value().trim().to_owned();
                    if address != current.address {
                        view.send(
                            CodeCommand::SetDevice {
                                session_id: session.id,
                                device: Some(sovra_core::code::DeviceTarget {
                                    board: None,
                                    model: current.model,
                                    address,
                                }),
                            },
                            cx,
                        );
                    }
                },
            ),
        ];
        let new_agent = new_agent::NewAgent::new(window, cx);
        let mut subscriptions = subscriptions;
        subscriptions.extend(device_events);
        subscriptions.extend(new_agent.events(window, cx));
        let several = several::Several::new(window, cx);
        subscriptions.push(several.events(cx));
        let overview = session_list::View::new(window, cx);
        subscriptions.push(
            cx.subscribe(&overview.search, |view, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    view.overview.reset();
                    cx.notify();
                }
            }),
        );
        let git_map = git_map::View::new(window, cx);
        subscriptions.push(
            cx.subscribe(&git_map.search, |view, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    view.git_map.reset_results();
                    cx.notify();
                }
            }),
        );
        let mut view = Self {
            shell,
            git_map,
            terminals: terminal_agents::View::default(),
            overview,
            width_class: design::WidthClass::Compact,
            panels: OpenPanels::default(),
            page: Page::Session,
            cockpit: cockpit::View::new(cx),
            rail_open: None,
            removing: None,
            opening: None,
            phone_opened: None,
            seen: None,
            confirm_save: None,
            confirm_bring: None,
            new_agent,
            several,
            box_lines: None,
            box_fit: None,
            box_rests: false,
            box_drag: None,
            box_edge_focus: cx.focus_handle().tab_stop(true),
            columns: columns::Columns::new(cx),
            docked_terminals: BTreeSet::new(),
            focus: cx.focus_handle(),
            drawn: None,
            pending: None,
            retry: None,
            notice: None,
            offered: None,
            info: None,
            recalled: HashMap::new(),
            mention_query: HashMap::new(),
            picker: None,
            turn_started: HashMap::new(),
            last_activity: HashMap::new(),
            turn_ticker: None,
            #[cfg(test)]
            renders: 0,
            picking: false,
            search,
            title,
            model,
            device,
            address,
            choices: Vec::new(),
            refresh: ControlRefresh {
                models: true,
                selection: true,
                box_lines: true,
            },
            selected: None,
            panes: panes::Panes::default(),
            drafts: BTreeMap::new(),
            submitted_goals: BTreeMap::new(),
            goal_choice: None,
            goal_details: BTreeSet::new(),
            session_list: design::list_state(1, window, cx),
            shown_sessions: Vec::new(),
            all_projects: ProjectList::Few,
            expanded: BTreeSet::new(),
            reply_box: None,
            reply,
            review_base,
            reviewed: BTreeSet::new(),
            pin: Pin::default(),
            reading: None,
            places: HashMap::new(),
            terminal_page: console::TerminalPage::default(),
            live: live_output::LivePanes::default(),
            console_focus: cx.focus_handle(),
            console_cols: 0,
            picks: BTreeMap::new(),
            typed: BTreeMap::new(),
            show_thinking: false,
            logs: crate::follow_end::EndScrolls::default(),
            scroll: gpui_kit::ScrollHandle::new(),
            rows: rows::Rows::default(),
            follow: (0, 0),
            written_address: None,
            code_revision: 0,
            terminals_drawn: BTreeSet::new(),
            transcript_cache: None,
            #[cfg(test)]
            transcript_releases: 0,
            waiting: std::cell::RefCell::default(),
            files_cache: std::cell::RefCell::new(None),
            carried: None,
            phone_words: crate::phone_words::PhoneWords::default(),
            asked: Asked::Person,
            retry_asked: Asked::Person,
            wanted_folder: None,
            folder_fill: None,
            suggested_folder: None,
            git,
            git_more,
            files_open: None,
            front: Front::Chat,
            expanded_folders: BTreeSet::new(),
            find,
            folder_path,
            missing_folder: None,
            language,
            thinking,
            mode,
            chat_model: None,
            agent,
            helper,
            engine_choices,
            engine_options: Vec::new(),
            editor: None,
            unsaved: BTreeMap::new(),
            followed_call: None,
            followed_path: None,
            changes_list: ChangesList::Folded,
            drawing: Drawing::Picture,
            tab_body: TabBody::File,
            pin_selection: None,
            _subscriptions: subscriptions,
            focus_lost: None,
            switch_after_stop: None,
        };
        view.attached(window, cx);
        view
    }

    /// Makes what belongs to the window showing Code: for the first window, and
    /// again for each later one.
    pub(crate) fn attached(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_lost = Some(cx.on_focus_lost(window, Self::keyboard_lost));
        // The next frame gives the keyboard to the page, as when Code is opened.
        self.drawn = None;
    }

    /// The folder picker belongs to the window that goes. Its answer may never come,
    /// and the page must not wait for it in the next one.
    pub(crate) fn window_closing(&mut self, cx: &mut App) {
        self.picking = false;
        self.live.close_all(cx);
    }

    /// Whether the Files rail docks beside the main pane. Editors dock their file tree
    /// from a laptop-sized pane, well below the window's own side-pane threshold.
    fn files_dock(&self) -> bool {
        self.width_class >= design::WidthClass::Expanded
    }

    /// Whether the Files pane shows: the person's choice, or on its own only where
    /// there is room for it beside the list of agents, the file and the conversation.
    fn files_shown(&self) -> bool {
        self.files_open
            .unwrap_or(self.width_class == design::WidthClass::ExtraLarge)
    }

    fn active(&self, cx: &App) -> Option<CodeSessionSummary> {
        self.shell
            .upgrade()?
            .read(cx)
            .state
            .code
            .active_session()
            .cloned()
    }

    /// The session with this id, while it is on the list.
    fn session_summary(&self, session_id: &str, cx: &App) -> Option<CodeSessionSummary> {
        self.shell
            .upgrade()?
            .read(cx)
            .state
            .code
            .sessions
            .iter()
            .find(|session| session.id == session_id && !session.archived)
            .cloned()
    }

    fn snapshot(&mut self, cx: &App) -> Snapshot {
        let shell = self
            .shell
            .upgrade()
            .expect("Code view is owned by the live shell");
        let state = &shell.read(cx).state.code;
        let active = state.active_session().cloned();
        let models = shell.read(cx).models_state(cx);
        let runs_on = active
            .as_ref()
            .and_then(|session| state.board.get(&session.id))
            .and_then(sovra_core::code::board::AgentCard::runs_on);
        let default_model = sovra_core::code::code_model_words(None, runs_on.as_ref(), models);
        let model_words = active
            .as_ref()
            .and_then(|session| session.model.as_ref())
            .map_or_else(
                || default_model.clone(),
                |key| sovra_core::code::code_model_words(Some(key), None, models),
            );
        let mut projects = state.project_entries();
        let current = state.current_project().filter(|_| !state.all_projects());
        let families = session_list::family::Index::for_project(
            &mut self.overview.index,
            &state.board.terminal,
            current.as_deref(),
        );
        for project in &mut projects {
            let counts = families.for_folder(&project.folder);
            project.agents += counts.live;
            project.needs_you += counts.waiting;
        }
        let here = if state.all_projects() {
            Some(agents::Here::All)
        } else {
            projects
                .iter()
                .find(|project| project.current)
                .map(|project| agents::Here::One(project.heading()))
        };
        Snapshot {
            model_words,
            default_model,
            unused_settings: state.unused_settings.clone(),
            goal: active
                .as_ref()
                .and_then(|session| state.goals.get(&session.id))
                .cloned(),
            inbox: active
                .as_ref()
                .and_then(|session| state.inbox.get(&session.id))
                .cloned()
                .unwrap_or_default(),
            files: active
                .as_ref()
                .and_then(|s| state.instructions.get(&s.id))
                .map(|files| files.iter().map(|f| f.path.clone()).collect())
                .unwrap_or_default(),
            draft_error: active
                .as_ref()
                .and_then(|s| state.draft_errors.get(&s.id))
                .cloned(),
            engines_found: state.engines_found.clone(),
            engine_install: active
                .as_ref()
                .and_then(|s| s.engine.as_ref())
                .and_then(|engine| state.engine_installs.get(engine))
                .cloned(),
            engine_options: active
                .as_ref()
                .and_then(|s| state.engine_options.get(&s.id))
                .cloned()
                .unwrap_or_default(),
            agents: active
                .as_ref()
                .and_then(|s| state.agents.get(&s.id))
                .cloned()
                .unwrap_or_default(),
            held: active
                .as_ref()
                .and_then(|s| state.held.get(&s.id))
                .cloned()
                .unwrap_or_default(),
            active_here: active
                .as_ref()
                .is_none_or(|session| state.is_here(&session.id)),
            active,
            rows: agents::rows(state, current.as_deref(), models),
            terminal: families.terminal.clone(),
            projects,
            here,
            summary_all: agents::summary_everywhere(&state.board, families.all),
            external: families.here,
            families,
            sandboxed: state.sandboxed,
            loaded: state.loaded,
            error: state.error.clone(),
        }
    }

    pub(crate) fn load(&mut self, cx: &mut Context<Self>) {
        // Code is being opened: its shortcuts must work before anything in it is clicked.
        self.drawn = None;
        if self.pending.is_none() {
            self.send(CodeCommand::Load, cx);
        }
    }

    /// Starts a project for a board in one click, at `address` when the board's
    /// setup on Plugins checked it.
    pub(crate) fn start_board_project(
        &mut self,
        model: &str,
        address: Option<String>,
        exact: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.send(
            CodeCommand::NewBoardProject {
                model: model.to_owned(),
                address,
                exact,
            },
            cx,
        );
    }

    /// Puts a request from chat into the composer of the session that is open, or
    /// the next one opened. `by_phone`: a press on a phone did, and nobody typed it.
    pub(crate) fn prefill(&mut self, prompt: String, by_phone: bool, cx: &mut Context<Self>) {
        // The words are for the open session's box. The Cockpit shows another
        // session's, so it gives way to the conversation they belong to.
        if self.page == Page::Cockpit {
            self.page = Page::Session;
        }
        self.carried = Some(Carried {
            prompt,
            send: false,
            device: None,
            by_phone,
            left_out: false,
        });
        cx.notify();
    }

    /// Shows the Start page with a request from chat and asks where its new project
    /// could be saved. The request goes to the helper as soon as the person chooses:
    /// the suggested folder, another folder, or the project already open.
    pub(crate) fn carry_request(&mut self, prompt: String, cx: &mut Context<Self>) {
        self.carry_project(NewProject::new(Some(prompt), None), None, cx);
    }

    /// [`Self::carry_request`] for new work chat understood more of: it may have no
    /// request ("start a new project on it"), and `device` is the board it is for. The
    /// Start page still asks where to save it first.
    pub(crate) fn carry_project(
        &mut self,
        project: NewProject,
        device: Option<sovra_core::code::DeviceTarget>,
        cx: &mut Context<Self>,
    ) {
        let name = project.folder_name;
        self.carried = Some(Carried {
            prompt: project.request.unwrap_or_default(),
            send: true,
            device,
            by_phone: false,
            left_out: project.left_out,
        });
        self.wanted_folder = Some(name.clone());
        // Not a session control: it never holds up the Start page's buttons.
        self.dispatch(CodeCommand::SuggestFolder { name }, cx);
        self.show_start(cx);
    }

    /// Switch only after dispatching the explicit choice. A pending request
    /// from chat belongs to its own Start screen, never to the new selection.
    pub(crate) fn open_linked(
        &mut self,
        folder: String,
        add_to: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.carried.is_some() {
            return Err("A request is waiting in Code. Finish choosing where it goes first.");
        }
        if self.pending.is_some() || self.picking || self.opening.is_some() {
            return Err("Code is still opening a project. Try again in a moment.");
        }
        self.show_start(cx);
        self.send(CodeCommand::OpenLinked { folder, add_to }, cx);
        self.pending
            .as_ref()
            .map(|_| ())
            .ok_or("Code could not open. Please try again.")
    }

    /// An empty start (`/code` on its own): choose the folder the project lives in.
    pub(crate) fn start_empty(&mut self, cx: &mut Context<Self>) {
        self.carried = None;
        self.show_start(cx);
    }

    /// Whether the Start page is showing: no open project is being worked on yet.
    pub(crate) fn showing_start(&self) -> bool {
        self.page == Page::Start
    }

    /// `/coding-helper <words>`: chooses who does the coding in `session`, the open
    /// project, then shows the choice under More so the result is in front of the
    /// person. With no words it only shows the choice.
    ///
    /// Returns the helper that was chosen but is not on this computer yet (`found`
    /// lists the ones that are), so the caller can set it up. The project and the
    /// list are passed in because chat calls this while it holds the app's state.
    pub(crate) fn choose_helper(
        &mut self,
        session: Option<CodeSessionSummary>,
        found: Option<&[String]>,
        arguments: &str,
        cx: &mut Context<Self>,
    ) -> Option<&'static str> {
        let Some(session) = session else {
            self.notice = Some(OPEN_AGENT_FIRST.to_owned());
            cx.notify();
            return None;
        };
        let mut missing = None;
        match helper_choice(arguments) {
            HelperChoice::Show => {}
            HelperChoice::Choose(engine) => {
                missing = engine
                    .filter(|id| found.is_some_and(|found| !found.iter().any(|have| have == id)));
                let engine = engine.map(str::to_owned);
                if engine != session.engine {
                    self.send(
                        CodeCommand::SetEngine {
                            session_id: session.id,
                            engine,
                        },
                        cx,
                    );
                }
            }
            HelperChoice::Unknown(words) => {
                let names: Vec<&str> = std::iter::once(BUILT_IN_NAME)
                    .chain(ENGINES.iter().map(|engine| engine.name))
                    .collect();
                self.notice = Some(format!(
                    "Sovra doesn't know a coding helper called “{words}”. Choose one of: {}.",
                    names.join(", ")
                ));
            }
        }
        self.show_model_choice(cx);
        missing
    }

    /// Opens More on the open project, where its own model is chosen.
    pub(crate) fn show_model_choice(&mut self, cx: &mut Context<Self>) {
        // Opening a project's settings does not choose it for a request from chat:
        // the words wait in its box instead of going to the helper.
        if let Some(carried) = &mut self.carried {
            carried.send = false;
        }
        self.page = Page::Session;
        self.panels.strip = Strip::More;
        cx.notify();
    }

    /// Shows the Start page. Only a project the person chooses there ends it: the
    /// last project reopening on its own, however often, stays behind it.
    fn show_start(&mut self, cx: &mut Context<Self>) {
        self.removing = None;
        self.confirm_bring = None;
        self.page = Page::Start;
        if !self.rail_fits() {
            self.rail_open = None;
        }
        self.panels.strip = Strip::None;
        self.notice = None;
        if !self.asking_where_to_save() {
            self.forget_suggestion();
        }
        cx.notify();
    }

    /// Whether a request the person already sent in chat is waiting for its project.
    fn asking_where_to_save(&self) -> bool {
        self.carried.as_ref().is_some_and(|carried| carried.send)
    }

    /// Takes a folder suggested for an earlier request out of the folder box.
    fn forget_suggestion(&mut self) {
        self.wanted_folder = None;
        if self.suggested_folder.is_some() {
            self.folder_fill = Some(String::new());
        }
    }

    /// Whether a session opened on a phone may come in front of what is showing. What
    /// phones are not shown, and what waits for the person's own answer, stays.
    fn gives_way_to_phone(&self, cx: &App) -> bool {
        // The next session in front takes a request that waits for its project.
        self.carried.is_none()
            && match self.page {
                Page::Session | Page::Start | Page::Git => true,
                // A decision that is still held, or words being typed, are the
                // person's own: a phone does not take the screen from them.
                Page::Cockpit => self.cockpit.state.hold.is_none() && !self.cockpit_typing(cx),
                Page::Agents => self.terminals.open.is_none(),
                Page::New => !self.asking_about_start(),
                Page::Terminal => false,
            }
    }

    /// Sends a `Resume` the person did not click, so it cannot cover the Start page.
    fn resume_quietly(&mut self, session_id: String, cx: &mut Context<Self>) {
        self.send_as(CodeCommand::Resume { session_id }, Asked::View, cx);
    }

    pub(crate) fn models_changed(&mut self, cx: &mut Context<Self>) {
        self.refresh.models = true;
        self.refresh.box_lines = true;
        cx.notify();
    }

    /// Called after the shell folds the event. This observes form acknowledgements;
    /// it never maintains a second copy of the domain model. `in_front` is whether this
    /// page is the one on show.
    pub(crate) fn observed(
        &mut self,
        event: &CodeEvent,
        state: &CodeState,
        in_front: bool,
        cx: &mut Context<Self>,
    ) {
        self.code_revision = self.code_revision.wrapping_add(1);
        if let CodeEvent::Integration(report) = event {
            self.observe_integration(report, cx);
        }
        let answered = self
            .pending
            .as_ref()
            .is_some_and(|pending| acknowledges(pending, event));
        // Only the answer to a command the person gave is their choice of project.
        // The last project reopening on its own is not, and neither is an `Opened`
        // this view is not waiting for.
        let chosen = answered && self.asked == Asked::Person;
        if answered {
            self.pending = None;
            self.asked = Asked::Person;
            if !matches!(event, CodeEvent::Error(_)) {
                self.retry = None;
                self.retry_asked = Asked::Person;
            }
        }
        match event {
            CodeEvent::GoalAccepted { session_id, input } => {
                if let Some(submitted) = self.submitted_goals.get_mut(session_id)
                    && submitted.input == *input
                    && !submitted.separate
                {
                    submitted.accepted = true;
                }
                // A separate goal is accepted by the new agent it started.
                for submitted in self.submitted_goals.values_mut() {
                    if submitted.separate && submitted.input == *input {
                        submitted.accepted = true;
                    }
                }
            }
            CodeEvent::Error(_) => {
                self.opening = None;
                self.phone_opened = None;
                self.live_refused();
                self.several.failed();
                self.submitted_goals
                    .retain(|_, submitted| submitted.accepted);
                self.refresh.selection = true;
            }
            // The page follows on its next frame: another project's agent is
            // never left on screen (see `render`).
            CodeEvent::TerminalAgents(terminal) => self.terminals.observe(terminal),
            CodeEvent::Projects(_) => self.shown_sessions.clear(),
            CodeEvent::FolderMissing { folder } => {
                if self.page == Page::Start
                    || (self.page == Page::Session && state.active.is_none())
                {
                    self.missing_folder = Some(folder.clone());
                }
            }
            CodeEvent::Loaded { .. } => {
                self.refresh.selection = true;
                self.new_agent.refresh = true;
                // An agent the person just asked for (from the bell, say) is not
                // swapped for the one that was open last.
                // Only an agent of the project in front reopens on its own.
                if let Some(id) = self
                    .opening
                    .as_ref()
                    .or(state.active.as_ref().filter(|id| state.is_here(id)))
                {
                    self.resume_quietly(id.clone(), cx);
                }
            }
            CodeEvent::AgentNotStarted { title, message } => {
                let back = self.agent_not_started(title, message, cx);
                self.separate_goal_failed(message);
                let from_cockpit = self.page == Page::Cockpit
                    && self
                        .cockpit
                        .starting
                        .take_if(|starting| starting == title)
                        .is_some();
                if let Some(words) = back {
                    // The form holds another request: the Cockpit's own line
                    // gets the words back and says why.
                    self.cockpit_start_failed(words, message);
                } else if from_cockpit {
                    // One started from the Cockpit's own box: the form has the
                    // words back and says why, so it comes in front instead of
                    // silence.
                    self.page = Page::New;
                }
            }
            CodeEvent::Opened(session) => {
                self.confirm_bring.take_if(|id| *id != session.id);
                if !self.rail_fits() {
                    self.rail_open = None;
                }
                let by_phone = self.phone_opened.take_if(|id| *id == session.id).is_some();
                let chosen = chosen
                    || self.opening.take_if(|id| *id == session.id).is_some()
                    || (by_phone && self.gives_way_to_phone(cx));
                self.agent_started(session);
                // The Start page gives way only to the project the person chose
                // there. A project that opened without being chosen stays behind it,
                // so a request from chat is never sent to an old project.
                // A session started from the Cockpit's own box stays a seat there:
                // the person asked for it without leaving the page.
                let started_here = self.page == Page::Cockpit
                    && self
                        .cockpit
                        .starting
                        .take_if(|title| *title == session.title)
                        .is_some();
                if chosen && !started_here {
                    self.page = Page::Session;
                    self.notice.take_if(|message| message == OPEN_AGENT_FIRST);
                }
                self.panels.rename = None;
                self.refresh.selection = true;
                self.refresh_folders(&session.id, state, cx);
            }
            CodeEvent::Committed { session_id, .. } => {
                self.git
                    .update(cx, |panel, cx| panel.committed(session_id, cx));
            }
            CodeEvent::FileOpened { .. } => {
                // The editor is rebuilt with the fresh text on the next frame; unsaved
                // edits come back from `unsaved`.
                self.editor = None;
            }
            CodeEvent::FileSaved {
                session_id,
                path,
                text,
            } => self.file_saved(session_id, path, text),
            // A finished edit shows in the middle as its diff while the helper works,
            // and the folders on the way to it unfold.
            CodeEvent::Call { session_id, call } => {
                self.last_activity
                    .insert(session_id.clone(), std::time::Instant::now());
                if call.state == sovra_core::code::CallState::Done
                    && let Some(change) = &call.change
                    && self.followed_call.as_deref() != Some(call.call_id.as_str())
                {
                    self.followed_call = Some(call.call_id.clone());
                    // The folder holding the file and the project folder list again at
                    // once, so a new file shows in the tree while the helper works, not
                    // only when the turn ends; the folders between open and list if they
                    // weren't shown yet.
                    let holder = change
                        .path
                        .rsplit_once('/')
                        .map_or("", |(folder, _)| folder);
                    let mut folder = holder;
                    loop {
                        let listed = state
                            .files
                            .get(session_id)
                            .is_some_and(|files| files.folders.contains_key(folder));
                        if folder == holder || folder.is_empty() || !listed {
                            self.request_folder(session_id, folder, cx);
                        }
                        if folder.is_empty() {
                            break;
                        }
                        self.expanded_folders
                            .insert(files::folder_key(session_id, folder));
                        folder = folder.rsplit_once('/').map_or("", |(folder, _)| folder);
                    }
                    // Only for someone watching the files: otherwise the conversation
                    // already shows each change where it happened.
                    if self.width_class.fits_detail_pane() && self.files_shown() {
                        self.tab_body = TabBody::Changes;
                        let previous = self
                            .followed_path
                            .replace((session_id.clone(), change.path.clone()));
                        if let Some((followed_session, followed)) = previous
                            && followed_session == *session_id
                            && followed != change.path
                        {
                            self.dispatch(
                                CodeCommand::CloseFile {
                                    session_id: session_id.clone(),
                                    path: followed,
                                },
                                cx,
                            );
                        }
                        self.dispatch(
                            CodeCommand::OpenFile {
                                session_id: session_id.clone(),
                                path: change.path.clone(),
                            },
                            cx,
                        );
                    }
                }
            }
            CodeEvent::FileClosed { session_id, .. } => {
                if state
                    .files
                    .get(session_id)
                    .is_none_or(|files| files.open.is_empty())
                {
                    self.front = Front::Chat;
                }
            }
            CodeEvent::Archived { session_id } => {
                self.forget_live(session_id, cx);
                if let Some(id) = state.active.as_ref().filter(|id| state.is_here(id)) {
                    self.resume_quietly(id.clone(), cx);
                }
            }
            CodeEvent::Renamed { .. } => self.panels.rename = None,
            CodeEvent::FolderSuggested { name, folder } => {
                // An answer for an earlier request is not for the one carried now.
                if self.wanted_folder.as_deref() == Some(name.as_str()) {
                    self.folder_fill = Some(folder.clone());
                }
            }
            CodeEvent::EnginesFound { .. } => {
                self.refresh.selection = true;
                self.new_agent.refresh = true;
            }
            CodeEvent::ModeChanged { .. }
            | CodeEvent::ModelChanged { .. }
            | CodeEvent::SubagentCounts(_)
            | CodeEvent::ModelInUse { .. }
            | CodeEvent::NotesFrom { .. }
            | CodeEvent::LanguageChanged { .. }
            | CodeEvent::ThinkingChanged { .. }
            | CodeEvent::EngineChanged { .. }
            | CodeEvent::AgentChanged { .. }
            | CodeEvent::AgentsListed { .. }
            | CodeEvent::RedoAvailable { .. }
            | CodeEvent::Redone { .. }
            | CodeEvent::Attached { .. }
            | CodeEvent::EngineOptions { .. }
            | CodeEvent::ChoicesHeld { .. }
            | CodeEvent::EngineInstall { .. }
            | CodeEvent::DeviceChanged { .. } => self.refresh.selection = true,
            CodeEvent::EngineSignIn { engine, sign_in } => {
                self.sign_in_changed(engine, sign_in.as_ref(), state, cx);
            }
            CodeEvent::AgentFolderMissing { .. }
            | CodeEvent::StartingPointNeeded { .. }
            | CodeEvent::CopyNotPossible { .. }
            | CodeEvent::StartingPointSaved { .. } => self.start_asks(event, state, cx),
            CodeEvent::GoalChanged { .. }
            | CodeEvent::InstructionsLoaded { .. }
            | CodeEvent::Folder { .. }
            | CodeEvent::FilesFound { .. }
            | CodeEvent::FileFailed { .. }
            | CodeEvent::TerminalAgent { .. }
            | CodeEvent::Integration(_)
            | CodeEvent::GitMap(_)
            | CodeEvent::Git { .. }
            | CodeEvent::GitFailed { .. }
            | CodeEvent::Reviewed { .. }
            | CodeEvent::SuggestedServices { .. }
            | CodeEvent::Console { .. }
            | CodeEvent::ApprovalSaved { .. }
            | CodeEvent::ApprovalsCleared { .. }
            | CodeEvent::SlashCommandsLoaded { .. }
            | CodeEvent::Question { .. }
            | CodeEvent::Notice { .. }
            | CodeEvent::UnusedSettings { .. }
            | CodeEvent::BoardAccess { .. }
            | CodeEvent::DraftSaved { .. }
            | CodeEvent::DraftFailed { .. }
            | CodeEvent::SessionIdle { .. }
            | CodeEvent::Inbox { .. }
            | CodeEvent::Usage { .. }
            | CodeEvent::ConversationRestored { .. }
            | CodeEvent::Peeked { .. }
            | CodeEvent::Seen { .. }
            | CodeEvent::Unfinished { .. }
            | CodeEvent::Leftovers { .. }
            | CodeEvent::CopyBehind { .. }
            | CodeEvent::CopyWorkStarted { .. }
            | CodeEvent::ProjectChangesSaved { .. }
            | CodeEvent::CopyChanges { .. }
            | CodeEvent::Undone { .. } => {}
            // Its work is in the project: on the Cockpit that is the session dealt
            // with, which the next frame there says.
            CodeEvent::BroughtIn { session_id, .. } => {
                self.cockpit.brought_in.push(session_id.clone());
            }
            // Something else may stand in its way now: an open question was about the last.
            CodeEvent::NotBroughtIn { session_id, .. } => {
                self.confirm_save.take_if(|id| id == session_id);
            }
            CodeEvent::AskedByPhone => self.live_asked_by_phone(),
            CodeEvent::OpenedByPhone { session_id } => {
                self.phone_opened = Some(session_id.clone());
            }
            CodeEvent::LiveOutput { session_id, live } => {
                self.live_changed(session_id, live, state, cx);
            }
            CodeEvent::AgentsTold { message, reached } => self.agents_told(message, reached, cx),
            // Summarising and carrying on after a background command are work too.
            CodeEvent::TurnStarted { session_id, .. }
            | CodeEvent::CompactionStarted { session_id }
            | CodeEvent::ContinuationStarted { session_id } => {
                self.confirm_bring.take_if(|id| id == session_id);
                // A session resumed mid-turn replays its start; keep the first time.
                self.turn_started
                    .entry(session_id.clone())
                    .or_insert_with(std::time::Instant::now);
                self.last_activity
                    .insert(session_id.clone(), std::time::Instant::now());
                self.ensure_turn_ticker(cx);
            }
            CodeEvent::Delta { session_id, .. }
            | CodeEvent::Steered { session_id, .. }
            | CodeEvent::Preparing { session_id }
            | CodeEvent::Todos { session_id, .. } => {
                self.last_activity
                    .insert(session_id.clone(), std::time::Instant::now());
            }
            // The helper may have added or removed files: the tree lists itself again.
            CodeEvent::TurnEnded { session_id, .. } => {
                self.confirm_bring.take_if(|id| id == session_id);
                self.turn_started.remove(session_id);
                self.last_activity.remove(session_id);
                self.refresh_folders(session_id, state, cx);
            }
        }
        match event {
            CodeEvent::Delta { .. } | CodeEvent::Preparing { .. } => {
                if in_front {
                    Self::redraw_words(state, cx);
                }
            }
            // One that opens or closes changes the page round it, which the shell
            // draws again.
            CodeEvent::Console {
                session_id,
                console,
                ..
            } => {
                let terminal = (session_id.clone(), *console);
                if in_front && self.terminals_drawn.contains(&terminal) {
                    cx.notify();
                }
            }
            _ => cx.notify(),
        }
    }

    /// Redraws for words that are still arriving. Every row of a conversation is built
    /// on every draw, because a paired phone reads all of them, so a long one shows
    /// new words together with the next turn of its busy sign.
    fn redraw_words(state: &CodeState, cx: &mut Context<Self>) {
        const SHORT: usize = 50;
        let rows = state
            .active
            .as_ref()
            .and_then(|id| state.transcripts.get(id))
            .map_or(0, |transcript| transcript.entries.len());
        if rows <= SHORT {
            cx.notify();
        } else {
            design::redraw_with_spinners(cx.entity_id(), cx);
        }
    }

    /// Sends a session control the person asked for.
    fn send(&mut self, command: CodeCommand, cx: &mut Context<Self>) {
        self.send_as(command, Asked::Person, cx);
    }

    /// Sends a session control and remembers who asked for it.
    fn send_as(&mut self, command: CodeCommand, asked: Asked, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        self.live_asked(false, cx);
        self.notice = None;
        self.retry = Some(command.clone());
        self.retry_asked = asked;
        match cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Code(command.clone()))
        {
            Ok(()) => {
                self.pending = Some(command);
                self.asked = asked;
            }
            Err(error) => self.notice = Some(error.to_string()),
        }
        cx.notify();
    }

    /// Changes one of the chosen helper's own choices, by its place in the list.
    fn set_engine_option(&mut self, index: usize, value: String, cx: &mut Context<Self>) {
        let (Some(session), Some(option)) = (self.active(cx), self.engine_options.get(index))
        else {
            return;
        };
        let held = self.shell.upgrade().and_then(|shell| {
            shell
                .read(cx)
                .state
                .code
                .held
                .get(&session.id)
                .and_then(|held| held.get(&HeldSetting::Engine(option.id.clone())).cloned())
        });
        // Picking what it uses already is a change only when another choice waits.
        if option.current == value && held.is_none() || held.is_some_and(|held| held.value == value)
        {
            return;
        }
        let option = option.id.clone();
        self.dispatch(
            CodeCommand::SetEngineOption {
                session_id: session.id,
                option,
                value,
            },
            cx,
        );
    }

    /// Sends a turn command. These don't block the session controls: a turn runs
    /// while the developer keeps working, and its progress arrives as events.
    /// Installs a helper with its maker's own installer, because the person named
    /// it with the skill or pressed **Install**.
    pub(crate) fn install_helper(&mut self, engine: &str, cx: &mut Context<Self>) {
        self.dispatch(
            CodeCommand::InstallEngine {
                engine: engine.to_owned(),
            },
            cx,
        );
    }

    fn dispatch(&mut self, command: CodeCommand, cx: &mut Context<Self>) {
        self.live_asked(false, cx);
        if let Err(error) = cx.global::<RuntimeClient>().0.send(Command::Code(command)) {
            self.notice = Some(error.to_string());
        }
        cx.notify();
    }

    /// Sends `prompt` to the helper and clears the composer. While the helper works
    /// it is steered in at its next step.
    fn submit(
        &mut self,
        session_id: &str,
        prompt: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self.submit_as(session_id, prompt, false, window, cx);
    }

    /// A keystroke can be newer than the saved session, and a session that has
    /// never been displayed here may only have its saved draft.
    pub(crate) fn would_replace_draft(
        &self,
        session: &CodeSessionSummary,
        text: &str,
        cx: &App,
    ) -> bool {
        let live = self
            .drafts
            .get(&session.id)
            .map(|draft| draft.input.read(cx).value());
        let draft = live.as_deref().unwrap_or(&session.draft);
        draft != text && !self.phone_words.free(&session.id, draft)
    }

    /// The words a shortcut brought here that wait in the box for somebody to send.
    pub(crate) fn words_to_send(&self) -> Option<&str> {
        self.carried
            .as_ref()
            .filter(|carried| !carried.send && !carried.prompt.is_empty())
            .map(|carried| carried.prompt.as_str())
    }

    /// The question over the box: a shortcut's words, or the message somebody was
    /// writing there.
    fn unsent_question(
        &self,
        session_id: &str,
        draft: &Entity<TextareaState>,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let offered = self
            .offered
            .as_ref()
            .filter(|offered| offered.conversation == session_id)?;
        let answer = |replace: bool| {
            let draft = draft.downgrade();
            cx.listener(move |view: &mut Self, press: &ClickEvent, window, cx| {
                let (Some(offered), Some(draft)) = (view.offered.take(), draft.upgrade()) else {
                    return;
                };
                if replace {
                    let by_phone = crate::remote_control_view::is_remote_input(cx);
                    view.phone_words
                        .put(&offered.conversation, &offered.words, by_phone);
                    draft.update(cx, |input, cx| input.set_value(offered.words, window, cx));
                }
                // After a key the keyboard stays around the place of the question. A second
                // Enter in the box would send what is there.
                if !matches!(press, ClickEvent::Keyboard(_)) {
                    draft.read(cx).focus_handle(cx).focus(window, cx);
                }
                cx.notify();
            })
        };
        Some(crate::unsent::question(
            "code-unsent",
            &offered.words,
            false,
            answer(false),
            answer(true),
            cx,
        ))
    }

    /// Submits a phone message through the active Code session's normal send path
    /// and returns why nothing was taken or started, when that is so. Every
    /// [`Self::notice`] of a message says that.
    pub(crate) fn submit_phone_code(
        &mut self,
        session_id: &str,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        self.notice = None;
        self.submit(session_id, text, window, cx);
        self.notice.clone()
    }

    /// `queue`: while the helper works, the message waits until it finishes
    /// (⌘Enter) instead of going in at the next step. Says what became of the
    /// words, for a page that moves on only when they were really sent.
    fn submit_as(
        &mut self,
        session_id: &str,
        prompt: String,
        queue: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Submitted {
        if prompt.trim().is_empty() {
            return Submitted::Refused;
        }
        self.live_asked(true, cx);
        if let Some(arguments) = helper_slash_input(&prompt) {
            // Typed here it is a choice, never a request for the helper. In a pane
            // of the Agents page it is for that pane's agent, not the open one.
            let session = self.shell.upgrade().and_then(|shell| {
                let sessions = &shell.read(cx).state.code.sessions;
                sessions
                    .iter()
                    .find(|session| session.id == session_id)
                    .cloned()
            });
            let found = self
                .shell
                .upgrade()
                .and_then(|shell| shell.read(cx).state.code.engines_found.clone());
            // The choice is shown under More for the open agent. From a pane the
            // Agents page stays in front, and the pane's own badge shows it.
            let from = self.page;
            let from_pane = matches!(from, Page::Agents | Page::Cockpit);
            let helpers = self.helper_rows(cx);
            if self.sign_in_by_words(arguments, helpers, window, cx) {
                self.clear_draft(session_id, window, cx);
                return Submitted::Handled;
            }
            let chosen = self.choose_helper(session, found.as_deref(), arguments, cx);
            if from_pane {
                self.page = from;
                self.panels.strip = Strip::None;
                if arguments.trim().is_empty() {
                    self.notice = Some(
                        "Add a name to choose who does this session's coding, such as Codex."
                            .to_owned(),
                    );
                }
            }
            if let Some(engine) = chosen {
                if installs_itself(engine) {
                    // Naming the helper is the yes: Sovra installs it now, and More
                    // is open on how that is going.
                    self.install_helper(engine, cx);
                } else if engine == "antigravity" {
                    self.panels.strip = Strip::More;
                    self.page = Page::Session;
                } else {
                    // One that needs more than its own installer is set up in chat.
                    let _ = self
                        .shell
                        .update(cx, |shell, cx| shell.set_up_helper(engine, cx));
                }
            }
            self.clear_draft(session_id, window, cx);
            return Submitted::Handled;
        }
        if let Some(input) = sovra_core::code::goal::slash_input(&prompt) {
            if let Err(message) = sovra_core::code::goal::parse_input(input) {
                self.notice = Some(message);
                cx.notify();
                return Submitted::Refused;
            }
            if self
                .submitted_goals
                .get(session_id)
                .is_some_and(|submitted| !submitted.accepted && submitted.prompt == prompt)
            {
                return Submitted::Handled;
            }
            let has = self
                .shell
                .upgrade()
                .and_then(|shell| shell.read(cx).state.code.goals.get(session_id).cloned());
            // An agent working toward a goal is asked whether these words join it.
            if let Ok(sovra_core::code::goal::GoalInput::Set(objective)) =
                sovra_core::code::goal::parse_input(input)
                && sovra_core::code::goal::new_objective(has.as_ref())
                    == sovra_core::code::goal::NewObjective::Choose
            {
                self.notice = None;
                self.goal_choice = Some(goal::GoalChoice {
                    session_id: session_id.to_owned(),
                    objective,
                    prompt,
                });
                cx.notify();
                return Submitted::Handled;
            }
            self.send_goal(session_id.to_owned(), input.to_owned(), false, prompt, cx);
            return Submitted::Handled;
        }
        // `!command` runs it yourself, as OpenCode's shell mode does.
        if let Some(command) = prompt.trim_start().strip_prefix('!')
            && !command.trim().is_empty()
        {
            if self.is_running(session_id, cx) {
                self.notice =
                    Some("The helper is still working. Run the command when it finishes.".into());
                cx.notify();
                return Submitted::Refused;
            }
            self.dispatch(
                CodeCommand::Shell {
                    session_id: session_id.to_owned(),
                    command: command.trim().to_owned(),
                },
                cx,
            );
            self.recalled.remove(session_id);
            self.clear_draft(session_id, window, cx);
            return Submitted::Handled;
        }
        let project_command = matches!(
            self.slash_target(session_id, &prompt, cx),
            Some(SlashTarget::Command { .. })
        );
        if !project_command && let Some(builtin) = sovra_core::code::builtin::parse(&prompt) {
            self.run_builtin(session_id, builtin, window, cx);
            return Submitted::Handled;
        }
        // A Sovra shortcut that does something (`/new-agent fix the login`) does it
        // here as from chat or Skills. It is never a message for the helper.
        if !project_command && self.run_typed_action(session_id, &prompt, window, cx) {
            return Submitted::Handled;
        }
        // Not sent, so not cleared: the words and what is attached stay in the box.
        if let Some(refusal) = self.attachment_refusal(session_id, cx) {
            self.notice = Some(refusal);
            cx.notify();
            return Submitted::Refused;
        }
        // A command file runs its shell blocks first, so it waits for the helper.
        if project_command && self.is_running(session_id, cx) {
            self.notice =
                Some("The helper is still working. Run the command when it finishes.".into());
            cx.notify();
            return Submitted::Refused;
        }
        // The session it was given, which on the Cockpit is not the open one.
        if !self.is_running(session_id, cx)
            && let Some(session) = self.session_summary(session_id, cx)
            && let Some(connection) = self.missing_model_key(&session, cx)
        {
            self.open_provider_key(connection, window, cx);
            return Submitted::Refused;
        }
        let ask = |prompt: String| {
            if queue {
                CodeCommand::Queue {
                    session_id: session_id.to_owned(),
                    prompt,
                }
            } else {
                CodeCommand::Send {
                    session_id: session_id.to_owned(),
                    prompt,
                }
            }
        };
        let command = match self.slash_target(session_id, &prompt, cx) {
            Some(SlashTarget::Command { name, arguments }) => CodeCommand::RunSlash {
                session_id: session_id.to_owned(),
                name,
                arguments,
            },
            // The helper loads a skill it sees mentioned as @name.
            Some(SlashTarget::Skill { name, rest }) => {
                ask(format!("@{name} {rest}").trim_end().to_owned())
            }
            None => ask(prompt),
        };
        self.dispatch(command, cx);
        // Sending is a wish to watch the work: the conversation gets its room back.
        self.panels.strip = Strip::None;
        self.panels.modes = ModeList::Closed;
        self.panels.models = ModeList::Closed;
        self.recalled.remove(session_id);
        self.clear_draft(session_id, window, cx);
        Submitted::Sent
    }

    /// Why this agent's helper cannot be sent what is attached in the box, if it
    /// cannot. Asked before sending: the runtime refuses too, but by then the box
    /// would have emptied itself.
    fn attachment_refusal(&self, session_id: &str, cx: &App) -> Option<String> {
        let shell = self.shell.upgrade()?;
        let code = &shell.read(cx).state.code;
        let session = code
            .sessions
            .iter()
            .find(|session| session.id == session_id)?;
        sovra_core::code::attach::engine_refusal(
            session.engine.as_deref(),
            code.attached.get(session_id)?,
        )
    }

    /// Runs the action a typed `/<skill> [words]` names, checked as chat checks it
    /// (switched off, words missing). False when it names no action skill: then
    /// the words are an ordinary request, or the helper's own command.
    fn run_typed_action(
        &mut self,
        session_id: &str,
        prompt: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use sovra_core::skills::SkillKind;
        let Some(shell) = self.shell.upgrade() else {
            return false;
        };
        let resolved = {
            let skills = &shell.read(cx).skills;
            let names_action = prompt
                .trim_start()
                .strip_prefix('/')
                .and_then(|rest| rest.split_whitespace().next())
                .and_then(|name| skills.find(name))
                .is_some_and(|skill| matches!(skill.kind, SkillKind::Action(_)));
            if !names_action {
                return false;
            }
            skills.resolve(prompt).map(|invocation| {
                invocation.and_then(|invocation| match invocation.skill.kind {
                    SkillKind::Action(action) => Some((action, invocation.arguments.to_owned())),
                    SkillKind::Procedure | SkillKind::Workspace { .. } => None,
                })
            })
        };
        match resolved {
            Ok(Some((action, arguments))) => {
                self.notice = None;
                self.clear_draft(session_id, window, cx);
                // The action reaches back into this page, so it runs once this
                // update is over.
                let shell = self.shell.clone();
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| {
                        shell.run_skill_action_from_code(action, &arguments, window, cx);
                    });
                });
            }
            Ok(None) => return false,
            // Said here, with the words left in the box to put right.
            Err(error) => self.notice = Some(error.to_string()),
        }
        cx.notify();
        true
    }

    /// Says on this page why something asked for here did not happen.
    pub(crate) fn say_not_done(&mut self, why: String, cx: &mut Context<Self>) {
        self.notice = Some(why);
        cx.notify();
    }

    /// Files matching the `@word` being typed; one click puts `@path ` in the box.
    fn mention_menu(
        &self,
        session_id: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let query = sovra_core::code::mention::typing_mention(text)?;
        let paths: Vec<String> = self.shell.upgrade().and_then(|shell| {
            let found = shell
                .read(cx)
                .state
                .code
                .files
                .get(session_id)?
                .found
                .as_ref()?;
            (found.query == query).then(|| {
                found
                    .paths
                    .iter()
                    .take(MAX_MENTION_CHOICES)
                    .cloned()
                    .collect()
            })
        })?;
        let t = design::tokens(cx);
        let mut menu = design::menu_panel("code-mention-menu", cx)
            .flex_shrink_0()
            .gap(t.space.hair);
        if paths.is_empty() {
            menu = menu.child(
                div()
                    .p(t.space.compact)
                    .sovra_text(TextRole::Small, cx)
                    .text_color(t.text_secondary)
                    .child("No file in the project matches that."),
            );
        }
        for path in paths {
            let (id, chosen) = (session_id.to_owned(), path.clone());
            menu = menu.child(
                design::menu_panel_row(format!("code-mention-{path}"), cx)
                    .accessibility_label(format!("Mention {path}"))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .truncate()
                            .font_family(cx.theme().mono_font_family.clone())
                            .sovra_text(TextRole::Detail, cx)
                            .child(format!("@{path}")),
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if let Some(draft) = view.drafts.get(&id) {
                            let draft = draft.input.clone();
                            let text = draft.read(cx).value().to_string();
                            let done = sovra_core::code::mention::complete_mention(&text, &chosen);
                            draft.update(cx, |input, cx| input.set_value(done, window, cx));
                        }
                        cx.notify();
                    })),
            );
        }
        Some(menu.into_any_element())
    }

    /// The prompts sent in this session, newest first, without repeats in a row.
    fn sent_prompts(&self, session_id: &str, cx: &App) -> Vec<String> {
        let Some(shell) = self.shell.upgrade() else {
            return Vec::new();
        };
        let shell = shell.read(cx);
        let mut sent: Vec<String> = Vec::new();
        for entry in shell
            .state
            .code
            .transcripts
            .get(session_id)
            .map(|transcript| transcript.entries.as_slice())
            .unwrap_or_default()
            .iter()
            .rev()
        {
            if let sovra_core::code::CodeEntry::Prompt(text) = entry
                && sent.last() != Some(text)
            {
                sent.push(text.clone());
            }
        }
        sent
    }

    /// Shows an older (`back`) or newer sent prompt in the box. Leaves the key to
    /// the box when it holds something else, so the caret still moves.
    fn recall(
        &mut self,
        session_id: &str,
        back: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = self.drafts.get(session_id).map(|draft| draft.input.clone()) else {
            return;
        };
        let value = draft.read(cx).value().to_string();
        let sent = self.sent_prompts(session_id, cx);
        let showing = self
            .recalled
            .get(session_id)
            .copied()
            .filter(|&index| sent.get(index) == Some(&value));
        if showing.is_none() && !value.is_empty() {
            self.recalled.remove(session_id);
            return;
        }
        let next = match (showing, back) {
            (None, true) if !sent.is_empty() => Some(0),
            (Some(index), true) if index + 1 < sent.len() => Some(index + 1),
            (Some(index), true) => Some(index),
            (Some(0), false) => None,
            (Some(index), false) => Some(index - 1),
            (None, _) => return,
        };
        let text = next.map_or_else(String::new, |index| sent[index].clone());
        match next {
            Some(index) => self.recalled.insert(session_id.to_owned(), index),
            None => self.recalled.remove(session_id),
        };
        draft.update(cx, |input, cx| input.set_value(text, window, cx));
        cx.stop_propagation();
        cx.notify();
    }

    fn is_running(&self, session_id: &str, cx: &App) -> bool {
        self.shell.upgrade().is_some_and(|shell| {
            shell
                .read(cx)
                .state
                .code
                .transcripts
                .get(session_id)
                .is_some_and(|transcript| transcript.running)
        })
    }

    /// Empties the box and the saved copy of it. Emptying the box alone leaves
    /// the sent words on disk, and the next start would offer them again.
    fn clear_draft(&mut self, session_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.phone_words.forget(session_id);
        if let Some(draft) = self.drafts.get(session_id) {
            draft
                .input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        if let Err(error) =
            cx.global::<RuntimeClient>()
                .0
                .send(Command::Code(CodeCommand::SaveDraft {
                    session_id: session_id.to_owned(),
                    draft: String::new(),
                }))
        {
            self.notice = Some(error.to_string());
        }
    }

    /// Does what a built-in slash command asks: sends the upstream `/init` or
    /// `/review` request, or acts on the workspace.
    fn run_builtin(
        &mut self,
        session_id: &str,
        builtin: sovra_core::code::builtin::Builtin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use sovra_core::code::builtin::{self, Builtin};
        let Some(session) = self.active(cx).filter(|session| session.id == session_id) else {
            // Typed in a pane of the Agents page: these act on the open agent's
            // own page, so they wait until that agent is opened. The words stay.
            self.notice = Some("Open this session to use that command.".to_owned());
            cx.notify();
            return;
        };
        let id = session_id.to_owned();
        let needs_idle = matches!(
            builtin,
            Builtin::Init(_)
                | Builtin::Review(_)
                | Builtin::Undo
                | Builtin::Redo
                | Builtin::Fork
                | Builtin::Compact
        );
        if needs_idle && self.is_running(session_id, cx) {
            self.notice =
                Some("The helper is still working. Stop it or wait for it to finish.".into());
            cx.notify();
            return;
        }
        // `/init` and `/review` are requests for the helper: one it cannot be sent
        // with what is attached stays in the box, as any other message does.
        if matches!(builtin, Builtin::Init(_) | Builtin::Review(_))
            && let Some(refusal) = self.attachment_refusal(session_id, cx)
        {
            self.notice = Some(refusal);
            cx.notify();
            return;
        }
        self.notice = None;
        self.info = None;
        match builtin {
            Builtin::Init(focus) => self.dispatch(
                CodeCommand::Send {
                    session_id: id,
                    prompt: builtin::init_prompt(&session.folder, &focus),
                },
                cx,
            ),
            Builtin::Review(target) => self.dispatch(
                CodeCommand::Send {
                    session_id: id,
                    prompt: builtin::review_prompt(&target),
                },
                cx,
            ),
            Builtin::Undo => self.dispatch(CodeCommand::Undo { session_id: id }, cx),
            Builtin::Redo => self.dispatch(CodeCommand::Redo { session_id: id }, cx),
            Builtin::Fork => {
                self.dispatch(
                    CodeCommand::Fork {
                        session_id: id,
                        entry: None,
                    },
                    cx,
                );
                self.info = Some("Copying this conversation into a new session…".into());
            }
            Builtin::Import(path) => {
                self.dispatch(
                    CodeCommand::Import {
                        session_id: id,
                        path,
                    },
                    cx,
                );
            }
            Builtin::Compact => self.dispatch(CodeCommand::Compact { session_id: id }, cx),
            Builtin::New => {
                self.page = Page::Start;
                if !self.rail_fits() {
                    self.rail_open = None;
                }
                self.panels.strip = Strip::None;
            }
            Builtin::Sessions => {
                self.panels.strip = Strip::None;
                self.show_agents(cx);
            }
            Builtin::Rename(Some(title)) => self.dispatch(
                CodeCommand::Rename {
                    session_id: id,
                    title,
                },
                cx,
            ),
            Builtin::Rename(None) => self.start_naming(
                names::Named::Here(id),
                names::Spot::Heading,
                &session.title,
                window,
                cx,
            ),
            Builtin::Models => self.panels.strip = Strip::More,
            Builtin::Agents => {
                self.dispatch(CodeCommand::ListAgents { session_id: id }, cx);
                self.panels.strip = Strip::More;
                // The helper style picker is under Advanced.
                self.panels.advanced = true;
            }
            Builtin::Copy => {
                let text =
                    self.shell
                        .upgrade()
                        .and_then(|shell| {
                            shell.read(cx).state.code.transcripts.get(session_id).map(
                                |transcript| {
                                    builtin::transcript_markdown(&session.title, transcript)
                                },
                            )
                        })
                        .unwrap_or_else(|| format!("# {}\n", session.title));
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.info = Some("Copied the conversation.".into());
            }
            Builtin::Export { json: false } => {
                self.dispatch(CodeCommand::ExportConversation { session_id: id }, cx);
                self.info =
                    Some("Saving the conversation as a Markdown file in the project…".into());
            }
            Builtin::Export { json: true } => {
                self.dispatch(CodeCommand::ExportJson { session_id: id }, cx);
                self.info =
                    Some("Saving the conversation as a file /import can open again…".into());
            }
            Builtin::BuildUi(description) => {
                // The chat page owns the questions, the screen and its Allow buttons.
                let shell = self.shell.clone();
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| {
                        shell.build_screen_in_chat(&description, window, cx);
                    });
                });
            }
            Builtin::Help => self.info = Some(builtin::help_text()),
            Builtin::Usage => {
                let usage = self.shell.upgrade().and_then(|shell| {
                    shell
                        .read(cx)
                        .state
                        .code
                        .transcripts
                        .get(session_id)
                        .map(|transcript| transcript.usage.clone())
                });
                self.info = Some(match usage {
                    Some(usage) if usage.summary().is_some() => usage.details(),
                    _ => "Nothing used yet: send a request first.".to_owned(),
                });
            }
        }
        self.clear_draft(session_id, window, cx);
        cx.notify();
    }

    /// Keeps the elapsed time moving while any turn runs; stops itself after.
    fn ensure_turn_ticker(&mut self, cx: &mut Context<Self>) {
        if self.turn_ticker.is_some() {
            return;
        }
        self.turn_ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                let running = this.update(cx, |view, cx| {
                    if view.turn_started.is_empty() {
                        view.turn_ticker = None;
                        false
                    } else {
                        cx.notify();
                        true
                    }
                });
                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// `12s`, `1m 5s`, `1h 2m` since the session's turn started.
    fn turn_elapsed(&self, session_id: &str) -> Option<String> {
        Some(clock(
            self.turn_started.get(session_id)?.elapsed().as_secs(),
        ))
    }

    /// How long the helper has shown nothing new, once that is worth saying.
    fn waiting_for(&self, session_id: &str) -> Option<String> {
        let secs = self.last_activity.get(session_id)?.elapsed().as_secs();
        (secs >= LONG_WAIT_SECS).then(|| format!("waiting {}", clock(secs)))
    }

    /// What a request starting with `/` names: a command file of the project, or a
    /// skill from the Skills page. Anything else is an ordinary request.
    fn slash_target(&self, session_id: &str, prompt: &str, cx: &App) -> Option<SlashTarget> {
        let rest = prompt.trim_start().strip_prefix('/')?;
        let (name, arguments) = rest
            .split_once(char::is_whitespace)
            .map_or((rest, ""), |(name, arguments)| (name, arguments.trim()));
        if name.is_empty() {
            return None;
        }
        let shell = self.shell.upgrade()?;
        let shell = shell.read(cx);
        let is_command = shell
            .state
            .code
            .slash_commands
            .get(session_id)
            .is_some_and(|commands| commands.iter().any(|command| command.name == name));
        if is_command {
            return Some(SlashTarget::Command {
                name: name.to_owned(),
                arguments: arguments.to_owned(),
            });
        }
        shell.skills.find(name).map(|skill| SlashTarget::Skill {
            name: skill.name.clone(),
            rest: arguments.to_owned(),
        })
    }

    /// The commands and skills a `/` prefix could mean, for the menu over the box.
    fn slash_choices(&self, session_id: &str, typed: &str, cx: &App) -> Vec<(String, String)> {
        let needle = typed
            .trim_start()
            .strip_prefix('/')
            .unwrap_or("")
            .to_lowercase();
        let Some(shell) = self.shell.upgrade() else {
            return Vec::new();
        };
        let shell = shell.read(cx);
        let mut choices: Vec<(String, String)> = shell
            .state
            .code
            .slash_commands
            .get(session_id)
            .map(|commands| {
                commands
                    .iter()
                    .map(|command| (command.name.clone(), command.description.clone()))
                    .collect()
            })
            .unwrap_or_default();
        // Project command files come before the built-ins: one with a built-in's
        // name replaces it, here and when it runs.
        choices.extend(
            sovra_core::code::builtin::BUILTINS
                .iter()
                .map(|(name, about)| ((*name).to_owned(), (*about).to_owned())),
        );
        choices.extend(
            shell
                .skills
                .skills()
                .iter()
                .map(|skill| (skill.name.clone(), skill.title.clone())),
        );
        choices.insert(
            0,
            (
                "goal".into(),
                "Keep working toward a goal · pause, resume or clear".into(),
            ),
        );
        choices.insert(
            1,
            (
                HELPER_SKILL.into(),
                format!(
                    "Choose who does the coding · {}",
                    std::iter::once(BUILT_IN_NAME)
                        .chain(ENGINES.iter().map(|engine| engine.name))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            ),
        );
        let mut seen = BTreeSet::new();
        choices.retain(|(name, _)| {
            name.to_lowercase().starts_with(&needle) && seen.insert(name.clone())
        });
        choices.truncate(MAX_SLASH_CHOICES);
        choices
    }

    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picking || self.pending.is_some() {
            return;
        }
        if crate::remote_control_view::is_remote_input(cx) {
            // The folder picker is a window of the computer's own: a phone can neither
            // see it nor close it, and it would sit over Sovra until someone at the
            // computer did. From a phone the folder is typed instead.
            self.notice = Some(
                "Type the folder's path in the folder box. The folder picker only opens from the computer itself."
                    .into(),
            );
            cx.notify();
            return;
        }
        let selection = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open project".into()),
        });
        self.picking = true;
        self.picker = Some(cx.spawn_in(window, async move |this, cx| {
            let result = selection.await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.picking = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.first() {
                            if let Some(folder) = path.to_str() {
                                if view.page == Page::New {
                                    view.new_agent_in(folder, window, cx);
                                    return;
                                }
                                view.send(
                                    CodeCommand::Open {
                                        folder: folder.to_owned(),
                                    },
                                    cx,
                                );
                            } else {
                                view.notice =
                                    Some("The project folder name must be valid UTF-8.".into());
                            }
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        view.notice = Some(
                            "The folder picker could not open. Type the folder's full path instead."
                                .into(),
                        );
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Opens the folder typed on the start page (the runtime expands a leading `~`); a
    /// picker still open is left to close on its own and its later answer, if any,
    /// opens another project. A relative or garbled path is refused here in plain
    /// words; a folder that does not exist is made only after the person agrees
    /// ([`CodeEvent::FolderMissing`]). The folder Sovra itself suggested for a new
    /// project is made at once: the page says it will be.
    fn open_folder_path(&mut self, cx: &mut Context<Self>) {
        let folder = self.folder_path.read(cx).value().trim().to_owned();
        if self.pending.is_some() {
            return;
        }
        if let Some(problem) = sovra_core::code::projects::typed_folder_problem(&folder, None) {
            self.missing_folder = None;
            self.notice = Some(problem.to_owned());
            cx.notify();
            return;
        }
        self.picking = false;
        self.missing_folder = None;
        if self.suggested_folder.as_deref() == Some(folder.as_str()) {
            self.send(CodeCommand::Open { folder }, cx);
        } else {
            self.send(CodeCommand::OpenTyped { folder }, cx);
        }
    }

    /// "Create the folder" on the question about a typed folder that does not exist.
    fn create_missing_folder(&mut self, cx: &mut Context<Self>) {
        if let Some(folder) = self.missing_folder.take() {
            self.send(CodeCommand::Open { folder }, cx);
        }
    }

    /// The question asked before a typed folder that does not exist is made, with
    /// its whole path in plain view.
    fn missing_folder_question(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let folder = self.missing_folder.clone()?;
        let t = design::tokens(cx);
        let question = format!("This folder doesn't exist. Create it? {folder}");
        Some(
            v_flex()
                .id("code-folder-missing")
                .test_support()
                .role(Role::Alert)
                .aria_label(question)
                .w_full()
                .max_w(t.layout.dialog_width)
                .min_w_0()
                .gap(t.space.small)
                .p(t.space.medium)
                .rounded(t.radius.card)
                .border_1()
                .border_color(cx.theme().warning)
                .child(
                    div()
                        .whitespace_normal()
                        .sovra_text(TextRole::Body, cx)
                        .child("This folder doesn't exist. Create it?"),
                )
                .child(
                    div()
                        .id("code-folder-missing-path")
                        .test_support()
                        .role(Role::Note)
                        .aria_label(folder.clone())
                        .w_full()
                        .min_w_0()
                        // The whole path, wrapped anywhere: a mistake is seen here.
                        .whitespace_normal()
                        .sovra_text(TextRole::Body, cx)
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(folder),
                )
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(
                            design::primary_button("code-folder-create", "Create the folder", cx)
                                .icon(IconName::FolderPlus)
                                .tooltip("Makes this new, empty folder and opens it as a project")
                                .disabled(self.pending.is_some())
                                .on_click(
                                    cx.listener(|view, _, _, cx| view.create_missing_folder(cx)),
                                ),
                        )
                        .child(
                            design::button("code-folder-create-cancel", "Cancel", cx)
                                .ghost()
                                .tooltip("Nothing is made. Fix the path in the box.")
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.missing_folder = None;
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element(),
        )
    }

    fn sync_controls(&mut self, snapshot: &Snapshot, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.switch_after_stop.clone()
            && !snapshot_running(snapshot, &id)
        {
            self.switch_after_stop = None;
            if snapshot
                .active
                .as_ref()
                .is_some_and(|active| active.id == id)
            {
                // Stopped: the choice is free now, and the keyboard is on it.
                self.panels.strip = Strip::More;
                self.helper
                    .update(cx, |select, cx| select.focus(window, cx));
            }
        }
        let on_start = self.page == Page::Start;
        if on_start && !matches!(self.drawn, Some((Page::Start, ..))) {
            // Each visit starts with an empty box, so typing never joins old text.
            // Sovra's own suggestion stays.
            let shown = self.folder_path.read(cx).value().to_string();
            if self.suggested_folder.as_deref() != Some(shown.as_str()) {
                self.folder_path
                    .update(cx, |input, cx| input.set_value("", window, cx));
            }
            self.missing_folder = None;
        }
        if let Some(folder) = self.folder_fill.take() {
            let shown = self.folder_path.read(cx).value().to_string();
            // Only an empty box or an earlier suggestion is replaced, never typing.
            if shown.trim().is_empty() || self.suggested_folder.as_deref() == Some(shown.as_str()) {
                self.folder_path.update(cx, |input, cx| {
                    input.set_value(folder.clone(), window, cx);
                });
                self.suggested_folder = (!folder.is_empty()).then_some(folder);
            } else if folder.is_empty() {
                self.suggested_folder = None;
            }
        }
        if std::mem::take(&mut self.refresh.box_lines) {
            self.load_box_lines(cx);
            self.load_columns(cx);
        }
        if self.refresh.models {
            let choices = self
                .shell
                .upgrade()
                .map(|s| s.read(cx).code_model_choices(cx))
                .unwrap_or_default();
            self.refresh.models = false;
            // The chat's model by the name the Model picker shows for "Same as chat".
            let chat_model = self.shell.upgrade().and_then(|shell| {
                let key = shell
                    .read(cx)
                    .models()
                    .read(cx)
                    .state
                    .preferences
                    .active
                    .clone()?;
                Some(
                    code_model_rows(&choices)
                        .into_iter()
                        .find(|(choice, _)| choice.as_ref() == Some(&key))
                        .map_or(key.model_id, |(_, name)| name),
                )
            });
            // Download progress and status events arrive constantly; the pickers
            // are only rebuilt when the list of models really changed.
            if choices != self.choices || chat_model != self.chat_model {
                self.choices = choices;
                self.chat_model = chat_model;
                self.refresh.selection = true;
            }
        }
        let selected = snapshot.active.as_ref().map(|s| s.id.clone());
        if selected != self.selected {
            self.selected = selected;
            self.refresh.selection = true;
            self.panels.rename = None;
            self.panels.advanced = false;
            // A fresh session starts with the conversation, not a strip.
            self.panels.strip = Strip::None;
            self.panels.modes = ModeList::Closed;
            self.panels.models = ModeList::Closed;
        }
        if !self.refresh.selection {
            return;
        }
        self.refresh.selection = false;
        let mut helpers = vec![Choice::new(
            BUILT_IN_HELPER,
            &format!("{BUILT_IN_NAME} · built in"),
        )];
        helpers.extend(ENGINES.iter().map(|engine| {
            // Said only once Sovra has looked, so nothing flashes "not set up".
            let missing = snapshot
                .engines_found
                .as_ref()
                .is_some_and(|found| !found.iter().any(|id| id == engine.id));
            let title = if missing {
                format!("{} · by {} · not set up yet", engine.name, engine.maker)
            } else {
                format!("{} · by {}", engine.name, engine.maker)
            };
            Choice::new(engine.id, &title)
        }));
        let chosen = snapshot
            .active
            .as_ref()
            .and_then(|s| s.engine.as_deref())
            .and_then(sovra_core::code::engine::engine)
            .map_or(BUILT_IN_HELPER, |engine| engine.id)
            .to_owned();
        self.helper.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(helpers), window, cx);
            select.set_selected_value(&chosen, window, cx);
        });
        self.engine_options = snapshot
            .engine_options
            .iter()
            .take(self.engine_choices.len())
            .cloned()
            .collect();
        for (select, option) in self.engine_choices.iter().zip(&self.engine_options) {
            let items: Vec<Choice> = option
                .choices
                .iter()
                .map(|choice| {
                    if choice.description.is_empty() {
                        Choice::new(&choice.value, &choice.name)
                    } else {
                        Choice::new(
                            &choice.value,
                            &format!("{} · {}", choice.name, choice.description),
                        )
                    }
                })
                .collect();
            // A choice waiting for the current step stays chosen in its list.
            let shown = snapshot
                .held
                .get(&HeldSetting::Engine(option.id.clone()))
                .map_or_else(|| option.current.clone(), |held| held.value.clone());
            select.update(cx, |select, cx| {
                select.set_items(SearchableVec::new(items), window, cx);
                select.set_selected_value(&shown, window, cx);
            });
        }
        let mut choices = vec![Choice::new("default", &snapshot.default_model)];
        // The name a person knows each by; price and where it comes from go on a
        // quieter line under it.
        choices.extend(self.choices.iter().map(|choice| {
            Choice::new(&model_value(&choice.key), &choice.name).detail(
                sovra_core::code::choice_detail(&choice.connection, choice.tools, choice.cost),
                sovra_core::code::choice_detail_spoken(
                    &choice.connection,
                    choice.tools,
                    choice.cost,
                ),
            )
        }));
        if let Some(key) = snapshot.active.as_ref().and_then(|s| s.model.as_ref())
            && !self.choices.iter().any(|choice| &choice.key == key)
        {
            choices.push(Choice::new(
                &model_value(key),
                &format!(
                    "{} · unavailable",
                    sovra_core::code::friendly_model_name("", &key.model_id)
                ),
            ));
        }
        let languages: Vec<Choice> = std::iter::once(Choice::new("any", readout::ANY_LANGUAGE))
            .chain(LANGUAGES.iter().map(|name| Choice::new(name, name)))
            .collect();
        let session_language = snapshot
            .active
            .as_ref()
            .and_then(|s| s.language.clone())
            .unwrap_or_else(|| "any".to_owned());
        self.language.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(languages), window, cx);
            select.set_selected_value(&session_language, window, cx);
        });
        let levels: Vec<Choice> = sovra_core::code::CODE_THINKING_LEVELS
            .into_iter()
            .map(|level| {
                Choice::new(
                    level.wire_name().unwrap_or("low"),
                    &format!(
                        "{} · {}",
                        sovra_core::code::code_thinking_label(level),
                        sovra_core::code::code_thinking_hint(level)
                    ),
                )
            })
            .collect();
        let session_thinking = snapshot
            .active
            .as_ref()
            .map_or(sovra_core::ai_tiers::ThinkingLevel::ModelDefault, |s| {
                s.thinking
            });
        let session_thinking = sovra_core::code::code_thinking(session_thinking)
            .wire_name()
            .unwrap_or("low")
            .to_owned();
        self.thinking.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(levels), window, cx);
            select.set_selected_value(&session_thinking, window, cx);
        });
        let sandboxed = snapshot.sandboxed;
        let modes: Vec<Choice> = PermissionMode::ALL
            .into_iter()
            .filter(|mode| mode.available(sandboxed))
            .map(|mode| {
                Choice::new(
                    mode_slug(mode),
                    &format!("{} · {}", mode.label(), mode_hint(mode)),
                )
            })
            .collect();
        let session_mode = snapshot
            .active
            .as_ref()
            .map_or(PermissionMode::Manual, |s| s.mode.effective(sandboxed));
        self.mode.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(modes), window, cx);
            select.set_selected_value(&mode_slug(session_mode).to_owned(), window, cx);
        });
        let (agents, chosen_agent) = agent_choices(snapshot);
        self.agent.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(agents), window, cx);
            select.set_selected_value(&chosen_agent, window, cx);
        });
        self.model.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(choices), window, cx);
            let value = snapshot
                .active
                .as_ref()
                .and_then(|s| s.model.as_ref())
                .map_or_else(|| "default".into(), model_value);
            select.set_selected_value(&value, window, cx);
        });
        let mut boards = vec![Choice::new("none", "No board: just this computer")];
        boards.extend(
            sovra_core::code::DEVICE_MODELS
                .iter()
                .map(|model| Choice::new(model.id, model.name)),
        );
        let current = snapshot.active.as_ref().and_then(|s| s.device.clone());
        self.device.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(boards), window, cx);
            let value = current
                .as_ref()
                .map_or("none", |d| d.model.as_str())
                .to_owned();
            select.set_selected_value(&value, window, cx);
        });
        // The address box is only written when the session or its saved address
        // changed: an unrelated event must not undo what is being typed.
        let address = current.map(|d| d.address).unwrap_or_default();
        let written = (self.selected.clone(), address.clone());
        if self.written_address.as_ref() != Some(&written) {
            self.written_address = Some(written);
            self.address
                .update(cx, |input, cx| input.set_value(address, window, cx));
        }
    }

    fn draft(
        &mut self,
        session: &CodeSessionSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        if let Some(draft) = self.drafts.get(&session.id) {
            return draft.input.clone();
        }
        let (least, most) = self.draft_lines(cx);
        let input = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx)
                .placeholder("Ask for a change, a fix or an explanation…")
                .submit_on_enter(true)
                .auto_grow(least, most);
            state.set_value(session.draft.clone(), window, cx);
            state
        });
        let session_id = session.id.clone();
        let mut sent = session.draft.clone();
        let send_id = session.id.clone();
        let events = cx.subscribe_in(
            &input,
            window,
            move |view, input, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter {
                    shift: false,
                    secondary,
                } = event
                {
                    let prompt = input.read(cx).value().to_string();
                    view.enter_in_draft(&send_id, prompt, *secondary, window, cx);
                    return;
                }
                if matches!(event, InputEvent::Change) {
                    let draft = input.read(cx).value().to_string();
                    view.phone_words.changed(&session_id, &draft);
                    // Writing on is an answer: what is written stays.
                    view.offered
                        .take_if(|offered| offered.conversation == session_id);
                    // One edit can raise several change events; save each text once.
                    if draft == sent {
                        return;
                    }
                    sent.clone_from(&draft);
                    // Typing `@word` looks for matching files, as OpenCode's `@` menu does.
                    if let Some(query) = sovra_core::code::mention::typing_mention(&draft)
                        && view.mention_query.get(&session_id).map(String::as_str) != Some(query)
                    {
                        view.mention_query
                            .insert(session_id.clone(), query.to_owned());
                        view.dispatch(
                            CodeCommand::FindFiles {
                                session_id: session_id.clone(),
                                query: query.to_owned(),
                            },
                            cx,
                        );
                    }
                    if let Err(error) =
                        cx.global::<RuntimeClient>()
                            .0
                            .send(Command::Code(CodeCommand::SaveDraft {
                                session_id: session_id.clone(),
                                draft,
                            }))
                    {
                        view.notice = Some(error.to_string());
                    }
                    cx.notify();
                }
            },
        );
        self.drafts.insert(
            session.id.clone(),
            Draft {
                input: input.clone(),
                _events: events,
            },
        );
        input
    }

    /// Each agent's conversation keeps its own reading place. Before this the
    /// place was shared: opening another agent showed it at the first one's
    /// offset, and coming back lost where the person had read to. A conversation
    /// opened for the first time starts at its newest line.
    fn read_place(&mut self, session_id: &str, snapshot: &Snapshot) {
        if self.reading.as_deref() == Some(session_id) {
            return;
        }
        self.logs.clear();
        let arriving = self.places.remove(session_id).unwrap_or(ReadingPlace {
            scroll: gpui_kit::ScrollHandle::new(),
            rows: rows::Rows::default(),
            follow: (0, 0),
            pin: Pin::default(),
        });
        self.rows.set_aside();
        let left = ReadingPlace {
            scroll: std::mem::replace(&mut self.scroll, arriving.scroll),
            rows: std::mem::replace(&mut self.rows, arriving.rows),
            follow: std::mem::replace(&mut self.follow, arriving.follow),
            pin: std::mem::replace(&mut self.pin, arriving.pin),
        };
        if let Some(before) = self.reading.replace(session_id.to_owned()) {
            self.places.insert(before, left);
        }
        // A reader who was not at the end is put back where they were.
        self.pin.restore = (!self.pin.on).then_some((self.pin.last, 0, 0));
        // Nothing is kept for an agent that is no longer listed.
        self.places
            .retain(|id, _| snapshot.rows.iter().any(|row| row.id == *id));
    }

    /// The main pane. `beside`: the settings already stand in their own pane.
    fn project(
        &mut self,
        snapshot: &Snapshot,
        beside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        match self.page {
            Page::Git => return self.git_map_page(snapshot, window, cx),
            Page::Terminal => return self.terminal_page(snapshot, window, cx),
            Page::Agents => return self.agents_page(snapshot, window, cx),
            Page::New => return self.new_agent_page(snapshot, window, cx),
            Page::Cockpit => return self.cockpit_page(snapshot, window, cx),
            Page::Start | Page::Session => {}
        }
        let Some(session) = snapshot
            .active
            .clone()
            .filter(|_| self.page == Page::Session)
        else {
            return self.welcome(snapshot, cx);
        };
        if session.surface == sovra_core::code::Surface::Terminal {
            return self.program_page(&session, window, cx);
        }
        self.read_place(&session.id, snapshot);
        let transcript = self.session_transcript(&session.id, cx);
        let transcript = transcript.as_deref();
        let entries = transcript.map_or(0, |t| t.entries.len());
        let tail = transcript
            .and_then(|t| t.entries.last())
            .map(entry_size)
            .unwrap_or_default();
        // The newest line stays in view, as in a terminal, for a reader who is at
        // the end: someone who scrolled up to read a diff is left where they are.
        // Checked on every frame, not only when the conversation changes: text is
        // laid out a frame after it arrives, so the end moves on its own. A long
        // saved conversation used to open part-way down for that reason.
        let offset = self.scroll.offset().y;
        let slack = t.layout.control_height.to_pixels(window.rem_size());
        let end = -self.scroll.max_offset().y;
        if let Some((wanted, held, tried)) = self.pin.restore {
            /// Frames the place must hold, and the most tried before giving up
            /// (the conversation may have become shorter than the place).
            const HELD: u8 = 3;
            const TRIED: u8 = 40;
            let held = if (offset - wanted).abs() <= t.layout.hairline {
                held + 1
            } else {
                self.scroll
                    .set_offset(gpui_kit::point(self.scroll.offset().x, wanted));
                0
            };
            self.pin.last = wanted;
            if held >= HELD || tried >= TRIED {
                self.pin.restore = None;
            } else {
                self.pin.restore = Some((wanted, held, tried + 1));
                let page = cx.weak_entity();
                window.on_next_frame(move |_, cx| {
                    page.update(cx, |_, cx| cx.notify()).ok();
                });
            }
        } else if offset <= end + t.layout.hairline {
            self.pin.on = true;
        } else if offset > self.pin.last {
            // Scrolled up, however little: a reader a line above the end is
            // reading, and is not pulled back down.
            self.pin.on = false;
        } else if offset < self.pin.last && offset <= end + slack {
            // Scrolled back down to about the end.
            self.pin.on = true;
        }
        self.pin.last = offset;
        if (entries, tail) != self.follow {
            // Their own new message always shows.
            if entries != self.follow.0
                && transcript
                    .and_then(|t| t.entries.last())
                    .is_some_and(|entry| matches!(entry, sovra_core::code::CodeEntry::Prompt(_)))
            {
                self.pin.on = true;
            }
            self.follow = (entries, tail);
        }
        if self.pin.on {
            self.scroll.scroll_to_bottom();
        }
        // More and the board panel sit above the conversation in their own bounded
        // scroll: inside the conversation's scroll they were pushed off the top as soon
        // as a long turn kept the newest output in view, so More looked like it did
        // nothing.
        let strip = match self.panels.strip {
            // Beside the conversation instead; see `render`.
            Strip::More if beside => None,
            Strip::Connect => Some(self.connect_panel(cx)),
            Strip::Review => Some(self.review_strip(&session, cx)),
            Strip::More => Some(self.more_strip(&session, snapshot, cx)),
            Strip::None => None,
        };
        let strip = strip.map(|panel| {
            div()
                .id("code-strip-scroll")
                .test_support()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .max_h(gpui_kit::relative(0.5))
                .overflow_y_scroll()
                .pt(t.space.large)
                // The same column as the conversation under it, so they line up.
                .child(design::chat_gutters(cx).child(design::chat_frame(cx).child(panel)))
        });
        let speaker = Self::speaker(&session, snapshot);
        // The drawing's column: 860 wide between 28 gutters, 8 above and 10 under.
        let column = design::chat_frame(cx)
            .flex()
            .flex_col()
            .gap(t.cockpit.gap)
            .child(self.transcript(&session, &speaker, transcript, window, cx))
            .children(transcript.and_then(|log| self.delegated_tasks(&session.id, log, cx)))
            .children(self.shell.upgrade().and_then(|shell| {
                let artifact = shell
                    .read(cx)
                    .state
                    .artifacts
                    .artifacts
                    .iter()
                    .find(|item| item.source.session_id == session.id)?;
                let id = artifact.id.clone();
                let webpage = artifact.kind == sovra_core::artifacts::ArtifactKind::Webpage
                    || (artifact.kind == sovra_core::artifacts::ArtifactKind::Project
                        && artifact.language == "static-website");
                let label = if webpage {
                    "Open website".to_owned()
                } else {
                    format!("Open {}", artifact.title)
                };
                Some(
                    design::button("code-open-result", label.clone(), cx)
                        .accessibility_label(label)
                        .on_click(move |_, _, cx| {
                            if webpage {
                                let _ = cx.global::<RuntimeClient>().0.send(Command::Artifacts(
                                    sovra_core::artifacts::ArtifactCommand::Open { id: id.clone() },
                                ));
                            } else {
                                shell.update(cx, |shell, cx| shell.open_artifact(&id, cx));
                            }
                        }),
                )
            }))
            .children(self.live_note(&session, cx))
            .children(self.unfinished_note("open", &session.id, cx))
            .children(self.copy_note(&session.id, cx));
        // Share the room left above the composer. Taking half of the whole pane
        // for More could leave only the bottom padding of the conversation visible.
        let conversation = div()
            .id("code-workspace-scroll")
            .test_support()
            // Phones and screen readers find the conversation by this.
            .role(Role::Log)
            .aria_label(readout::CONVERSATION)
            .flex_1()
            .min_w_0();
        let conversation = conversation
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                design::chat_gutters(cx)
                    .pt(t.space.small)
                    .pb(t.cockpit.gap)
                    .child(column),
            );
        // With the terminal under a short window the message box already takes
        // most of the session. A control-height floor on the conversation then
        // pushed the terminal below the page.
        let area = if let Some(strip) = strip {
            v_flex()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .w_full()
                .child(strip)
                .child(conversation.min_h_0())
                .into_any_element()
        } else if self.cut_short(cx) {
            conversation.min_h_0().into_any_element()
        } else {
            conversation
                .min_h(t.layout.control_height)
                .into_any_element()
        };
        v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .children(self.session_heading(&session, cx))
            .child(area)
            .child(self.composer(&session, snapshot, transcript, window, cx))
            .into_any_element()
    }

    /// The session's conversation for this frame. The shell owns it and cannot be
    /// borrowed across the calls that build the page, so a shared handle to it
    /// is kept (no copy) and taken again only after a Code event (or when it
    /// visibly differs). The handle is let go before the next event is folded
    /// in ([`Self::release_transcript`]), so that change copies nothing either.
    fn session_transcript(
        &mut self,
        session_id: &str,
        cx: &App,
    ) -> Option<std::sync::Arc<CodeTranscript>> {
        let shell = self.shell.upgrade()?;
        let transcripts = &shell.read(cx).state.code.transcripts;
        let Some(live) = transcripts.get(session_id) else {
            self.transcript_cache = None;
            return None;
        };
        let stamp = (
            self.code_revision,
            live.entries.len(),
            live.removed_entries,
            live.running,
        );
        if let Some(cache) = &self.transcript_cache
            && cache.session_id == session_id
            && cache.stamp == stamp
        {
            return Some(cache.transcript.clone());
        }
        let transcript = transcripts.shared(session_id)?;
        self.transcript_cache = Some(TranscriptCache {
            session_id: session_id.to_owned(),
            stamp,
            transcript: transcript.clone(),
        });
        Some(transcript)
    }

    /// Lets go of the conversation handle kept for drawing. Called before a
    /// Code event is folded into the state: with no reader left, the change is
    /// made in place instead of on a copy of the whole conversation.
    pub(crate) fn release_transcript(&mut self) {
        self.transcript_cache = None;
        #[cfg(test)]
        {
            self.transcript_releases += 1;
        }
    }

    /// Where the project runs. With a session it changes that session's target; on
    /// the start screen it creates a project for the board.
    /// Where a board project runs: the board and its address.
    fn connect_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .id("code-connect-panel")
            .test_support()
            .role(Role::Group)
            .aria_label(readout::CONNECT)
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.small)
            .sovra_surface(Surface::Subtle, cx)
            .child(
                div()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child("Where this project runs"),
            )
            .child(
                div()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child("The board, then its address as you would type it after `ssh` (for example pi@raspberrypi.local). Sovra uses your SSH keys; it never asks the board for a password. USB boards need no address."),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        div()
                            .flex_1()
                            .flex_basis(t.diff.picker_width)
                            .min_w_0()
                            .h(t.layout.control_height)
                            .child(
                                Select::new(&self.device)
                                    .cursor_pointer()
                                    .id("code-device")
                                    .accessibility_label("Board or computer")
                                    .disabled(self.pending.is_some())
                                    .size_full(),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex_basis(t.diff.picker_width)
                            .min_w_0()
                            .child(
                                Input::new(&self.address)
                                    .id("code-device-address")
                                    .aria_label("Address, such as pi@raspberrypi.local")
                                    .w_full(),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// What rarely changes about an agent, behind the More button, in the order a
    /// person needs it (`sovra_core::code::more`): **How it works** (who does the
    /// coding, its model, how much it thinks and asks), **Saving your work**
    /// (checkpoints in plain words), **Advanced** (closed until opened) and, apart at
    /// the bottom, archiving it. Every choice is a picker that names what it is set to.
    fn more_strip(
        &mut self,
        session: &CodeSessionSummary,
        snapshot: &Snapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let id = session.id.clone();
        let pending = self.pending.is_some();
        let mut panel = v_flex()
            .id("code-more-panel")
            .test_support()
            .role(Role::Group)
            .aria_label(readout::MORE)
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .p(t.space.medium)
            .sovra_surface(Surface::Subtle, cx)
            .child(self.more_header(session, cx));
        let who = names::Named::Here(session.id.clone());
        panel = panel.children(self.name_box(&who, names::Spot::More, cx));
        // A narrow top bar has no room for these; everywhere else they are there.
        if self.width_class == design::WidthClass::Compact {
            panel = panel.child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child({
                        let id = id.clone();
                        design::button("code-more-console", "Session terminal", cx)
                            .ghost()
                            .icon(IconName::SquareTerminal)
                            .accessibility_label("Terminal: your own shell in the project folder")
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.panels.strip = Strip::None;
                                view.open_console(&id, window, cx);
                            }))
                    })
                    .child({
                        let id = id.clone();
                        design::button("code-more-review", "Review changes", cx)
                            .ghost()
                            .icon(IconName::Eye)
                            .accessibility_label(
                                "Review changes: every file that differs from the last commit",
                            )
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.open_review(&id, window, cx);
                                cx.notify();
                            }))
                    }),
            );
        }
        let suggested = self
            .shell
            .upgrade()
            .and_then(|shell| {
                shell
                    .read(cx)
                    .state
                    .code
                    .suggested_services
                    .get(&session.id)
                    .cloned()
            })
            .unwrap_or_default();
        if !suggested.is_empty() {
            panel = panel.child(Self::suggested_services(&suggested, cx));
        }
        // Every control here that cannot be used now says why, in words a screen
        // reader reads: a change still being saved, or a helper at work.
        if pending {
            panel = panel.child(
                agents::caption(SAVING_CHANGE, cx)
                    .id("code-more-saving")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(SAVING_CHANGE),
            );
        }
        panel = panel
            .child(section(MoreSection::HowItWorks, cx))
            .child(self.how_it_works(session, snapshot, cx))
            .child(section(MoreSection::Saving, cx));
        self.git.update(cx, |git, _| git.show(&session.id));
        self.git_more.update(cx, |git, _| git.show(&session.id));
        panel = panel
            .child(self.git.clone())
            .child(self.advanced_toggle(cx));
        if self.panels.advanced {
            panel = panel.child(self.advanced(session, snapshot, cx));
        }
        panel
            .child(
                v_flex()
                    .id(MoreSection::Archive.id())
                    .test_support()
                    .role(Role::Group)
                    .aria_label(MoreSection::Archive.title())
                    .w_full()
                    .min_w_0()
                    .gap(t.space.small)
                    .pt(t.space.medium)
                    .border_t_1()
                    .border_color(t.material_border)
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(more::ARCHIVE_HINT),
                    )
                    .child(
                        h_flex().child(
                            design::button("code-archive", more::ARCHIVE, cx)
                                .ghost()
                                .icon(IconName::Archive)
                                .tooltip(more::ARCHIVE_HINT)
                                .disabled(pending)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.send(
                                        CodeCommand::Archive {
                                            session_id: id.clone(),
                                        },
                                        cx,
                                    );
                                })),
                        ),
                    ),
            )
            .into_any_element()
    }

    /// The agent's name (click to rename), its folder, and the close button.
    fn more_header(&self, session: &CodeSessionSummary, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let pending = self.pending.is_some();
        let location = self
            .shell
            .upgrade()
            .and_then(|shell| {
                shell
                    .read(cx)
                    .state
                    .code
                    .board
                    .get(&session.id)
                    .map(sovra_core::code::board::AgentCard::workspace_details)
            })
            .unwrap_or_else(|| session.folder.clone());
        let start_rename = |view: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            if let Some(session) = view.active(cx) {
                view.start_naming(
                    names::Named::Here(session.id),
                    names::Spot::More,
                    &session.title,
                    window,
                    cx,
                );
            }
        };
        h_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.small)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .id("code-session-title")
                            .test_support()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .cursor_pointer()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child(session.title.clone())
                            .on_click(cx.listener(move |view, _, window, cx| {
                                start_rename(view, window, cx);
                            })),
                    )
                    .child(
                        div()
                            .id("code-agent-location")
                            .test_support()
                            .role(Role::Note)
                            .aria_label(location.clone())
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(location),
                    ),
            )
            .child(
                design::button("code-rename", "", cx)
                    .ghost()
                    .flex_shrink_0()
                    .icon(IconName::Pencil)
                    .accessibility_label("Rename")
                    .tooltip("Rename this session")
                    .disabled(pending)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        start_rename(view, window, cx);
                    })),
            )
            .child(
                design::button("code-more-close", "", cx)
                    .ghost()
                    .flex_shrink_0()
                    .icon(IconName::Close)
                    .accessibility_label("Close More")
                    .tooltip("Back to the conversation (Esc)")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.panels.strip = Strip::None;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// Who does the coding, its model, how much it thinks and how much it asks: one
    /// labelled picker per row, a held change under its own row.
    fn how_it_works(
        &mut self,
        session: &CodeSessionSummary,
        snapshot: &Snapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let pending = self.pending.is_some();
        let engine = session
            .engine
            .as_deref()
            .and_then(sovra_core::code::engine::engine);
        let abilities = EngineAbilities::of(session.engine.as_deref());
        let running = snapshot_running(snapshot, &session.id);
        let waiting = snapshot.rows.iter().any(|row| {
            row.id == session.id && row.state == sovra_core::code::board::AgentState::NeedsYou
        });
        let helper_name = engine.map_or(BUILT_IN_NAME, |engine| engine.name);
        let mut rows = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(setting_row(
                "code-helper-field",
                "Who does the coding",
                Select::new(&self.helper)
                    .cursor_pointer()
                    .id("code-helper")
                    // Named with its current choice, as a paired phone and a screen
                    // reader read every setting here: `Who does the coding: Grok`.
                    .accessibility_label(if running {
                        format!(
                            "Who does the coding: {helper_name}. {}",
                            sovra_core::code::held::switch_waits(helper_name, waiting)
                        )
                    } else {
                        format!("Who does the coding: {helper_name}")
                    })
                    .disabled(pending || running)
                    .size_full(),
                None,
                None,
                cx,
            ));
        if running {
            let words = sovra_core::code::held::switch_waits(helper_name, waiting);
            let stop_id = session.id.clone();
            rows = rows.child(
                h_flex()
                    .id("code-helper-busy")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(words.clone())
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        div()
                            .flex_1()
                            .flex_basis(t.layout.card_min_width)
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(words),
                    )
                    .child(
                        design::button("code-helper-stop-switch", "Stop and switch", cx)
                            .small()
                            .icon(IconName::Square)
                            .accessibility_label(format!(
                                "Stop {helper_name} now and choose who does the coding"
                            ))
                            .tooltip("Stops this step, as Stop does, then opens the choice")
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.switch_after_stop = Some(stop_id.clone());
                                view.dispatch(
                                    CodeCommand::Stop {
                                        session_id: stop_id.clone(),
                                    },
                                    cx,
                                );
                            })),
                    ),
            );
        }
        if let Some(engine) = engine {
            rows = rows.child(self.helper_hint(engine, snapshot, cx));
        }
        if abilities.sovra_models {
            let opener = self.code_model_opener(cx);
            rows = rows.child(setting_row(
                "code-model-field",
                "Model",
                Select::new(&self.model)
                    .cursor_pointer()
                    .id("code-model")
                    // A picker shows its choice only as text inside it, which is
                    // never reported: its name says what it is set to.
                    .accessibility_label(readout::setting_label(
                        readout::SETTING_MODEL,
                        &code_model_setting_value(
                            session.model.as_ref(),
                            &self.choices,
                            &snapshot.default_model,
                        ),
                    ))
                    .disabled(pending)
                    .size_full(),
                opener,
                // The held choice is the agent's saved one: named as the chip
                // names it, never by its id.
                snapshot.held.get(&HeldSetting::Model).map(|_| {
                    (
                        "code-model-held",
                        sovra_core::code::held::held_caption(&snapshot.model_words),
                    )
                }),
                cx,
            ));
            if self.choices.is_empty() {
                rows = rows.child(
                    h_flex().child(
                        design::button("code-manage-models", "Set up a model", cx)
                            .ghost()
                            .on_click(cx.listener(|view, _, _, cx| {
                                let _ = view
                                    .shell
                                    .update(cx, |shell, cx| shell.select_tab(NavTab::Models, cx));
                            })),
                    ),
                );
            }
            // Only when it holds something: an empty part would add a gap.
            if self.panels.models == ModeList::Open || self.missing_model_key(session, cx).is_some()
            {
                rows = rows.child(self.code_model_list(session, &snapshot.default_model, cx));
            }
            rows = rows.child(setting_row(
                "code-thinking-field",
                "How much it thinks",
                Select::new(&self.thinking)
                    .cursor_pointer()
                    .id("code-thinking-level")
                    .accessibility_label(readout::setting_label(
                        readout::SETTING_THINKING,
                        sovra_core::code::code_thinking_label(session.thinking),
                    ))
                    .disabled(pending)
                    .size_full(),
                None,
                snapshot
                    .held
                    .get(&HeldSetting::Thinking)
                    .map(|held| ("code-thinking-held", held.caption())),
                cx,
            ));
        } else {
            for ((field, id), (select, option)) in ENGINE_CHOICE_FIELDS
                .into_iter()
                .zip(self.engine_choices.iter().zip(&self.engine_options))
            {
                // Chosen while it works: the list keeps it, and the line under it
                // says when it takes hold.
                let held = snapshot
                    .held
                    .get(&HeldSetting::Engine(option.id.clone()))
                    .map(|held| {
                        let name = option
                            .choices
                            .iter()
                            .find(|choice| choice.value == held.value)
                            .map_or(held.shown.as_str(), |choice| choice.name.as_str());
                        (held_id(id), sovra_core::code::held::held_caption(name))
                    });
                rows = rows.child(setting_row(
                    field,
                    option.name.clone(),
                    Select::new(select)
                        .cursor_pointer()
                        .id(id)
                        .accessibility_label(format!("{}: {}", option.name, option.current_name()))
                        .size_full(),
                    None,
                    held,
                    cx,
                ));
            }
        }
        let asks = readout::setting_label(more::SETTING_ASKS, session.mode.label());
        rows.child(setting_row(
            "code-mode-field",
            more::SETTING_ASKS,
            Select::new(&self.mode)
                .cursor_pointer()
                .id("code-more-mode")
                .accessibility_label(asks)
                .disabled(pending)
                .size_full(),
            None,
            None,
            cx,
        ))
        .into_any_element()
    }

    /// One plain sentence on where another helper stands, and the one thing to
    /// press when it is not ready. A helper that installs itself is installed by
    /// Sovra with one press; no chat model is involved.
    fn helper_hint(
        &self,
        engine: &'static sovra_core::code::engine::CodeEngine,
        snapshot: &Snapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let missing = snapshot
            .engines_found
            .as_ref()
            .is_some_and(|found| !found.iter().any(|id| id == engine.id));
        let installer = engine.installer_for(cfg!(windows));
        let installing = matches!(snapshot.engine_install, Some(EngineInstall::Installing));
        let words = match (&snapshot.engine_install, missing) {
            (Some(EngineInstall::Installing), _) => format!(
                "Installing {} with its own installer. This takes about a minute.",
                engine.name
            ),
            (Some(EngineInstall::Failed(why)), true) => {
                format!("{} couldn't be installed: {why}", engine.name)
            }
            (_, true) if installer.is_some() => format!(
                "{0} isn't on this computer yet. Sovra can install it with {0}'s own installer.",
                engine.name
            ),
            (_, true) if engine.id == "antigravity" => "Set up opens Google’s installation guide. Install Antigravity CLI, then reopen New session to check again.".to_owned(),
            (_, true) => format!("{} isn't set up on this computer yet.", engine.name),
            (_, false) if engine.id == "antigravity" => helpers::ANTIGRAVITY_PERMISSIONS.to_owned(),
            (_, false) if self.engine_options.is_empty() => format!(
                "{} brings its own model. Its choices appear here after your first request.",
                engine.name
            ),
            (_, false) => format!(
                "{} uses the sign-in you set up in it. Sovra's permission setting still decides what it may do.",
                engine.name
            ),
        };
        let mut hint = h_flex()
            .id("code-helper-hint")
            .test_support()
            .role(Role::Status)
            .aria_label(words.clone())
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .child(
                div()
                    .flex_1()
                    .flex_basis(t.layout.card_min_width)
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(words),
            );
        if missing && let Some(command) = installer {
            let failed = matches!(snapshot.engine_install, Some(EngineInstall::Failed(_)));
            let label = if installing {
                "Installing…".to_owned()
            } else if failed {
                "Try again".to_owned()
            } else {
                format!("Install {}", engine.name)
            };
            hint = hint.child(
                design::primary_button("code-helper-install", label, cx)
                    // The press is the yes: the button says exactly what runs.
                    .tooltip(format!("Runs {}'s own installer: {command}", engine.name))
                    .disabled(installing)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.install_helper(engine.id, cx);
                    })),
            );
        } else if missing {
            hint = hint.child(
                design::primary_button("code-helper-setup", format!("Set up {}", engine.name), cx)
                    .tooltip(if engine.id == "antigravity" {
                        "Open Google’s Antigravity CLI setup guide in your browser"
                    } else {
                        "Sovra adds its plugin and sets it up in chat, asking before each step"
                    })
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let _ = view
                            .shell
                            .update(cx, |shell, cx| shell.set_up_helper(engine.id, cx));
                    })),
            );
        }
        hint.into_any_element()
    }

    /// The Advanced heading: one press opens or closes it, and it says what is inside.
    fn advanced_toggle(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let open = self.panels.advanced;
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.hair)
            .pt(t.space.small)
            .border_t_1()
            .border_color(t.material_border)
            .child(
                h_flex().child(
                    design::button(MoreSection::Advanced.id(), more::ADVANCED_BUTTON, cx)
                        .ghost()
                        .icon(if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .accessibility_label(more::ADVANCED_BUTTON)
                        // Reported as checked while open: GPUI buttons have no
                        // expanded state of their own.
                        .selected(open)
                        .toggled(open)
                        .tooltip(more::ADVANCED_HINT)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.panels.advanced = !view.panels.advanced;
                            cx.notify();
                        })),
                ),
            )
            .children((!open).then(|| {
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(more::ADVANCED_HINT)
            }))
            .into_any_element()
    }

    /// Helper style, language, instructions, show thinking, copy draft and the
    /// branch: what a beginner never needs, shown once Advanced is opened.
    fn advanced(
        &mut self,
        session: &CodeSessionSummary,
        snapshot: &Snapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let pending = self.pending.is_some();
        let abilities = EngineAbilities::of(session.engine.as_deref());
        let mut part = v_flex()
            .id("code-more-advanced-part")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium);
        if abilities.sovra_models {
            if let Some(note) = &snapshot.unused_settings {
                part = part.child(
                    div()
                        .id("code-unused-settings")
                        .test_support()
                        .role(Role::Note)
                        .aria_label(note.clone())
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(note.clone()),
                );
            }
            part = part
                .child(setting_row(
                    "code-agent-field",
                    more::SETTING_STYLE,
                    Select::new(&self.agent)
                        .cursor_pointer()
                        .id("code-agent")
                        .accessibility_label(readout::setting_label(
                            more::SETTING_STYLE,
                            &agent_name(snapshot, session.agent.as_deref()),
                        ))
                        .disabled(pending)
                        .size_full(),
                    None,
                    None,
                    cx,
                ))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(more::STYLE_HINT),
                );
        }
        part = part.child(setting_row(
            "code-language-field",
            "Language for new code",
            Select::new(&self.language)
                .cursor_pointer()
                .id("code-language")
                .accessibility_label(readout::setting_label(
                    readout::SETTING_LANGUAGE,
                    session.language.as_deref().unwrap_or(readout::ANY_LANGUAGE),
                ))
                .disabled(pending)
                .size_full(),
            None,
            None,
            cx,
        ));
        let mut extras = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .child(
                design::button(
                    "code-instructions",
                    format!("Instructions · {}", snapshot.files.len()),
                    cx,
                )
                .ghost()
                .selected(self.panels.instructions)
                .tooltip("The AGENTS.md and CLAUDE.md files the helper follows here")
                .on_click(cx.listener(|view, _, _, cx| {
                    view.panels.instructions = !view.panels.instructions;
                    cx.notify();
                })),
            )
            .child(
                design::button("code-thinking", "Show thinking", cx)
                    .ghost()
                    .selected(self.show_thinking)
                    .toggled(self.show_thinking)
                    .tooltip("Show the helper's reasoning in the conversation")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.show_thinking = !view.show_thinking;
                        cx.notify();
                    })),
            );
        if let Some(draft) = self.drafts.get(&session.id) {
            let copy = draft.input.clone();
            extras = extras.child(
                design::button("code-copy-draft", "Copy draft", cx)
                    .ghost()
                    .icon(IconName::Copy)
                    .tooltip("Copy what is in the message box")
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            copy.read(cx).value().to_string(),
                        ));
                    }),
            );
        }
        part = part.child(extras);
        if self.panels.instructions {
            part = part.child(
                div()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .child("Instructions apply from the project root to this folder. Permission controls still apply."),
            );
            for file in &snapshot.files {
                part = part.child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .font_family(cx.theme().mono_font_family.clone())
                        .child(file.clone()),
                );
            }
            if snapshot.files.is_empty() {
                part = part.child(
                    div()
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .child("No AGENTS.md or CLAUDE.md files were found for this folder."),
                );
            }
        }
        part.child(self.git_more.clone()).into_any_element()
    }

    /// Who answers in `session` and where, for the line over a message of its
    /// conversation: the program or helper, the model it uses now, and the folder.
    fn speaker(session: &CodeSessionSummary, snapshot: &Snapshot) -> transcript::Speaker {
        let (name, model) = match session
            .engine
            .as_deref()
            .and_then(sovra_core::code::engine::engine)
        {
            Some(engine) => (
                engine.name.to_owned(),
                sovra_core::code::engine_model(&snapshot.engine_options)
                    .or_else(|| {
                        snapshot
                            .engine_options
                            .first()
                            .map(EngineOption::current_name)
                    })
                    .map(ToString::to_string),
            ),
            None => (
                session.agent.as_deref().map_or_else(
                    || BUILT_IN_NAME.to_owned(),
                    |agent| agent_name(snapshot, Some(agent)),
                ),
                Some(snapshot.model_words.clone()).filter(|model| !model.is_empty()),
            ),
        };
        let place = sovra_core::code::board::folder_name(
            session.project.as_deref().unwrap_or(&session.folder),
        );
        transcript::Speaker {
            number: session.number,
            name,
            model,
            place: sovra_core::code::visible::visible(place).into_owned(),
        }
    }

    fn composer(
        &mut self,
        session: &CodeSessionSummary,
        snapshot: &Snapshot,
        transcript: Option<&CodeTranscript>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let draft = self.draft(session, window, cx);
        if let Some(carried) = self.carried.take() {
            self.forget_suggestion();
            // The board goes first, so the helper's first turn already knows it.
            if session.device.is_none()
                && let Some(device) = carried.device
            {
                self.dispatch(
                    CodeCommand::SetDevice {
                        session_id: session.id.clone(),
                        device: Some(device),
                    },
                    cx,
                );
            }
            if !carried.prompt.is_empty() {
                let held = draft.read(cx).value().to_string();
                let nobodys = self.phone_words.free(&session.id, &held);
                let lost = !nobodys && crate::unsent::would_lose(&held, &carried.prompt);
                if lost && !carried.send {
                    // Somebody's unsent message is not written over: the box asks.
                    self.offered = Some(crate::unsent::Offered {
                        conversation: session.id.clone(),
                        words: carried.prompt,
                        ordinary_room: false,
                    });
                } else {
                    self.phone_words
                        .put(&session.id, &carried.prompt, carried.by_phone && nobodys);
                    draft.update(cx, |input, cx| {
                        input.set_value(carried.prompt.clone(), window, cx);
                    });
                    if carried.send {
                        self.submit(&session.id, carried.prompt, window, cx);
                        // It was sent already. What was being written here goes on.
                        if lost && draft.read(cx).value().is_empty() {
                            draft.update(cx, |input, cx| input.set_value(held, window, cx));
                        }
                    }
                }
            }
        }
        self.settle_goal_draft(&session.id, &draft, window, cx);
        // Whether the box may rest as one pill is known from the pane it is in;
        // the draft then starts at one line, not two.
        let rests = self.rests_now(window, cx);
        if rests != self.box_rests {
            self.box_rests = rests;
            self.fit_boxes(cx);
        }
        let text = draft.read(cx).value().to_string();
        let saved = text == session.draft;
        let running = transcript.is_some_and(|t| t.running);
        let undoable = transcript.is_some_and(|t| t.undoable) && !running;
        let redoable = !running
            && self
                .shell
                .upgrade()
                .is_some_and(|shell| shell.read(cx).state.code.redo.contains(&session.id));
        // Typing `/` lists the project's commands and the Skills page's skills; one
        // click puts the name in the box.
        let slash_menu = (text.trim_start().starts_with('/')
            && !text.trim_start().contains(char::is_whitespace))
        .then(|| {
            let choices = self.slash_choices(&session.id, &text, cx);
            // The drawing's list over the box: glass, a radius of 14, in the flow
            // so a press reaches it.
            let mut menu = design::menu_panel("code-slash-menu", cx)
                .flex_shrink_0()
                .gap(t.space.hair);
            if choices.is_empty() {
                menu = menu.child(
                    div()
                        .p(t.space.compact)
                        .sovra_text(TextRole::Small, cx)
                        .text_color(t.text_secondary)
                        .child("No command or skill starts like that."),
                );
            }
            for (name, about) in choices {
                let session_id = session.id.clone();
                let chosen = name.clone();
                menu = menu.child(
                    design::menu_panel_row(format!("code-slash-{name}"), cx)
                        .accessibility_label(format!("Use {name}"))
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap(t.space.small)
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .sovra_text(TextRole::Detail, cx)
                                        .child(format!("/{name}")),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .sovra_text(TextRole::Small, cx)
                                        .text_color(t.text_secondary)
                                        .child(about),
                                ),
                        )
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if let Some(draft) = view.drafts.get(&session_id) {
                                let draft = draft.input.clone();
                                draft.update(cx, |input, cx| {
                                    input.set_value(format!("/{chosen} "), window, cx);
                                });
                            }
                            cx.notify();
                        })),
                );
            }
            menu
        });
        let mention_menu = self.mention_menu(&session.id, &text, cx);
        // The same box as the chat's: the words on top, and one quiet row under them
        // for how much the helper asks, what does the work, and Send or Stop.
        let c = &t.chat;
        let focused = draft.read(cx).focus_handle(cx).is_focused(window);
        // How much the helper asks, in one word; the list opens above the box.
        // The chip of the drawing's box: a 32 pill that opens the list of modes.
        let mode_chip = design::message_chip_button(
            "code-mode-chip",
            design::ChipKind::To,
            None,
            session.mode.label(),
            self.panels.modes == ModeList::Open,
            cx,
        )
        .accessibility_label(readout::mode_chip_label(session.mode.label()))
        .tooltip("How much the helper asks before it acts. Shift+Tab switches.")
        .disabled(self.pending.is_some())
        .on_click(cx.listener(|view, _, _, cx| {
            view.panels.modes = view.panels.modes.toggled();
            cx.notify();
        }));
        let modes = (self.panels.modes == ModeList::Open).then(|| {
            // In the message box, above the words. An absolute list sat outside
            // the box, so a press could not reach it, and a list inside the
            // scrolling words was clipped.
            let mut menu = design::menu_panel("code-modes", cx)
                .role(Role::RadioGroup)
                .aria_label(readout::MODES)
                .flex_shrink_0()
                .gap(t.space.hair);
            for mode in PermissionMode::ALL
                .into_iter()
                .filter(|mode| mode.available(snapshot.sandboxed))
            {
                let session_id = session.id.clone();
                let current = session.mode == mode;
                menu = menu.child(
                    design::menu_panel_row(format!("code-mode-{}", mode_slug(mode)), cx)
                        .selected(current)
                        // The current choice, for phones and screen readers.
                        .toggled(current)
                        .accessibility_label(readout::mode_choice_label(
                            mode.label(),
                            mode_description(mode),
                        ))
                        .tooltip(mode_description(mode))
                        .disabled(self.pending.is_some())
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .gap(t.space.small)
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .sovra_text(TextRole::Detail, cx)
                                        .child(mode.label()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .sovra_text(TextRole::Small, cx)
                                        .text_color(t.text_secondary)
                                        .child(mode_hint(mode)),
                                )
                                .children(current.then(|| {
                                    Icon::new(IconName::Check)
                                        .small()
                                        .text_color(t.text_secondary)
                                })),
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.panels.modes = ModeList::Closed;
                            if view.active(cx).is_some_and(|s| s.mode != mode) {
                                view.send(
                                    CodeCommand::SetMode {
                                        session_id: session_id.clone(),
                                        mode,
                                    },
                                    cx,
                                );
                            }
                            cx.notify();
                        })),
                );
            }
            menu
        });
        // What is doing the work and how hard it thinks; one click opens More to
        // change either. It gives way first when the pane is narrow.
        let setup_text = if let Some(engine) = session
            .engine
            .as_deref()
            .and_then(sovra_core::code::engine::engine)
        {
            // Another helper: its name, and the model it says it uses, else its
            // own first choice.
            match sovra_core::code::engine_model(&snapshot.engine_options).or_else(|| {
                snapshot
                    .engine_options
                    .first()
                    .map(EngineOption::current_name)
            }) {
                Some(choice) => format!("{} · {choice}", engine.name),
                None => engine.name.to_owned(),
            }
        } else {
            // Always a name a person knows, never an id.
            let model_name = snapshot.model_words.clone();
            let thinks = session.model.as_ref().is_none_or(|key| {
                self.choices
                    .iter()
                    .find(|choice| &choice.key == key)
                    .is_none_or(|choice| choice.thinks)
            });
            let setup = sovra_core::code::code_setup_label(&model_name, session.thinking, thinks);
            match session.agent.as_deref() {
                Some(agent) => format!("{} · {setup}", agent_name(snapshot, Some(agent))),
                None => setup,
            }
        };
        // The button itself will not shrink. This slot does, so Send stays
        // inside the box at the largest text size.
        let setup = div().flex_1().min_w_0().overflow_hidden().child(
            design::button("code-setup-chip", "", cx)
                .ghost()
                .small()
                .w_full()
                .max_w_full()
                .justify_start()
                .icon(IconName::Settings)
                .accessibility_label(setup_text.clone())
                .tooltip("What does the coding and how. Click to change it under More.")
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .sovra_text(TextRole::Small, cx)
                        .text_color(cx.theme().muted_foreground)
                        .child(setup_text),
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.panels.strip = Strip::More;
                    cx.notify();
                })),
        );
        // Nothing to read here unless saving failed: the box, the conversation and
        // the Stop button already say what is happening.
        let status = div()
            .id("code-draft-status")
            .test_support()
            .flex_shrink_0()
            .role(Role::Status)
            .aria_label(if snapshot.draft_error.is_some() {
                "Draft could not be saved"
            } else if saved {
                "Draft saved"
            } else {
                "Saving draft"
            });
        let goal_choice = self.goal_choice_panel("chat", &session.id, cx);
        let draft_error = snapshot.draft_error.clone().map(|error| {
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Small, cx)
                .text_color(cx.theme().danger)
                .child(error)
        });
        // A round sign of the chip's height: its name is said and is in its tip.
        let undo = undoable.then(|| {
            let id = session.id.clone();
            design::round_fill_button(
                "code-undo",
                IconName::Undo2,
                t.cockpit.chip_height,
                "Undo changes",
                cx,
            )
            .tooltip("Undo: put every file the last request changed back the way it was.")
            .on_click(cx.listener(move |view, _, _, cx| {
                view.dispatch(
                    CodeCommand::Undo {
                        session_id: id.clone(),
                    },
                    cx,
                );
            }))
        });
        let attached_items: Vec<sovra_core::code::attach::AttachedItem> = self
            .shell
            .upgrade()
            .and_then(|shell| shell.read(cx).state.code.attached.get(&session.id).cloned())
            .unwrap_or_default();
        let attached_count = attached_items.len();
        let attach_button = {
            let id = session.id.clone();
            design::round_fill_button(
                "code-attach",
                IconName::Plus,
                t.cockpit.chip_height,
                "Attach pictures or files",
                cx,
            )
                .tooltip("Attach pictures or files to your next request. You can also paste a picture into the box.")
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.choose_attachments(&id, window, cx);
                }))
        };
        let redo = redoable.then(|| {
            let id = session.id.clone();
            design::round_fill_button(
                "code-redo",
                IconName::Redo2,
                t.cockpit.chip_height,
                "Redo: bring back what Go back took away",
                cx,
            )
            .tooltip("Redo: puts the files and the conversation back as they were before you went back. Sending a new request clears this.")
            .on_click(cx.listener(move |view, _, _, cx| {
                view.dispatch(
                    CodeCommand::Redo {
                        session_id: id.clone(),
                    },
                    cx,
                );
            }))
        });
        let running = running && sovra_core::code::goal::slash_input(&text).is_none();
        let ready = !text.trim().is_empty();
        let send_id = session.id.clone();
        // The drawing's round arrow: the plain button ground until there are words.
        let send = design::send_button("code-send", ready, cx)
            .accessibility_label("Send")
            .tooltip(if running {
                "Send this message to the helper's next step. Enter does the same; ⌘Enter waits until it finishes."
            } else {
                "Send (Enter). Shift+Enter starts a new line."
            })
            .on_click(cx.listener(move |view, _, window, cx| {
                let prompt = view
                    .drafts
                    .get(&send_id)
                    .map(|draft| draft.input.read(cx).value().to_string())
                    .unwrap_or_default();
                view.submit(&send_id, prompt, window, cx);
            }));
        let act: AnyElement = if running {
            let stop_id = session.id.clone();
            let stop = design::round_icon_button("code-stop", c.send_size)
                .icon(IconName::Square)
                .accessibility_label("Stop")
                .tooltip("Stop the helper")
                .bg(cx.theme().danger)
                .text_color(cx.theme().danger_foreground)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.dispatch(
                        CodeCommand::Stop {
                            session_id: stop_id.clone(),
                        },
                        cx,
                    );
                }));
            let row = h_flex()
                .items_center()
                .gap(t.space.small)
                .children(ready.then_some(send))
                .child(stop);
            row.into_any_element()
        } else {
            send.into_any_element()
        };
        // Closed: the cap keeps the conversation's room, and only the words scroll,
        // so Send stays on the bottom edge of the box. Open: the list is in the
        // flow, above the words, and this box fills the session so a short window
        // can scroll to a choice. A list drawn outside the box could not be pressed.
        // A choice list has to scroll inside this box. The closed cap keeps
        // Send on the bottom edge, and that cap cannot bring a list back.
        let menu_open = modes.is_some()
            || slash_menu.is_some()
            || mention_menu.is_some()
            || goal_choice.is_some();
        // At rest the box is the drawing's one pill: attach, the chip, the words,
        // what does the work, and the round arrow, 52 high. It becomes two rows
        // (the words over the buttons) once the words have a line of their own
        // making, something is attached, a list is open, the box was dragged
        // taller, or the pane is too narrow to leave the words their room.
        let one_row =
            !menu_open && attached_items.is_empty() && !text.contains('\n') && self.box_rests;
        let field = if one_row {
            design::message_pill_growing("code-composer-box", focused, cx)
        } else {
            v_flex()
                .id("code-composer-box")
                .test_support()
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .pl(t.space.medium)
                .pr(t.space.small)
                .py(t.space.small)
                .bg(c.composer_background)
                .rounded(c.composer_radius)
                .border_1()
                .border_color(if focused {
                    c.composer_focus_border
                } else {
                    c.composer_border
                })
                .shadow(vec![if focused {
                    c.composer_focus_glow.clone()
                } else {
                    t.glass_shadow.clone()
                }])
        };
        let mut field = field.relative().child(self.box_edge(window, cx));
        // The least the box can be: one line of words over the buttons, with its
        // own edge and room, or the pill.
        let least_box = if one_row {
            t.cockpit.box_min_height
        } else {
            t.space.hair
                + t.space.small
                + t.space.small
                + c.composer_line
                + t.space.compact
                + c.send_size
        };
        if !menu_open && !one_row {
            // Shrink only down to the words and Send. A clip here trapped Send
            // under the cap, where scrolling the message box could not reach it.
            // Under that least it does not shrink: the composer scrolls.
            field = field.flex_1().min_h(least_box);
        }
        let mut words = div()
            .id("code-draft")
            .test_support()
            .relative()
            .w_full()
            .capture_action(cx.listener({
                let id = session.id.clone();
                move |view, _: &MoveUp, window, cx| view.recall(&id, true, window, cx)
            }))
            .capture_action(cx.listener({
                let id = session.id.clone();
                move |view, _: &MoveDown, window, cx| view.recall(&id, false, window, cx)
            }));
        if !menu_open && !one_row {
            // The draft fills the note, so a click in its middle hits the words.
            // A picture note inside this element stole that click.
            words = words.flex_1().min_h(c.composer_line);
        }
        let mut area = Textarea::new(&draft)
            .on_paste({
                let view = cx.entity().downgrade();
                let (session_id, already) = (session.id.clone(), attached_count);
                move |item, _, cx| {
                    let found = attach::pasted(item, already);
                    if found.is_empty() {
                        return false;
                    }
                    view.update(cx, |view, cx| {
                        for attachment in found {
                            view.dispatch(
                                CodeCommand::Attach {
                                    session_id: session_id.clone(),
                                    attachment,
                                },
                                cx,
                            );
                        }
                    })
                    .is_ok()
                }
            })
            .aria_label("Describe your next code change")
            .appearance(false)
            .bordered(false)
            .w_full();
        if !menu_open && !one_row {
            area = area.h_full();
        }
        // At large text the field is shorter than its own line, so a click in
        // the middle misses the text. Hit-testing then ignores this box. The
        // painted bounds still contain the click. Stopping the click here also
        // skips placing the caret, so a slash command would be typed at the
        // start. The composer's first child reads these bounds and focuses the
        // words after the text frame, once the caret is already in place.
        let draft_bounds: std::rc::Rc<std::cell::Cell<Option<gpui_kit::Bounds<gpui_kit::Pixels>>>> =
            std::rc::Rc::new(std::cell::Cell::new(None));
        let record_bounds = draft_bounds.clone();
        let words = words.child(area).child(
            gpui_kit::canvas(
                move |bounds, _, _| {
                    record_bounds.set(Some(bounds));
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        );
        // The note follows the words. Above Send it used the whole cap, and
        // the cap could not scroll Send back into reach. Scrolling needs an id.
        let mut note = v_flex().id("code-composer-note").w_full().min_w_0();
        if !menu_open && !one_row {
            // A zero floor let the action row cover the words at large text.
            // One line stays visible; a picture under it scrolls away.
            note = note.flex_1().min_h(c.composer_line).overflow_y_scroll();
        }
        let mut note = note.child(words);
        if !attached_items.is_empty() {
            note = note.child(Self::attached_panel(&session.id, &attached_items, cx));
        }
        let field = if one_row {
            // One line: each part stands in the pill's own 36, so the chip and the
            // arrow stay on the last line when the words wrap to more.
            field
                .child(design::pill_slot(attach_button, cx))
                .child(design::pill_chip_slot(mode_chip, cx))
                .child(design::pill_field(note, cx).min_w(t.layout.filter_width))
                // What does the work gives way first, down to its sign.
                .child(
                    design::pill_chip_slot(setup, cx)
                        .flex_basis(t.layout.filter_width)
                        .max_w(t.cockpit.chip_max_width),
                )
                // Nothing to see: out of the row, so it adds no room between parts.
                .child(status.absolute())
                .children(undo.map(|undo| design::pill_slot(undo, cx)))
                .children(redo.map(|redo| design::pill_slot(redo, cx)))
                .child(design::pill_slot(act, cx))
        } else {
            field.child(note).child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_nowrap()
                    .flex_shrink_0()
                    .items_center()
                    .gap(t.space.small)
                    .child(attach_button)
                    .child(
                        div()
                            .min_w_0()
                            .flex_shrink_1()
                            .overflow_hidden()
                            .child(mode_chip),
                    )
                    .child(setup)
                    .child(status)
                    .children(undo)
                    .children(redo)
                    .child(div().flex_shrink_0().child(act)),
            )
        };
        // This element is the session column's child. A wrapper around it made the
        // height cap a share of that wrapper, which clipped the mode chip and Send.
        let mut composer = v_flex()
            .id("code-composer")
            .test_support()
            .relative()
            .w_full()
            .min_w_0();
        if menu_open {
            composer = composer.flex_1().min_h_0().overflow_y_scroll();
        } else {
            composer = composer
                .flex_shrink_0()
                .overflow_y_scroll()
                .max_h(gpui_kit::relative(self.box_share(cx)));
            // With the terminal open, a taller floor covered it. Otherwise the
            // share can be shorter than Send, and the minimum wins.
            if !self.cut_short(cx) {
                let floor = if one_row {
                    // The pill and the room round it.
                    t.cockpit.box_min_height + t.space.small + t.cockpit.band_pad
                } else {
                    c.send_size + c.composer_line + t.space.small + t.space.medium
                };
                composer = composer.min_h(floor);
            }
        }
        // The drawing's column: 860 wide between 28 gutters, 8 above the box and
        // 14 under it. The goal and the messages that wait stand in it too, so
        // they line up with the conversation.
        let mut column = design::chat_frame(cx)
            .flex()
            .flex_col()
            .gap(t.space.small)
            // Room for the box's drag edge, which straddles its top border.
            .pt(t.space.small)
            .pb(t.cockpit.band_pad)
            .children(self.unsent_question(&session.id, &draft, cx))
            .children(slash_menu)
            .children(mention_menu)
            .children(modes)
            .children(draft_error)
            .child(field)
            .children(goal_choice);
        let mut holder = design::chat_gutters(cx);
        if !menu_open {
            // With a goal or waiting messages over it in a short pane, the box
            // keeps its least height and the composer scrolls to the rest.
            let least = least_box + t.space.small + t.cockpit.band_pad;
            column = column.flex_1().min_h(least);
            holder = holder.flex_1().min_h(least);
        }
        let focus_draft = draft.clone();
        let restore_bounds = draft_bounds;
        // Painted before the field, so on the way back up this runs after the
        // text frame. That frame takes focus when the line is taller than the
        // field. The caret is already placed, and stopping the default keeps it.
        let restore_focus = gpui_kit::canvas(
            |_, _, _| (),
            move |_, (), window, _cx| {
                window.on_mouse_event(
                    move |event: &gpui_kit::MouseDownEvent, phase, window, cx| {
                        let inside = phase == gpui_kit::DispatchPhase::Bubble
                            && event.button == gpui_kit::MouseButton::Left
                            && restore_bounds
                                .get()
                                .is_some_and(|bounds| bounds.contains(&event.position));
                        if inside {
                            // The words already accepted this click. A parent frame
                            // would take focus next when the line is taller than the
                            // field. Stopping that default leaves the caret where it is.
                            focus_draft.read(cx).focus_handle(cx).focus(window, cx);
                            window.prevent_default();
                        }
                    },
                );
            },
        )
        .w_full()
        .h(gpui_kit::px(0.))
        .flex_shrink_0();
        // The goal and the messages that wait stand in the same column, in a
        // box of their own that keeps its height: the box under them gives way
        // to the room there is, and what does not fit is scrolled to.
        let goal = snapshot
            .goal
            .as_ref()
            .map(|goal| self.goal_panel(&session.id, goal, cx));
        let waiting = (!snapshot.inbox.is_empty())
            .then(|| Self::inbox_panel(&session.id, &snapshot.inbox, cx));
        let over = (goal.is_some() || waiting.is_some()).then(|| {
            design::chat_gutters(cx).flex_shrink_0().child(
                design::chat_frame(cx)
                    .flex()
                    .flex_col()
                    .gap(t.space.small)
                    .pt(t.space.small)
                    .children(goal)
                    .children(waiting),
            )
        });
        // No band and no line over it: the box stands on the page, as drawn.
        composer
            .child(restore_focus)
            .children(over)
            .child(holder.child(column))
            .into_any_element()
    }

    /// The start: where the project lives. A request from chat asks where to save its
    /// new project before anything else, with a folder already suggested. The model
    /// and the language wait under More for whoever wants them.
    fn welcome(&mut self, snapshot: &Snapshot, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let busy = self.pending.is_some();
        let asking = self.asking_where_to_save();
        let typed = !self.folder_path.read(cx).value().trim().is_empty();
        // A request from chat can go on in the project already open, in one click.
        let keep_working = snapshot.active.as_ref().filter(|_| asking).map(|session| {
            // A button label cannot wrap; the whole name and folder are in the tooltip.
            let mut name: String = session.title.chars().take(32).collect();
            if name.len() < session.title.len() {
                name.push('…');
            }
            design::button("code-keep-working", format!("Keep working on {name}"), cx)
                .icon(IconName::FolderOpen)
                .tooltip(format!("{} · {}", session.title, session.folder))
                .disabled(busy)
                .on_click(cx.listener(|view, _, _, cx| {
                    view.page = Page::Session;
                    cx.notify();
                }))
        });
        // With a folder in the box, starting there is the one obvious step.
        let start_here = (typed && self.missing_folder.is_none()).then(|| {
            design::primary_button(
                "code-start-here",
                if asking { "Start here" } else { "Open folder" },
                cx,
            )
            .icon(IconName::Check)
            .tooltip("Make this folder if it is new, and start the helper in it")
            .disabled(busy)
            .on_click(cx.listener(|view, _, _, cx| view.open_folder_path(cx)))
        });
        let choose = if asking && start_here.is_some() {
            design::button("code-start-project", "Choose another folder…", cx)
        } else {
            design::primary_button("code-start-project", "Choose a folder…", cx)
        }
        .icon(IconName::FolderOpen)
        .disabled(busy)
        .on_click(cx.listener(Self::open_clicked));
        let actions = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .justify_center()
            .gap(t.space.small)
            .children(start_here)
            .child(choose)
            .children(keep_working);
        let folder = v_flex()
            .w_full()
            .max_w(t.layout.dialog_width)
            .min_w_0()
            .gap(t.space.compact)
            .children(asking.then(|| {
                div()
                    .id("code-folder-label")
                    .test_support()
                    // What a box holds is not reported to a phone; the folder is said here.
                    .role(Role::Note)
                    .aria_label(readout::save_place(&self.folder_path.read(cx).value()))
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child("Folder for the new project")
            }))
            .child(
                Input::new(&self.folder_path)
                    .id("code-folder-path")
                    .aria_label(if asking {
                        readout::SAVE_FOLDER_BOX
                    } else {
                        readout::FOLDER_BOX
                    })
                    .disabled(busy)
                    .w_full(),
            );
        let body = v_flex()
            .w_full()
            .max_w(t.layout.reading_width)
            .min_w_0()
            .items_center()
            .gap(t.space.large)
            .p(t.space.large)
            .py(t.space.section)
            .child(Icon::new(IconName::Code).size(t.layout.logo_medium))
            .child(
                div()
                    .id("code-start-title")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(readout::start_title(asking))
                    .whitespace_normal()
                    .text_center()
                    .sovra_text(TextRole::Display, cx)
                    .child(readout::start_title(asking)),
            )
            .child(
                div()
                    .id("code-start-hint")
                    .test_support()
                    .aria_label(readout::start_hint(asking))
                    .whitespace_normal()
                    .text_center()
                    .sovra_text(TextRole::Body, cx)
                    .text_color(t.text_secondary)
                    .child(readout::start_hint(asking)),
            )
            .children(self.carried.as_ref().map(|carried| {
                let (short, full) = if carried.prompt.is_empty() {
                    (
                        readout::WAITING_TO_BEGIN.to_owned(),
                        readout::WAITING_TO_BEGIN.to_owned(),
                    )
                } else {
                    let request = carried.prompt.chars().take(200).collect::<String>();
                    (
                        readout::waiting_request(&request, carried.send),
                        readout::waiting_request(&carried.prompt, carried.send),
                    )
                };
                div()
                    .id("code-carried")
                    .test_support()
                    // The page shows a short form; the whole request is said here.
                    .role(Role::Note)
                    .aria_label(full)
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .text_center()
                    .sovra_text(TextRole::Caption, cx)
                    .child(short)
            }))
            .children((self.carried.as_ref()).filter(|one| one.left_out).map(|_| {
                let line = readout::left_in_the_chat();
                div()
                    .id("code-carried-left-out")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(line.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .text_center()
                    .sovra_text(TextRole::Caption, cx)
                    .child(line)
            }))
            .children(
                self.carried
                    .as_ref()
                    .and_then(|carried| carried.device.as_ref())
                    .map(|device| {
                        let line = readout::waiting_board(device.name(), &device.address);
                        div()
                            .id("code-carried-board")
                            .test_support()
                            .role(Role::Note)
                            .aria_label(line.clone())
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .text_center()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(line)
                    }),
            );
        // Asked where to save, the folder comes first; otherwise the one button does.
        let folder = folder.children(self.missing_folder_question(cx));
        let body = if asking {
            body.child(folder).child(actions)
        } else {
            body.child(actions).child(folder)
        };
        div()
            .id("code-workspace-scroll")
            .test_support()
            // The page scrolls in a small window; a phone scrolls it by this name to
            // reach the folder box and the buttons under it.
            .role(Role::Group)
            .aria_label(readout::START)
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .overflow_y_scroll()
            .child(h_flex().w_full().min_w_0().justify_center().child(body))
            .into_any_element()
    }

    /// One row: Projects, Files, the project, More. A board project adds where it runs
    /// and Deploy.
    fn top_bar(
        &mut self,
        snapshot: &Snapshot,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let session = snapshot
            .active
            .clone()
            .filter(|_| self.page == Page::Session);
        let running = session.as_ref().is_some_and(|session| {
            self.shell.upgrade().is_some_and(|shell| {
                shell
                    .read(cx)
                    .state
                    .code
                    .transcripts
                    .get(&session.id)
                    .is_some_and(|transcript| transcript.running)
            })
        });
        let rail = self.rail_shown(snapshot, cx);
        let waiting = snapshot
            .rows
            .iter()
            .filter(|row| row.state == sovra_core::code::board::AgentState::NeedsYou)
            .count()
            + terminal_agents::waiting(&snapshot.terminal);
        // Words beside the icons only where they don't crowd the project's name.
        let across = self.columns.room.map(|(across, _)| across);
        let wordless = self.width_class < design::WidthClass::Large
            || (session.is_some() && across.is_some_and(|across| across < MOST_WORDS));
        let count_badge = |count: usize, cx: &App| {
            (count > 0).then(|| {
                div()
                    .flex_shrink_0()
                    .px(t.space.compact)
                    .rounded(t.radius.pill)
                    .bg(t.nav_active_background)
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(cx.theme().link)
                    .child(count.to_string())
            })
        };
        let badge = |cx: &App| count_badge(waiting, cx);
        // What the Cockpit would show in turn: this project's sessions that wait.
        let in_turn = self.cockpit_waiting(cx);
        // Keep the device and Git buttons on one row at large text sizes so
        // a short window still has room for the file being viewed.
        let tight = compact && session.is_some();
        // The nine buttons of the smallest window at the largest text size fit on that
        // row only side by side and narrowed; a second row would leave a running page
        // no height.
        let touching = tight && self.tiny();
        let narrow = design::from_points(TOUCHING_BUTTON);
        let mut bar = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .flex_shrink_0()
            .items_center()
            .when(!touching, |bar| {
                bar.gap_x(if tight { t.space.hair } else { t.space.small })
            })
            .gap_y(t.space.small)
            .px(if tight {
                t.space.compact
            } else {
                t.space.small
            })
            .py(t.space.small)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                design::button(
                    "code-toggle-sessions",
                    if compact { "" } else { "Projects" },
                    cx,
                )
                .ghost()
                .when(touching, |button| button.w(narrow))
                .icon(if rail {
                    IconName::PanelLeftClose
                } else {
                    IconName::PanelLeftOpen
                })
                .accessibility_label("Projects")
                .tooltip("Switch projects or add a project folder")
                .selected(rail)
                .toggled(rail)
                .children(badge(cx).filter(|_| tight))
                .on_click(cx.listener(|view, _, _, cx| view.toggle_rail(cx))),
            );
        // On smaller windows Projects already contains New project. Keep
        // the remaining tabs and New session together on one line.
        let new_project = self.width_class.fits_detail_pane() && self.page != Page::Start && !rail;
        // The Sessions page and the Cockpit have their own New session.
        let new_session = !compact && !matches!(self.page, Page::Agents | Page::Cockpit);
        // Without a session the bar is the tabs and the two ways to start. Where
        // they do not all fit with their words, New project and New session become
        // their icons first, then the Cockpit tab: the row never breaks for a word.
        let tabs = {
            let starts = u16::from(new_project) + u16::from(new_session);
            let counts = u16::from(waiting > 0) + u16::from(in_turn > 0);
            TABS_ROOM + starts * START_BUTTON + counts * COUNT_ROOM
        };
        // Not measured yet on the first frame: as before, every word.
        let tabs_room = across.unwrap_or(u16::MAX);
        let every_word = if session.is_some() {
            across.is_some_and(|across| across >= EVERY_WORD)
        } else {
            let starts = u16::from(new_project) + u16::from(new_session);
            tabs_room >= tabs + COCKPIT_WORD + starts * START_WORDS
        };
        // In a middling width the project's own buttons are a second row. Wrapping would
        // break the first one wherever it ran out, and leave Run on its own.
        let board = session.as_ref().is_some_and(|open| open.device.is_some());
        let one_row = if board {
            EVERY_WORD + BOARD_ROOM
        } else {
            ONE_ROW
        };
        let two_rows =
            !compact && session.is_some() && across.is_some_and(|across| across < one_row);
        // A name is cut before it pushes a button to the next row.
        let across = across.unwrap_or(0);
        // On a row of its own with the other tabs the word always fits.
        let cockpit_word = !compact
            && if session.is_some() {
                across >= TABS_WITH_WORDS && (two_rows || across >= one_row + COCKPIT_WORD)
            } else {
                tabs_room >= tabs + COCKPIT_WORD
            };
        let room = match (two_rows, board) {
            (true, false) => across.saturating_sub(BESIDE_NAME),
            (true, true) => across.saturating_sub(BESIDE_NAME + BOARD_ROOM - NAME_ROOM) / 2,
            (false, _) => NAME_ROOM + across.saturating_sub(one_row.max(EVERY_WORD)) / 2,
        };
        let room = design::from_points(room);
        let chip_width = if room.0 < t.layout.detail_width.0 {
            room
        } else {
            t.layout.detail_width
        };
        if new_project {
            let label = if every_word { "New project" } else { "" };
            bar = bar.child(
                design::button("code-new-project", label, cx)
                    .ghost()
                    .icon(IconName::FolderPlus)
                    .accessibility_label("New project")
                    .tooltip("Choose a folder or create one for a new project")
                    .on_click(cx.listener(|view, _, _, cx| view.show_start(cx))),
            );
        }
        bar = bar.child(
            design::button(
                "code-cockpit-open",
                if cockpit_word { "Cockpit" } else { "" },
                cx,
            )
            .ghost()
            .when(touching, |button| button.w(narrow))
            .icon(IconName::Gauge)
            .accessibility_label(match in_turn {
                0 => "Cockpit".to_owned(),
                1 => "Cockpit: 1 session waits for you".to_owned(),
                count => format!("Cockpit: {count} sessions wait for you"),
            })
            .tooltip("The session that needs you, one at a time")
            .selected(self.page == Page::Cockpit)
            .toggled(self.page == Page::Cockpit)
            // In a narrow bar the count is in its name only: Projects has the one
            // badge there is room for.
            .children(count_badge(in_turn, cx).filter(|_| !tight))
            .on_click(cx.listener(|view, _, _, cx| view.show_cockpit(cx))),
        );
        // At every width: the sessions are nowhere else.
        bar = bar.child(
            design::button(
                "code-agents-open",
                if compact { "" } else { "Sessions" },
                cx,
            )
            .ghost()
            .when(touching, |button| button.w(narrow))
            .icon(IconName::LayoutGrid)
            .accessibility_label(agents::summary(snapshot).map_or_else(
                || "Sessions".to_owned(),
                |summary| format!("Sessions: {summary}"),
            ))
            .tooltip("What every session is doing")
            .selected(self.page == Page::Agents)
            .toggled(self.page == Page::Agents)
            .children(badge(cx))
            .on_click(cx.listener(|view, _, window, cx| {
                // The tab always starts at providers. Back inside a conversation
                // keeps the provider, filters and position in the list.
                view.overview.clear(window, cx);
                view.show_agents(cx);
            })),
        );
        bar = bar.child(
            design::button("code-git-map", if compact { "" } else { "Git" }, cx)
                .ghost()
                .when(touching, |button| button.w(narrow))
                .icon(IconName::GitBranch)
                .accessibility_label("Git")
                .tooltip("See this project’s branches and worktrees")
                .selected(self.page == Page::Git)
                .toggled(self.page == Page::Git)
                .on_click(cx.listener(|view, _, _, cx| {
                    if view.page != Page::Git {
                        view.show_git_map(cx);
                    }
                })),
        );
        bar = bar.child(
            design::button(
                "code-terminal-tab",
                if compact || (session.is_some() && wordless) {
                    ""
                } else {
                    "Terminal"
                },
                cx,
            )
            .ghost()
            .when(touching, |button| button.w(narrow))
            .icon(IconName::SquareTerminal)
            .accessibility_label("Terminal")
            .tooltip(if session.is_some() {
                "Show or hide a terminal under this session"
            } else {
                "Open your computer’s terminal in this project"
            })
            .selected(self.page == Page::Terminal || self.terminal_docked(cx))
            .toggled(self.page == Page::Terminal || self.terminal_docked(cx))
            .on_click(cx.listener(|view, _, window, cx| {
                view.toggle_terminal(window, cx);
            })),
        );
        if new_session {
            let label = if every_word || two_rows {
                "New session"
            } else {
                ""
            };
            bar = bar.child(
                design::button("code-new-agent-open", label, cx)
                    .ghost()
                    .icon(IconName::Plus)
                    .accessibility_label("New session")
                    .tooltip("Start a new coding session")
                    .selected(self.page == Page::New)
                    .on_click(cx.listener(|view, _, window, cx| view.show_new_agent(window, cx))),
            );
        }
        let Some(session) = session else {
            return bar.into_any_element();
        };
        let first_row = two_rows.then(|| {
            std::mem::replace(
                &mut bar,
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small),
            )
        });
        let shown = self.files_shown();
        bar = bar.child(
            design::button("code-toggle-files", if wordless { "" } else { "Files" }, cx)
                .ghost()
                .when(touching, |button| button.w(narrow))
                .icon(IconName::Folder)
                .accessibility_label("Files")
                .tooltip("The project's files (⌘B). Click one to read it.")
                .selected(shown)
                .toggled(shown)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.files_open = Some(!shown);
                    cx.notify();
                })),
        );
        let path = session.folder.clone();
        // The project's own name, not the agent's: an agent's name is its task.
        let project = sovra_core::code::board::project_of(&session);
        let project = sovra_core::code::board::folder_name(&project).to_owned();
        bar = bar.child(
            design::button("code-project-path", "", cx)
                .ghost()
                .when(touching, |button| button.w(narrow))
                .icon(IconName::FolderOpen)
                // Names the open project at every width; the name itself is left
                // out of a narrow bar.
                .accessibility_label(readout::project_label(&project))
                .tooltip(path.clone())
                .children((!compact).then(|| {
                    div()
                        .min_w_0()
                        .max_w(chip_width)
                        .truncate()
                        .sovra_text(TextRole::Body, cx)
                        .child(project)
                }))
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                }),
        );
        if let Some(device) = session.device.as_ref() {
            let target = if device.address.trim().is_empty() {
                device.name().to_owned()
            } else {
                format!("{} · {}", device.name(), device.address.trim())
            };
            bar = bar.child(
                design::button("code-target", "", cx)
                    .ghost()
                    .icon(IconName::Cpu)
                    .accessibility_label(format!("Runs on {target}. Change where it runs"))
                    .tooltip(format!("Runs on {target}. Click to change where it runs."))
                    .selected(self.panels.strip == Strip::Connect)
                    .children((!compact).then(|| {
                        div()
                            .min_w_0()
                            .max_w(chip_width)
                            .truncate()
                            .sovra_text(TextRole::Caption, cx)
                            .child(target.clone())
                    }))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.panels.strip = view.panels.strip.toggle(Strip::Connect);
                        cx.notify();
                    })),
            );
        }
        let review_id = session.id.clone();
        bar = bar.child(div().flex_1().min_w_0());
        // A narrow bar would wrap onto a second line; Review and Terminal are under
        // More there.
        if !compact {
            bar = bar.child(
            design::button("code-review", if wordless { "" } else { "Review" }, cx)
                .ghost()
                .icon(IconName::Eye)
                .accessibility_label("Review changes: every file that differs from the last commit")
                .tooltip(
                    "Every file that differs from the last commit or a branch, with its changes",
                )
                .selected(self.panels.strip == Strip::Review)
                .toggled(self.panels.strip == Strip::Review)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.panels.strip == Strip::Review {
                        view.panels.strip = Strip::None;
                    } else {
                        view.open_review(&review_id, window, cx);
                    }
                    cx.notify();
                })),
            );
        }
        bar = bar.child(
            design::button("code-more", if wordless { "" } else { "More" }, cx)
                .ghost()
                .when(touching, |button| button.w(narrow))
                .icon(IconName::Settings)
                .accessibility_label("More: name, model, thinking, language, instructions and git")
                .tooltip("Name, model, thinking, language, instructions and git")
                .selected(self.panels.strip == Strip::More)
                .toggled(self.panels.strip == Strip::More)
                .on_click(cx.listener(|view, _, _, cx| {
                    view.panels.strip = view.panels.strip.toggle(Strip::More);
                    cx.notify();
                })),
        );
        let run = self.shell.upgrade().and_then(|shell| {
            shell
                .read(cx)
                .state
                .code
                .files
                .get(&session.id)
                .and_then(|files| files.folders.get(""))
                .and_then(|listing| sovra_core::code::run::run_kind(&listing.items))
        });
        bar = bar.children(self.run_controls(&session, run, compact, running, cx));
        if let Some(device) = session.device.as_ref() {
            let id = session.id.clone();
            bar = bar.child(
                design::primary_button("code-deploy", if compact { "" } else { "Deploy" }, cx)
                    .icon(IconName::Rocket)
                    .accessibility_label(format!("Deploy to {}", device.name()))
                    .tooltip("Copy this project to the board, start it and show what it does. Each command asks first in Manual mode.")
                    .disabled(running || self.pending.is_some())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.dispatch(
                            CodeCommand::Deploy {
                                session_id: id.clone(),
                            },
                            cx,
                        );
                    })),
            );
        }
        match first_row {
            Some(first) => first.child(bar),
            None => bar,
        }
        .into_any_element()
    }

    /// Whether the page is as narrow as in the smallest window at the largest text size.
    fn tiny(&self) -> bool {
        self.columns
            .room
            .is_some_and(|(across, _)| across < NINE_BUTTONS)
    }

    /// Whether the list of projects shows: the person's choice, or on its own where it
    /// fits beside everything else that is open.
    fn rail_shown(&self, snapshot: &Snapshot, cx: &App) -> bool {
        self.rail_open.unwrap_or_else(|| {
            let session = snapshot
                .active
                .as_ref()
                .filter(|_| self.page == Page::Session);
            let beside = session.map_or(0, |session| {
                let file = self.front == Front::Pins || self.has_open_file(&session.id, cx);
                let settings = self.panels.strip == Strip::More && !file;
                usize::from(self.files_shown())
                    + usize::from(file)
                    + usize::from(settings)
                    + usize::from(self.live.shown(&session.id))
            });
            self.rail_fits()
                && !self.live_fills(cx)
                // Choosing where a project lives is one question at a time.
                && self.page != Page::Start
                // One project is no choice: its session gets the room instead.
                && snapshot.projects.len() > 1
                && match self.width_class {
                    design::WidthClass::Compact | design::WidthClass::Medium => false,
                    // On the Agents page two panes side by side come before the
                    // list: every agent is on the page itself.
                    design::WidthClass::Expanded => {
                        beside == 0 && !matches!(self.page, Page::Agents | Page::Cockpit)
                    }
                    design::WidthClass::Large => beside <= 1,
                    design::WidthClass::ExtraLarge => beside <= 2,
                }
        })
    }

    fn has_open_file(&self, session_id: &str, cx: &App) -> bool {
        self.shell.upgrade().is_some_and(|shell| {
            shell
                .read(cx)
                .state
                .code
                .files
                .get(session_id)
                .is_some_and(|files| files.active.is_some())
        })
    }

    fn toggle_rail(&mut self, cx: &mut Context<Self>) {
        let snapshot = self.snapshot(cx);
        let shown = self.rail_shown(&snapshot, cx);
        self.rail_open = Some(!shown);
        cx.notify();
    }

    fn open_clicked(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.choose_folder(window, cx);
    }
}

impl Render for CodeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            self.renders += 1;
        }
        self.terminals_drawn.clear();
        self.show_prepared_project(window, cx);
        let t = design::tokens(cx);
        let snapshot = self.snapshot(cx);
        // Another project's agent is never on screen: the page shows this
        // project's agents instead.
        if self.page == Page::Session && !snapshot.active_here {
            self.page = Page::Agents;
        }
        self.sync_controls(&snapshot, window, cx);
        self.sync_cockpit(window, cx);
        self.fit_boxes(cx);
        self.sync_new_agent(&snapshot, window, cx);
        self.note_seen(&snapshot, window, cx);
        self.keep_keyboard(window, cx);
        self.open_wanted_terminal(window, cx);
        self.settle_live(cx);
        let docked = self.width_class.fits_detail_pane();
        // A one-line toolbar leaves short windows room for the sessions list.
        let compact = self.width_class == design::WidthClass::Compact;
        let mut root = v_flex()
            .id("code-workspace")
            .test_support()
            // Everything a phone reads of Code sits inside this.
            .role(Role::Group)
            .aria_label(readout::WORKSPACE)
            .key_context("CodeWorkspace")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .sovra_surface(Surface::Canvas, cx)
            .on_action(
                cx.listener(|view, _: &OpenProject, window, cx| view.choose_folder(window, cx)),
            )
            .on_action(cx.listener(|view, _: &SaveOpenFile, _, cx| view.save_open_file(cx)))
            .on_action(cx.listener(|view, _: &ToggleSessions, _, cx| {
                view.toggle_rail(cx);
            }))
            .on_action(cx.listener(|view, _: &NewAgent, window, cx| {
                view.show_new_agent(window, cx);
            }))
            .on_action(cx.listener(|view, _: &ShowAgents, _, cx| view.show_agents(cx)))
            // An edge keeps its pointer while it is held, wherever the hand goes.
            .when_some(self.columns.dragging(), |root, pane| {
                if pane == Pane::Terminal {
                    root.cursor_row_resize()
                } else {
                    root.cursor_col_resize()
                }
            })
            .on_mouse_move(cx.listener(|view, event, window, cx| {
                view.drag_box(event, window, cx);
                view.drag_column(event, window, cx);
            }))
            .on_mouse_up(
                gpui_kit::MouseButton::Left,
                cx.listener(|view, _, _, cx| {
                    view.end_box_drag(cx);
                    view.end_column_drag(cx);
                }),
            )
            .on_action(cx.listener(|view, _: &ClosePanel, window, cx| {
                // A question over the box is closed first: the message there stays.
                let open = view.active(cx).map(|session| session.id);
                if view
                    .offered
                    .take_if(|offered| Some(&offered.conversation) == open.as_ref())
                    .is_some()
                {
                    cx.notify();
                    return;
                }
                // Esc closes what is open first; only with nothing to close does
                // it step back to the Agents page.
                let docked = view.terminal_docked(cx);
                let panel = view.panels.rename.is_some()
                    || view.panels.modes == ModeList::Open
                    || view.panels.models == ModeList::Open
                    || view.panels.strip != Strip::None;
                let live = !panel && view.leave_live(cx);
                let closing = live
                    || panel
                    || docked
                    || (!view.rail_fits() && view.rail_open == Some(true))
                    || (!view.files_dock()
                        && (view.files_open == Some(true) || view.front != Front::Chat));
                if !view.rail_fits() {
                    view.rail_open = None;
                }
                // What was opened last goes first: a name being typed, then the
                // panel, then a running page that covers the conversation, and the
                // terminal at the bottom only when nothing else is.
                if docked && !panel && !live {
                    view.hide_terminal(cx);
                }
                view.panels.rename = None;
                view.panels.modes = ModeList::Closed;
                view.panels.strip = Strip::None;
                if !view.files_dock() {
                    // Overlays close; the conversation comes back.
                    view.files_open = Some(false);
                    view.front = Front::Chat;
                }
                if !closing {
                    view.step_back(window, cx);
                }
                cx.notify();
            }))
            .on_action(cx.listener(|view, _: &GoToAgent1, window, cx| {
                view.go_to_agent(1, window, cx);
            }))
            .on_action(cx.listener(|view, _: &GoToAgent2, window, cx| {
                view.go_to_agent(2, window, cx);
            }))
            .on_action(cx.listener(|view, _: &GoToAgent3, window, cx| {
                view.go_to_agent(3, window, cx);
            }))
            .on_action(cx.listener(|view, _: &GoToAgent4, window, cx| {
                view.go_to_agent(4, window, cx);
            }))
            .on_action(cx.listener(|view, _: &GoToAgent5, window, cx| {
                view.go_to_agent(5, window, cx);
            }))
            .on_action(cx.listener(|view, _: &GoToAgent6, window, cx| {
                view.go_to_agent(6, window, cx);
            }))
            .on_action(cx.listener(|view, _: &GoToAgent7, window, cx| {
                view.go_to_agent(7, window, cx);
            }))
            .on_action(cx.listener(|view, _: &GoToAgent8, window, cx| {
                view.go_to_agent(8, window, cx);
            }))
            .on_action(cx.listener(|view, _: &GoToAgent9, window, cx| {
                view.go_to_agent(9, window, cx);
            }))
            .on_action(cx.listener(|view, _: &NextAgent, window, cx| {
                view.step_agent(true, window, cx);
            }))
            .on_action(cx.listener(|view, _: &PreviousAgent, window, cx| {
                view.step_agent(false, window, cx);
            }))
            .on_action(cx.listener(|view, _: &NextNeedsYou, window, cx| {
                view.go_to_needing(window, cx);
            }))
            .on_action(cx.listener(|view, _: &WriteToAgent, window, cx| {
                view.write_to_agent(window, cx);
            }))
            .on_action(cx.listener(|view, _: &TellSeveral, window, cx| {
                view.tell_several_with("", window, cx);
            }))
            .on_action(cx.listener(|view, _: &CycleMode, _, cx| {
                if let Some(session) = view.active(cx) {
                    let sandboxed = view
                        .shell
                        .upgrade()
                        .is_some_and(|shell| shell.read(cx).state.code.sandboxed);
                    view.send(
                        CodeCommand::SetMode {
                            session_id: session.id,
                            mode: session.mode.next(sandboxed),
                        },
                        cx,
                    );
                }
            }))
            .on_action(cx.listener(|view, _: &ToggleFiles, _, cx| {
                view.files_open = Some(!view.files_shown());
                cx.notify();
            }))
            .on_action(cx.listener(|view, _: &FindFile, window, cx| {
                view.files_open = Some(true);
                view.find.read(cx).focus_handle(cx).focus(window, cx);
                cx.notify();
            }))
            .child(design::width_probe(cx, |view: &mut Self| {
                &mut view.width_class
            }))
            .child(self.top_bar(&snapshot, compact, cx));
        let cockpit_says = self.cockpit_says_notices();
        if self.pending.is_some() || self.picking {
            let doing = if self.picking {
                "Choose a project folder…"
            } else if !snapshot.loaded {
                "Opening your sessions…"
            } else {
                "Saving your session…"
            };
            root = root.child(
                div()
                    .id("code-operation-status")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(doing)
                    .px(t.space.medium)
                    .sovra_text(TextRole::Caption, cx)
                    .child(doing),
            );
        } else if let Some(info) = self
            .info
            .clone()
            .filter(|_| self.notice.is_none() && snapshot.error.is_none())
        {
            root = root.child(
                h_flex()
                    .min_w_0()
                    .flex_wrap()
                    .items_start()
                    .gap(t.space.small)
                    .p(t.space.small)
                    .child(
                        div()
                            .id("code-info")
                            .test_support()
                            .role(Role::Status)
                            .aria_label(info.clone())
                            .min_w_0()
                            .flex_1()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(info),
                    )
                    .child(
                        design::button("code-info-close", "Close", cx)
                            .ghost()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.info = None;
                                cx.notify();
                            })),
                    ),
            );
        } else if let Some(error) = self
            .notice
            .as_ref()
            // The Cockpit says it beside the box the words were typed in.
            .filter(|_| !cockpit_says)
            .or(snapshot.error.as_ref())
            // The New agent page says this beside its own box; once is enough.
            .filter(|error| {
                !(self.page == Page::New && self.new_agent.problem.as_ref() == Some(*error))
            })
        {
            root = root.child(
                h_flex()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .p(t.space.small)
                    .child(
                        div()
                            .id("code-error")
                            .test_support()
                            .role(Role::Alert)
                            .aria_label(error.clone())
                            .min_w_0()
                            .flex_1()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .child(error.clone()),
                    )
                    // Nothing to try again after a hint Sovra wrote itself.
                    .children(
                        (self.retry.is_some() || self.notice.is_none() || cockpit_says).then(
                            || {
                                design::button("code-retry", "Retry", cx).on_click(cx.listener(
                                    |view, _, _, cx| {
                                        if let Some(command) = view.retry.clone() {
                                            view.send_as(command, view.retry_asked, cx);
                                        } else {
                                            view.load(cx);
                                        }
                                    },
                                ))
                            },
                        ),
                    ),
            );
        }
        // The Cockpit's session in front is not the open one: its own helper's
        // sign-in is the one that stands in the way there.
        let signing_in = if self.page == Page::Cockpit {
            self.cockpit_front_session(cx)
        } else {
            snapshot.active.clone()
        };
        root = root.children(self.sign_in_strips(signing_in.as_ref(), window, cx));
        let side = self.files_dock();
        let session = snapshot
            .active
            .clone()
            .filter(|_| self.page == Page::Session);
        let files_open = session.is_some() && self.files_shown();
        let rail_open = self.rail_shown(&snapshot, cx);
        let docked_terminal = session
            .as_ref()
            .filter(|session| self.docked_terminals.contains(&session.id))
            // In a narrow page the list covers the session, terminal and all.
            .filter(|_| side || !rail_open)
            .cloned();
        let live = self.live_pane(session.as_ref(), cx);
        // With the page beside the conversation, a file and the settings have a column
        // of their own only on the widest pages.
        let roomy =
            docked && (live.is_none() || self.width_class == design::WidthClass::ExtraLarge);
        let fills = live.is_some() && self.live_fills(cx);
        // The panes from left to right: the one in the middle, and the ones beside
        // it that an edge sizes.
        let mut row: Vec<(Option<Pane>, AnyElement)> = Vec::new();
        if side {
            if rail_open {
                row.push((Some(Pane::Projects), self.sessions(&snapshot, cx)));
            }
            if let Some(session) = session.as_ref().filter(|_| files_open) {
                row.push((Some(Pane::Files), self.files_pane(session, false, cx)));
            }
            let editor = session.as_ref().and_then(|session| match self.front {
                _ if fills => None,
                Front::Pins => self.pins_pane(session, roomy, cx),
                Front::File => self.editor_pane(session, roomy, window, cx),
                // The conversation has the page to itself until a file is open.
                Front::Chat if roomy && self.has_open_file(&session.id, cx) => {
                    self.editor_pane(session, roomy, window, cx)
                }
                Front::Chat => None,
            });
            match editor {
                // Cursor's shape: the file in the middle, the conversation at the right.
                Some(editor) if roomy => {
                    let chat = self.project(&snapshot, false, window, cx);
                    row.push((None, editor));
                    row.push((Some(Pane::Chat), chat));
                }
                Some(editor) => row.push((None, editor)),
                None if fills => {}
                None => {
                    let settings = session
                        .as_ref()
                        .filter(|_| roomy && self.panels.strip == Strip::More)
                        .map(|session| self.more_strip(session, &snapshot, cx));
                    let chat = self.project(&snapshot, settings.is_some(), window, cx);
                    row.push((None, chat));
                    row.extend(settings.map(|settings| {
                        (
                            Some(Pane::Chat),
                            div()
                                .id("code-strip-scroll")
                                .test_support()
                                .size_full()
                                .min_h_0()
                                .overflow_y_scroll()
                                .child(settings)
                                .into_any_element(),
                        )
                    }));
                }
            }
            // Beside the conversation with an edge to drag, or alone when it was given
            // the whole page.
            row.extend(live.map(|live| ((!fills).then_some(Pane::Live), live)));
        } else {
            let pane = if rail_open {
                self.sessions(&snapshot, cx)
            } else if let Some(session) = session.as_ref().filter(|_| files_open) {
                self.files_pane(session, true, cx)
            } else if let Some(editor) = session.as_ref().and_then(|session| match self.front {
                Front::Pins => self.pins_pane(session, false, cx),
                Front::File => self.editor_pane(session, false, window, cx),
                Front::Chat => None,
            }) {
                editor
            } else if let Some(live) = live {
                live
            } else {
                self.project(&snapshot, false, window, cx)
            };
            row.push((None, pane));
        }
        let panes = self.share_row(row, window, cx);
        let area = v_flex()
            .id("code-session-area")
            .test_support()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(design::room_points_probe(cx, |view: &mut Self| {
                &mut view.columns.room
            }));
        root.child(match docked_terminal {
            // The area's height comes from the page, not from the file. An in-flow
            // child as tall as the picture was laid out past the bottom of that
            // area and clipped. Pin the panes to the area's own box.
            None => area.overflow_hidden().child(
                v_flex()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .overflow_hidden()
                    .child(panes),
            ),
            Some(session) => area
                .overflow_y_scroll()
                .children(self.with_terminal(panes, &session, window, cx)),
        })
    }
}

/// How much an entry has grown, cheaply: streamed text and output only append.
fn entry_size(entry: &sovra_core::code::CodeEntry) -> usize {
    match entry {
        sovra_core::code::CodeEntry::Prompt(text)
        | sovra_core::code::CodeEntry::Notice { text, .. } => text.len(),
        sovra_core::code::CodeEntry::Reply { text, thinking } => text.len() + thinking.len(),
        sovra_core::code::CodeEntry::Call(call) => call.output.len() + call.state as usize,
    }
}

impl CodeView {
    fn missing_model_key(
        &self,
        session: &CodeSessionSummary,
        cx: &App,
    ) -> Option<sovra_core::models::ModelConnection> {
        if !EngineAbilities::of(session.engine.as_deref()).sovra_models {
            return None;
        }
        let shell = self.shell.upgrade()?;
        let models = shell.read(cx).models();
        let state = &models.read(cx).state;
        let key = session
            .model
            .as_ref()
            .or(state.preferences.active.as_ref())?;
        state
            .connections
            .iter()
            .find(|c| c.id == key.connection_id && !c.is_ready())
            .cloned()
    }

    fn open_provider_key(
        &self,
        connection: sovra_core::models::ModelConnection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self.shell.update(cx, |shell, cx| {
            shell.select_tab(NavTab::Models, cx);
            shell.models().update(cx, |models, cx| {
                models.open_model_key(connection, None, window, cx);
            });
        });
    }

    /// The Code project's model, named the way a phone reads it, and the other models
    /// the computer can switch that project to.
    fn code_model_list(
        &self,
        session: &CodeSessionSummary,
        default_model: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let open = self.panels.models == ModeList::Open;
        let t = design::tokens(cx);
        let session_id = session.id.clone();
        let current = session.model.clone();
        let pending = self.pending.is_some();
        let rows = code_model_rows(&self.choices);
        let list = open.then(|| {
            let model_rows = &rows[1..];
            let current_index = current.as_ref().and_then(|key| {
                model_rows
                    .iter()
                    .position(|(choice, _)| choice.as_ref() == Some(key))
            });
            let page =
                readout::model_page(model_rows.len(), self.panels.model_shown, current_index);
            let mut menu = v_flex()
                .id("code-session-models")
                .test_support()
                .role(Role::RadioGroup)
                .aria_label(readout::CODE_MODELS)
                .w_full()
                .min_w_0()
                .gap(t.space.hair)
                .p(t.space.compact)
                .rounded(t.radius.small)
                .sovra_surface(Surface::Subtle, cx);
            if model_rows.is_empty() {
                menu = menu.child(
                    div()
                        .id("code-models-empty")
                        .test_support()
                        .role(Role::Note)
                        .aria_label(readout::NO_OTHER_MODELS)
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(readout::NO_OTHER_MODELS),
                );
            }
            let chat_current = current.is_none();
            menu = menu.child(code_model_choice_button(
                "code-session-model-chat",
                default_model.to_owned(),
                chat_current,
                pending,
                session_id.clone(),
                None,
                cx,
            ));
            for &index in &page {
                let (key, name) = model_rows[index].clone();
                let chosen = key.as_ref() == current.as_ref();
                menu = menu.child(code_model_choice_button(
                    format!("code-session-model-{index}"),
                    name,
                    chosen,
                    pending,
                    session_id.clone(),
                    key,
                    cx,
                ));
            }
            if readout::model_page_has_more(model_rows.len(), &page) {
                menu = menu.child(
                    design::button("code-models-more", readout::SHOW_MORE_MODELS, cx)
                        .ghost()
                        .w_full()
                        .accessibility_label(readout::SHOW_MORE_MODELS)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.panels.model_shown =
                                view.panels.model_shown.max(readout::MODEL_PAGE)
                                    + readout::MODEL_PAGE;
                            cx.notify();
                        })),
                );
            }
            menu
        });
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .children(self.missing_model_key(session, cx).map(|connection| {
                design::button(
                    "code-model-add-key",
                    format!("Add {} API key", connection.name),
                    cx,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.open_provider_key(connection.clone(), window, cx);
                }))
            }))
            .children(list)
    }

    /// Opens the Code model's choices as a list of names. A picker never reports its
    /// choices, so a paired phone changes the model by pressing a name here; on the
    /// computer the Model picker does the same, so this shows only while phone
    /// control is on, as a small button at the end of the Model row.
    fn code_model_opener(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let phone = self
            .shell
            .upgrade()
            .is_some_and(|shell| shell.read(cx).state.remote_control.generation.is_some());
        let open = self.panels.models == ModeList::Open;
        (phone || open).then(|| {
            let label = if open {
                readout::CANCEL_MODEL_CHANGE
            } else {
                readout::CHANGE_CODE_MODEL
            };
            design::button("code-model-change", "", cx)
                .ghost()
                .flex_shrink_0()
                .icon(if open {
                    IconName::Close
                } else {
                    IconName::ListChecks
                })
                .selected(open)
                .accessibility_label(label)
                .tooltip(if open {
                    "Close the list of models"
                } else {
                    "Show every model as a list of names"
                })
                .disabled(self.pending.is_some())
                .on_click(cx.listener(|view, _, _, cx| {
                    if view.panels.models == ModeList::Open {
                        view.panels.models = ModeList::Closed;
                    } else {
                        view.panels.models = ModeList::Open;
                        view.panels.model_shown = readout::MODEL_PAGE;
                    }
                    cx.notify();
                }))
                .into_any_element()
        })
    }
}

fn code_model_choice_button(
    id: impl Into<gpui_kit::ElementId>,
    name: impl Into<String>,
    current: bool,
    pending: bool,
    session_id: String,
    model: Option<ModelKey>,
    cx: &mut Context<CodeView>,
) -> impl IntoElement {
    let name = name.into();
    design::button(id, name.clone(), cx)
        .ghost()
        .w_full()
        .selected(current)
        .toggled(current)
        .accessibility_label(name)
        .disabled(pending)
        .on_click(cx.listener(move |view, _, _, cx| {
            view.panels.models = ModeList::Closed;
            view.send(
                CodeCommand::SetModel {
                    session_id: session_id.clone(),
                    model: model.clone(),
                },
                cx,
            );
            cx.notify();
        }))
}

/// `Use the chat model`, then each catalog model under a name a person can tell apart.
fn code_model_rows(choices: &[CodeModelChoice]) -> Vec<(Option<ModelKey>, String)> {
    let pairs: Vec<(&str, &str)> = choices
        .iter()
        .map(|choice| (choice.name.as_str(), choice.connection.as_str()))
        .collect();
    let names = readout::distinct_choice_names(&pairs);
    let mut rows = vec![(None, readout::CHAT_MODEL.to_owned())];
    rows.extend(
        choices
            .iter()
            .zip(names)
            .map(|(choice, name)| (Some(choice.key.clone()), name)),
    );
    rows
}

/// What `Code session model:` says. A known choice uses its recognizable name.
fn code_model_setting_value(
    model: Option<&ModelKey>,
    choices: &[CodeModelChoice],
    default_model: &str,
) -> String {
    match model {
        None => default_model.to_owned(),
        Some(key) => code_model_rows(choices)
            .into_iter()
            .find(|(choice, _)| choice.as_ref() == Some(key))
            .map_or_else(
                || sovra_core::code::friendly_model_name("", &key.model_id),
                |(_, name)| name,
            ),
    }
}

fn model_value(key: &ModelKey) -> String {
    format!(
        "{}:{}{}",
        key.connection_id.len(),
        key.connection_id,
        key.model_id
    )
}

/// How many commands and skills the `/` menu lists at once.
const MAX_SLASH_CHOICES: usize = 24;
/// Most files the `@` menu lists.
const MAX_MENTION_CHOICES: usize = 8;

/// A wait the status starts counting out loud, so a slow model never looks hung.
const LONG_WAIT_SECS: u64 = 5;

/// `12s`, `1m 5s`, `1h 2m`.
fn clock(secs: u64) -> String {
    match (secs / 3600, (secs % 3600) / 60, secs % 60) {
        (0, 0, s) => format!("{s}s"),
        (0, m, s) => format!("{m}m {s}s"),
        (h, m, _) => format!("{h}h {m}m"),
    }
}

/// What a `/name` at the start of a request means.
enum SlashTarget {
    Command { name: String, arguments: String },
    Skill { name: String, rest: String },
}

impl CodeView {
    /// The services the project's `opencode.json` uses, each with a button that
    /// adds it under Connections, where a program still waits for approval.
    fn suggested_services(
        services: &[sovra_core::code::SuggestedService],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let mut list = v_flex()
            .id("code-suggested-services")
            .test_support()
            .role(Role::Group)
            .aria_label("Services this project uses")
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(
                div()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child("Services this project uses. Add one to let the helper use it; a program on this computer still asks you before it first runs."),
            );
        for (index, service) in services.iter().enumerate() {
            let service = service.clone();
            list = list.child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .sovra_text(TextRole::Body, cx)
                            .child(format!("{} · {}", service.name(), service.summary())),
                    )
                    .child(
                        design::button(("code-add-service", index), "Add to Connections", cx)
                            .ghost()
                            .small()
                            .accessibility_label(format!("Add {} to Connections", service.name()))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                let command = match &service {
                                    sovra_core::code::SuggestedService::Local {
                                        name,
                                        command,
                                        environment,
                                    } => sovra_core::mcp::McpCommand::AddProgram {
                                        name: name.clone(),
                                        command: command[0].clone(),
                                        args: command[1..].to_vec(),
                                        env: environment.clone(),
                                        working_dir: None,
                                    },
                                    sovra_core::code::SuggestedService::Remote { name, url } => {
                                        sovra_core::mcp::McpCommand::Connect {
                                            name: name.clone(),
                                            address: url.clone(),
                                            secret: None,
                                        }
                                    }
                                };
                                match cx
                                    .global::<RuntimeClient>()
                                    .0
                                    .send(Command::Mcp(command))
                                {
                                    Ok(()) => {
                                        view.info = Some(
                                            "Added under Connections. Open Connections to finish setting it up."
                                                .into(),
                                        );
                                    }
                                    Err(error) => view.notice = Some(error.to_string()),
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        list.into_any_element()
    }
}

/// The Agent picker's value for "the project's default agent".
const DEFAULT_AGENT: &str = "default";

/// The Agent picker's choices and the one selected. The project's default comes
/// first, named after the agent it stands for; an agent the project no longer
/// offers stays visible as unavailable so the setting is never hidden.
fn agent_choices(snapshot: &Snapshot) -> (Vec<Choice>, String) {
    let default_name = snapshot
        .agents
        .first()
        .map_or("Build", |agent| agent.name.as_str());
    let mut choices = vec![Choice::new(
        DEFAULT_AGENT,
        &format!("Project default · {default_name}"),
    )];
    choices.extend(snapshot.agents.iter().map(|agent| {
        if agent.description.is_empty() {
            Choice::new(&agent.id, &agent.name)
        } else {
            Choice::new(
                &agent.id,
                &format!("{} · {}", agent.name, agent.description),
            )
        }
    }));
    let chosen = snapshot.active.as_ref().and_then(|s| s.agent.clone());
    if let Some(id) = &chosen
        && !snapshot.agents.iter().any(|agent| &agent.id == id)
    {
        choices.push(Choice::new(id, &format!("{id} · unavailable")));
    }
    (choices, chosen.unwrap_or_else(|| DEFAULT_AGENT.to_owned()))
}

/// An agent's name as the picker lists it; the project default when `None`.
fn agent_name(snapshot: &Snapshot, id: Option<&str>) -> String {
    match id {
        Some(id) => snapshot
            .agents
            .iter()
            .find(|agent| agent.id == id)
            .map_or_else(|| id.to_owned(), |agent| agent.name.clone()),
        None => "Project default".to_owned(),
    }
}

/// A picker value back into a thinking level.
fn thinking_from_value(value: &str) -> Option<sovra_core::ai_tiers::ThinkingLevel> {
    sovra_core::code::CODE_THINKING_LEVELS
        .into_iter()
        .find(|level| level.wire_name() == Some(value))
}

/// A picker value back into a language; `any` is no preference.
fn language_from_value(value: &str) -> Option<String> {
    (value != "any").then(|| value.to_owned())
}

fn mode_description(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Manual => "Every edit and every changing command asks you first.",
        PermissionMode::AcceptEdits => {
            "Edits go in without asking; commands that change things still ask."
        }
        PermissionMode::Plan => "Reads and plans only; nothing is changed until you say so.",
        PermissionMode::Auto => {
            // Read out after the mode's name: "Auto: Runs every step …".
            "Runs every step without asking you. Only your own Never-allow rules and steps that could wipe your computer or expose passwords are refused."
        }
        PermissionMode::Bypass => {
            "Nothing asks, inside the OS sandbox only. Your ask and deny rules still apply."
        }
    }
}

/// The heading of one part of More, with a line above it.
fn section(part: MoreSection, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    div()
        .id(part.id())
        .test_support()
        .role(Role::Heading)
        .aria_label(part.title())
        .w_full()
        .min_w_0()
        .pt(t.space.small)
        .border_t_1()
        .border_color(t.material_border)
        .sovra_text(TextRole::Caption, cx)
        .text_color(t.text_secondary)
        .child(part.title())
        .into_any_element()
}

/// One setting in More: its name, then its picker, side by side where they fit
/// and the picker under the name where they don't. `trailing` sits after the
/// picker; `held` is the one muted line under the row while a change waits.
///
/// Every part has a height of its own. The old layout nested a column with a
/// `flex_basis` meant as a width inside another column, where a basis is a height,
/// which left a picker-width gap under Model and How much it thinks.
fn setting_row(
    id: &'static str,
    label: impl Into<gpui_kit::SharedString>,
    control: impl IntoElement,
    trailing: Option<AnyElement>,
    held: Option<(&'static str, String)>,
    cx: &App,
) -> AnyElement {
    let t = design::tokens(cx);
    v_flex()
        .id(id)
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.hair)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap_x(t.space.medium)
                .gap_y(t.space.hair)
                .child(
                    div()
                        .flex_grow(1.)
                        .flex_basis(t.layout.filter_width)
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Body, cx)
                        .child(label.into()),
                )
                .child(
                    h_flex()
                        .flex_grow(1.)
                        .flex_basis(t.diff.picker_width)
                        .min_w_0()
                        .items_center()
                        .gap(t.space.compact)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h(t.layout.control_height)
                                .child(control),
                        )
                        .children(trailing),
                ),
        )
        .children(held.map(|(id, held)| {
            agents::caption(held.clone(), cx)
                .id(id)
                .test_support()
                .role(Role::Status)
                .aria_label(held)
        }))
        .into_any_element()
}

fn labelled(
    id: &'static str,
    label: impl Into<gpui_kit::SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    let t = design::tokens(cx);
    v_flex()
        .id(id)
        .test_support()
        .flex_1()
        .flex_basis(t.diff.picker_width)
        .min_w_0()
        .gap(t.space.hair)
        .child(
            div()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(label.into()),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .h(t.layout.control_height)
                .child(control),
        )
}

/// Said under More while a change is being saved, for each control that waits.
const SAVING_CHANGE: &str = "Saving your last change. These choices are back in a moment.";

/// The id of the line under one of a helper's own choices.
fn held_id(select: &'static str) -> &'static str {
    match select {
        "code-helper-choice-1" => "code-helper-choice-1-held",
        _ => "code-helper-choice-2-held",
    }
}

/// Whether Sovra can install this helper itself on this computer, with its
/// maker's own installer.
pub(crate) fn installs_itself(engine: &str) -> bool {
    sovra_core::code::engine::engine(engine)
        .is_some_and(|engine| engine.installer_for(cfg!(windows)).is_some())
}

/// Whether the helper is working in `session_id` right now; who codes and how can
/// only change between requests.
fn snapshot_running(snapshot: &Snapshot, session_id: &str) -> bool {
    snapshot
        .rows
        .iter()
        .any(|row| row.id == session_id && row.running)
}

fn acknowledges(command: &CodeCommand, event: &CodeEvent) -> bool {
    if matches!(event, CodeEvent::Error(_)) {
        return true;
    }
    match (command, event) {
        (CodeCommand::Load, CodeEvent::Loaded { .. })
        | (
            CodeCommand::Open { .. }
            | CodeCommand::OpenLinked { .. }
            | CodeCommand::OpenTyped { .. }
            | CodeCommand::NewBoardProject { .. },
            CodeEvent::Opened(_),
        )
        | (CodeCommand::OpenTyped { .. }, CodeEvent::FolderMissing { .. }) => true,
        (CodeCommand::Resume { session_id }, CodeEvent::Opened(session)) => {
            *session_id == session.id
        }
        (CodeCommand::Rename { session_id: a, .. }, CodeEvent::Renamed { session_id: b, .. })
        | (CodeCommand::Archive { session_id: a }, CodeEvent::Archived { session_id: b })
        | (
            CodeCommand::SetMode { session_id: a, .. },
            CodeEvent::ModeChanged { session_id: b, .. },
        )
        | (
            CodeCommand::SetModel { session_id: a, .. },
            CodeEvent::ModelChanged { session_id: b, .. },
        )
        | (
            CodeCommand::SetEngine { session_id: a, .. },
            CodeEvent::EngineChanged { session_id: b, .. },
        )
        | (
            CodeCommand::SetLanguage { session_id: a, .. },
            CodeEvent::LanguageChanged { session_id: b, .. },
        )
        | (
            CodeCommand::SetThinking { session_id: a, .. },
            CodeEvent::ThinkingChanged { session_id: b, .. },
        )
        | (
            CodeCommand::SetDevice { session_id: a, .. },
            CodeEvent::DeviceChanged { session_id: b, .. },
        ) => a == b,
        _ => false,
    }
}

#[cfg(test)]
mod mode_label_tests {
    use super::*;

    /// The mode's name is added before its description once: "Auto: Runs every
    /// step …", never "Auto: Auto: …".
    #[test]
    fn a_mode_choice_names_the_mode_once() {
        for mode in PermissionMode::ALL {
            let label = readout::mode_choice_label(mode.label(), mode_description(mode));
            let name = format!("{}:", mode.label());
            assert_eq!(label.matches(name.as_str()).count(), 1, "{label}");
            assert!(!mode_description(mode).starts_with(mode.label()), "{label}");
        }
        assert!(
            readout::mode_choice_label(
                PermissionMode::Auto.label(),
                mode_description(PermissionMode::Auto)
            )
            .starts_with("Auto: Runs every step without asking you.")
        );
    }
}
