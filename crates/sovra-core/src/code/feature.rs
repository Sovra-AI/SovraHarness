//! One feature, several agents: the overall goal a person gave to more than one
//! agent, and one message said to several of them at once.
//!
//! Each agent still has its own request, which is its part of the work. The
//! feature is what they have in common: it is kept with every agent started under
//! it, shown as a heading over them, and told to each of them with the names of the
//! others ([`super::agent_talk`]). Why this is not a [`super::goal::GoalState`] is
//! said there.
//!
//! Saying one thing to several agents is the person's own message to each, so each
//! agent's asking mode decides what it may do with it exactly as if it had been
//! typed in its own box. Nothing here grants access. What will happen to each
//! recipient is worked out first ([`Reach`]), so the screen can show it before
//! anything is sent: starting agents that are not working uses their AI service and
//! may cost money, and an agent run by another company's tool reads nothing until
//! its request is over. Only plain words go to several agents: a `/` or `!` command
//! belongs to one agent's own box.

use serde::{Deserialize, Serialize};

use super::board::{AgentBoard, AgentCard, AgentState};
use super::visible::without_hidden;
use super::{CodeSessionSummary, PermissionMode};

/// The longest overall goal kept.
pub const MAX_GOAL_CHARS: usize = 1_000;
/// How much of a goal stands as a heading over its agents.
pub const MAX_HEADING_CHARS: usize = 80;
const MAX_ID_BYTES: usize = 64;
/// The most agents one message is sent to.
pub const MAX_RECIPIENTS: usize = 20;
/// The heading over agents that were started without an overall goal.
pub const NO_FEATURE_HEADING: &str = "Other sessions";

/// The overall goal several agents work toward, in the person's words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feature {
    /// What tells one feature from another. Empty in a request to start an agent
    /// means "the feature with this goal in this project, or a new one"; Sovra
    /// fills it in, and a saved agent always has it.
    #[serde(default)]
    pub id: String,
    pub goal: String,
}

impl Feature {
    /// A feature for a new agent, from what the person typed as the overall goal.
    /// `None` when they typed nothing.
    pub fn new(goal: &str) -> Option<Self> {
        Self {
            id: String::new(),
            goal: goal.to_owned(),
        }
        .cleaned()
    }

    /// The feature as it is kept: the goal without hidden characters and bounded,
    /// the id only if it is one Sovra could have made. `None` without a goal.
    pub fn cleaned(&self) -> Option<Self> {
        let goal: String = without_hidden(self.goal.trim())
            .chars()
            .take(MAX_GOAL_CHARS)
            .collect();
        let goal = goal.trim().to_owned();
        if goal.is_empty() {
            return None;
        }
        let id = self.id.trim();
        let valid = !id.is_empty()
            && id.len() <= MAX_ID_BYTES
            && id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
        Some(Self {
            id: if valid { id.to_owned() } else { String::new() },
            goal,
        })
    }

    /// The goal in one short line, for the heading over its agents.
    pub fn heading(&self) -> String {
        let line = self
            .goal
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or_default();
        if line.chars().count() <= MAX_HEADING_CHARS {
            return line.to_owned();
        }
        let cut: String = line.chars().take(MAX_HEADING_CHARS).collect();
        format!("{}…", cut.trim_end())
    }

    /// Whether `goal` says the same as this feature's, however it was spaced or
    /// capitalised.
    fn says(&self, goal: &str) -> bool {
        let plain = |text: &str| {
            text.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase()
        };
        plain(&self.goal) == plain(goal)
    }
}

/// The feature a new agent in `project` joins when it is started with `goal` and no
/// id: the one an agent that is still open there already works toward under the same
/// words. `None` means a new feature.
pub fn joins<'a>(
    sessions: impl IntoIterator<Item = &'a CodeSessionSummary>,
    project: &str,
    goal: &str,
) -> Option<&'a Feature> {
    sessions
        .into_iter()
        .filter(|session| !session.archived && super::board::project_of(session) == project)
        .filter_map(|session| session.feature.as_ref())
        .find(|feature| !feature.id.is_empty() && feature.says(goal))
}

/// The agents of one feature as the list shows them, under the goal as a heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeatureGroup<'a> {
    /// `None` for the agents started without an overall goal.
    pub feature: Option<&'a Feature>,
    /// In the order of their numbers.
    pub agents: Vec<&'a AgentCard>,
}

impl FeatureGroup<'_> {
    /// What stands over the group.
    pub fn heading(&self) -> String {
        self.feature
            .map_or_else(|| NO_FEATURE_HEADING.to_owned(), Feature::heading)
    }
}

