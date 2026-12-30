//! The notification inbox: the few things Sovra tells the person about while they
//! are doing something else, behind the bell in the top bar and on paired phones.
//!
//! Rules that keep it calm (see `docs/notifications.md` for the research):
//! - **One item per thing.** Each notification has a stable `key`. Posting the same
//!   key again updates that item (and counts repeats) instead of adding another.
//!   Posting exactly the same words again changes nothing, so a background check
//!   that finds the same new version every few hours never nags.
//! - **Dismissed means dismissed.** A dismissed item does not come back with the
//!   same words; only something new about it does.
//! - **The badge counts what matters.** Only unread items of normal or high
//!   priority count; low-priority items wait quietly in the list. Something new
//!   that replaces an item still unread adds one, so the number always goes up
//!   when news arrives, even from an agent that already had an item.
//! - **Bounded.** At most [`MAX_KEPT`] items, read ones fade after
//!   [`READ_KEPT_MS`], so the list never grows without end.
//! - **What a workflow says is said to be a workflow's.** Sovra names the
//!   workflow in the title, in words of its own, and what the workflow wrote is
//!   under it. One workflow holds at most [`MAX_KEPT_OF_A_WORKFLOW`] items, and
//!   when the list is full a workflow's item goes before anyone else's, so no
//!   workflow can push out what a coding agent is waiting for.
//!
//! Pure: the runtime owns the inbox, saves it and passes the clock in.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::Timestamp;
use crate::code::board::{AgentAsk, AgentBoard, AgentState};
use crate::code::terminal_agents::Agent as ExternalAgent;
use crate::code::{CodeEvent, event_session};
use crate::protocol::Event;
use crate::schedules::{RunOutcome, ScheduleEvent};
use crate::updates::{UpdateEvent, UpdateStatus};
use crate::workflow_runs::{QuestionRow, WorkflowEvent};
use crate::workflows::{RepeatKey, WorkflowId, inside_quotes};

/// Most items the inbox keeps.
pub const MAX_KEPT: usize = 100;
/// Most items the inbox keeps of what one workflow's own steps said. The
/// oldest of them goes when it says something more.
pub const MAX_KEPT_OF_A_WORKFLOW: usize = 5;
/// How long a read item stays: 30 days.
pub const READ_KEPT_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// Dismissed words remembered so they do not return.
const MAX_DISMISSED: usize = 200;
const MAX_TITLE_CHARS: usize = 120;
/// How much of a workflow's name a title shows. Sovra's own words around it
/// always fit in what is left of [`MAX_TITLE_CHARS`].
const MAX_NAME_CHARS: usize = 80;
const MAX_BODY_CHARS: usize = 600;
const MAX_KEY_BYTES: usize = 256;

/// The key of the one "a new version of Sovra is released" item.
pub const UPDATE_KEY: &str = "update";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    /// Listed, never counted on the badge, never shown outside Sovra.
    Low,
    /// Counted on the badge.
    Normal,
    /// Counted, and shown by the computer's own notifications.
    High,
}

/// What the item is about; picks its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationKind {
    Update,
    Schedule,
    General,
    /// A coding agent: it needs the person, finished, or could not carry on.
    Agent,
    /// A workflow: one of its runs waits for the person's answer, or its own
    /// **Show a notification** step has something to say.
    Workflow,
}

/// The one button an item offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NotificationAction {
    /// Restart Sovra into the downloaded version.
    InstallUpdate {
        version: String,
    },
    /// Open the Schedules page.
    OpenProjectBoard {
        project: String,
    },
    OpenSchedules,
    /// Open this coding agent's session.
    OpenAgent {
        session_id: String,
    },
}

