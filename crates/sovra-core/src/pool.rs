//! Computer-pool cards on a chat reply.
//!
//! Setup, the computers in the pool, and a job each become one native card.
//! A helper reports a reading as [`PoolActivity`] (the `show_pool_card` action
//! reads it from the helper's request); [`pool_card`] turns it into the words the
//! card shows. Anything that looks like the pool's join secret (a word holding
//! `da1.`) is dropped from every line, so a careless helper cannot put it on a
//! card or in the saved conversation.

/// Every pool join secret contains this; see the plugin's `dist-alloc token`.
const JOIN_SECRET_MARK: &str = "da1.";

/// The helper action that puts a pool card on the reply.
pub const SHOW_POOL_CARD_TOOL_NAME: &str = "show_pool_card";

/// One reading of the pool, as the helper reported it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(tag = "card", rename_all = "snake_case")]
pub enum PoolActivity {
    Setup(SetupActivity),
    /// Adding a computer and checking on the pool both use this reading.
    Computers(ComputersActivity),
    Job(JobActivity),
}

/// How far setup has got. There is deliberately no field for the join secret.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct SetupActivity {
    pub install: PoolStepState,
    pub start: PoolStepState,
    pub join_this_computer: PoolStepState,
}

/// Waiting, working, or done for one setup step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PoolStepState {
    Waiting,
    Working,
    Done,
}

impl PoolStepState {
    fn label(self) -> &'static str {
        match self {
            Self::Waiting => "Waiting",
            Self::Working => "Working",
            Self::Done => "Done",
        }
    }
}

/// The computers the pool knows about.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct ComputersActivity {
    #[serde(default)]
    pub computers: Vec<PoolComputer>,
}

/// One computer. `reachable` is false when it has stopped responding.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct PoolComputer {
    pub name: String,
    /// Processor count offered to the pool.
    #[serde(default)]
    pub processors: u32,
    /// Amount of memory in plain words, such as "64 GB".
    #[serde(default)]
    pub memory: String,
    #[serde(default)]
    pub graphics_cards: Vec<String>,
    /// What it is working on. Ignored when the computer cannot be reached.
    #[serde(default)]
    pub busy_with: String,
    pub reachable: bool,
}

/// A job handed to the pool.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct JobActivity {
    pub program: String,
    #[serde(default)]
    pub placements: Vec<JobPlacement>,
    pub phase: JobPhase,
    /// How far the job has got, from 0 to 100. Shown only while it is running.
    #[serde(default)]
    pub progress_percent: u8,
    /// Files brought back. Shown only after the job finishes.
    #[serde(default)]
    pub result_files: Vec<String>,
    /// The computer the work moved to, when it moved.
    #[serde(default)]
    pub moved_to: String,
}

/// Where one part of a job was placed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct JobPlacement {
    pub computer: String,
    #[serde(default)]
    pub graphics_cards: Vec<String>,
}

/// Whether a job is waiting, running, finished, failed, or moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobPhase {
    Waiting,
    Running,
    Finished,
    Failed,
    Moved,
}

impl JobPhase {
    fn label(self) -> &'static str {
        match self {
            Self::Waiting => "Waiting",
            Self::Running => "Running",
            Self::Finished => "Finished",
            Self::Failed => "Failed",
            Self::Moved => "Moved to another computer",
        }
    }
}

/// The card saved on a reply. It has no field for the join secret.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "card", rename_all = "snake_case")]
pub enum PoolCard {
    Setup {
        steps: Vec<SetupLine>,
        action: String,
    },
    Computers {
        computers: Vec<ComputerLine>,
        action: String,
    },
    Job {
        program: String,
        placements: Vec<PlacementLine>,
        state: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        progress: Option<u8>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        results: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        moved_to: Option<String>,
        action: String,
    },
}

/// One setup step, in the words the card shows.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SetupLine {
    pub label: String,
    pub state: String,
}

