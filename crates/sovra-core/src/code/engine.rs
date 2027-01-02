//! Who does the coding in a Code project: Sovra's own helper, or another coding
//! helper installed on this computer (Claude, Codex, Grok, `OpenCode`, Antigravity) that Sovra starts and
//! talks to over the Agent Client Protocol ([`super::acp`]).
//!
//! An engine is data: a name, an optional plugin for setup, and the
//! commands that start it. One client serves every engine, so adding one is a row
//! here plus setup guidance. The commands live in Sovra, not in
//! the plugin, so a changed repository can never make Sovra start another program.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::mode::PermissionMode;

/// One way to start an engine. Sovra tries them in order and uses the first whose
/// program is on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineLaunch {
    /// A program name looked up on the person's `PATH`, never a path.
    pub program: &'static str,
    pub args: &'static [&'static str],
}

/// A coding helper other than Sovra's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeEngine {
    /// Saved with the project, so it never changes once shipped.
    pub id: &'static str,
    /// What people call it: `Claude`, `Codex`, `Grok`.
    pub name: &'static str,
    /// Who makes it, for the line under its name.
    pub maker: &'static str,
    /// One plain sentence for the picker.
    pub summary: &'static str,
    /// The official setup plugin (`owner/name`), when one exists.
    pub plugin: Option<&'static str>,
    pub launches: &'static [EngineLaunch],
    /// Its setup skill, or the shared coding helper picker, and the request that
    /// starts that skill in chat.
    pub setup_skill: &'static str,
    pub setup_prompt: &'static str,
    /// Said when the helper answers that nobody is signed in.
    pub sign_in_hint: &'static str,
    /// The tool's own command that signs the person in, as its `--help` prints it.
    /// Sovra runs it in Code's terminal when the helper offers no sign-in of its own
    /// over the protocol; the person types into the tool, never into Sovra. `None`
    /// for a tool whose command Sovra has not checked.
    pub login: Option<EngineLaunch>,
    /// A command sent once when a conversation opens, for an engine that would
    /// otherwise act without asking: it makes the engine ask, so Sovra's permission
    /// setting decides.
    pub ask_first_command: Option<&'static str>,
    /// Settings given to the engine's program when it starts, for an engine that
    /// takes its "ask before acting" rule that way.
    pub environment: &'static [(&'static str, &'static str)],
    /// The shell setting that holds a pay-as-you-go key for this engine. When that
    /// key has no credit, Sovra starts the engine without it so the person's plan
    /// sign-in is used instead.
    pub key_variable: Option<&'static str>,
    /// The maker's own one-line installer for macOS and Linux, when the engine is a
    /// single program that installs itself into the person's home folder. Sovra runs
    /// it when the person presses **Install**, so setting up never depends on how
    /// capable the chat model is. `None` for an engine that needs something else
    /// first, or has a separate setup guide.
    pub installer: Option<&'static str>,
}

impl CodeEngine {
    /// What to say when a request is sent and this engine's program is not there:
    /// the one thing to press, which differs by whether Sovra can install it.
    pub fn missing_words(&self, windows: bool) -> String {
        if self.installer_for(windows).is_some() {
            format!(
                "{0} isn't on this computer yet. Open More and press Install {0}.",
                self.name
            )
        } else if self.plugin.is_none() {
            format!(
                "{0} isn't on this computer yet. Open More and press Set up {0}.",
                self.name
            )
        } else {
            format!(
                "{0} isn't on this computer yet. Open Plugins, choose {0}, and press Set up {0}.",
                self.name
            )
        }
    }

    /// The installer Sovra can run on this kind of computer, if any.
    pub fn installer_for(&self, windows: bool) -> Option<&'static str> {
        self.installer.filter(|_| !windows)
    }
}

/// Where a helper stands on this computer: the three things a person can be told
/// before they start an agent with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelperState {
    Ready,
    /// Its program is here and nobody is signed in to it.
    NeedsSignIn,
    /// Its program is not on this computer.
    NotInstalled,
}

impl HelperState {
    /// The words shown beside the helper's name.
    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "Ready",
            Self::NeedsSignIn => "Needs sign-in",
            Self::NotInstalled => "Not on this computer",
        }
    }
}

/// The one button a helper that is not ready gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelperAction {
    /// Sovra runs the maker's installer: [`super::CodeCommand::InstallEngine`].
    Install,
    /// The helper’s plugin or its maker’s setup guide walks the person through it.
    SetUp,
    /// [`super::CodeCommand::SignInEngine`].
    SignIn,
}

impl HelperAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Install => "Install",
            Self::SetUp => "Set up",
            Self::SignIn => "Sign in",
        }
    }

    /// What a screen reader says, since every row has a button with the same word.
    pub fn accessible_label(self, helper: &str) -> String {
        match self {
            Self::Install => format!("Install {helper}"),
            Self::SetUp => format!("Set up {helper}"),
            Self::SignIn => format!("Sign in to {helper}"),
        }
    }
}

/// One row of "Who does the work".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelperRow {
    /// `None` is Sovra's own helper.
    pub id: Option<&'static str>,
    pub name: &'static str,
    pub summary: &'static str,
    pub state: HelperState,
    /// `None` when it is ready.
    pub action: Option<HelperAction>,
}

/// Sovra's own helper and every helper Sovra knows, each in one of three states.
/// `found` are the helpers whose program is on this computer and `signed_out`
/// answers whether one of them said nobody is signed in.
pub fn helper_rows(
    found: &[String],
    signed_out: impl Fn(&str) -> bool,
    windows: bool,
) -> Vec<HelperRow> {
    let own = HelperRow {
        id: None,
        name: BUILT_IN_NAME,
        summary: BUILT_IN_SUMMARY,
        state: HelperState::Ready,
        action: None,
    };
    std::iter::once(own)
        .chain(ENGINES.iter().map(|engine| {
            let (state, action) = if !found.iter().any(|id| id == engine.id) {
                let action = if engine.installer_for(windows).is_some() {
                    HelperAction::Install
                } else {
                    HelperAction::SetUp
                };
                (HelperState::NotInstalled, Some(action))
            } else if signed_out(engine.id) {
                (HelperState::NeedsSignIn, Some(HelperAction::SignIn))
            } else {
                (HelperState::Ready, None)
            };
            HelperRow {
                id: Some(engine.id),
                name: engine.name,
                summary: engine.summary,
                state,
                action,
            }
        }))
        .collect()
}

/// Where signing in to a helper stands. Absent means it is signed in, as far as
/// Sovra knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineSignIn {
    /// The helper said nobody is signed in.
    Needed,
    /// Sovra is asking the helper to sign in. Its own page may have opened in the
    /// browser; Sovra waits for it.
    Working,
    /// The tool's own sign-in is running in Code's terminal: the screens arrive as
    /// [`super::CodeEvent::Console`] for the session [`sign_in_terminal`] names,
    /// terminal [`super::console::FIRST`]. `command` is what runs, for the heading.
    Terminal { command: String },
    /// Sovra cannot start this tool's sign-in here (its own program is not on this
    /// computer): the helper's plugin walks the person through it
    /// ([`CodeEngine::setup_prompt`]).
    Walkthrough,
    /// It did not work; why, in words safe to show.
    Failed(String),
}