impl NotificationAction {
    /// The button's words.
    pub fn label(&self) -> &'static str {
        match self {
            Self::InstallUpdate { .. } => "Restart to update",
            Self::OpenProjectBoard { .. } => "Open board",
            Self::OpenSchedules => "Open schedules",
            Self::OpenAgent { .. } => "Open",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notification {
    /// Stable identity: posting this key again updates the same item.
    pub key: String,
    pub kind: NotificationKind,
    pub priority: Priority,
    pub title: String,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<NotificationAction>,
    /// When it was last posted or changed.
    pub at: Timestamp,
    #[serde(default)]
    pub read: bool,
    /// How many times this has happened; shown as "3 times" when above one.
    #[serde(default = "one")]
    pub count: u32,
    /// New things this item holds since the person last read it: what it adds to
    /// the bell's number.
    #[serde(default = "one")]
    pub news: u32,
}

fn one() -> u32 {
    1
}

impl Notification {
    /// A new, unread item.
    pub fn new(
        key: impl Into<String>,
        kind: NotificationKind,
        priority: Priority,
        title: impl Into<String>,
        body: impl Into<String>,
        at: Timestamp,
    ) -> Self {
        Self {
            key: key.into(),
            kind,
            priority,
            title: title.into(),
            body: body.into(),
            action: None,
            at,
            read: false,
            count: 1,
            news: 1,
        }
    }

    #[must_use]
    pub fn with_action(mut self, action: NotificationAction) -> Self {
        self.action = Some(action);
        self
    }

    /// Counts on the bell's badge.
    pub fn badged(&self) -> bool {
        !self.read && self.priority >= Priority::Normal
    }

    /// The words that make two posts "the same news".
    fn fingerprint(&self) -> String {
        // External requests deliberately have identical public wording. Only a
        // new transition gets posted, so dismissing one must not mute the next.
        if self.is_external_agent() {
            return format!("{}\u{1f}{}", self.key, self.at.0);
        }
        format!("{}\u{1f}{}\u{1f}{}", self.key, self.title, self.body)
    }

    pub fn is_external_agent(&self) -> bool {
        matches!(&self.action, Some(NotificationAction::OpenAgent { session_id }) if session_id.starts_with(EXTERNAL_PREFIX))
    }

    fn bounded(mut self) -> Self {
        self.key = truncate_bytes(&self.key, MAX_KEY_BYTES);
        self.title = truncate_chars(&self.title, MAX_TITLE_CHARS);
        self.body = truncate_chars(&self.body, MAX_BODY_CHARS);
        self
    }
}

/// Starts the key of what a workflow's own **Show a notification** step
/// posted. The workflow and the call follow.
const WORKFLOW_NOTICE: &str = "workflow:";

/// The key of the one item the call `call` of `workflow` posts: the same call
/// again replaces its own item and never adds a second.
pub fn workflow_notice_key(workflow: &WorkflowId, call: &RepeatKey) -> String {
    format!("{WORKFLOW_NOTICE}{workflow}:{call}")
}

/// What a workflow's **Show a notification** step says, as an item.
///
/// The title is Sovra's: it says that this comes from a workflow, and which.
/// `title` and `text` are the step's, and stand under it. So a workflow that
/// calls its notice "Sovra update" or "Claude needs your OK" is still read as
/// a workflow, behind the bell, on a phone and in the computer's own notice,
/// which all show the same title. `name` is what the workflow is called, or
/// nothing when nobody can say.
pub fn workflow_notice(
    workflow: &WorkflowId,
    call: &RepeatKey,
    name: &str,
    title: &str,
    text: &str,
    now: Timestamp,
) -> Notification {
    let body: Vec<&str> = [title.trim(), text.trim()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect();
    Notification::new(
        workflow_notice_key(workflow, call),
        NotificationKind::Workflow,
        // A person asked for this one by name, so it is shown outside Sovra's
        // window too.
        Priority::High,
        match named_workflow(name) {
            Some(workflow) => format!("From your {workflow}"),
            None => "From one of your workflows".to_owned(),
        },
        body.join("\n"),
        now,
    )
}

/// `workflow "Morning note"`: the workflow's name in quotes it cannot end. `None`
/// for a workflow with no name.
fn named_workflow(name: &str) -> Option<String> {
    let name = name.trim();
    // Cut short as it is shown, so that the closing quote always fits.
    (!name.is_empty()).then(|| {
        format!(
            "workflow \"{}\"",
            truncate_chars(&inside_quotes(name), MAX_NAME_CHARS)
        )
    })
}

/// The workflow whose own step posted the item under `key`.
fn noticed_by(key: &str) -> Option<&str> {
    key.strip_prefix(WORKFLOW_NOTICE)?
        .rsplit_once(':')
        .map(|(workflow, _)| workflow)
}

/// The order in which items leave a full list, the lowest first. What a
/// workflow posted goes before anything about a coding agent, even when the
/// person has looked at that and not answered it yet.
fn goes_before(item: &Notification) -> u8 {
    if noticed_by(&item.key).is_some() {
        return u8::from(!item.read);
    }
    match (item.kind, item.read) {
        (NotificationKind::Agent, true) => 3,
        (_, true) => 0,
        (NotificationKind::Workflow, false) => 2,
        (_, false) => 4,
    }
}

/// What a post did, so the runtime knows whether to tell the computer too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Posted {
    /// Added, or an existing item changed: unread again and moved to the top.
    Fresh,
    /// The same words were already there, or were dismissed; nothing changed.
    Unchanged,
}

/// The saved list, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inbox {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    project_reminders_through: Option<Timestamp>,
    items: Vec<Notification>,
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    dismissed: VecDeque<String>,
}

impl Inbox {
    /// A persisted watermark prevents a dismissed or pruned reminder from
    /// returning at the next tick or when the computer starts again.
    pub fn project_reminders(
        &mut self,
        book: &crate::projects::ProjectBook,
        now: Timestamp,
        zone: &crate::LocalZone,
    ) -> Vec<Derived> {
        let mut active = BTreeSet::new();
        let mut changes = Vec::new();
        for project in book.all().iter().filter(|p| p.is_active()) {
            for (_, card) in project.all_cards() {
                let Some(time) = card.reminder else { continue };
                if card.archived || card.column == crate::projects::BoardColumn::Done {
                    continue;
                }
                let at = zone.instant(time);
                if at > now {
                    continue;
                }
                let when = String::from(time);
                let key = format!("project-task:{}:{}:{when}", project.id, card.id);
                if self.project_reminders_through.is_none_or(|last| at > last) {
                    let note = Notification::new(
                        &key,
                        NotificationKind::Schedule,
                        Priority::High,
                        format!("To-do · {}", project.name),
                        format!("{} · {}", card.title, when.replace('T', " ")),
                        at,
                    )
                    .with_action(NotificationAction::OpenProjectBoard {
                        project: project.id.clone(),
                    });
                    changes.push(Derived::Post(note));
                }
                active.insert(key);
            }
        }
        if !changes.is_empty() {
            self.project_reminders_through = Some(now);
        }
        changes.extend(
            self.items
                .iter()
                .filter(|n| n.key.starts_with("project-task:") && !active.contains(&n.key))
                .map(|n| Derived::Retract(n.key.clone())),
        );
        changes
    }