impl SetupLine {
    fn sentence(&self) -> String {
        format!("{} · {}", self.label, self.state)
    }
}

/// One computer, in the words the card shows.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ComputerLine {
    pub name: String,
    pub reach: String,
    pub processors: String,
    pub memory: String,
    pub graphics: String,
    /// Absent when the computer is lost, so the card does not call it busy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busy: Option<String>,
}

impl ComputerLine {
    fn sentence(&self) -> String {
        let mut parts = vec![
            self.name.clone(),
            self.reach.clone(),
            self.processors.clone(),
            self.memory.clone(),
            self.graphics.clone(),
        ];
        if let Some(busy) = &self.busy {
            parts.push(busy.clone());
        }
        parts.join(" · ")
    }
}

/// One placement, in the words the card shows.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PlacementLine {
    pub computer: String,
    pub graphics: String,
}

impl PlacementLine {
    fn sentence(&self) -> String {
        format!("Placed on {} · {}", self.computer, self.graphics)
    }
}

impl PoolCard {
    /// Whether two cards are the same kind, so a newer reading replaces it.
    pub fn same_kind(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }

    /// The button's words. Pressing it sends this text.
    pub fn action(&self) -> &str {
        match self {
            Self::Setup { action, .. }
            | Self::Computers { action, .. }
            | Self::Job { action, .. } => action,
        }
    }

    /// Percent complete while a job is running.
    pub fn progress_percent(&self) -> Option<u8> {
        match self {
            Self::Job { progress, .. } => *progress,
            Self::Setup { .. } | Self::Computers { .. } => None,
        }
    }

    /// Every line of text the card shows, title first. The button is separate.
    pub fn facts(&self) -> Vec<String> {
        match self {
            Self::Setup { steps, .. } => {
                let mut lines = vec!["Setting up your computer pool".to_owned()];
                lines.extend(steps.iter().map(SetupLine::sentence));
                lines
            }
            Self::Computers { computers, .. } => {
                let mut lines = vec!["Computers in your pool".to_owned()];
                if computers.is_empty() {
                    lines.push("No computers have joined yet.".to_owned());
                } else {
                    lines.extend(computers.iter().map(ComputerLine::sentence));
                }
                lines
            }
            Self::Job {
                program,
                placements,
                state,
                progress,
                results,
                moved_to,
                ..
            } => {
                let mut lines = vec!["Job on your pool".to_owned(), format!("Program {program}")];
                if placements.is_empty() {
                    lines.push("Not placed on a computer yet.".to_owned());
                } else {
                    lines.extend(placements.iter().map(PlacementLine::sentence));
                }
                lines.push(state.clone());
                if let Some(percent) = progress {
                    lines.push(format!("Progress {percent}%"));
                }
                if !results.is_empty() {
                    lines.push(format!("Brought back {}", join_and(results)));
                }
                if let Some(computer) = moved_to {
                    lines.push(format!("Now on {computer}"));
                }
                lines
            }
        }
    }

    /// Title, lines, and the button, for checks that the words stay plain.
    pub fn visible_copy(&self) -> Vec<String> {
        let mut lines = self.facts();
        lines.push(self.action().to_owned());
        lines
    }
}

/// Turns one activity reading into the card. Join-secret words are dropped.
pub fn pool_card(activity: &PoolActivity) -> PoolCard {
    match activity {
        PoolActivity::Setup(setup) => PoolCard::Setup {
            steps: vec![
                SetupLine {
                    label: "Install the program".to_owned(),
                    state: setup.install.label().to_owned(),
                },
                SetupLine {
                    label: "Start the pool".to_owned(),
                    state: setup.start.label().to_owned(),
                },
                SetupLine {
                    label: "This computer joins".to_owned(),
                    state: setup.join_this_computer.label().to_owned(),
                },
            ],
            action: "Add another computer".to_owned(),
        },
        PoolActivity::Computers(report) => PoolCard::Computers {
            computers: report.computers.iter().map(computer_line).collect(),
            action: "Run a job".to_owned(),
        },
        PoolActivity::Job(job) => job_card(job),
    }
}

