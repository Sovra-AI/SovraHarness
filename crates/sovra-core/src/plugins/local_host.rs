//! Whether a local service may be called ready.
//!
//! A saved "Connected" flag is not a fresh check. The program the service runs
//! inside (Docker, for Supabase) and the service itself are asked separately.
//! The same decision covers every official service that names a host, and it
//! never starts a host for a service the person has not already asked for.

use super::{OFFICIAL_PLUGINS, OfficialConnection};
use crate::mcp::check_service_address;
use serde::{Deserialize, Serialize};

/// The program a local service runs inside, in the words the person uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalHost {
    /// "Docker".
    pub name: &'static str,
    /// What they get once it is up: "the database on this computer".
    pub runs: &'static str,
}

/// What a probe found about that program. Tests pass this in; nothing here
/// starts a process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostProbe {
    /// The program is not on this computer.
    Missing,
    /// Installed, and not running. `can_start` is true when Sovra can start it
    /// without the person opening it.
    Stopped { can_start: bool },
    /// The program is running.
    Running,
}

/// Whether the local service answered a fresh check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceProbe {
    /// Nothing answered at its address.
    Silent,
    /// It answered.
    Answering,
}

/// What to do next. At most one of these asks the person to do something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalStep {
    /// Start the installed host, then continue. No extra choice.
    StartHost,
    /// The host is up. Bring the service up, then check again. No extra choice.
    StartService,
    /// The program is not installed. The label is the one button.
    AskInstall { label: String },
    /// The person has to open the program. The label is the one button.
    AskStart { label: String },
    /// Both checks passed.
    Ready,
}

/// The words for the card, and whether the service may be called ready.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalReadiness {
    pub step: LocalStep,
    pub words: String,
    /// True only when the host is running and the service just answered.
    pub ready: bool,
}

/// A fresh check for one saved local address. Not stored as the connection's
/// phase: the phase can still say Connected from an earlier run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalServiceReport {
    pub address: String,
    pub host: HostProbe,
    pub service: ServiceProbe,
}

/// Why a bring-up is happening.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartIntent {
    /// A service the person already asked for is being brought back.
    /// Start the host only when Sovra can do that on its own.
    Automatic,
    /// The person pressed the one button that starts an installed host.
    Person,
}

/// What the runtime may do. `Leave` is the only outcome when they have not
/// asked for the service: the host stays untouched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostBringUp {
    Leave,
    /// Start the installed host, then check again. Do not ask first.
    Start,
    /// One named action. Do not start or install yet.
    Wait {
        label: String,
        install: bool,
    },
    /// The host is running. Ask the service, and connect only if it answers.
    CheckService,
}

/// Turns three facts from the operating system into a [`HostProbe`].
/// `answers` means the program's own check succeeded (for Docker, `docker info`).
pub fn classify_host(binary_found: bool, answers: bool, can_launch: bool) -> HostProbe {
    if answers {
        HostProbe::Running
    } else if !binary_found && !can_launch {
        HostProbe::Missing
    } else {
        HostProbe::Stopped {
            can_start: can_launch,
        }
    }
}

/// The next step from a host probe and a service probe.
/// A service that claims to be answering does not count while its host is down.
pub fn local_readiness(
    host: &LocalHost,
    host_probe: HostProbe,
    service: ServiceProbe,
) -> LocalReadiness {
    let runs = host.runs;
    let name = host.name;
    match host_probe {
        HostProbe::Missing => LocalReadiness {
            step: LocalStep::AskInstall {
                label: format!("Install {name}"),
            },
            words: format!("{name} is not installed. Install {name} so {runs} can start."),
            ready: false,
        },
        HostProbe::Stopped { can_start: true } => LocalReadiness {
            step: LocalStep::StartHost,
            words: format!("{name} has to start. Starting {name}, then {runs}."),
            ready: false,
        },
        HostProbe::Stopped { can_start: false } => LocalReadiness {
            step: LocalStep::AskStart {
                label: format!("Start {name}"),
            },
            words: format!("{name} has to start before {runs} can run."),
            ready: false,
        },
        HostProbe::Running => match service {
            ServiceProbe::Silent => LocalReadiness {
                step: LocalStep::StartService,
                words: format!(
                    "{name} is running. {} is not answering yet.",
                    sentence(runs)
                ),
                ready: false,
            },
            ServiceProbe::Answering => LocalReadiness {
                step: LocalStep::Ready,
                words: format!("{} is running.", sentence(runs)),
                ready: true,
            },
        },
    }
}

/// What to do with the host before the service is checked.
/// `asked` is false until the person has added that service. A host is never
/// started for a service they have not asked for.
pub fn bring_up(
    host: &LocalHost,
    asked: bool,
    probe: HostProbe,
    intent: StartIntent,
) -> HostBringUp {
    if !asked {
        return HostBringUp::Leave;
    }
    match (probe, intent) {
        (HostProbe::Running, _) => HostBringUp::CheckService,
        (HostProbe::Missing, _) => HostBringUp::Wait {
            label: format!("Install {}", host.name),
            install: true,
        },
        // An installed host that Sovra can start needs no extra choice. Pressing
        // Start is that choice when the computer needs the person to open it,
        // so that press starts it without a second question.
        (HostProbe::Stopped { can_start: true }, _)
        | (HostProbe::Stopped { can_start: false }, StartIntent::Person) => HostBringUp::Start,
        (HostProbe::Stopped { can_start: false }, StartIntent::Automatic) => HostBringUp::Wait {
            label: format!("Start {}", host.name),
            install: false,
        },
    }
}

