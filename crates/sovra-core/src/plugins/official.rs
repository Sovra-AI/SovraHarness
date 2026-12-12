//! Plugins Sovra itself publishes and supports. They are listed on the Plugins page
//! with plain words about what they do and install, switched on, with one click.
//!
//! Only these repositories can be installed through `PluginCommand::InstallOfficial`,
//! so the one-click path can never be pointed at an arbitrary address. They are still
//! instruction-only GitHub plugins: nothing in them runs unless the person approves it.
//! One may name the online service its skills work through, so its card can offer
//! **Connect** right after **Install** instead of leaving that under *What's included*.

use super::{GitHubRepository, LocalHost, PluginEntry, skill_command_prefix};
use crate::skills::SkillError;

/// One plugin made and kept working by the Sovra team.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OfficialPlugin {
    /// The public GitHub repository, as `owner/name`.
    pub repository: &'static str,
    /// A short everyday name shown instead of the repository name.
    pub title: &'static str,
    /// One sentence saying what it is for.
    pub summary: &'static str,
    /// What it lets Sovra do, one plain line each.
    pub does: &'static [&'static str],
    /// What the person needs before it is useful, in plain words.
    pub needs: &'static str,
    /// What it is not, when people could mix it up with something Sovra already has.
    pub good_to_know: &'static str,
    /// What the person can do once it is on, as buttons. The first one is the
    /// starting point, offered as **Try it in chat**.
    pub actions: &'static [OfficialAction],
    /// Boards it supports, as `code::DEVICE_MODELS` ids, offered under "Which board do
    /// you have?". Choosing one installs the plugin if needed and opens its setup: the
    /// official first steps, this computer's SSH key, then **Start developing** opens
    /// the Code workspace with a project for it.
    pub boards: &'static [&'static str],
    /// The service its skills work through, when there is one: a program the plugin
    /// starts on this computer (a local address) or an online service with a browser
    /// sign-in. Naming it here lets the card offer **Connect** once the plugin is on,
    /// and say when it is done.
    pub connection: Option<OfficialConnection>,
    /// The coding helper it sets up, as a [`crate::code::engine::CodeEngine`] id.
    /// Once the plugin is on, that helper can be chosen in any Code project.
    pub engine: Option<&'static str>,
}

/// A service an official plugin connects to through the Connections page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OfficialConnection {
    /// The connection's name on the Connections page.
    pub name: &'static str,
    /// Its address: HTTPS, or plain HTTP only on this computer (`127.0.0.1`, `localhost`).
    pub address: &'static str,
    /// The program this service runs inside, when one must be up on this
    /// computer before the address can answer. None for a service that only
    /// signs in on the web.
    pub host: Option<LocalHost>,
}

/// One thing to do with an official plugin, started in chat with one click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OfficialAction {
    /// The button's words.
    pub label: &'static str,
    /// The skill it starts, by its `SKILL.md` name.
    pub skill: &'static str,
    /// The request it puts in the message box, ready to send.
    pub prompt: &'static str,
}