/// The board's agents grouped by feature: each feature in the order of its first
/// agent's number, then the agents without one. When no agent has a feature there
/// is one group, and the screen needs no heading.
pub fn groups(board: &AgentBoard) -> Vec<FeatureGroup<'_>> {
    let mut groups: Vec<FeatureGroup<'_>> = Vec::new();
    let mut alone = Vec::new();
    for card in board.by_number() {
        let Some(feature) = card.feature.as_ref() else {
            alone.push(card);
            continue;
        };
        match groups
            .iter_mut()
            .find(|group| group.feature.is_some_and(|known| known.id == feature.id))
        {
            Some(group) => group.agents.push(card),
            None => groups.push(FeatureGroup {
                feature: Some(feature),
                agents: vec![card],
            }),
        }
    }
    if !alone.is_empty() {
        groups.push(FeatureGroup {
            feature: None,
            agents: alone,
        });
    }
    groups
}

/// What happens to one message for one agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    /// It is working, and reads the message before its next step.
    Now,
    /// Sovra's own helper waiting for the person's answer: it reads the message
    /// when the step it waits on ends.
    AfterStep,
    /// Another company's tool at work. It takes nothing in between its steps: the
    /// message waits in the agent's box and is sent as its next request once all it
    /// is doing now has ended. If that is stopped or fails first, the message
    /// stays in the box, unsent, for the person to send or remove.
    AfterRequest,
    /// It is not working: the message starts it again.
    StartsAgain,
}

impl Reach {
    /// What happens to a message for `card`. `busy`: its helper is working, or
    /// waiting for the person, right now.
    pub fn of(card: &AgentCard, busy: bool) -> Self {
        if !busy {
            Self::StartsAgain
        } else if card.engine.is_some() {
            // Another company's tool reads it only when its whole request ends.
            Self::AfterRequest
        } else if card.asks.is_empty() {
            // Sovra's own helper takes a message in between two steps.
            Self::Now
        } else {
            // Waiting for an answer, it takes no step until it has one.
            Self::AfterStep
        }
    }

    /// The same, as far as the card alone tells: for the list shown before sending.
    pub fn expected(card: &AgentCard) -> Self {
        Self::of(
            card,
            matches!(card.state, AgentState::Working | AgentState::NeedsYou),
        )
    }

    /// The words beside a recipient.
    pub fn label(self) -> &'static str {
        match self {
            Self::Now => "Gets it now",
            Self::AfterStep => "Gets it when its current step ends",
            Self::AfterRequest => {
                "Gets it as its next request, when it has finished what it is doing now"
            }
            Self::StartsAgain => "Starts this session again",
        }
    }

    /// The same once the message has gone, as the list of who got it says.
    pub fn outcome(self) -> &'static str {
        match self {
            Self::Now => "Got it",
            Self::AfterStep => "Reads it when its current step ends",
            Self::AfterRequest => {
                "Waiting in its box until it has finished what it is doing now. If you stop it first, the message stays there unsent"
            }
            Self::StartsAgain => "Started again with it",
        }
    }
}

/// One agent a message could go to, as the list shows it before sending. Nobody
/// starts out ticked: the person chooses every recipient, with one press per goal
/// or for everyone at work when that is quicker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipient {
    pub session_id: String,
    pub number: Option<u32>,
    pub title: String,
    /// Who does its work: `Claude`, `Codex`, `Sovra`.
    pub helper: String,
    pub reach: Reach,
    /// Its asking mode does not ask before every change (accept edits, auto,
    /// bypass), so it may change files without asking the person first. The
    /// message does not change that either way; it is said so nobody is surprised.
    pub changes_without_asking: bool,
    /// It is working, or waiting for the person, right now: what **Everyone
    /// working in this project** ticks.
    pub working: bool,
    /// The overall goal it was started under.
    pub feature: Option<Feature>,
}

/// Whether an agent in `mode` changes files without asking first.
fn changes_without_asking(mode: PermissionMode) -> bool {
    match mode {
        PermissionMode::AcceptEdits | PermissionMode::Auto | PermissionMode::Bypass => true,
        PermissionMode::Manual | PermissionMode::Plan => false,
    }
}

/// Every agent in `project` a message can go to, by number, with what would happen
/// to each. `sessions` tells how each agent asks.
pub fn recipients(
    board: &AgentBoard,
    sessions: &[CodeSessionSummary],
    project: &str,
) -> Vec<Recipient> {
    board
        .by_number()
        .into_iter()
        .filter(|card| card.project == project)
        .take(MAX_RECIPIENTS)
        .map(|card| {
            let mode = sessions
                .iter()
                .find(|session| session.id == card.id)
                .map_or(PermissionMode::Manual, |session| session.mode);
            Recipient {
                session_id: card.id.clone(),
                number: card.number,
                title: card.title.clone(),
                helper: card.helper().to_owned(),
                reach: Reach::expected(card),
                changes_without_asking: changes_without_asking(mode),
                working: matches!(card.state, AgentState::Working | AgentState::NeedsYou),
                feature: card.feature.clone(),
            }
        })
        .collect()
}

/// What **Send** says: how many agents get the message. Without anybody ticked it
/// says only `Send`, and the reason it cannot be pressed stands under it.
pub fn send_label(count: usize) -> String {
    match count {
        0 => "Send".to_owned(),
        1 => "Send to 1 session".to_owned(),
        many => format!("Send to {many} sessions"),
    }
}