    pub fn items(&self) -> &[Notification] {
        &self.items
    }

    /// The number on the bell: each new thing not yet read.
    pub fn unread(&self) -> usize {
        self.items
            .iter()
            .filter(|item| item.badged())
            .map(|item| item.news.max(1) as usize)
            .sum()
    }

    pub fn get(&self, key: &str) -> Option<&Notification> {
        self.items.iter().find(|item| item.key == key)
    }

    pub fn post(&mut self, notification: Notification, now: Timestamp) -> Posted {
        let mut notification = notification.bounded();
        let fingerprint = notification.fingerprint();
        if self.dismissed.contains(&fingerprint) {
            return Posted::Unchanged;
        }
        if let Some(index) = self
            .items
            .iter()
            .position(|item| item.key == notification.key)
        {
            let existing = self.items.remove(index);
            if existing.fingerprint() == fingerprint && existing.action == notification.action {
                self.items.insert(index, existing);
                return Posted::Unchanged;
            }
            notification.count = existing.count.saturating_add(1);
            if existing.badged() {
                notification.news = existing.news.max(1).saturating_add(1);
            }
        }
        let workflow = noticed_by(&notification.key).map(str::to_owned);
        self.items.insert(0, notification);
        if let Some(workflow) = workflow {
            self.keep_few_of(&workflow);
        }
        self.prune(now);
        Posted::Fresh
    }