impl EngineSignIn {
    /// One plain line for under the helper's name.
    pub fn words(&self, engine: &CodeEngine) -> String {
        let name = engine.name;
        match self {
            Self::Needed => engine.sign_in_hint.to_owned(),
            Self::Working => {
                format!("Signing in to {name}… If a page opened in your browser, finish there.")
            }
            Self::Terminal { .. } => format!(
                "Follow {name}'s own steps below. You sign in with {}, never with Sovra.",
                engine.maker
            ),
            Self::Walkthrough => format!(
                "Sovra can't open {name}'s sign-in by itself on this computer. Press Set up and Sovra walks you through it."
            ),
            Self::Failed(why) => format!("Signing in to {name} didn't work: {why}"),
        }
    }

    /// Whether a sign-in is under way, so its button waits.
    pub fn busy(&self) -> bool {
        matches!(self, Self::Working | Self::Terminal { .. })
    }
}

/// Why a sign-in failed when the tool's own login command ended without signing
/// anybody in. Reads on from "Signing in to <helper> didn't work: ".
pub const SIGN_IN_ENDED_EARLY: &str =
    "its sign-in ended before it was finished. Press Sign in to try again.";

/// The stand-in session id under which a helper's sign-in terminal sends its screens
/// and takes its keys. It is no agent: nothing is saved under it.
pub fn sign_in_terminal(engine: &str) -> String {
    format!("{SIGN_IN_TERMINAL}{engine}")
}

const SIGN_IN_TERMINAL: &str = "sign-in:";

/// The helper whose sign-in terminal `session_id` names, if it names one.
pub fn sign_in_terminal_engine(session_id: &str) -> Option<&'static CodeEngine> {
    session_id.strip_prefix(SIGN_IN_TERMINAL).and_then(engine)
}

/// The helper a failure message says is not signed in, so the failed turn can offer
/// the same **Sign in** button as the list of helpers.
pub fn sign_in_failure(message: &str) -> Option<&'static CodeEngine> {
    ENGINES
        .iter()
        .find(|engine| message.trim() == engine.sign_in_hint)
}

impl CodeEngine {
    /// The sign-in command as a person would type it: `claude auth login`.
    pub fn login_words(&self) -> Option<String> {
        self.login.map(|login| {
            std::iter::once(login.program)
                .chain(login.args.iter().copied())
                .collect::<Vec<_>>()
                .join(" ")
        })
    }
}

/// Where installing an engine stands. Absent means nothing is being installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineInstall {
    Installing,
    /// It did not work; the installer's last words, safe to show.
    Failed(String),
}

/// The name of the helper built into Sovra, wherever a helper is named.
pub const BUILT_IN_NAME: &str = "Sovra";
/// One plain sentence for the built-in helper's row in the picker.
pub const BUILT_IN_SUMMARY: &str = "Built in. Works with any AI model you connected in Models.";

/// Google's official setup instructions for the Antigravity CLI.
pub const ANTIGRAVITY_SETUP: &str = "https://antigravity.google/docs/getting-started/?tab=cli";

/// Every engine Sovra can start, in the order the picker shows them. The adapter
/// versions are pinned: a newer one is taken with a Sovra release, after it was
/// tried, never picked up unseen from the network.
pub const ENGINES: &[CodeEngine] = &[
    CodeEngine {
        id: "claude",
        name: "Claude",
        maker: "Anthropic",
        summary: "Anthropic's coding helper, the one inside Claude Code. Uses your own Claude sign-in.",
        plugin: Some("Sovra-AI/sovra-claude"),
        launches: &[
            EngineLaunch {
                program: "claude-agent-acp",
                args: &[],
            },
            EngineLaunch {
                program: "npx",
                args: &["-y", "@agentclientprotocol/claude-agent-acp@0.115.1"],
            },
        ],
        setup_skill: "set-up-claude",
        setup_prompt: "Set up Claude as my coding helper on this computer.",
        sign_in_hint: "Claude isn't signed in on this computer yet. Press Sign in to Claude.",
        login: Some(EngineLaunch {
            program: "claude",
            args: &["auth", "login"],
        }),
        ask_first_command: None,
        environment: &[],
        key_variable: Some("ANTHROPIC_API_KEY"),
        installer: None,
    },
    CodeEngine {
        id: "codex",
        name: "Codex",
        maker: "OpenAI",
        summary: "OpenAI's coding helper. Uses your own ChatGPT or OpenAI sign-in.",
        plugin: Some("Sovra-AI/sovra-codex"),
        launches: &[
            EngineLaunch {
                program: "codex-acp",
                args: &[],
            },
            EngineLaunch {
                program: "npx",
                args: &["-y", "@agentclientprotocol/codex-acp@2.13.0"],
            },
        ],
        setup_skill: "set-up-codex",
        setup_prompt: "Set up Codex as my coding helper on this computer.",
        sign_in_hint: "Codex isn't signed in on this computer yet. Press Sign in to Codex.",
        login: Some(EngineLaunch {
            program: "codex",
            args: &["login"],
        }),
        ask_first_command: None,
        environment: &[],
        key_variable: Some("OPENAI_API_KEY"),
        installer: None,
    },
    CodeEngine {
        id: "grok",
        name: "Grok",
        maker: "xAI",
        summary: "xAI's coding helper, Grok Build. Uses your own Grok sign-in.",
        plugin: Some("Sovra-AI/sovra-grok"),
        launches: &[EngineLaunch {
            program: "grok",
            args: &["agent", "stdio"],
        }],
        setup_skill: "set-up-grok",
        setup_prompt: "Set up Grok as my coding helper on this computer.",
        sign_in_hint: "Grok isn't signed in on this computer yet. Press Sign in to Grok.",
        login: Some(EngineLaunch {
            program: "grok",
            args: &["login"],
        }),
        // Grok can be set to approve everything by itself; this turns that off for
        // the conversation Sovra opens, and leaves the person's own setting alone.
        ask_first_command: Some("/always-approve off"),
        environment: &[],
        key_variable: Some("XAI_API_KEY"),
        installer: Some("curl -fsSL https://x.ai/cli/unified/install.sh | bash"),
    },
    CodeEngine {
        id: "opencode",
        name: "OpenCode",
        maker: "Anomaly",
        summary: "An open coding helper that works with many AI services. Uses the ones you connect in it.",
        plugin: Some("Sovra-AI/sovra-opencode"),
        launches: &[EngineLaunch {
            program: "opencode",
            args: &["acp"],
        }],
        setup_skill: "set-up-opencode",
        setup_prompt: "Set up OpenCode as my coding helper on this computer.",
        sign_in_hint: "OpenCode has no AI service connected yet. Press Sign in to OpenCode.",
        login: Some(EngineLaunch {
            program: "opencode",
            args: &["auth", "login"],
        }),
        ask_first_command: None,
        // OpenCode edits and runs commands unasked unless its settings say to ask.
        environment: &[(
            "OPENCODE_CONFIG_CONTENT",
            r#"{"permission":{"edit":"ask","bash":"ask"}}"#,
        )],
        key_variable: None,
        // OpenCode 2's own installer, pinned like the adapters above to the version
        // Sovra was tried with. The older address installs OpenCode 1, which cannot
        // open the data of an OpenCode 2 that was on the computer before.
        installer: Some("curl -fsSL https://opencode.ai/v2/install | bash -s -- --version 2.4.3"),
    },
    CodeEngine {
        id: "antigravity",
        name: "Antigravity",
        maker: "Google",
        summary: "Google's coding helper. Uses your Antigravity sign-in and its own permissions.",
        plugin: None,
        launches: &[EngineLaunch {
            program: "agy",
            args: &["acp", "--process-per-session", "--disable-telemetry"],
        }],
        setup_skill: HELPER_SKILL,
        setup_prompt: "Set up Antigravity as my coding helper on this computer.",
        sign_in_hint: "Antigravity isn't signed in on this computer yet. Press Sign in to Antigravity.",
        login: Some(EngineLaunch {
            program: "agy",
            args: &["login"],
        }),
        ask_first_command: None,
        environment: &[],
        key_variable: None,
        installer: None,
    },
];