fn sentence(text: &str) -> String {
    let mut letters = text.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().collect::<String>() + letters.as_str(),
        None => String::new(),
    }
}

/// The official connection at `address`, when that service names a host program.
pub fn official_local_host(address: &str) -> Option<(OfficialConnection, LocalHost)> {
    let checked = check_service_address(address).ok()?;
    OFFICIAL_PLUGINS.iter().find_map(|plugin| {
        let connection = plugin.connection?;
        let host = connection.host?;
        let same =
            check_service_address(connection.address).is_ok_and(|known| known.url == checked.url);
        same.then_some((connection, host))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn docker() -> LocalHost {
        LocalHost {
            name: "Docker",
            runs: "the database on this computer",
        }
    }

    fn podman() -> LocalHost {
        LocalHost {
            name: "Podman",
            runs: "the notes service on this computer",
        }
    }

    fn plain(text: &str) {
        for word in ["daemon", "container", "CLI", "MCP", "JSON"] {
            assert!(
                !text
                    .to_ascii_lowercase()
                    .contains(&word.to_ascii_lowercase()),
                "{text}"
            );
        }
    }

    #[test]
    fn each_start_state_names_the_next_step_for_any_host() {
        // Supabase's host and a second host go through the same decision.
        for host in [docker(), podman()] {
            let missing = local_readiness(&host, HostProbe::Missing, ServiceProbe::Answering);
            assert!(!missing.ready);
            assert_eq!(
                missing.step,
                LocalStep::AskInstall {
                    label: format!("Install {}", host.name),
                }
            );
            assert!(missing.words.contains("is not installed"));
            assert!(missing.words.contains(host.name));
            plain(&missing.words);
            assert_eq!(
                bring_up(&host, true, HostProbe::Missing, StartIntent::Automatic),
                HostBringUp::Wait {
                    label: format!("Install {}", host.name),
                    install: true,
                }
            );

            let stopped = local_readiness(
                &host,
                HostProbe::Stopped { can_start: true },
                ServiceProbe::Silent,
            );
            assert!(!stopped.ready);
            assert_eq!(stopped.step, LocalStep::StartHost);
            assert!(stopped.words.contains(&format!("Starting {}", host.name)));
            plain(&stopped.words);
            assert_eq!(
                bring_up(
                    &host,
                    true,
                    HostProbe::Stopped { can_start: true },
                    StartIntent::Automatic
                ),
                HostBringUp::Start
            );

            let needs_person = local_readiness(
                &host,
                HostProbe::Stopped { can_start: false },
                ServiceProbe::Answering,
            );
            assert!(!needs_person.ready, "a down host is not ready");
            assert_eq!(
                needs_person.step,
                LocalStep::AskStart {
                    label: format!("Start {}", host.name),
                }
            );
            assert!(needs_person.words.contains("has to start"));
            plain(&needs_person.words);
            assert_eq!(
                bring_up(
                    &host,
                    true,
                    HostProbe::Stopped { can_start: false },
                    StartIntent::Automatic
                ),
                HostBringUp::Wait {
                    label: format!("Start {}", host.name),
                    install: false,
                }
            );
            // The one button is the choice. Pressing it starts without asking again.
            assert_eq!(
                bring_up(
                    &host,
                    true,
                    HostProbe::Stopped { can_start: false },
                    StartIntent::Person
                ),
                HostBringUp::Start
            );

            let silent = local_readiness(&host, HostProbe::Running, ServiceProbe::Silent);
            assert!(!silent.ready);
            assert_eq!(silent.step, LocalStep::StartService);
            assert!(silent.words.contains("not answering yet"));
            plain(&silent.words);
            assert_eq!(
                bring_up(&host, true, HostProbe::Running, StartIntent::Automatic),
                HostBringUp::CheckService
            );

            let ready = local_readiness(&host, HostProbe::Running, ServiceProbe::Answering);
            assert!(ready.ready);
            assert_eq!(ready.step, LocalStep::Ready);
            assert!(ready.words.ends_with("is running."));
            plain(&ready.words);

            // Not asked for: the host is left alone in every probe state.
            for probe in [
                HostProbe::Missing,
                HostProbe::Stopped { can_start: true },
                HostProbe::Stopped { can_start: false },
                HostProbe::Running,
            ] {
                assert_eq!(
                    bring_up(&host, false, probe, StartIntent::Automatic),
                    HostBringUp::Leave,
                    "{probe:?}"
                );
            }
        }
    }

    #[test]
    fn classify_host_is_the_three_states() {
        assert_eq!(classify_host(false, false, false), HostProbe::Missing);
        assert_eq!(
            classify_host(true, false, true),
            HostProbe::Stopped { can_start: true }
        );
        assert_eq!(
            classify_host(false, false, true),
            HostProbe::Stopped { can_start: true },
            "an installed app can be started before its command is on the path"
        );
        assert_eq!(
            classify_host(true, false, false),
            HostProbe::Stopped { can_start: false }
        );
        assert_eq!(classify_host(true, true, true), HostProbe::Running);
    }

    #[test]
    fn supabase_names_docker_at_its_loopback_address() {
        let (connection, host) =
            official_local_host("http://127.0.0.1:54321/mcp").expect("supabase");
        assert_eq!(connection.name, "Supabase");
        assert_eq!(host.name, "Docker");
        assert_eq!(host.runs, "the database on this computer");
        let checked = check_service_address(connection.address).expect("address");
        assert_eq!(checked.url, connection.address);
    }
}
