//! Who does the coding in a Code project: Sovra's own helper, or another coding
//! helper installed on this computer (Claude, Codex, Grok) that Sovra starts and
//! talks to over the Agent Client Protocol ([`super::acp`]).
//!
//! An engine is data: a name, the official plugin that explains it, and the
//! commands that start it. One client serves every engine, so adding one is a row
//! here plus a plugin of plain-English skills. The commands live in Sovra, not in
//! the plugin, so a changed repository can never make Sovra start another program.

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
    /// The official plugin (`owner/name`) that sets it up and signs it in.
    pub plugin: &'static str,
    pub launches: &'static [EngineLaunch],
    /// The plugin skill that installs it and signs it in, and the request that
    /// starts that skill in chat.
    pub setup_skill: &'static str,
    pub setup_prompt: &'static str,
    /// Said when the helper answers that nobody is signed in.
    pub sign_in_hint: &'static str,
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
}

/// The name of the helper built into Sovra, wherever a helper is named.
pub const BUILT_IN_NAME: &str = "Sovra";
/// One plain sentence for the built-in helper's row in the picker.
pub const BUILT_IN_SUMMARY: &str = "Built in. Works with any AI model you connected in Models.";

/// Every engine Sovra can start, in the order the picker shows them. The adapter
/// versions are pinned: a newer one is taken with a Sovra release, after it was
/// tried, never picked up unseen from the network.
pub const ENGINES: &[CodeEngine] = &[
    CodeEngine {
        id: "claude",
        name: "Claude",
        maker: "Anthropic",
        summary: "Anthropic's coding helper, the one inside Claude Code. Uses your own Claude sign-in.",
        plugin: "Sovra-AI/sovra-claude",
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
        sign_in_hint: "Claude isn't signed in on this computer yet. Open Plugins, choose Claude, and press Sign in.",
        ask_first_command: None,
        environment: &[],
        key_variable: Some("ANTHROPIC_API_KEY"),
    },
    CodeEngine {
        id: "codex",
        name: "Codex",
        maker: "OpenAI",
        summary: "OpenAI's coding helper. Uses your own ChatGPT or OpenAI sign-in.",
        plugin: "Sovra-AI/sovra-codex",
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
        sign_in_hint: "Codex isn't signed in on this computer yet. Open Plugins, choose Codex, and press Sign in.",
        ask_first_command: None,
        environment: &[],
        key_variable: Some("OPENAI_API_KEY"),
    },
    CodeEngine {
        id: "grok",
        name: "Grok",
        maker: "xAI",
        summary: "xAI's coding helper, Grok Build. Uses your own Grok sign-in.",
        plugin: "Sovra-AI/sovra-grok",
        launches: &[EngineLaunch {
            program: "grok",
            args: &["agent", "stdio"],
        }],
        setup_skill: "set-up-grok",
        setup_prompt: "Set up Grok as my coding helper on this computer.",
        sign_in_hint: "Grok isn't signed in on this computer yet. Open Plugins, choose Grok, and press Sign in.",
        // Grok can be set to approve everything by itself; this turns that off for
        // the conversation Sovra opens, and leaves the person's own setting alone.
        ask_first_command: Some("/always-approve off"),
        environment: &[],
        key_variable: Some("XAI_API_KEY"),
    },
    CodeEngine {
        id: "opencode",
        name: "OpenCode",
        maker: "Anomaly",
        summary: "An open coding helper that works with many AI services. Uses the ones you connect in it.",
        plugin: "Sovra-AI/sovra-opencode",
        launches: &[EngineLaunch {
            program: "opencode",
            args: &["acp"],
        }],
        setup_skill: "set-up-opencode",
        setup_prompt: "Set up OpenCode as my coding helper on this computer.",
        sign_in_hint: "OpenCode has no AI service connected yet. Open Plugins, choose OpenCode, and press Sign in.",
        ask_first_command: None,
        // OpenCode edits and runs commands unasked unless its settings say to ask.
        environment: &[(
            "OPENCODE_CONFIG_CONTENT",
            r#"{"permission":{"edit":"ask","bash":"ask"}}"#,
        )],
        key_variable: None,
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
    let known: [(&str, &[&str]); 4] = [
        ("claude", &["claude", "claude code", "anthropic"]),
        ("codex", &["codex", "openai", "chatgpt"]),
        ("grok", &["grok", "grok build", "xai"]),
        ("opencode", &["opencode", "open code", "open-code"]),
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

/// The engine an official plugin sets up, by the plugin's repository.
pub fn engine_for_plugin(repository: &str) -> Option<&'static CodeEngine> {
    ENGINES
        .iter()
        .find(|engine| engine.plugin.eq_ignore_ascii_case(repository))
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
/// `None` leaves the engine as it is.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_engine_is_set_up_by_an_official_plugin() {
        for engine in ENGINES {
            let plugin = crate::plugins::OFFICIAL_PLUGINS
                .iter()
                .find(|plugin| plugin.repository == engine.plugin)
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