/// Every official plugin, in the order the Plugins page shows them: boards first,
/// because choosing your board is the most common reason to open the page.
pub const OFFICIAL_PLUGINS: &[OfficialPlugin] = &[
    OfficialPlugin {
        repository: "Sovra-AI/sovra-raspberry-pi",
        title: "Raspberry Pi",
        summary: "Build things for your Raspberry Pi or Pico, put them on the board with one click, and keep it healthy.",
        does: &[
            "Finds your Pi on the network and signs in without a password",
            "Writes programs for your exact board's pins, lights and sensors",
            "Copies your project to the Pi or Pico and starts it when you press Deploy",
            "Tests pins, parts and projects, and checks temperature, power and space",
        ],
        needs: "A Raspberry Pi on your network, or a Pico plugged in by USB. Sovra asks before it installs or runs anything on this computer or the board.",
        good_to_know: "Choose your board below. Sovra shows the official first steps, asks for the Pi's password once, then opens a place to build your project and put it on the board.",
        actions: &[
            OfficialAction {
                label: "Set up my Pi",
                skill: "set-up-a-raspberry-pi",
                prompt: "Set up my Raspberry Pi so you can reach it and look after it.",
            },
            OfficialAction {
                label: "Set up my Pico",
                skill: "set-up-a-pico",
                prompt: "Set up the Raspberry Pi Pico I plugged in and make its light blink.",
            },
            OfficialAction {
                label: "Check on my Pi",
                skill: "check-on-my-pi",
                prompt: "How is my Raspberry Pi doing? Is anything wrong with it?",
            },
            OfficialAction {
                label: "Show my Pi's pins",
                skill: "show-pi-pins",
                prompt: "Show me which pin is which on my Raspberry Pi.",
            },
        ],
        boards: &["raspberry-pi", "raspberry-pi-pico"],
        connection: None,
        engine: None,
    },
    OfficialPlugin {
        repository: "Sovra-AI/sovra-beaglebone",
        title: "BeagleBone",
        summary: "Build things for your BeagleBone Black or other BeagleBoard, put them on the board with one click, and keep it healthy.",
        does: &[
            "Finds your board over USB or your network and signs in without a password",
            "Writes programs for the board's pins, lights and sensors",
            "Copies your project to the board and starts it when you press Deploy",
            "Checks temperature, memory, space and failing services",
        ],
        needs: "A BeagleBone Black or another BeagleBoard plugged in by USB or on your network. Sovra asks before it runs anything on the board.",
        good_to_know: "Choose your board below. Sovra shows the official first steps, asks for the board's password once (temppwd on a new board), then opens a place to build your project and put it on the board.",
        actions: &[
            OfficialAction {
                label: "Set up my BeagleBone",
                skill: "set-up-a-beaglebone",
                prompt: "Set up the BeagleBone I plugged into this computer.",
            },
            OfficialAction {
                label: "Check on my BeagleBone",
                skill: "check-on-my-beaglebone",
                prompt: "How is my BeagleBone doing? Is anything wrong with it?",
            },
        ],
        boards: &["beaglebone-black", "beagleboard"],
        connection: None,
        engine: None,
    },
    OfficialPlugin {
        repository: "Sovra-AI/sovra-microcontrollers",
        title: "Small boards",
        summary: "Program an ESP32, ESP8266, Arduino or similar board plugged into this computer, and upload with one click.",
        does: &[
            "Finds the board and installs the tools to program it",
            "Puts MicroPython on ESP boards when you want it",
            "Writes programs for your exact board's pins and uploads them when you press Deploy",
            "Fixes boards that won't show up, won't upload or keep restarting",
        ],
        needs: "A board plugged in by USB with a data cable. Sovra asks before it installs anything or writes to the board.",
        good_to_know: "Choose your board below, plug it in, and start building. For a Raspberry Pi Pico, use the Raspberry Pi plugin.",
        actions: &[
            OfficialAction {
                label: "Set up my board",
                skill: "set-up-a-microcontroller",
                prompt: "Set up the small board I just plugged in and make its light blink.",
            },
            OfficialAction {
                label: "Fix my board",
                skill: "check-my-microcontroller",
                prompt: "My board isn't working. Can you find out why?",
            },
        ],
        boards: &["esp32", "arduino"],
        connection: None,
        engine: None,
    },
    OfficialPlugin {
        repository: "Sovra-AI/sovra-compute-pool",
        title: "Computer pool",
        summary: "Join the computers you already have into one big shared computer, and run large jobs such as training an AI model across all of them at once.",
        does: &[
            "Sets up a pool on this computer and shows you how to add your other computers",
            "Runs a job on whichever computers have room, including their graphics cards",
            "Shares files between the computers and brings the results back to you",
            "Shows what each computer in the pool is doing, and helps when something goes wrong",
        ],
        needs: "Works with Linux computers on your network or over the internet. Sovra asks before it installs or runs anything on a computer.",
        good_to_know: "This is separate from the Training page. Training teaches Sovra's own small models with your group; the pool runs programs you choose, such as your own training scripts, on your computers.",
        actions: &[
            OfficialAction {
                label: "Set up the pool",
                skill: "set-up-a-computer-pool",
                prompt: "Set up a computer pool on this computer so I can add my other computers to it.",
            },
            OfficialAction {
                label: "Add another computer",
                skill: "add-a-computer-to-the-pool",
                prompt: "Help me add another of my computers to my computer pool.",
            },
            OfficialAction {
                label: "Run a job",
                skill: "run-a-job-on-the-pool",
                prompt: "Help me run a program on my computer pool and bring the results back.",
            },
            OfficialAction {
                label: "Check on the pool",
                skill: "check-on-the-pool",
                prompt: "How is my computer pool doing? Which computers are in it and what are they busy with?",
            },
        ],
        boards: &[],
        connection: None,
        engine: None,
    },
    OfficialPlugin {
        repository: "Sovra-AI/sovra-supabase",
        title: "Supabase",
        summary: "Run Supabase on your own computer, in Docker, with nothing in the cloud: a database, sign-in for your app's users, file storage and code that runs in the background.",
        does: &[
            "Installs Docker and Supabase on this computer and starts them, all stored on this computer",
            "Sets up the tables your app keeps its information in, with privacy rules",
            "Adds sign-in with email, Google, Apple or GitHub, and a profile for each person",
            "Stores photos and files, runs code in the background, answers questions about your data",
            "Checks it is healthy, keeps backups, and moves it to a server you own when the app goes live",
        ],
        needs: "Room for about 3 GB on this computer. Sovra asks before it installs or runs anything, and before anything that deletes data. No Supabase account is needed.",
        good_to_know: "This is for the service behind an app you are building. Sovra's own memory and knowledge stay as they are and do not use Supabase.",
        actions: &[
            OfficialAction {
                label: "Set it up here",
                skill: "set-up-supabase-locally",
                prompt: "Set up Supabase on this computer so my app has a database and sign-in that I control.",
            },
            OfficialAction {
                label: "Set up my tables",
                skill: "set-up-my-database",
                prompt: "Set up the tables my app needs in Supabase. I'll describe the app.",
            },
            OfficialAction {
                label: "Add sign-in to my app",
                skill: "add-sign-in-to-my-app",
                prompt: "Add sign-in to my app with Supabase, with email and a Google button.",
            },
            OfficialAction {
                label: "Check on it",
                skill: "check-on-my-supabase",
                prompt: "How is my Supabase doing? Is anything wrong, slow or unsafe?",
            },
        ],
        boards: &[],
        connection: Some(OfficialConnection {
            name: "Supabase",
            address: "http://127.0.0.1:54321/mcp",
            host: Some(LocalHost {
                name: "Docker",
                runs: "the database on this computer",
            }),
        }),
        engine: None,
    },
    OfficialPlugin {
        repository: "Sovra-AI/sovra-claude",
        title: "Claude",
        summary: "Let Claude, Anthropic's coding helper, do the coding in your projects, inside Sovra's Code page.",
        does: &[
            "Adds Claude to the helpers you can choose in any Code project",
            "Shows every change it wants to make and asks first, the same way Sovra's own helper does",
            "Lets it look things up in what Sovra remembers about you and your work",
            "Keeps Undo working, so anything it changes can be put back",
        ],
        needs: "A Claude plan or a key from Anthropic. You sign in with Anthropic yourself; Sovra never sees or stores your password or key.",
        good_to_know: "This runs Claude Code, Anthropic's own program, on this computer. Sovra's built-in helper stays. Choose between them under More in each Code project.",
        actions: &[
            OfficialAction {
                label: "Set up Claude",
                skill: "set-up-claude",
                prompt: "Set up Claude as my coding helper on this computer.",
            },
            OfficialAction {
                label: "Sign in",
                skill: "sign-in-to-claude",
                prompt: "Help me sign in to Claude on this computer.",
            },
            OfficialAction {
                label: "Check it works",
                skill: "check-claude",
                prompt: "Check that Claude is installed, signed in and ready to code.",
            },
        ],
        boards: &[],
        connection: None,
        engine: Some("claude"),
    },
    OfficialPlugin {
        repository: "Sovra-AI/sovra-codex",
        title: "Codex",
        summary: "Let Codex, OpenAI's coding helper, do the coding in your projects, inside Sovra's Code page.",
        does: &[
            "Adds Codex to the helpers you can choose in any Code project",
            "Shows every change it wants to make and asks first, the same way Sovra's own helper does",
            "Lets it look things up in what Sovra remembers about you and your work",
            "Keeps Undo working, so anything it changes can be put back",
        ],
        needs: "A ChatGPT plan or a key from OpenAI. You sign in with OpenAI yourself; Sovra never sees or stores your password or key.",
        good_to_know: "This runs Codex, OpenAI's own program, on this computer. Sovra's built-in helper stays. Choose between them under More in each Code project.",
        actions: &[
            OfficialAction {
                label: "Set up Codex",
                skill: "set-up-codex",
                prompt: "Set up Codex as my coding helper on this computer.",
            },
            OfficialAction {
                label: "Sign in",
                skill: "sign-in-to-codex",
                prompt: "Help me sign in to Codex on this computer.",
            },
            OfficialAction {
                label: "Check it works",
                skill: "check-codex",
                prompt: "Check that Codex is installed, signed in and ready to code.",
            },
        ],
        boards: &[],
        connection: None,
        engine: Some("codex"),
    },
    OfficialPlugin {
        repository: "Sovra-AI/sovra-grok",
        title: "Grok",
        summary: "Let Grok, xAI's coding helper, do the coding in your projects, inside Sovra's Code page.",
        does: &[
            "Adds Grok to the helpers you can choose in any Code project",
            "Shows every change it wants to make and asks first, the same way Sovra's own helper does",
            "Lets it look things up in what Sovra remembers about you and your work",
            "Keeps Undo working, so anything it changes can be put back",
        ],
        needs: "A Grok plan or a key from xAI. You sign in with xAI yourself; Sovra never sees or stores your password or key.",
        good_to_know: "This runs Grok Build, xAI's own program, on this computer. Sovra's built-in helper stays. Choose between them under More in each Code project.",
        actions: &[
            OfficialAction {
                label: "Set up Grok",
                skill: "set-up-grok",
                prompt: "Set up Grok as my coding helper on this computer.",
            },
            OfficialAction {
                label: "Sign in",
                skill: "sign-in-to-grok",
                prompt: "Help me sign in to Grok on this computer.",
            },
            OfficialAction {
                label: "Check it works",
                skill: "check-grok",
                prompt: "Check that Grok is installed, signed in and ready to code.",
            },
        ],
        boards: &[],
        connection: None,
        engine: Some("grok"),
    },
    OfficialPlugin {
        repository: "Sovra-AI/sovra-opencode",
        title: "OpenCode",
        summary: "Let OpenCode, an open coding helper that works with many AI services, do the coding in your projects, inside Sovra's Code page.",
        does: &[
            "Adds OpenCode to the helpers you can choose in any Code project",
            "Shows every change it wants to make and asks first, the same way Sovra's own helper does",
            "Lets it look things up in what Sovra remembers about you and your work",
            "Keeps Undo working, so anything it changes can be put back",
        ],
        needs: "An account or a key for one of the AI services OpenCode works with. You connect it in OpenCode yourself; Sovra never sees or stores your password or key.",
        good_to_know: "This runs OpenCode's own program on this computer. Sovra's built-in helper stays. Choose between them under More in each Code project.",
        actions: &[
            OfficialAction {
                label: "Set up OpenCode",
                skill: "set-up-opencode",
                prompt: "Set up OpenCode as my coding helper on this computer.",
            },
            OfficialAction {
                label: "Sign in",
                skill: "sign-in-to-opencode",
                prompt: "Help me connect an AI service to OpenCode on this computer.",
            },
            OfficialAction {
                label: "Check it works",
                skill: "check-opencode",
                prompt: "Check that OpenCode is installed, connected and ready to code.",
            },
        ],
        boards: &[],
        connection: None,
        engine: Some("opencode"),
    },
    OfficialPlugin {
        repository: "Sovra-AI/sovra-trading-plugin",
        title: "Markets and practice trading",
        summary: "Explore daily currency charts, import stock history and practise with sample money.",
        does: &[
            "Loads daily currency rates automatically, with no account or key",
            "Imports Yahoo stock history from a CSV you are entitled to use",
            "Keeps your watchlist, notes and practice orders together across paired devices",
        ],
        needs: "An internet connection for currency rates. Keep this computer running to use the workspace from a paired phone.",
        good_to_know: "Includes its currency-data and Yahoo-import helpers automatically. Currency rates are daily reference rates, not live trading quotes. Practice orders never reach a broker.",
        actions: &[OfficialAction {
            label: "Open markets",
            skill: "workspace",
            prompt: "Open my market charts, watchlist and practice account.",
        }],
        boards: &[],
        connection: None,
        engine: None,
    },
];