/// Whether an engine's failure is about money: a key with no credit, a plan out
/// of quota. Engines word it differently; these are the words they share.
pub fn is_credit_failure(message: &str) -> bool {
    let message = message.to_lowercase();
    [
        "credit balance",
        "insufficient credit",
        "insufficient_quota",
        "billing",
    ]
    .iter()
    .any(|words| message.contains(words))
}

/// The most of an installer's output kept to explain a failure.
pub const MAX_INSTALL_WORDS: usize = 300;

/// Why an installer failed, from what it printed: the line where it says "error",
/// or else the last thing it said, without terminal colour codes.
pub fn install_failure_words(printed: &str) -> Option<String> {
    let plain = without_colour_codes(printed);
    let mut lines = plain.lines().map(str::trim).filter(|line| !line.is_empty());
    let all: Vec<&str> = lines.by_ref().collect();
    let line = all
        .iter()
        .find(|line| line.to_ascii_lowercase().contains("error"))
        .or(all.last())?;
    Some(
        line.chars()
            .filter(|c| !c.is_control())
            .take(MAX_INSTALL_WORDS)
            .collect(),
    )
}

/// Drops terminal colour and cursor sequences (`ESC [ … letter`).
fn without_colour_codes(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for code in chars.by_ref() {
                if code.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            plain.push(c);
        }
    }
    plain
}

/// Folders under the person's home folder where these helpers install themselves.
/// Sovra looks here as well as on the `PATH` it read when it started, so a helper
/// set up a moment ago is found without restarting Sovra.
pub const INSTALL_FOLDERS: &[&str] = &[
    ".local/bin",
    ".grok/bin",
    ".opencode/bin",
    ".npm-global/bin",
];

/// The skill that chooses who does the coding: `/coding-helper claude`.
pub const HELPER_SKILL: &str = "coding-helper";

/// What `/coding-helper <words>` asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelperChoice {
    /// Nothing named: show the choice.
    Show,
    /// A helper was named; `None` is Sovra's own.
    Choose(Option<&'static str>),
    /// Words Sovra could not match to a helper.
    Unknown(String),
}

/// Reads the words after `/coding-helper`. A helper is named by its own name, its
/// maker or the product people know it by, in any letter case.
pub fn helper_choice(arguments: &str) -> HelperChoice {
    let words = arguments.trim().to_lowercase();
    let words = words
        .trim_start_matches("use ")
        .trim_start_matches("to ")
        .trim_end_matches(['.', '!']);
    if words.is_empty() {
        return HelperChoice::Show;
    }
    let named = |names: &[&str]| names.contains(&words);
    if named(&[
        "sovra", "sovra's", "built in", "built-in", "default", "own", "yours",
    ]) {
        return HelperChoice::Choose(None);
    }
    let known: [(&str, &[&str]); 5] = [
        ("claude", &["claude", "claude code", "anthropic"]),
        ("codex", &["codex", "openai", "chatgpt"]),
        ("grok", &["grok", "grok build", "xai"]),
        ("opencode", &["opencode", "open code", "open-code"]),
        (
            "antigravity",
            &[
                "antigravity",
                "anti gravity",
                "anti-gravity",
                "google",
                "google antigravity",
                "google anti gravity",
                "agy",
            ],
        ),
    ];
    for (id, names) in known {
        if named(names)
            && let Some(engine) = engine(id)
        {
            return HelperChoice::Choose(Some(engine.id));
        }
    }
    HelperChoice::Unknown(arguments.trim().chars().take(40).collect())
}

/// The helper `/coding-helper sign in <name>` names. Checked before
/// [`helper_choice`], which would read the same words as an unknown helper.
pub fn helper_sign_in(arguments: &str) -> Option<&'static CodeEngine> {
    let words = arguments.trim().to_lowercase();
    let rest = [
        "sign in to ",
        "sign in ",
        "sign-in ",
        "signin ",
        "log in to ",
        "log in ",
        "login ",
    ]
    .iter()
    .find_map(|start| words.strip_prefix(start))?;
    match helper_choice(rest) {
        HelperChoice::Choose(Some(id)) => engine(id),
        HelperChoice::Choose(None) | HelperChoice::Show | HelperChoice::Unknown(_) => None,
    }
}

/// The words after `/coding-helper` when a message is that skill, as typed into
/// Code's own message box.
pub fn helper_slash_input(prompt: &str) -> Option<&str> {
    let rest = prompt
        .trim()
        .strip_prefix('/')?
        .strip_prefix(HELPER_SKILL)?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

/// The engine saved under `id`, if Sovra still knows it.
pub fn engine(id: &str) -> Option<&'static CodeEngine> {
    ENGINES.iter().find(|engine| engine.id == id)
}

/// How one engine's own terminal interface is started, as its `--help` prints it.
struct TuiRow {
    engine: &'static str,
    /// A program name looked up on the person's `PATH`, never a path.
    program: &'static str,
    /// Comes before the model's name. Always ahead of everything else: Codex only
    /// takes it before its `resume` subcommand. `None` where the program's own
    /// screen takes no model when it starts and the person picks one inside it.
    model: Option<&'static str>,
    /// Comes before the first request; `None` where the request is given bare.
    prompt: Option<&'static str>,
    /// Comes before the id of the conversation to carry on.
    resume: &'static str,
    /// Carries on the newest conversation in the folder it is started in.
    carry_on: &'static [&'static str],
    /// Starts it without its own web search and page reading; stands right after the
    /// program's name. `None` where the program cannot be told, or where a project's
    /// own settings could take it back.
    web_off: Option<&'static [&'static str]>,
}

/// One row per engine that has a terminal interface Sovra can run.
const TUI: &[TuiRow] = &[
    TuiRow {
        engine: "claude",
        program: "claude",
        model: Some("--model"),
        prompt: None,
        resume: "--resume",
        carry_on: &["--continue"],
        // One word: with a space, the option would take the request as another tool.
        web_off: Some(&["--disallowedTools=WebSearch,WebFetch"]),
    },
    TuiRow {
        engine: "codex",
        program: "codex",
        model: Some("-m"),
        prompt: None,
        resume: "resume",
        carry_on: &["resume", "--last"],
        web_off: Some(&["-c", "web_search=disabled"]),
    },
    TuiRow {
        engine: "grok",
        program: "grok",
        model: Some("-m"),
        prompt: None,
        resume: "-r",
        carry_on: &["--continue"],
        web_off: Some(&["--disable-web-search"]),
    },
    TuiRow {
        engine: "opencode",
        program: "opencode",
        // OpenCode 2 takes `--model` on `opencode run` only: its own screen ends
        // with "Unrecognized flag" when given one.
        model: None,
        prompt: Some("--prompt"),
        resume: "--session",
        carry_on: &["--continue"],
        // Only through settings, where a rule of the project that comes later wins.
        web_off: None,
    },
    TuiRow {
        engine: "antigravity",
        program: "agy",
        model: Some("--model"),
        prompt: Some("-i"),
        resume: "--conversation",
        carry_on: &["--continue"],
        // It has a rule for reading pages and none for its web search.
        web_off: None,
    },
];