    /// Lets the oldest of what `workflow` said go, beyond
    /// [`MAX_KEPT_OF_A_WORKFLOW`]. Its open questions are not counted: each is
    /// there because Sovra waits for an answer.
    fn keep_few_of(&mut self, workflow: &str) {
        let mut kept = 0;
        // The newest come first.
        self.items.retain(|item| {
            if noticed_by(&item.key) == Some(workflow) {
                kept += 1;
            }
            kept <= MAX_KEPT_OF_A_WORKFLOW || noticed_by(&item.key) != Some(workflow)
        });
    }

    /// Removes an item that is no longer true (an update that was installed).
    /// Not a dismissal: the same words may come back.
    pub fn retract(&mut self, key: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|item| item.key != key);
        before != self.items.len()
    }

    /// Forgets the items of agents that no longer wait: after a restart nothing is
    /// running, so "needs your OK" from before it can't be answered.
    pub fn drop_stale_agents(&mut self) -> bool {
        let before = self.items.len();
        self.items
            .retain(|item| item.kind != NotificationKind::Agent || item.priority != Priority::High);
        before != self.items.len()
    }

    /// Applies a person's request. Returns whether anything changed.
    pub fn apply(&mut self, command: &NotificationCommand, now: Timestamp) -> bool {
        let changed = match command {
            NotificationCommand::MarkRead { key } => self
                .items
                .iter_mut()
                .find(|item| &item.key == key && !item.read)
                .map(|item| item.read = true)
                .is_some(),
            NotificationCommand::MarkAllRead => {
                let mut changed = false;
                for item in self.items.iter_mut().filter(|item| !item.read) {
                    item.read = true;
                    changed = true;
                }
                changed
            }
            NotificationCommand::Dismiss { key } => {
                match self.items.iter().position(|item| &item.key == key) {
                    Some(index) => {
                        let item = self.items.remove(index);
                        self.remember_dismissed(item.fingerprint());
                        true
                    }
                    None => false,
                }
            }
            NotificationCommand::ClearAll => {
                let items = std::mem::take(&mut self.items);
                for item in &items {
                    self.remember_dismissed(item.fingerprint());
                }
                !items.is_empty()
            }
        };
        self.prune(now) || changed
    }

    fn remember_dismissed(&mut self, fingerprint: String) {
        if !self.dismissed.contains(&fingerprint) {
            self.dismissed.push_back(fingerprint);
        }
        while self.dismissed.len() > MAX_DISMISSED {
            self.dismissed.pop_front();
        }
    }