fn computer_line(computer: &PoolComputer) -> ComputerLine {
    let busy = if computer.reachable {
        Some(if computer.busy_with.trim().is_empty() {
            "Not busy".to_owned()
        } else {
            format!("Busy with {}", shown(&computer.busy_with))
        })
    } else {
        None
    };
    ComputerLine {
        name: shown(&computer.name),
        reach: if computer.reachable {
            "Can be reached"
        } else {
            "Lost"
        }
        .to_owned(),
        processors: processors(computer.processors),
        memory: format!("{} of memory", shown(&computer.memory)),
        graphics: graphics_phrase(&computer.graphics_cards),
        busy,
    }
}

fn job_card(job: &JobActivity) -> PoolCard {
    let program = {
        let name = shown(&job.program);
        if name.is_empty() {
            "Unnamed program".to_owned()
        } else {
            name
        }
    };
    let placements = job
        .placements
        .iter()
        .map(|placement| PlacementLine {
            computer: shown(&placement.computer),
            graphics: graphics_phrase(&placement.graphics_cards),
        })
        .collect();
    let progress = if job.phase == JobPhase::Running {
        Some(job.progress_percent.min(100))
    } else {
        None
    };
    let results = if job.phase == JobPhase::Finished {
        job.result_files
            .iter()
            .map(|file| shown(file))
            .filter(|file| !file.is_empty())
            .collect()
    } else {
        Vec::new()
    };
    let moved_to = if job.phase == JobPhase::Moved {
        let name = shown(&job.moved_to);
        if name.is_empty() { None } else { Some(name) }
    } else {
        None
    };
    PoolCard::Job {
        program,
        placements,
        state: job.phase.label().to_owned(),
        progress,
        results,
        moved_to,
        action: "Check on the pool".to_owned(),
    }
}

fn processors(count: u32) -> String {
    if count == 1 {
        "1 processor".to_owned()
    } else {
        format!("{count} processors")
    }
}

fn graphics_phrase(cards: &[String]) -> String {
    let names: Vec<String> = cards
        .iter()
        .map(|card| shown(card))
        .filter(|card| !card.is_empty())
        .collect();
    if names.is_empty() {
        "No graphics card".to_owned()
    } else {
        join_and(&names)
    }
}

fn join_and(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [first, second] => format!("{first} and {second}"),
        _ => {
            let last = items.len() - 1;
            format!("{}, and {}", items[..last].join(", "), items[last])
        }
    }
}