/// The recipients of one goal as the panel lists them, under the same heading as
/// on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipientGroup<'a> {
    /// `None` for the agents started without an overall goal.
    pub feature: Option<&'a Feature>,
    pub recipients: Vec<&'a Recipient>,
}

impl RecipientGroup<'_> {
    /// What stands over the group: `Goal: Build the photo page`, or `Other agents`.
    pub fn heading(&self) -> String {
        self.feature.map_or_else(
            || NO_FEATURE_HEADING.to_owned(),
            |feature| format!("Goal: {}", feature.heading()),
        )
    }
}

/// `recipients` grouped as the page groups its agents: each goal in the order of
/// its first agent, then the agents without one. Empty when no recipient has a
/// goal: the list then needs no headings.
pub fn recipient_groups(recipients: &[Recipient]) -> Vec<RecipientGroup<'_>> {
    if recipients.iter().all(|one| one.feature.is_none()) {
        return Vec::new();
    }
    let mut groups: Vec<RecipientGroup<'_>> = Vec::new();
    let mut alone = Vec::new();
    for recipient in recipients {
        let Some(feature) = recipient.feature.as_ref() else {
            alone.push(recipient);
            continue;
        };
        match groups
            .iter_mut()
            .find(|group| group.feature.is_some_and(|known| known.id == feature.id))
        {
            Some(group) => group.recipients.push(recipient),
            None => groups.push(RecipientGroup {
                feature: Some(feature),
                recipients: vec![recipient],
            }),
        }
    }
    if !alone.is_empty() {
        groups.push(RecipientGroup {
            feature: None,
            recipients: alone,
        });
    }
    groups
}

/// What to say above **Send** about the agents that are ticked, one line each:
/// how many agents that are not working the message starts, and that this uses
/// their AI service and may cost money; then how many get it only after what they
/// are doing now. Which of them change files without asking is said beside each of
/// them. Empty when there is nothing to warn about.
pub fn warnings<'a>(chosen: impl IntoIterator<Item = &'a Recipient>) -> Vec<String> {
    let (mut starts, mut later) = (0usize, 0usize);
    for recipient in chosen {
        starts += usize::from(recipient.reach == Reach::StartsAgain);
        later += usize::from(recipient.reach == Reach::AfterRequest);
    }
    let mut lines = Vec::new();
    match starts {
        0 => {}
        1 => lines.push(
            "This starts 1 session that is not working now. That uses its AI service and may cost money."
                .to_owned(),
        ),
        many => lines.push(format!(
            "This starts {many} sessions that are not working now. That uses their AI service and may cost money."
        )),
    }
    match later {
        0 => {}
        1 => lines.push(
            "1 working session reads it only after it has finished what it is doing now."
                .to_owned(),
        ),
        many => lines.push(format!(
            "{many} working sessions read it only after they have finished what they are doing now."
        )),
    }
    lines
}

/// What stands beside a ticked agent that may change files without asking.
pub const CHANGES_WITHOUT_ASKING: &str = "May change files without asking you first.";

/// What became of the message for one agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reached {
    pub session_id: String,
    /// How it reached the agent, or why it did not, in words for the person.
    pub result: Result<Reach, String>,
}

/// One line on how a message to several agents went: `Sent to 3 agents.`, or what
/// did not go.
pub fn summary(reached: &[Reached]) -> String {
    let sent = reached.iter().filter(|one| one.result.is_ok()).count();
    let failed = reached.len() - sent;
    let agents = |count: usize| match count {
        1 => "1 session".to_owned(),
        many => format!("{many} sessions"),
    };
    match (sent, failed) {
        (_, 0) => format!("Sent to {}.", agents(sent)),
        (0, _) => format!("Not sent to {}.", agents(failed)),
        _ => format!("Sent to {}. Not sent to {}.", agents(sent), agents(failed)),
    }
}

/// Checks a message for several agents before any of it is sent: there is something
/// to say and somebody to say it to. The ids come back without repeats, in order.
pub fn check(session_ids: &[String], message: &str) -> Result<Vec<String>, String> {
    let words = message.trim_start();
    if words.trim().is_empty() {
        return Err("Write what the sessions should know.".to_owned());
    }
    // `/compact` or `!ls` is a command for one agent, run in its own box: said to
    // several at once it would run in each, which nobody asked for.
    if words.starts_with('/') || words.starts_with('!') {
        return Err(
            "Write plain words here. Words starting with / or ! are commands for one session. Type them in that session's own box."
                .to_owned(),
        );
    }
    let mut ids: Vec<String> = Vec::new();
    for id in session_ids {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    if ids.is_empty() {
        return Err("Choose at least one session to send this to.".to_owned());
    }
    if ids.len() > MAX_RECIPIENTS {
        return Err(format!(
            "Choose at most {MAX_RECIPIENTS} sessions for one message."
        ));
    }
    Ok(ids)
}

#[cfg(test)]
#[path = "feature_tests.rs"]
mod tests;