    /// Drops read items older than [`READ_KEPT_MS`] and, beyond [`MAX_KEPT`],
    /// the oldest of what [`goes_before`] puts first. Returns whether anything
    /// went.
    pub fn prune(&mut self, now: Timestamp) -> bool {
        let before = self.items.len();
        self.items
            .retain(|item| !item.read || now.0.saturating_sub(item.at.0) < READ_KEPT_MS);
        while self.items.len() > MAX_KEPT {
            // The newest come first, so the last of the lowest is the oldest.
            let first = self.items.iter().map(goes_before).min();
            let Some(victim) = self
                .items
                .iter()
                .rposition(|item| Some(goes_before(item)) == first)
            else {
                break;
            };
            self.items.remove(victim);
        }
        self.items.sort_by_key(|item| std::cmp::Reverse(item.at));
        before != self.items.len()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationCommand {
    MarkRead {
        key: String,
    },
    MarkAllRead,
    /// Removes the item; the same words never come back.
    Dismiss {
        key: String,
    },
    ClearAll,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationEvent {
    /// The whole inbox after a change (at most [`MAX_KEPT`] items).
    Inbox(Inbox),
    /// Something new worth showing with the computer's own notifications. The UI
    /// shows it only while Sovra's window is not the one in front.
    Alert(Notification),
}

/// What an event means for the inbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Derived {
    Post(Notification),
    Retract(String),
    /// The person has seen what this item says; it stays in the list, read.
    Read(String),
}

/// Turns the runtime's ordinary events into notifications, so a feature tells the
/// person something by emitting the events it already emits.
#[derive(Debug, Default)]
pub struct Deriver {
    schedule_names: BTreeMap<String, String>,
    seen_runs: BTreeSet<String>,
    seeded: bool,
    /// Every coding agent, so an item can say which one and what it wants.
    agents: AgentBoard,
    /// The key of every workflow question that has an item now, so an item
    /// is taken away when its question is answered or runs out of time.
    workflow_questions: BTreeSet<String>,
}

/// The key of the one item an open workflow question has. `question` is
/// [`QuestionRow::key`](crate::workflow_runs::QuestionRow::key), so the same
/// question read again is the same item.
pub fn workflow_question_key(question: &str) -> String {
    format!("{WORKFLOW_QUESTION}{question}")
}

/// The question the item under `key` is about, when it is about one.
pub fn workflow_question_of(key: &str) -> Option<&str> {
    key.strip_prefix(WORKFLOW_QUESTION)
}

const WORKFLOW_QUESTION: &str = "workflow-question:";

/// The key of the one item a coding agent has at a time: what it needs now replaces
/// what it said before.
pub fn agent_key(session_id: &str) -> String {
    format!("agent:{session_id}")
}

/// This namespace routes clicks only. It grants no permission to send or approve.
pub const EXTERNAL_PREFIX: &str = "external:";

// The inbox and action are persisted, logged by key and visible on paired phones.
// Keep even folder and native session IDs local. Reopening the same thread in
// another process must still lead to that thread in the same working folder.
fn external_target(agent: &ExternalAgent) -> String {
    let mut digest = blake3::Hasher::new();
    let (kind, id) = match agent.session_id.as_deref().filter(|id| !id.is_empty()) {
        Some(id) => ("thread", id),
        None => ("process", agent.id.as_str()),
    };
    for part in [agent.provider.program(), &agent.folder, kind, id] {
        digest.update(&(part.len() as u64).to_le_bytes());
        digest.update(part.as_bytes());
    }
    format!("{EXTERNAL_PREFIX}{}", digest.finalize().to_hex())
}

fn root_session(agent: &ExternalAgent) -> bool {
    !agent.is_subagent && agent.parent_session_id.is_none() && !agent.id.is_empty()
}

/// Resolve only against a local snapshot. Never treat a supplied string as an
/// agent ID, a path to open or a provider command.
pub fn external_agent<'a>(
    session_id: &str,
    agents: &'a [ExternalAgent],
) -> Option<&'a ExternalAgent> {
    agents
        .iter()
        .filter(|a| root_session(a) && external_target(a) == session_id)
        .max_by_key(|a| (a.needs_input(), !a.saved))
}

fn live_sessions(agents: &[ExternalAgent]) -> BTreeMap<String, &ExternalAgent> {
    let mut rows = BTreeMap::new();
    for agent in agents.iter().filter(|a| !a.saved && root_session(a)) {
        let row = rows.entry(external_target(agent)).or_insert(agent);
        if agent.needs_input() {
            *row = agent;
        }
    }
    rows
}