/// The program and arguments that open `engine`'s own terminal interface: with a
/// first request, or carrying on the conversation `resume` names, where the request
/// is not sent again. Blank text counts as not given. `None` for an engine Sovra has
/// no terminal command for. The words are separate arguments, never a shell line:
/// whoever runs them through a shell quotes each one.
pub fn tui_command(
    engine: &str,
    prompt: Option<&str>,
    model: Option<&str>,
    resume: Option<&str>,
) -> Option<Vec<String>> {
    fn given(text: Option<&str>) -> Option<&str> {
        text.map(str::trim).filter(|text| !text.is_empty())
    }
    let row = TUI.iter().find(|row| row.engine == engine)?;
    let mut command = vec![row.program];
    if let (Some(flag), Some(model)) = (row.model, given(model)) {
        if !valid_terminal_model(model) {
            return None;
        }
        command.extend([flag, model]);
    }
    let padded;
    if let Some(id) = given(resume) {
        if id.starts_with('-') {
            return None;
        }
        command.extend([row.resume, id]);
    } else if let Some(prompt) = given(prompt) {
        command.extend(row.prompt);
        // These programs use different option parsers. Keep the request one
        // argument and protect a leading dash even for a bulleted first line.
        if prompt.starts_with('-') {
            padded = format!(" {prompt}");
            command.push(&padded);
        } else {
            command.push(prompt);
        }
    }
    Some(command.into_iter().map(str::to_owned).collect())
}

/// Check before making a project copy or passing the model to an external CLI.
pub fn valid_terminal_model(model: &str) -> bool {
    !model.trim_start().starts_with('-') && !model.chars().any(char::is_control)
}

/// Whether `engine`'s own terminal interface can be started on a named model.
pub fn tui_takes_model(engine: &str) -> bool {
    TUI.iter()
        .any(|row| row.engine == engine && row.model.is_some())
}

/// The program and arguments that open `engine`'s own terminal interface on the
/// newest conversation of the folder it is started in. A session has its own folder,
/// so that is the session's conversation, with no id of the program's to keep.
pub fn tui_continue(engine: &str, model: Option<&str>) -> Option<Vec<String>> {
    let row = TUI.iter().find(|row| row.engine == engine)?;
    let mut command = vec![row.program];
    let model = model.map(str::trim).filter(|model| !model.is_empty());
    if let (Some(flag), Some(model)) = (row.model, model) {
        if !valid_terminal_model(model) {
            return None;
        }
        command.extend([flag, model]);
    }
    command.extend(row.carry_on);
    Some(command.into_iter().map(str::to_owned).collect())
}

/// The words that start `engine`'s own terminal interface without its web search and
/// page reading, for right after the program's name. `None` when Sovra cannot make sure
/// of that, which [`web_off_note`] then says.
pub fn tui_web_off(engine: &str) -> Option<&'static [&'static str]> {
    TUI.iter().find(|row| row.engine == engine)?.web_off
}

/// What a person who switched **Web search** off is told about a program they choose
/// for the coding. `None` for Sovra's own helper, which follows the switch.
pub fn web_off_note(chosen: &str, own_screen: bool) -> Option<String> {
    let name = engine(chosen)?.name;
    Some(match (tui_web_off(chosen), own_screen) {
        (Some(_), true) => format!(
            "Web search is off in Settings, so {name} starts without its own web search. \
             Commands it runs and tools you added to it can still reach the internet."
        ),
        (Some(_), false) => format!(
            "Web search is off in Settings, but here {name} can still look things up online. \
             In its own screen it starts without its web search."
        ),
        (None, _) => format!(
            "Web search is off in Settings, but {name} can still look things up online. \
             Sovra can't turn that off for you."
        ),
    })
}

/// The engine an official plugin sets up, by the plugin's repository.
pub fn engine_for_plugin(repository: &str) -> Option<&'static CodeEngine> {
    ENGINES.iter().find(|engine| {
        engine
            .plugin
            .is_some_and(|name| name.eq_ignore_ascii_case(repository))
    })
}

/// The helper's name for a project's saved choice. A choice Sovra no longer knows
/// (a plugin from a newer version) reads as the built-in helper, which is what runs.
pub fn engine_name(choice: Option<&str>) -> &'static str {
    choice
        .and_then(engine)
        .map_or(BUILT_IN_NAME, |engine| engine.name)
}

/// What only Sovra's own helper does. Another engine keeps its own conversation,
/// so Sovra cannot summarise it, judge a goal against it, or pick its thinking
/// level; those controls are hidden for it, not shown switched off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineAbilities {
    /// `/goal`: Sovra reviews each turn against the objective.
    pub goals: bool,
    /// Summarising the conversation on request.
    pub compaction: bool,
    /// Sovra's model and thinking pickers; another engine brings its own choices.
    pub sovra_models: bool,
}

impl EngineAbilities {
    pub fn of(choice: Option<&str>) -> Self {
        let built_in = choice.and_then(engine).is_none();
        Self {
            goals: built_in,
            compaction: built_in,
            sovra_models: built_in,
        }
    }
}

/// A choice an engine offers for itself, such as its model or how hard it thinks.
/// Sovra shows whatever the engine sends; nothing here is specific to one maker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineOption {
    pub id: String,
    /// The engine's own words for it: `Model`, `Effort`.
    pub name: String,
    pub current: String,
    pub choices: Vec<EngineChoice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineChoice {
    pub value: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
}

impl EngineOption {
    /// The current choice in the engine's words, for a chip.
    pub fn current_name(&self) -> &str {
        self.choices
            .iter()
            .find(|choice| choice.value == self.current)
            .map_or(self.current.as_str(), |choice| choice.name.as_str())
    }
}

/// At most this many options, and choices per option, are kept from an engine.
pub const MAX_ENGINE_OPTIONS: usize = 8;
pub const MAX_ENGINE_CHOICES: usize = 40;

/// The engine's own working mode for one of Sovra's, from the mode ids it offers.
///
/// Sovra's permission setting stays the one place people choose how much a helper
/// may do. So an engine is put in its most careful mode, where it asks before each
/// change, and Sovra's rules answer for it ([`super::acp::Fold::permission`]).
/// Planning is the exception: an engine with a plan mode plans better in it.
/// Auto stays in the asking mode too: each step then still comes to Sovra, which
/// applies the person's deny rules and the catastrophic list and answers the rest
/// at once, without showing a card. The engine's own auto or bypass mode would skip
/// both for the steps it does not ask about. `None` leaves the engine as it is.
pub fn engine_mode(offered: &[String], mode: PermissionMode) -> Option<&str> {
    let wanted: &[&str] = match mode {
        PermissionMode::Plan => &["plan", "read-only"],
        PermissionMode::Manual
        | PermissionMode::AcceptEdits
        | PermissionMode::Auto
        | PermissionMode::Bypass => &["default", "ask", "manual", "read-only"],
    };
    wanted.iter().find_map(|id| {
        offered
            .iter()
            .find(|offered| offered.eq_ignore_ascii_case(id))
            .map(String::as_str)
    })
}