/// Text as the card shows it: trimmed, with any join-secret word left out.
fn shown(text: &str) -> String {
    text.split_whitespace()
        .filter(|word| !word.contains(JOIN_SECRET_MARK))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AgUiWidget, ChatThread, Event, MessageRole, WorkspaceState};

    const SECRET: &str = "da1.f1a9c0.JOIN-SECRET-9f3e";
    const STALE_WORK: &str = "rendering a wedding video";

    fn assistant(state: &WorkspaceState) -> &crate::ChatMessage {
        state
            .messages
            .iter()
            .rev()
            .find(|message| message.role == MessageRole::Assistant)
            .expect("reply")
    }

    fn pool_widget(message: &crate::ChatMessage, kind: fn(&PoolCard) -> bool) -> &PoolCard {
        message
            .widgets
            .iter()
            .find_map(|widget| match widget {
                AgUiWidget::Pool(card) if kind(card) => Some(card),
                _ => None,
            })
            .expect("pool card on the reply")
    }

    fn computers() -> PoolActivity {
        PoolActivity::Computers(ComputersActivity {
            computers: vec![
                PoolComputer {
                    name: "Desk".into(),
                    processors: 16,
                    memory: "64 GB".into(),
                    graphics_cards: vec!["RTX 2080 Ti".into()],
                    busy_with: "train.py".into(),
                    reachable: true,
                },
                PoolComputer {
                    name: "Spare laptop".into(),
                    processors: 8,
                    memory: "16 GB".into(),
                    graphics_cards: vec![],
                    busy_with: STALE_WORK.into(),
                    reachable: false,
                },
            ],
        })
    }

    fn job(phase: JobPhase, progress: u8, files: &[&str], moved_to: &str) -> PoolActivity {
        PoolActivity::Job(JobActivity {
            program: "train.py".into(),
            placements: vec![
                JobPlacement {
                    computer: "Desk".into(),
                    graphics_cards: vec!["RTX 2080 Ti".into()],
                },
                JobPlacement {
                    computer: "Game box".into(),
                    graphics_cards: vec!["RTX 4090".into()],
                },
            ],
            phase,
            progress_percent: progress,
            result_files: files.iter().map(|file| (*file).to_owned()).collect(),
            moved_to: moved_to.into(),
        })
    }

    /// What the reducer does when the `show_pool_card` action reports a reading.
    fn place_pool_activity(state: &mut WorkspaceState, activity: &PoolActivity) {
        let session_id = state.session_id.clone();
        state.apply_event(&Event::AgUiSurface {
            session_id,
            widget: AgUiWidget::Pool(pool_card(activity)),
        });
    }

    fn assert_plain(text: &str) {
        for word in ["agent", "persona", "repository", "cli", "api", "cluster"] {
            let hit = text
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|part| part.eq_ignore_ascii_case(word));
            assert!(!hit, "{text} contains {word}");
        }
    }

    #[test]
    fn pool_activity_places_cards_on_the_reply_without_the_join_secret() {
        let mut state = WorkspaceState::new(0);
        state.submit_prompt("Set up a computer pool on this computer");
        let session = state.session_id.clone();
        state.apply_event(&Event::AgentChunk {
            session_id: session,
            text: "The pool is up.".into(),
        });

        let setup = PoolActivity::Setup(SetupActivity {
            install: PoolStepState::Done,
            start: PoolStepState::Working,
            join_this_computer: PoolStepState::Waiting,
        });
        place_pool_activity(&mut state, &setup);
        let reply = assistant(&state);
        assert!(reply.text.contains("The pool is up"));
        let card = pool_widget(reply, |card| matches!(card, PoolCard::Setup { .. }));
        assert_eq!(card, &pool_card(&setup));
        let PoolCard::Setup { steps, action } = card else {
            panic!("setup card");
        };
        assert_eq!(steps[0].label, "Install the program");
        assert_eq!(steps[0].state, "Done");
        assert_eq!(steps[1].label, "Start the pool");
        assert_eq!(steps[1].state, "Working");
        assert_eq!(steps[2].label, "This computer joins");
        assert_eq!(steps[2].state, "Waiting");
        assert_eq!(action, "Add another computer");

        let mut computers = computers();
        if let PoolActivity::Computers(report) = &mut computers {
            // A careless helper pastes the secret into a name and the work.
            report.computers[0].name = format!("Desk {SECRET}");
            report.computers[0].busy_with = format!("train.py --token {SECRET}");
        }
        place_pool_activity(&mut state, &computers);
        let card = pool_widget(assistant(&state), |card| {
            matches!(card, PoolCard::Computers { .. })
        });
        assert_eq!(card, &pool_card(&computers));
        let PoolCard::Computers {
            computers: lines, ..
        } = card
        else {
            panic!("computers card");
        };
        assert_eq!(lines[0].name, "Desk");
        assert_eq!(lines[0].reach, "Can be reached");
        assert_eq!(lines[0].processors, "16 processors");
        assert_eq!(lines[0].memory, "64 GB of memory");
        assert_eq!(lines[0].graphics, "RTX 2080 Ti");
        assert_eq!(lines[0].busy.as_deref(), Some("Busy with train.py --token"));
        assert_eq!(lines[1].name, "Spare laptop");
        assert_eq!(lines[1].reach, "Lost");
        assert_eq!(lines[1].processors, "8 processors");
        assert_eq!(lines[1].memory, "16 GB of memory");
        assert_eq!(lines[1].graphics, "No graphics card");
        assert_eq!(lines[1].busy, None);
        let lost = lines[1].sentence();
        assert!(!lost.to_ascii_lowercase().contains("busy"));
        assert!(!lost.contains(STALE_WORK));

        let running = job(JobPhase::Running, 40, &["model.pt"], "");
        place_pool_activity(&mut state, &running);
        let card = pool_widget(assistant(&state), |card| {
            matches!(card, PoolCard::Job { .. })
        });
        assert_eq!(card, &pool_card(&running));
        let PoolCard::Job {
            program,
            placements,
            state: phase,
            progress,
            results,
            ..
        } = card
        else {
            panic!("job card");
        };
        assert_eq!(program, "train.py");
        assert_eq!(placements[0].computer, "Desk");
        assert_eq!(placements[0].graphics, "RTX 2080 Ti");
        assert_eq!(placements[1].computer, "Game box");
        assert_eq!(placements[1].graphics, "RTX 4090");
        assert_eq!(phase, "Running");
        assert_eq!(*progress, Some(40));
        assert_eq!(results.as_slice(), &[] as &[String]);

        let finished = job(JobPhase::Finished, 40, &["model.pt", "metrics.json"], "");
        place_pool_activity(&mut state, &finished);
        let reply = assistant(&state);
        let jobs: Vec<_> = reply
            .widgets
            .iter()
            .filter(|widget| matches!(widget, AgUiWidget::Pool(PoolCard::Job { .. })))
            .collect();
        assert_eq!(jobs.len(), 1, "a newer reading replaces the job card");
        let card = pool_widget(reply, |card| matches!(card, PoolCard::Job { .. }));
        assert_eq!(card, &pool_card(&finished));
        let PoolCard::Job {
            state: phase,
            progress,
            results,
            ..
        } = card
        else {
            panic!("finished job");
        };
        assert_eq!(phase, "Finished");
        assert_eq!(*progress, None);
        assert_eq!(
            results.as_slice(),
            ["model.pt".to_owned(), "metrics.json".to_owned()]
        );
        let facts = card.facts().join("\n");
        assert!(facts.contains("Brought back model.pt and metrics.json"));
        assert!(!facts.contains("Progress"));

        for card in [pool_card(&setup), pool_card(&computers), card.clone()] {
            for line in card.visible_copy() {
                assert_plain(&line);
                assert!(!line.contains(SECRET));
            }
        }

        let thread = state
            .threads
            .iter()
            .find(|thread| thread.id == state.session_id)
            .expect("saved conversation")
            .clone();
        let saved = serde_json::to_string(&thread).expect("conversation serializes");
        assert!(!saved.contains(SECRET));
        assert!(!saved.contains(STALE_WORK));
        let restored: ChatThread = serde_json::from_str(&saved).expect("conversation reads back");
        assert_eq!(restored.messages, thread.messages);
        let reply_json = serde_json::to_string(assistant(&state)).expect("reply serializes");
        assert!(!reply_json.contains(SECRET));
    }

    #[test]
    fn a_job_card_names_waiting_failed_and_moved() {
        let waiting = pool_card(&job(JobPhase::Waiting, 10, &["model.pt"], "Spare laptop"));
        let PoolCard::Job {
            state,
            progress,
            results,
            moved_to,
            ..
        } = &waiting
        else {
            panic!("waiting");
        };
        assert_eq!(state, "Waiting");
        assert_eq!(*progress, None);
        assert_eq!(results.as_slice(), &[] as &[String]);
        assert_eq!(*moved_to, None);

        let failed = pool_card(&job(JobPhase::Failed, 80, &["model.pt"], ""));
        let PoolCard::Job {
            state,
            progress,
            results,
            ..
        } = &failed
        else {
            panic!("failed");
        };
        assert_eq!(state, "Failed");
        assert_eq!(*progress, None);
        assert_eq!(results.as_slice(), &[] as &[String]);

        let moved = job(JobPhase::Moved, 55, &["model.pt"], "Spare laptop");
        let card = pool_card(&moved);
        let PoolCard::Job {
            state,
            progress,
            results,
            moved_to,
            placements,
            ..
        } = &card
        else {
            panic!("moved");
        };
        assert_eq!(state, "Moved to another computer");
        assert_eq!(moved_to.as_deref(), Some("Spare laptop"));
        assert_eq!(placements[0].computer, "Desk");
        assert_eq!(placements[0].graphics, "RTX 2080 Ti");
        assert_eq!(*progress, None);
        assert_eq!(results.as_slice(), &[] as &[String]);
        assert!(
            card.facts()
                .iter()
                .any(|line| line == "Now on Spare laptop")
        );

        let mut state = WorkspaceState::new(2);
        state.submit_prompt("How is the job?");
        let session = state.session_id.clone();
        state.apply_event(&Event::AgentChunk {
            session_id: session,
            text: "It moved.".into(),
        });
        place_pool_activity(&mut state, &moved);
        let reply = assistant(&state);
        assert_eq!(
            pool_widget(reply, |card| matches!(card, PoolCard::Job { .. })),
            &card
        );
        for line in card.visible_copy() {
            assert_plain(&line);
        }
    }

    #[test]
    fn a_helper_request_reads_into_a_reading_and_keeps_secrets_off() {
        let setup: PoolActivity = serde_json::from_value(serde_json::json!({
            "card": "setup",
            "install": "done",
            "start": "working",
            "join_this_computer": "waiting",
            "join_secret": SECRET,
        }))
        .expect("an unknown field is ignored");
        assert_eq!(
            setup,
            PoolActivity::Setup(SetupActivity {
                install: PoolStepState::Done,
                start: PoolStepState::Working,
                join_this_computer: PoolStepState::Waiting,
            })
        );

        let lean: PoolActivity = serde_json::from_value(serde_json::json!({
            "card": "computers",
            "computers": [{"name": "Desk", "reachable": true}],
        }))
        .expect("only the name and reach are needed");
        let PoolActivity::Computers(report) = &lean else {
            panic!("computers");
        };
        assert_eq!(report.computers[0].processors, 0);
        assert_eq!(report.computers[0].graphics_cards, Vec::<String>::new());

        let job: PoolActivity = serde_json::from_value(serde_json::json!({
            "card": "job",
            "program": format!("train.py {SECRET}"),
            "phase": "finished",
            "placements": [{"computer": "Desk", "graphics_cards": ["RTX 4090"]}],
            "result_files": ["model.pt", SECRET],
        }))
        .expect("job reading");
        let card = pool_card(&job);
        let words = serde_json::to_string(&card).expect("card serializes");
        assert!(!words.contains(SECRET), "{words}");
        assert!(card.facts().iter().any(|line| line == "Program train.py"));
        assert!(
            card.facts()
                .iter()
                .any(|line| line == "Brought back model.pt")
        );

        assert!(
            serde_json::from_value::<PoolActivity>(serde_json::json!({"card": "party"})).is_err()
        );
    }

    #[test]
    fn a_pool_card_round_trips_inside_a_saved_reply() {
        let card = pool_card(&job(JobPhase::Running, 200, &[], ""));
        let PoolCard::Job { progress, .. } = &card else {
            panic!("running");
        };
        assert_eq!(*progress, Some(100));
        let widget = AgUiWidget::Pool(card.clone());
        let saved = serde_json::to_string(&widget).expect("card serializes");
        let restored: AgUiWidget = serde_json::from_str(&saved).expect("card reads back");
        assert_eq!(restored, widget);
    }
}