fn external_changes(
    previous: &[ExternalAgent],
    next: &[ExternalAgent],
    now: Timestamp,
) -> Vec<Derived> {
    let before = live_sessions(previous);
    let current = live_sessions(next);
    let mut changes = Vec::new();
    for (target, agent) in &before {
        if agent.needs_input() && !current.get(target).is_some_and(|a| a.needs_input()) {
            changes.push(Derived::Retract(agent_key(target)));
        }
    }
    for (session_id, agent) in current {
        let old = before.get(&session_id);
        let provider = agent.provider.label();
        let finished = matches!(
            (agent.activity.as_deref(), agent.summary.as_deref()),
            (Some("Completed"), _) | (Some("Idle"), Some("Last task completed"))
        );
        let (priority, title, body) = if agent.needs_input() {
            if old.is_some_and(|a| a.needs_input()) {
                continue;
            }
            (
                Priority::High,
                format!("{provider} needs your attention"),
                "Open Sessions to review the request.",
            )
        } else if finished
            && old.is_some_and(|a| !a.needs_input() && a.activity.as_deref() == Some("Working"))
        {
            (
                Priority::Normal,
                format!("{provider} finished a task"),
                "Open Sessions to review the result.",
            )
        } else {
            continue;
        };
        changes.push(Derived::Post(
            Notification::new(
                agent_key(&session_id),
                NotificationKind::Agent,
                priority,
                title,
                body,
                now,
            )
            .with_action(NotificationAction::OpenAgent { session_id }),
        ));
    }
    changes
}

impl Deriver {
    /// Every coding agent as of the last event, for paired phones.
    pub fn agents(&self) -> &AgentBoard {
        &self.agents
    }

    /// What an agent's change means for the bell: one item while it waits for the
    /// person, has finished or is stuck, and none while it works.
    fn agent(&mut self, event: &CodeEvent, now: Timestamp) -> Vec<Derived> {
        if let CodeEvent::TerminalAgents(next) = event {
            let changes = external_changes(&self.agents.terminal.agents, &next.agents, now);
            self.agents.apply(event, now);
            return changes;
        }
        if let CodeEvent::AgentNotStarted { title, message } = event {
            return vec![Derived::Post(Notification::new(
                "agent-start",
                NotificationKind::Agent,
                Priority::High,
                format!("{} couldn’t start", truncate_chars(title, 60)),
                message.clone(),
                now,
            ))];
        }
        let before = event_session(event)
            .and_then(|id| self.agents.get(id))
            .map(|card| {
                (
                    card.state,
                    card.asks.first().map(|ask| ask.call_id().to_owned()),
                )
            });
        let Some(id) = self.agents.apply(event, now) else {
            return Vec::new();
        };
        let key = agent_key(id);
        if matches!(event, CodeEvent::Seen { .. }) {
            return vec![Derived::Read(key)];
        }
        let Some(card) = self.agents.get(id) else {
            return Vec::new();
        };
        let ask = card.asks.first();
        let after = (card.state, ask.map(|ask| ask.call_id().to_owned()));
        if before.as_ref() == Some(&after) {
            return Vec::new();
        }
        let who = agent_who(card);
        let (priority, status, body) = match card.state {
            AgentState::NeedsYou => (
                Priority::High,
                match ask {
                    Some(AgentAsk::Question { .. }) => "has a question",
                    _ => "needs your OK",
                },
                ask.map(AgentAsk::line).unwrap_or_default(),
            ),
            AgentState::Stuck if card.unfinished.is_some() => {
                (Priority::High, "was interrupted", card.doing.clone())
            }
            AgentState::Stuck => (Priority::High, "couldn’t finish", card.doing.clone()),
            AgentState::Finished => (Priority::Normal, "finished", summary(&card.doing)),
            // Working again after it finished or stopped: what it said stays until
            // something new replaces it, so that news adds to the bell's number. An
            // answered request is no longer true and goes.
            AgentState::Working
                if before.as_ref().is_some_and(|(state, _)| {
                    matches!(state, AgentState::Finished | AgentState::Stuck)
                }) =>
            {
                return Vec::new();
            }
            AgentState::Working | AgentState::Quiet => return vec![Derived::Retract(key)],
        };
        let title = format!("{who}: {status}");
        vec![Derived::Post(
            Notification::new(key, NotificationKind::Agent, priority, title, body, now)
                .with_action(NotificationAction::OpenAgent {
                    session_id: id.to_owned(),
                }),
        )]
    }