/// How an engine is made to ask before every change in the first request after Sovra
/// stopped in the middle of one, so that a step which may already have happened is
/// not done again without the person's OK.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskFirst {
    /// Put it in this working mode of its own.
    Mode(String),
    /// It already asks: by the settings it was started with, or by its ask-first
    /// command, which it took.
    Settled,
    /// It offers no way that Sovra knows of: the request must not be sent.
    Unavailable,
}

impl CodeEngine {
    /// Antigravity can start in Auto, even when no legacy mode list is
    /// advertised. Require a successful switch before sending each prompt.
    pub fn required_mode(&self, mode: PermissionMode) -> Option<&'static str> {
        (self.id == "antigravity").then_some(match mode {
            PermissionMode::Plan => "plan",
            PermissionMode::Manual
            | PermissionMode::AcceptEdits
            | PermissionMode::Auto
            | PermissionMode::Bypass => "default",
        })
    }

    /// A mode that must be acknowledged before a prompt cannot safely be
    /// switched mid-request. This includes the time spent starting the helper.
    pub fn can_change_mode_live(&self, from: PermissionMode, to: PermissionMode) -> bool {
        self.required_mode(from) == self.required_mode(to)
    }

    /// Keep the helper's independent permission switch out of the model picker.
    pub fn offers_option(&self, option: &str) -> bool {
        self.id != "antigravity" || option != "mode"
    }

    /// See [`AskFirst`]. `offered` are the working modes the engine offers and
    /// `command_taken` whether it took its [`Self::ask_first_command`]. Auto has no
    /// careful turn, so the runtime never calls this for it.
    pub fn ask_first(
        &self,
        offered: &[String],
        mode: PermissionMode,
        command_taken: bool,
    ) -> AskFirst {
        // Even in default mode, Antigravity can act under its own workspace
        // and sandbox rules. An interrupted change could be repeated silently.
        if self.id == "antigravity" || (self.ask_first_command.is_some() && !command_taken) {
            return AskFirst::Unavailable;
        }
        let careful = match mode {
            PermissionMode::Plan => PermissionMode::Plan,
            PermissionMode::Manual
            | PermissionMode::AcceptEdits
            | PermissionMode::Auto
            | PermissionMode::Bypass => PermissionMode::Manual,
        };
        if let Some(id) =
            engine_mode(offered, careful).or_else(|| engine_mode(offered, PermissionMode::Manual))
        {
            return AskFirst::Mode(id.to_owned());
        }
        if !self.environment.is_empty() || self.ask_first_command.is_some() {
            AskFirst::Settled
        } else {
            AskFirst::Unavailable
        }
    }

    /// The engine's own settings files that can let a step run without asking, even
    /// in its asking mode: in the project `folder`, the folders above it, the
    /// person's `home` and the computer-wide place. An engine that keeps no such rules
    /// Sovra knows of has none.
    pub fn own_rule_files(&self, folder: &Path, home: Option<&Path>) -> Vec<PathBuf> {
        let names: &[&str] = match self.id {
            "claude" => &[".claude/settings.json", ".claude/settings.local.json"],
            "opencode" => &[
                "opencode.json",
                "opencode.jsonc",
                ".opencode/opencode.json",
                ".opencode/opencode.jsonc",
            ],
            _ => return Vec::new(),
        };
        let mut files: Vec<PathBuf> = folder
            .ancestors()
            .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
            .collect();
        match self.id {
            "claude" => {
                if let Some(home) = home {
                    files.push(home.join(".claude/settings.json"));
                }
                files.push(PathBuf::from("/etc/claude-code/managed-settings.json"));
                files.push(PathBuf::from(
                    "/Library/Application Support/ClaudeCode/managed-settings.json",
                ));
            }
            _ => {
                if let Some(home) = home {
                    for name in ["opencode.json", "opencode.jsonc", "config.json"] {
                        files.push(home.join(".config/opencode").join(name));
                    }
                }
            }
        }
        files.sort();
        files.dedup();
        files
    }

    /// Whether one of [`Self::own_rule_files`], with this `text`, lets a step run
    /// without asking. Text Sovra cannot read as settings counts as letting it:
    /// Sovra can't tell.
    pub fn lets_run_unasked(&self, text: &str) -> bool {
        if text.trim().is_empty() {
            return false;
        }
        // Whole comment lines, as a settings file with comments may have.
        let plain: String = text
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let Ok(settings) = serde_json::from_str::<serde_json::Value>(&plain) else {
            return true;
        };
        match self.id {
            // Claude runs whatever an allow rule matches without asking, in every mode.
            "claude" => settings
                .pointer("/permissions/allow")
                .is_some_and(|allow| allow.as_array().is_none_or(|rules| !rules.is_empty())),
            // OpenCode's own permission settings, also those of one of its agents,
            // can say "allow" for a step Sovra's setting does not cover.
            "opencode" => allows_somewhere(&settings),
            _ => false,
        }
    }

    /// Why a request after an interruption was not sent, when the engine's own
    /// settings let some steps run without asking.
    pub fn own_rules_words(&self) -> String {
        format!(
            "{0}'s own settings let some steps run without asking, so Sovra didn't send this. Sovra stopped in the middle of {0}'s last request, and a step from it could repeat without asking. Turn off {0}'s \"always allow\" settings for this project, or choose another helper for this session, then try again.",
            self.name
        )
    }

    /// Why a request after an interruption was not sent, when the engine could not be
    /// made to ask first.
    pub fn not_careful_words(&self) -> String {
        format!(
            "{0} couldn't be set to ask before each change, so Sovra didn't send this. Sovra stopped in the middle of {0}'s last request, and a step from it could repeat without asking. Try again, or choose another helper for this session.",
            self.name
        )
    }
}