impl OfficialPlugin {
    /// The repository this plugin is added from.
    pub fn github(&self) -> GitHubRepository {
        GitHubRepository::parse(self.repository).expect("official repositories are valid")
    }

    /// The plugin ID it is installed under, the same as adding the repository by hand.
    pub fn id(&self) -> String {
        self.github().plugin_id()
    }

    /// The starting point, offered as **Try it in chat**.
    pub fn starter(&self) -> &'static OfficialAction {
        &self.actions[0]
    }

    /// The chat command of an action's skill.
    pub fn command(&self, action: &OfficialAction) -> String {
        format!("{}{}", skill_command_prefix(&self.id()), action.skill)
    }
}

/// The official plugin installed under `id`, if any.
pub fn official_plugin(id: &str) -> Option<&'static OfficialPlugin> {
    OFFICIAL_PLUGINS.iter().find(|plugin| plugin.id() == id)
}

/// Whether a one-click install may save this package switched on. A package with
/// code never is: its code runs only after the person has seen what it can reach
/// and chosen **Allow and turn on** (`PluginCommand::AllowCode`), official or not.
pub fn turns_on_at_install(entry: &PluginEntry) -> bool {
    entry.api_version == 1
}

/// Looks up an official plugin for a one-click install, refusing any other ID.
pub fn require_official(id: &str) -> Result<&'static OfficialPlugin, SkillError> {
    official_plugin(id)
        .ok_or_else(|| SkillError("This plugin is not one of Sovra's official plugins.".into()))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::skills::valid_name;

    #[test]
    fn every_official_board_opens_in_the_code_workspace() {
        let boards: Vec<_> = OFFICIAL_PLUGINS
            .iter()
            .flat_map(|plugin| plugin.boards.iter())
            .collect();
        for board in &boards {
            assert!(
                crate::code::device_model(board).is_some(),
                "{board} is not a Code board"
            );
        }
        for wanted in [
            "raspberry-pi",
            "raspberry-pi-pico",
            "beaglebone-black",
            "esp32",
            "arduino",
        ] {
            assert!(boards.contains(&&wanted), "{wanted} has no plugin");
        }
    }

    #[test]
    fn every_official_plugin_is_a_valid_unique_repository() {
        let mut ids = BTreeSet::new();
        for plugin in OFFICIAL_PLUGINS {
            let repository = GitHubRepository::parse(plugin.repository)
                .unwrap_or_else(|error| panic!("{}: {error}", plugin.repository));
            assert_eq!(
                format!("{}/{}", repository.owner, repository.name),
                plugin.repository,
                "write the repository exactly as owner/name"
            );
            assert!(
                ids.insert(plugin.id()),
                "{} is listed twice",
                plugin.repository
            );
            assert_eq!(official_plugin(&plugin.id()), Some(plugin));
        }
    }

    #[test]
    fn official_plugin_copy_is_short_plain_and_complete() {
        for plugin in OFFICIAL_PLUGINS {
            let name = plugin.repository;
            assert!(
                !plugin.title.is_empty() && plugin.title.len() <= 40,
                "{name} title"
            );
            assert!(
                plugin.summary.ends_with('.') && plugin.summary.len() <= 200,
                "{name} summary"
            );
            assert!(
                (2..=5).contains(&plugin.does.len()),
                "{name} lists 2–5 things it does"
            );
            for line in plugin.does {
                assert!(
                    !line.is_empty() && line.len() <= 100 && !line.ends_with('.'),
                    "{line}"
                );
            }
            assert!(
                plugin.needs.ends_with('.') && plugin.needs.len() <= 200,
                "{name} needs"
            );
            assert!(plugin.good_to_know.ends_with('.') && plugin.good_to_know.len() <= 240);
            assert!(
                (1..=4).contains(&plugin.actions.len()),
                "{name} offers 1–4 actions"
            );
            let mut skills = BTreeSet::new();
            for action in plugin.actions {
                assert!(valid_name(action.skill), "{name}: {}", action.skill);
                assert!(skills.insert(action.skill), "{name}: one button per skill");
                assert!(!action.label.is_empty() && action.label.len() <= 24);
                assert!(!action.prompt.is_empty() && action.prompt.len() <= 200);
            }
            if let Some(connection) = plugin.connection {
                assert!(
                    !connection.name.is_empty() && connection.name.len() <= 40,
                    "{name} connection name"
                );
                crate::mcp::check_service_address(connection.address)
                    .unwrap_or_else(|error| panic!("{name} connection address: {error:?}"));
            }
            for jargon in ["agent", "persona", "repository", "CLI", "API", "cluster"] {
                let copy = [
                    plugin.title,
                    plugin.summary,
                    plugin.needs,
                    plugin.good_to_know,
                ]
                .into_iter()
                .chain(plugin.does.iter().copied())
                .chain(
                    plugin
                        .actions
                        .iter()
                        .flat_map(|action| [action.label, action.prompt]),
                );
                for text in copy {
                    assert!(
                        !text.contains(jargon),
                        "{name}: avoid “{jargon}” in “{text}”"
                    );
                }
            }
        }
    }

    #[test]
    fn one_click_never_switches_on_code_without_its_approval() {
        let entry = |api_version| PluginEntry {
            id: OFFICIAL_PLUGINS
                .iter()
                .find(|plugin| plugin.boards.is_empty())
                .expect("the computer pool")
                .id(),
            title: "Computer pool".into(),
            description: String::new(),
            version: "1.0.0".into(),
            api_version,
            package_url: String::new(),
            sha256: String::new(),
        };
        assert!(turns_on_at_install(&entry(1)));
        assert!(!turns_on_at_install(&entry(super::super::CODE_API_VERSION)));
        assert!(!turns_on_at_install(&entry(
            super::super::WORKSPACE_API_VERSION
        )));
    }

    #[test]
    fn only_official_ids_pass_the_one_click_check() {
        let pool = OFFICIAL_PLUGINS
            .iter()
            .find(|plugin| plugin.boards.is_empty())
            .expect("the computer pool");
        assert_eq!(pool.id(), "io.github.sovra-ai.sovra-compute-pool");
        let starter = pool.command(pool.starter());
        assert!(
            starter.starts_with(&skill_command_prefix(&pool.id()))
                && starter.ends_with("set-up-a-computer-pool")
        );
        assert_eq!(require_official(&pool.id()).ok(), Some(pool));
        for other in [
            "io.github.sovra-ai.sovraharness",
            "io.github.someone.sovra-compute-pool",
            "",
        ] {
            assert!(require_official(other).is_err(), "{other}");
        }
    }
}