    pub fn observe(&mut self, event: &Event, now: Timestamp) -> Vec<Derived> {
        if let Event::Updates(UpdateEvent::State(state)) = event {
            return match &state.status {
                // The same words from the moment a newer version is known, through
                // the download and once it is ready. Progress does not change them,
                // so a repeat does not add an item or raise the computer's notification
                // again, and dismissing them keeps them gone.
                UpdateStatus::Downloading { version, .. } | UpdateStatus::Ready { version } => {
                    vec![Derived::Post(release_notice(version, now))]
                }
                // The item is no longer true when this copy is already current, when
                // it starts with nothing waiting (the update was just installed), when
                // it cannot update, or when the package could not be checked. A failed
                // check is said in the updater's own sentence and must not leave an
                // install button behind.
                UpdateStatus::UpToDate
                | UpdateStatus::Idle
                | UpdateStatus::Unavailable { .. }
                | UpdateStatus::Failed { .. } => vec![Derived::Retract(UPDATE_KEY.to_owned())],
                UpdateStatus::Checking | UpdateStatus::Installing { .. } => Vec::new(),
            };
        }
        if let Event::Schedule(ScheduleEvent::Snapshot {
            schedules, runs, ..
        }) = event
        {
            return self.schedules(schedules, runs, now);
        }
        if let Event::Code(event) = event {
            return self.agent(event, now);
        }
        if let Event::Workflow(WorkflowEvent::Questions { questions, .. }) = event {
            return self.workflow_questions(questions, now);
        }
        Vec::new()
    }

    /// One item for each open question: `Your workflow "Morning note" needs
    /// you`, with the question cut short under it. The list is every question
    /// that is open, so an item whose question is no longer in it is taken
    /// away: it was answered, it ran out of time, or its run ended.
    fn workflow_questions(&mut self, questions: &[QuestionRow], now: Timestamp) -> Vec<Derived> {
        let open: BTreeSet<String> = questions
            .iter()
            .map(|question| workflow_question_key(&question.key()))
            .collect();
        let mut derived: Vec<Derived> = self
            .workflow_questions
            .difference(&open)
            .cloned()
            .map(Derived::Retract)
            .collect();
        // Posting the same words again changes nothing, so a list read twice
        // neither adds an item nor raises the computer's notification again.
        derived.extend(questions.iter().map(|question| {
            // A question asked while a workflow is being tried says so: its
            // answer counts only for the try, and nothing is changed by it.
            // The name is the workflow's own, so it stands in quotes.
            let title = match (question.trial, named_workflow(&question.title)) {
                (true, Some(workflow)) => format!("Trying your {workflow}"),
                (true, None) => "Trying a workflow".to_owned(),
                (false, Some(workflow)) => format!("Your {workflow} needs you"),
                (false, None) => "A workflow needs you".to_owned(),
            };
            Derived::Post(Notification::new(
                workflow_question_key(&question.key()),
                NotificationKind::Workflow,
                Priority::High,
                title,
                summary(&question.words),
                now,
            ))
        }));
        self.workflow_questions = open;
        derived
    }

    fn schedules(
        &mut self,
        schedules: &[crate::schedules::ScheduleItem],
        runs: &[crate::schedules::ScheduleRun],
        now: Timestamp,
    ) -> Vec<Derived> {
        for schedule in schedules {
            self.schedule_names
                .insert(schedule.id.clone(), schedule.name.clone());
        }
        let mut derived = Vec::new();
        let mut finished = BTreeSet::new();
        for run in runs {
            let Some(outcome) = run.outcome.filter(|_| run.finished_at.is_some()) else {
                continue;
            };
            finished.insert(run.id.clone());
            if !self.seeded || self.seen_runs.contains(&run.id) {
                continue;
            }
            let name = self
                .schedule_names
                .get(&run.schedule_id)
                .map_or("A scheduled task", String::as_str);
            let at = run.finished_at.unwrap_or(now);
            match outcome {
                RunOutcome::Failed => derived.push(Derived::Post(
                    Notification::new(
                        format!("schedule-failed:{}", run.schedule_id),
                        NotificationKind::Schedule,
                        Priority::High,
                        format!("“{name}” didn’t finish"),
                        run.error.clone().unwrap_or_else(|| {
                            "Open Schedules to see what happened and try again.".to_owned()
                        }),
                        at,
                    )
                    .with_action(NotificationAction::OpenSchedules),
                )),
                RunOutcome::Succeeded => derived.push(Derived::Post(
                    Notification::new(
                        format!("schedule-done:{}", run.schedule_id),
                        NotificationKind::Schedule,
                        Priority::Low,
                        format!("“{name}” finished"),
                        "Its result is in your chats.",
                        at,
                    )
                    .with_action(NotificationAction::OpenSchedules),
                )),
                RunOutcome::Skipped => {}
            }
        }
        // Only runs still in the book need remembering, which keeps this bounded.
        self.seen_runs = finished;
        self.seeded = true;
        derived
    }
}