/// Whether a `permission` setting anywhere in `OpenCode`'s settings says "allow".
fn allows_somewhere(settings: &serde_json::Value) -> bool {
    fn says_allow(value: &serde_json::Value) -> bool {
        match value {
            serde_json::Value::String(text) => text.eq_ignore_ascii_case("allow"),
            serde_json::Value::Array(items) => items.iter().any(says_allow),
            serde_json::Value::Object(map) => map.values().any(says_allow),
            serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {
                false
            }
        }
    }
    match settings {
        serde_json::Value::Object(map) => map.iter().any(|(key, value)| {
            (key == "permission" && says_allow(value)) || allows_somewhere(value)
        }),
        serde_json::Value::Array(items) => items.iter().any(allows_somewhere),
        serde_json::Value::Null
        | serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::String(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// After an interruption, an engine's own "always allow" settings would let a step
    /// repeat unasked even in its asking mode: they are found, and they count.
    #[test]
    fn an_engines_own_allow_rules_are_found() {
        let [claude, codex, grok, opencode] = [ENGINES[0], ENGINES[1], ENGINES[2], ENGINES[3]];
        let folder = Path::new("/home/ada/shop");
        let home = Some(Path::new("/home/ada"));
        let files = claude.own_rule_files(folder, home);
        for wanted in [
            "/home/ada/shop/.claude/settings.json",
            "/home/ada/shop/.claude/settings.local.json",
            "/home/ada/.claude/settings.json",
            "/.claude/settings.json",
            "/etc/claude-code/managed-settings.json",
        ] {
            assert!(
                files.contains(&PathBuf::from(wanted)),
                "{wanted}: {files:?}"
            );
        }
        let files = opencode.own_rule_files(folder, home);
        assert!(files.contains(&PathBuf::from("/home/ada/shop/opencode.json")));
        assert!(files.contains(&PathBuf::from("/home/ada/.config/opencode/opencode.json")));
        assert_eq!(codex.own_rule_files(folder, home), Vec::<PathBuf>::new());
        assert_eq!(grok.own_rule_files(folder, home), Vec::<PathBuf>::new());

        assert!(claude.lets_run_unasked(r#"{"permissions":{"allow":["Bash(git push:*)"]}}"#));
        assert!(!claude.lets_run_unasked(r#"{"permissions":{"allow":[],"deny":["Bash"]}}"#));
        assert!(!claude.lets_run_unasked(r#"{"model":"opus"}"#));
        assert!(!claude.lets_run_unasked("  "));
        assert!(claude.lets_run_unasked("{ not settings"), "unsure counts");
        assert!(opencode.lets_run_unasked(
            "// mine\n{\"agent\":{\"build\":{\"permission\":{\"bash\":{\"git push\":\"allow\"}}}}}"
        ));
        assert!(opencode.lets_run_unasked(r#"{"permission":{"webfetch":"allow"}}"#));
        assert!(!opencode.lets_run_unasked(r#"{"permission":{"edit":"ask"},"theme":"allow"}"#));
        assert!(!codex.lets_run_unasked(r#"{"permissions":{"allow":["x"]}}"#));
        assert!(
            claude
                .own_rules_words()
                .starts_with("Claude's own settings let some steps run without asking")
        );
    }

    #[test]
    fn each_engine_is_made_to_ask_first_or_the_request_is_not_sent() {
        let modes = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
        let [claude, codex, grok, opencode] = [ENGINES[0], ENGINES[1], ENGINES[2], ENGINES[3]];
        let claude_modes = modes(&["default", "acceptEdits", "plan", "bypassPermissions"]);
        assert_eq!(
            claude.ask_first(&claude_modes, PermissionMode::Bypass, false),
            AskFirst::Mode("default".into())
        );
        assert_eq!(
            claude.ask_first(&claude_modes, PermissionMode::Plan, false),
            AskFirst::Mode("plan".into())
        );
        // No mode to put it in, and no other way.
        assert_eq!(
            claude.ask_first(&[], PermissionMode::Manual, false),
            AskFirst::Unavailable
        );
        assert_eq!(
            codex.ask_first(
                &modes(&["read-only", "auto", "full-access"]),
                PermissionMode::Auto,
                false
            ),
            AskFirst::Mode("read-only".into())
        );
        assert_eq!(
            grok.ask_first(&[], PermissionMode::Auto, false),
            AskFirst::Unavailable
        );
        assert_eq!(
            grok.ask_first(&[], PermissionMode::Auto, true),
            AskFirst::Settled
        );
        assert_eq!(
            opencode.ask_first(&modes(&["build", "plan"]), PermissionMode::Auto, false),
            AskFirst::Settled
        );
        assert!(
            claude
                .not_careful_words()
                .starts_with("Claude couldn't be set to ask")
        );
    }

    #[test]
    fn every_engine_has_an_official_setup_path() {
        for engine in ENGINES {
            if let Some(repository) = engine.plugin {
                let plugin = crate::plugins::OFFICIAL_PLUGINS
                    .iter()
                    .find(|plugin| plugin.repository == repository)
                    .unwrap_or_else(|| panic!("{} names no official plugin", engine.id));
                assert_eq!(plugin.engine, Some(engine.id), "{}", engine.id);
                assert!(
                    plugin
                        .actions
                        .iter()
                        .any(|action| action.skill == engine.setup_skill),
                    "{} needs its set-up action on the plugin card",
                    engine.id
                );
            } else {
                assert_eq!(engine.id, "antigravity");
                assert_eq!(engine.setup_skill, HELPER_SKILL);
                assert!(ANTIGRAVITY_SETUP.starts_with("https://antigravity.google/"));
            }
            assert_ne!(engine.launches, []);
            for launch in engine.launches {
                assert!(
                    !launch.program.contains(['/', '\\', ' ']),
                    "{} must be a bare program name",
                    launch.program
                );
            }
        }
    }

    #[test]
    fn a_helper_is_named_by_its_name_its_maker_or_its_product() {
        assert_eq!(helper_choice(""), HelperChoice::Show);
        assert_eq!(helper_choice("  "), HelperChoice::Show);
        assert_eq!(
            helper_choice("Claude"),
            HelperChoice::Choose(Some("claude"))
        );
        assert_eq!(
            helper_choice("use claude code."),
            HelperChoice::Choose(Some("claude"))
        );
        assert_eq!(helper_choice("OpenAI"), HelperChoice::Choose(Some("codex")));
        assert_eq!(helper_choice("grok"), HelperChoice::Choose(Some("grok")));
        assert_eq!(helper_choice("Sovra"), HelperChoice::Choose(None));
        assert_eq!(helper_choice("built in"), HelperChoice::Choose(None));
        assert_eq!(
            helper_choice("gemini"),
            HelperChoice::Unknown("gemini".into())
        );
        for engine in ENGINES {
            assert_eq!(
                helper_choice(engine.name),
                HelperChoice::Choose(Some(engine.id)),
                "{} is chosen by its own name",
                engine.name
            );
        }
    }

    #[test]
    fn antigravity_uses_the_local_google_cli_and_respects_its_permission_limits() {
        let agy = engine("antigravity").expect("registered helper");
        assert_eq!(
            agy.launches,
            &[EngineLaunch {
                program: "agy",
                args: &["acp", "--process-per-session", "--disable-telemetry"]
            }]
        );
        assert_eq!(agy.installer, None);
        assert!(agy.offers_option("model") && agy.offers_option("thought_level"));
        assert!(!agy.offers_option("mode"));
        assert_eq!(agy.required_mode(PermissionMode::Auto), Some("default"));
        assert_eq!(agy.required_mode(PermissionMode::Plan), Some("plan"));
        assert!(!agy.can_change_mode_live(PermissionMode::Manual, PermissionMode::Plan));
        assert!(!agy.can_change_mode_live(PermissionMode::Plan, PermissionMode::Auto));
        assert!(agy.can_change_mode_live(PermissionMode::Auto, PermissionMode::Manual));
        assert!(
            engine("claude")
                .unwrap()
                .can_change_mode_live(PermissionMode::Manual, PermissionMode::Plan)
        );
        assert_eq!(engine_for_plugin(""), None);
        for alias in [
            "anti gravity",
            "Google Antigravity",
            "agy",
            "google",
            "Antigravity",
        ] {
            assert_eq!(helper_choice(alias), HelperChoice::Choose(Some(agy.id)));
        }
        assert_eq!(helper_sign_in("sign in agy"), Some(agy));
        assert_eq!(
            agy.ask_first(&["default".into()], PermissionMode::Manual, false),
            AskFirst::Unavailable
        );
        for windows in [true, false] {
            let rows = helper_rows(&[], |_| false, windows);
            let row = rows
                .iter()
                .find(|row| row.id == Some(agy.id))
                .expect("listed helper");
            assert_eq!(row.action, Some(HelperAction::SetUp));
            assert!(agy.missing_words(windows).contains("Set up Antigravity"));
        }
    }

    #[test]
    fn every_helper_is_listed_in_one_of_three_states_with_one_button() {
        let found = vec!["claude".to_owned(), "grok".to_owned()];
        let rows = helper_rows(&found, |id| id == "grok", false);
        assert_eq!(rows.len(), ENGINES.len() + 1, "Sovra and every helper");
        assert_eq!(
            (rows[0].id, rows[0].state, rows[0].action),
            (None, HelperState::Ready, None)
        );
        let of = |id: &str| {
            rows.iter()
                .find(|row| row.id == Some(id))
                .map(|row| (row.state, row.action))
        };
        assert_eq!(of("claude"), Some((HelperState::Ready, None)));
        assert_eq!(
            of("grok"),
            Some((HelperState::NeedsSignIn, Some(HelperAction::SignIn)))
        );
        // Codex starts through Node.js, which Sovra cannot install by one line.
        assert_eq!(
            of("codex"),
            Some((HelperState::NotInstalled, Some(HelperAction::SetUp)))
        );
        assert_eq!(
            of("opencode"),
            Some((HelperState::NotInstalled, Some(HelperAction::Install)))
        );
        // A helper that is not here is never "needs sign-in", whatever was heard.
        let none = helper_rows(&[], |_| true, false);
        assert!(
            none.iter()
                .skip(1)
                .all(|row| row.state == HelperState::NotInstalled)
        );
        // No installer runs on Windows.
        let windows = helper_rows(&[], |_| false, true);
        assert!(
            windows
                .iter()
                .skip(1)
                .all(|row| row.action == Some(HelperAction::SetUp))
        );
        assert_eq!(
            HelperAction::SignIn.accessible_label("Grok"),
            "Sign in to Grok"
        );
        assert_eq!(HelperState::NeedsSignIn.label(), "Needs sign-in");
    }

    #[test]
    fn signing_in_is_named_by_the_tools_own_command_and_never_sends_to_plugins() {
        let commands: Vec<_> = ENGINES
            .iter()
            .map(|engine| (engine.id, engine.login_words()))
            .collect();
        assert_eq!(
            commands,
            [
                ("claude", Some("claude auth login".to_owned())),
                ("codex", Some("codex login".to_owned())),
                ("grok", Some("grok login".to_owned())),
                ("opencode", Some("opencode auth login".to_owned())),
                ("antigravity", Some("agy login".to_owned())),
            ]
        );
        for engine in ENGINES {
            assert!(
                !engine.sign_in_hint.contains("Plugins"),
                "{}: the button is where the person is",
                engine.id
            );
            assert!(
                engine
                    .sign_in_hint
                    .ends_with(&format!("Press Sign in to {}.", engine.name))
            );
            assert_eq!(sign_in_failure(engine.sign_in_hint), Some(engine));
            assert_eq!(
                sign_in_terminal_engine(&sign_in_terminal(engine.id)),
                Some(engine)
            );
            for state in [
                EngineSignIn::Needed,
                EngineSignIn::Working,
                EngineSignIn::Terminal {
                    command: "x".into(),
                },
                EngineSignIn::Walkthrough,
                EngineSignIn::Failed("no network".into()),
            ] {
                let words = state.words(engine);
                assert!(words.contains(engine.name), "{words}");
                assert!(!words.contains("Plugins"), "{words}");
            }
        }
        assert_eq!(sign_in_failure("Claude took too long to start."), None);
        assert_eq!(sign_in_terminal_engine("sign-in:nobody"), None);
        assert_eq!(sign_in_terminal_engine("3f2a"), None);
        assert!(EngineSignIn::Working.busy() && !EngineSignIn::Needed.busy());
    }

    #[test]
    fn the_skill_signs_in_to_a_named_helper() {
        assert_eq!(helper_sign_in("sign in claude"), engine("claude"));
        assert_eq!(helper_sign_in("Sign in to Codex."), engine("codex"));
        assert_eq!(helper_sign_in("log in to open code"), engine("opencode"));
        assert_eq!(helper_sign_in("login xai"), engine("grok"));
        assert_eq!(helper_sign_in("claude"), None, "that chooses it");
        assert_eq!(
            helper_sign_in("sign in sovra"),
            None,
            "nothing to sign in to"
        );
        assert_eq!(helper_sign_in("sign in gemini"), None);
        assert_eq!(helper_sign_in("sign in"), None);
    }

    #[test]
    fn the_skill_is_recognised_in_codes_own_message_box() {
        assert_eq!(helper_slash_input("/coding-helper"), Some(""));
        assert_eq!(helper_slash_input(" /coding-helper  grok "), Some("grok"));
        assert_eq!(helper_slash_input("/coding-helpers"), None);
        assert_eq!(helper_slash_input("/goal ship it"), None);
        assert_eq!(helper_slash_input("coding-helper grok"), None);
    }

    #[test]
    fn a_money_failure_is_told_apart_from_other_failures() {
        assert!(is_credit_failure(
            "Internal error: Credit balance is too low"
        ));
        assert!(is_credit_failure(
            "You exceeded your current quota (insufficient_quota)"
        ));
        assert!(!is_credit_failure("Authentication required"));
        assert!(!is_credit_failure("The model is overloaded"));
    }

    #[test]
    fn a_failed_installer_is_explained_by_its_error_line_without_colour_codes() {
        let printed = "\u{1b}[0;31mError: OpenCode 9 can't be installed this way.\u{1b}[0m\n\u{1b}[0;2mDocs: https://example.test/docs\u{1b}[0m\n";
        assert_eq!(
            install_failure_words(printed).as_deref(),
            Some("Error: OpenCode 9 can't be installed this way.")
        );
        assert_eq!(
            install_failure_words("downloading\n\ncurl: (6) Could not resolve host\n").as_deref(),
            Some("curl: (6) Could not resolve host")
        );
        assert_eq!(install_failure_words(" \n"), None);
        let long = "x".repeat(2 * MAX_INSTALL_WORDS);
        assert_eq!(
            install_failure_words(&long).map(|words| words.chars().count()),
            Some(MAX_INSTALL_WORDS)
        );
    }

    #[test]
    fn only_self_installing_helpers_have_an_installer_and_never_on_windows() {
        for engine in ENGINES {
            assert_eq!(engine.installer_for(true), None, "{}", engine.id);
            if let Some(command) = engine.installer {
                assert!(
                    command.starts_with("curl -fsSL https://") && command.contains(" | bash"),
                    "{} installs from its maker's own address",
                    engine.id
                );
                // It lands where Sovra looks without a restart.
                assert_eq!(engine.launches.len(), 1, "{}", engine.id);
            }
        }
        assert!(engine("grok").is_some_and(|engine| engine.installer.is_some()));
        assert_eq!(
            engine("opencode").map(|engine| engine.missing_words(false)),
            Some(
                "OpenCode isn't on this computer yet. Open More and press Install OpenCode."
                    .to_owned()
            )
        );
        assert!(
            engine("claude")
                .is_some_and(|engine| engine.missing_words(false).contains("press Set up Claude"))
        );
        assert!(engine("opencode").is_some_and(|engine| engine.installer.is_some()));
        // These start through Node.js, which one line cannot promise.
        assert!(engine("claude").is_some_and(|engine| engine.installer.is_none()));
        assert!(engine("codex").is_some_and(|engine| engine.installer.is_none()));
    }

    #[test]
    fn engine_ids_are_unique_and_plain() {
        let mut ids: Vec<_> = ENGINES.iter().map(|engine| engine.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), ENGINES.len());
        assert!(ENGINES.iter().all(|engine| {
            engine
                .id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c == '-')
        }));
    }

    #[test]
    fn an_unknown_choice_reads_as_the_built_in_helper() {
        assert_eq!(engine_name(None), "Sovra");
        assert_eq!(engine_name(Some("gone")), "Sovra");
        assert_eq!(engine_name(Some("grok")), "Grok");
        assert!(EngineAbilities::of(Some("gone")).goals);
        assert!(!EngineAbilities::of(Some("claude")).goals);
    }

    #[test]
    fn engines_ask_first_and_sovra_decides_except_when_planning() {
        let offered: Vec<String> = ["default", "acceptEdits", "plan", "auto"]
            .map(str::to_owned)
            .into();
        assert_eq!(engine_mode(&offered, PermissionMode::Auto), Some("default"));
        assert_eq!(
            engine_mode(&offered, PermissionMode::Manual),
            Some("default")
        );
        assert_eq!(engine_mode(&offered, PermissionMode::Plan), Some("plan"));
        assert_eq!(engine_mode(&[], PermissionMode::Plan), None);
        // Codex's adapter: its ask-before-editing mode is called read-only.
        let codex: Vec<String> = ["read-only", "workspace-write", "agent", "agent-full-access"]
            .map(str::to_owned)
            .into();
        assert_eq!(engine_mode(&codex, PermissionMode::Auto), Some("read-only"));
        assert_eq!(engine_mode(&codex, PermissionMode::Plan), Some("read-only"));
        assert_eq!(
            engine_mode(&["build".to_owned()], PermissionMode::Auto),
            None
        );
    }

    #[test]
    fn every_engine_carries_on_the_newest_conversation_of_its_folder() {
        let rows = [
            ("claude", "claude --model m --continue"),
            ("codex", "codex -m m resume --last"),
            ("grok", "grok -m m --continue"),
            ("opencode", "opencode --continue"),
            ("antigravity", "agy --model m --continue"),
        ];
        assert_eq!(rows.len(), TUI.len(), "a row for every engine");
        for (engine, line) in rows {
            let with: Vec<String> = line.split(' ').map(str::to_owned).collect();
            assert_eq!(tui_continue(engine, Some(" m ")), Some(with.clone()));
            let without: Vec<String> = with
                .into_iter()
                .filter(|word| !["--model", "-m", "m"].contains(&word.as_str()))
                .collect();
            assert_eq!(tui_continue(engine, None), Some(without.clone()));
            assert_eq!(tui_continue(engine, Some("  ")), Some(without));
        }
        assert_eq!(tui_continue("nobody", None), None);
        // OpenCode's own screen takes no model: the person picks one inside it.
        assert!(!tui_takes_model("opencode"));
        assert!(tui_takes_model("claude"));
        assert!(!tui_takes_model("nobody"));
    }

    #[test]
    fn every_engine_has_a_terminal_command() {
        let words = |line: &str| -> Option<Vec<String>> {
            Some(line.split('|').map(str::to_owned).collect())
        };
        // (engine, with a request and a model, carried on, carried on with a model)
        let rows = [
            (
                "claude",
                "claude|--model|m|fix it",
                "claude|--resume|abc",
                "claude|--model|m|--resume|abc",
            ),
            (
                "codex",
                "codex|-m|m|fix it",
                "codex|resume|abc",
                "codex|-m|m|resume|abc",
            ),
            (
                "grok",
                "grok|-m|m|fix it",
                "grok|-r|abc",
                "grok|-m|m|-r|abc",
            ),
            (
                "opencode",
                "opencode|--prompt|fix it",
                "opencode|--session|abc",
                "opencode|--session|abc",
            ),
            (
                "antigravity",
                "agy|--model|m|-i|fix it",
                "agy|--conversation|abc",
                "agy|--model|m|--conversation|abc",
            ),
        ];
        assert_eq!(rows.len(), ENGINES.len(), "a row for every engine");
        for (id, start, resume, resume_on) in rows {
            assert!(engine(id).is_some(), "{id} is an engine Sovra knows");
            assert_eq!(
                tui_command(id, Some("fix it"), Some("m"), None),
                words(start),
                "{id}"
            );
            assert_eq!(
                tui_command(id, None, None, Some("abc")),
                words(resume),
                "{id}"
            );
            // Carrying on never sends the first request again.
            assert_eq!(
                tui_command(id, Some("fix it"), Some("m"), Some("abc")),
                words(resume_on),
                "{id}"
            );
            let program = words(start).map(|words| words[..1].to_vec());
            assert_eq!(tui_command(id, None, None, None), program, "{id}");
            assert_eq!(
                tui_command(id, Some("  \n"), Some(" "), Some("")),
                program,
                "{id}: blank text is not given"
            );
        }
        assert_eq!(
            tui_command("opencode", Some("fix it"), None, None),
            words("opencode|--prompt|fix it")
        );
        assert_eq!(
            tui_command("claude", Some("fix it\nand test it"), None, None),
            words("claude|fix it\nand test it"),
            "a request stays one argument"
        );
    }

    #[test]
    fn a_dash_at_the_start_of_a_request_is_text_for_every_program() {
        for row in TUI {
            let args = tui_command(row.engine, Some("  - check this"), None, None).unwrap();
            let request = args.last().unwrap();
            assert!(!request.starts_with('-'));
            assert_eq!(request.trim(), "- check this");
            if row.model.is_some() {
                assert!(tui_command(row.engine, None, Some("--help"), None).is_none());
                assert!(tui_continue(row.engine, Some("--help")).is_none());
            }
        }
    }

    #[test]
    fn every_program_says_whether_it_can_start_without_its_web_search() {
        for row in TUI {
            let name = engine(row.engine).expect("an engine").name;
            let [screen, conversation] =
                [true, false].map(|own| web_off_note(row.engine, own).expect("a sentence"));
            let still = "can still look things up online";
            assert!(conversation.contains(still), "{conversation}");
            assert_eq!(screen.contains(still), tui_web_off(row.engine).is_none());
            for words in [screen, conversation] {
                assert!(
                    words.contains(name) && words.contains("Settings"),
                    "{words}"
                );
            }
            // Each is one whole option, so that it takes nothing from what follows it.
            for word in tui_web_off(row.engine).into_iter().flatten() {
                assert!(!word.contains(char::is_whitespace), "{word}");
            }
        }
        let told: Vec<&str> = TUI
            .iter()
            .filter(|row| row.web_off.is_some())
            .map(|row| row.engine)
            .collect();
        assert_eq!(told, ["claude", "codex", "grok"]);
        assert_eq!(web_off_note("nobody", true), None);
        assert_eq!(tui_web_off("nobody"), None);
    }

    #[test]
    fn an_unknown_engine_has_no_terminal_command() {
        assert_eq!(tui_command("emacs", Some("fix it"), None, None), None);
        assert_eq!(tui_command("", None, None, Some("abc")), None);
        assert_eq!(tui_command("Claude", None, None, None), None);
    }

    #[test]
    fn an_option_shows_the_engines_own_name_for_the_current_choice() {
        let option = EngineOption {
            id: "model".into(),
            name: "Model".into(),
            current: "opus".into(),
            choices: vec![EngineChoice {
                value: "opus".into(),
                name: "Opus 5.5".into(),
                description: String::new(),
            }],
        };
        assert_eq!(option.current_name(), "Opus 5.5");
        let unknown = EngineOption {
            current: "other".into(),
            ..option
        };
        assert_eq!(unknown.current_name(), "other");
    }
}
