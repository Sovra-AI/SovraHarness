//! Plugins Sovra itself publishes and supports. They are listed on the Plugins page
//! with plain words about what they do and install, switched on, with one click.
//!
//! Only these repositories can be installed through `PluginCommand::InstallOfficial`,
//! so the one-click path can never be pointed at an arbitrary address. They are still
//! instruction-only GitHub plugins: nothing in them runs unless the person approves it.
//! One may name the online service its skills work through, so its card can offer
//! **Connect** right after **Install** instead of leaving that under *What's included*.

use super::{
    GitHubRepository, InstalledPlugin, LocalHost, PluginEntry, PluginLibrary, skill_command_prefix,
};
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
        summary: "Build things for your Raspberry Pi or Pico, put them on the board in one step, and keep the board healthy.",
        does: &[
            "Finds your Pi on your home network and signs in without a password",
            "Writes programs for your board's pins, lights and sensors",
            "Copies your project onto the Pi or Pico and starts it for you",
            "Tests pins and parts, and checks temperature, power and free space",
        ],
        needs: "A Raspberry Pi on your home network, or a Pico plugged in with a data cable. Sovra asks before it changes this computer or the board.",
        good_to_know: "Choose your board below. Sovra shows the first steps, asks for the Pi's password once, then opens a place to build your project and put it on the board.",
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
        summary: "Build things for your BeagleBone Black or another BeagleBoard, put them on the board in one step, and keep the board healthy.",
        does: &[
            "Finds your board over a cable or your home network and signs in without a password",
            "Writes programs for the board's pins, lights and sensors",
            "Copies your project onto the board and starts it for you",
            "Checks temperature, memory, free space and anything that has stopped",
        ],
        needs: "A BeagleBone Black or another BeagleBoard, plugged in or on your home network. Sovra asks before it runs anything on the board.",
        good_to_know: "Choose your board below. Sovra shows the first steps, asks for the board's password once (a new board starts with temppwd), then opens a place to build and put your project on the board.",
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
        summary: "Program an ESP32, ESP8266, Arduino or similar small board plugged into this computer, and send your project to it in one step.",
        does: &[
            "Finds the board and installs what you need to program it",
            "Adds the starter software an ESP board needs, when you want it",
            "Writes programs for your board's pins and sends them to the board",
            "Helps when a board will not show up, will not take a project, or keeps restarting",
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
        summary: "Join the computers you already have into one shared computer, and run a large job such as teaching an AI model on all of them at once.",
        does: &[
            "Sets up a pool on this computer and shows you how to add your other computers",
            "Runs a job on whichever computers have room, including their graphics cards",
            "Shares files between the computers and brings the results back to you",
            "Shows what each computer in the pool is doing, and helps when something goes wrong",
        ],
        needs: "Your other computers use Linux. This is not a normal Windows or Mac. They can be at home or on the internet. Sovra asks before it changes a computer.",
        good_to_know: "This is separate from the Training page. Training teaches Sovra's own small models with your group. The pool runs programs you choose on your computers.",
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
        summary: "Run Supabase on your own computer so your app can sign people in, keep files, and do work in the background.",
        does: &[
            "Installs Supabase on this computer and starts it, with everything stored here",
            "Sets up where your app keeps its information, with rules about who can see it",
            "Adds sign-in with email, Google, Apple or GitHub, and a profile for each person",
            "Stores photos and files, does work in the background, and answers questions about your information",
            "Checks it is healthy, keeps backups, and moves it to a computer you own",
        ],
        needs: "Docker is the program on this computer that runs it. Starting downloads Supabase if needed; allow at least 6 GB free. No hosted account is needed.",
        good_to_know: "This is for the service behind an app you are building. Sovra's own memory and knowledge stay as they are and do not use Supabase.",
        actions: &[
            OfficialAction {
                label: "Set it up here",
                skill: "set-up-supabase-locally",
                prompt: "Set up Supabase on this computer so my app can save information and sign people in, and I stay in control.",
            },
            OfficialAction {
                label: "Set up my tables",
                skill: "set-up-my-database",
                prompt: "Set up where my app keeps its information in Supabase. I'll describe the app.",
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
        needs: "A Claude plan from Anthropic. You sign in with Anthropic yourself. Sovra never sees or stores your password.",
        good_to_know: "This runs Anthropic's own coding program on this computer. Sovra's built-in helper stays. Choose between them under More in each Code project.",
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
        needs: "A ChatGPT plan from OpenAI. You sign in with OpenAI yourself. Sovra never sees or stores your password.",
        good_to_know: "This runs OpenAI's own coding program on this computer. Sovra's built-in helper stays. Choose between them under More in each Code project.",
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
        needs: "A Grok plan from xAI. You sign in with xAI yourself. Sovra never sees or stores your password.",
        good_to_know: "This runs xAI's own coding program on this computer. Sovra's built-in helper stays. Choose between them under More in each Code project.",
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
        needs: "An account with one of the AI services OpenCode can use. You connect that service yourself. Sovra never sees or stores your password.",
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
        summary: "Explore daily currency charts, bring in stock history and practise with sample money.",
        does: &[
            "Loads each day's currency rates on its own, with nothing to sign up for",
            "Brings in Yahoo stock history from a spreadsheet file you are allowed to use",
            "Keeps your watchlist, notes and practice orders on this computer and a linked phone",
        ],
        needs: "You need the internet for currency rates. Leave this computer on to open the same page from a linked phone.",
        good_to_know: "The helpers that load currency rates and stock history come with it. Rates are once-a-day guides, not live prices. Practice orders stay here and never go to a real broker.",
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

    /// Only a matching GitHub pin identifies the repository. A catalog can use
    /// the same ID, and distinct repository names can normalize to one ID.
    pub fn installed_in<'a>(
        &self,
        library: &'a PluginLibrary,
    ) -> Result<Option<&'a InstalledPlugin>, SkillError> {
        let id = self.id();
        let Some(item) = library.installed.iter().find(|item| item.entry.id == id) else {
            return Ok(None);
        };
        if item
            .official()
            .is_some_and(|plugin| plugin.repository == self.repository)
        {
            return Ok(Some(item));
        }
        Err(SkillError(format!(
            "Another plugin uses the same identifier as {}. Open Plugins and check Your plugins before continuing.",
            self.title
        )))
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

impl InstalledPlugin {
    /// Verify the saved repository before presenting an installation as made by Sovra.
    pub fn official(&self) -> Option<&'static OfficialPlugin> {
        let pin = self.github.as_ref()?;
        pin.validate(self).ok()?;
        let plugin = official_plugin(&self.entry.id)?;
        let expected = plugin.github();
        (pin.repository.owner.eq_ignore_ascii_case(&expected.owner)
            && pin.repository.name.eq_ignore_ascii_case(&expected.name))
        .then_some(plugin)
    }
}

/// The official definition for an ID. Use `InstalledPlugin::official` to check a saved item.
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
                plugin.summary.ends_with('.')
                    && plugin.summary.len() <= 200
                    && plugin.summary.chars().filter(|c| *c == '.').count() == 1,
                "{name} summary is one sentence"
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
            let copy = [
                ("title", plugin.title),
                ("summary", plugin.summary),
                ("needs", plugin.needs),
                ("good to know", plugin.good_to_know),
            ]
            .into_iter()
            .chain(
                plugin
                    .does
                    .iter()
                    .copied()
                    .map(|line| ("what it does", line)),
            )
            .chain(
                plugin
                    .actions
                    .iter()
                    .flat_map(|action| [("button", action.label), ("chat request", action.prompt)]),
            );
            for (field, text) in copy {
                assert_plain_words(name, field, text);
                if field == "summary" {
                    assert_no_docker_or_database(name, field, text);
                }
                if field == "needs" || field == "good to know" {
                    assert_docker_is_explained(name, field, text);
                }
                assert_linux_is_explained(name, field, text);
            }
        }
    }

    #[test]
    fn official_plugin_copy_is_short_plain_and_complete_in_the_guides() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        for relative in ["README.md", "docs/plugins.md"] {
            let path = root.join(relative);
            let source = std::fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
            assert_guide_plugin_table(relative, &source);
        }
        let voice = root.join("crates/sovra-ui/src/voice_view.rs");
        let source = std::fs::read_to_string(&voice)
            .unwrap_or_else(|error| panic!("read {}: {error}", voice.display()));
        let sentence = voice_preinstall_sentence(&source);
        assert_plain_words("Voice", "before it is added", &sentence);
        assert_no_docker_or_database("Voice", "before it is added", &sentence);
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

    /// Words a person should not have to know to understand a plugin card or guide row.
    const BANNED_WORDS: &[&str] = &[
        "deploy",
        "micropython",
        "mcp",
        "ssh",
        "cli",
        "api",
        "repository",
        "cluster",
        "agent",
        "persona",
        "claude code",
        "grok build",
        " a key",
        "scripts",
        "sealed box",
    ];

    fn assert_plain_words(owner: &str, field: &str, text: &str) {
        let lower = text.to_lowercase();
        for term in BANNED_WORDS {
            assert!(
                !lower.contains(term),
                "{owner} {field} contains “{term}”: {text}"
            );
        }
    }

    fn assert_no_docker_or_database(owner: &str, field: &str, text: &str) {
        let lower = text.to_lowercase();
        for term in ["docker", "database"] {
            assert!(
                !lower.contains(term),
                "{owner} {field} contains “{term}”: {text}"
            );
        }
    }

    fn assert_docker_is_explained(owner: &str, field: &str, text: &str) {
        for sentence in sentences(text) {
            let lower = sentence.to_lowercase();
            if lower.contains("docker") {
                assert!(
                    lower.contains("program on this computer"),
                    "{owner} {field} mentions Docker without saying it is a program on this computer: {sentence}"
                );
            }
        }
    }

    fn assert_linux_is_explained(owner: &str, field: &str, text: &str) {
        let lower = text.to_lowercase();
        if lower.contains("linux") {
            assert!(
                lower.contains("not a normal windows or mac"),
                "{owner} {field} mentions Linux without saying this is not a normal Windows or Mac: {text}"
            );
        }
    }

    fn sentences(text: &str) -> Vec<String> {
        let mut sentences = Vec::new();
        let mut current = String::new();
        for character in text.chars() {
            current.push(character);
            if matches!(character, '.' | '!' | '?') {
                let sentence = current.trim().to_string();
                if !sentence.is_empty() {
                    sentences.push(sentence);
                }
                current.clear();
            }
        }
        let tail = current.trim().to_string();
        if !tail.is_empty() {
            sentences.push(tail);
        }
        sentences
    }

    fn visible_cell(cell: &str) -> String {
        let mut out = String::new();
        let mut rest = cell;
        while let Some(start) = rest.find('[') {
            out.push_str(&rest[..start]);
            let after = &rest[start + 1..];
            if let Some(text_end) = after.find("](")
                && !after[..text_end].contains('\n')
                && let Some(url_end) = after[text_end + 2..].find(')')
            {
                out.push_str(&after[..text_end]);
                rest = &after[text_end + 2 + url_end + 1..];
                continue;
            }
            out.push('[');
            rest = &rest[start + 1..];
        }
        out.push_str(rest);
        out.replace(['*', '`'], "")
    }

    fn markdown_tables(source: &str) -> Vec<Vec<Vec<String>>> {
        let mut tables = Vec::new();
        let mut current = Vec::new();
        for line in source.lines() {
            let trimmed = line.trim();
            if let Some(cells) = table_row(trimmed) {
                current.push(cells);
            } else if !current.is_empty() {
                tables.push(std::mem::take(&mut current));
            }
        }
        if !current.is_empty() {
            tables.push(current);
        }
        tables
    }

    fn table_row(line: &str) -> Option<Vec<String>> {
        if !line.starts_with('|') {
            return None;
        }
        let cells: Vec<String> = line
            .trim_matches('|')
            .split('|')
            .map(|cell| cell.trim().to_string())
            .collect();
        let separator = cells.iter().all(|cell| {
            !cell.is_empty()
                && cell
                    .chars()
                    .all(|character| matches!(character, '-' | ':' | ' '))
        });
        (!separator).then_some(cells)
    }

    fn assert_guide_plugin_table(file: &str, source: &str) {
        let titles: Vec<&str> = OFFICIAL_PLUGINS
            .iter()
            .map(|plugin| plugin.title)
            .chain(std::iter::once("Voice"))
            .collect();
        let mut found = BTreeSet::new();
        let mut tables = 0;
        for table in markdown_tables(source) {
            let names: Vec<String> = table
                .iter()
                .filter_map(|row| row.first())
                .map(|cell| visible_cell(cell).trim().to_string())
                .filter(|name| titles.contains(&name.as_str()))
                .collect();
            if names.is_empty() {
                continue;
            }
            let computer_pool = names.iter().any(|name| *name == "Computer pool");
            tables += 1;
            for row in &table {
                for cell in row {
                    assert_plain_words(file, "table", cell);
                    let shown = visible_cell(cell);
                    assert_plain_words(file, "table", &shown);
                    assert_no_docker_or_database(file, "table", &shown);
                    assert_docker_is_explained(file, "table", &shown);
                    if computer_pool {
                        assert_linux_is_explained(file, "table", &shown);
                    }
                }
            }
            for name in names {
                assert!(
                    found.insert(name.clone()),
                    "{file} lists {name} more than once"
                );
            }
        }
        assert!(tables > 0, "{file} has no plugin table");
        for title in titles {
            assert!(
                found.contains(title),
                "{file} plugin table is missing {title}"
            );
        }
    }

    /// The sentence on the Voice card before the person adds Voice.
    fn voice_preinstall_sentence(source: &str) -> String {
        let marker = "} else if !state.installed {";
        let at = source
            .find(marker)
            .expect("Voice shows a sentence before it is added");
        let rest = &source[at + marker.len()..];
        let start = rest
            .find('"')
            .expect("the pre-install sentence is a string");
        let bytes = rest.as_bytes();
        let mut end = start + 1;
        while end < bytes.len() {
            if bytes[end] == b'\\' {
                end += 2;
                continue;
            }
            if bytes[end] == b'"' {
                break;
            }
            end += 1;
        }
        assert!(end < bytes.len(), "the pre-install sentence is unfinished");
        rest[start + 1..end].to_string()
    }
}