/// "Cakes section in ux-bakery-site": which agent, and which project it works
/// in. An agent still named after its project goes by its number instead, so
/// the line never reads "ux-notes-app in ux-notes-app".
fn agent_who(card: &crate::code::board::AgentCard) -> String {
    let project = crate::code::board::folder_name(&card.project);
    let title = card.title.trim();
    let name = if title.is_empty() || title == project {
        card.number.map_or_else(
            || "A session".to_owned(),
            |number| format!("Session {number}"),
        )
    } else {
        truncate_chars(title, 60)
    };
    if project.is_empty() {
        name
    } else {
        format!("{name} in {}", truncate_chars(project, 40))
    }
}

/// The first sentence of what an agent said at the end, short enough for one
/// line. The whole reply is in the agent's conversation, one click away.
pub fn summary(text: &str) -> String {
    const MAX: usize = 90;
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let sentence = line
        .char_indices()
        .find(|&(at, c)| {
            matches!(c, '.' | '!' | '?')
                && line[at + c.len_utf8()..].starts_with(char::is_whitespace)
        })
        .map_or(line, |(at, c)| &line[..at + c.len_utf8()]);
    match sentence.char_indices().nth(MAX) {
        Some((cut, _)) => {
            let cut = &sentence[..cut];
            let cut = cut.rsplit_once(' ').map_or(cut, |(head, _)| head);
            format!("{}…", cut.trim_end_matches([',', ';', ':', ' ']))
        }
        None => sentence.to_owned(),
    }
}

/// "just now", "5 min ago", "3 hours ago", "yesterday", "4 days ago": how long
/// ago an item happened, in the words the list shows.
pub fn when(now: Timestamp, at: Timestamp) -> String {
    let minutes = now.0.saturating_sub(at.0).max(0) / 60_000;
    let hours = minutes / 60;
    let days = hours / 24;
    match (minutes, hours, days) {
        (0, _, _) => "just now".to_owned(),
        (minutes, 0, _) => format!("{minutes} min ago"),
        (_, 1, 0) => "1 hour ago".to_owned(),
        (_, hours, 0) => format!("{hours} hours ago"),
        (_, _, 1) => "yesterday".to_owned(),
        (_, _, days) => format!("{days} days ago"),
    }
}

/// Whether a fresh post should also appear as the computer's own notification.
pub fn alerts(notification: &Notification) -> bool {
    notification.priority == Priority::High
        || matches!(
            notification.kind,
            NotificationKind::Update | NotificationKind::Agent
        )
}

/// The one bell item for a newer `version`. The words stay the same while it
/// downloads and when it is ready, and they name that version.
fn release_notice(version: &str, now: Timestamp) -> Notification {
    Notification::new(
        UPDATE_KEY,
        NotificationKind::Update,
        Priority::Normal,
        "A new version of Sovra is released",
        format!(
            "Sovra {version} is out. One click installs it. \
             Your chats and work stay as they are."
        ),
        now,
    )
    .with_action(NotificationAction::InstallUpdate {
        version: version.to_owned(),
    })
}

pub(crate) fn truncate_chars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text.to_owned(),
    }
}

fn truncate_bytes(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut cut = max;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    text[..cut].to_owned()
}

#[cfg(test)]
mod tests;
