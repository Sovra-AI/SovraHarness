//! The agent board: every coding agent on this computer at a glance.
//!
//! A person can have many sessions working at once, in one project or several. This
//! folds the events the runtime already emits into one small card per session: who is
//! working, on what, and above all which ones are waiting for the person. The Code
//! page, the bell, paired phones and the agents themselves (`list_agents`) all read
//! the same card, so they never disagree about what needs attention.
//!
//! Pure. The runtime and the window each fold their own copy from the same events;
//! the clock is passed in.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::bring_in::{self, Blocked};
use super::feature::Feature;
use super::goal::GoalStatus;
use super::inbox::{Delivery, QueuedMessage};
use super::question::QuestionPrompt;
use super::terminal_state::TerminalState;
use super::unfinished::{Interrupted, Leftovers};
use super::visible::visible;
use super::{
    CallState, CodeCall, CodeEvent, CodeSessionSummary, CodeTranscript, MAX_REQUEST_BYTES,
    ProjectPath, Request, TodoStatus, engine, resolve, sovra_worktree,
};
use crate::Timestamp;

/// What **Bring into project** says when the copy holds nothing the project lacks.
pub const NOTHING_TO_BRING_IN: &str = "There is nothing new to bring in.";

/// The words a turn ends with when the person stopped it: not a failure to report.
pub const STOPPED: &str = "Stopped.";
/// The same, when Sovra itself was closed.
pub const STOPPED_BY_CLOSING: &str = "Stopped when Sovra closed.";

/// Files remembered per card, for the overlap warning.
const MAX_FILES: usize = 200;
/// How much of the agent's last reply a card keeps.
const MAX_WORDS: usize = 280;
/// How much of what the person last said a card keeps.
const MAX_SAID: usize = 280;
/// The longest session name made from a request, and the longest branch name.
const MAX_TITLE: usize = 40;
/// Openings that ask nicely but name nothing, longest first.
const POLITE_LEADS: &[&[&str]] = &[
    &["i", "would", "like", "you", "to"],
    &["i", "want", "you", "to"],
    &["i'd", "like", "you", "to"],
    &["can", "you", "please"],
    &["could", "you", "please"],
    &["can", "you"],
    &["could", "you"],
    &["would", "you"],
    &["will", "you"],
    &["help", "me"],
    &["please"],
    &["pls"],
    &["hey"],
    &["hi"],
    &["hello"],
    &["ok"],
    &["okay"],
    &["so"],
    &["now"],
];
/// A name is a few words, not a sentence.
const MAX_TITLE_WORDS: usize = 6;
const MAX_SLUG: usize = 40;
/// How much of a step or question a card shows.
const MAX_LINE: usize = 200;

/// Where an agent stands, in the order the board shows them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    /// Waiting for the person: a step to allow, or a question.
    NeedsYou,
    /// It could not carry on, and the person has not looked yet.
    Stuck,
    /// It finished, and the person has not looked yet.
    Finished,
    Working,
    /// Nothing is running and there is nothing new to see.
    #[default]
    Quiet,
}

impl AgentState {
    pub const ALL: [Self; 5] = [
        Self::NeedsYou,
        Self::Stuck,
        Self::Finished,
        Self::Working,
        Self::Quiet,
    ];

    /// The word on the card, and the heading of its group.
    pub fn label(self) -> &'static str {
        match self {
            Self::NeedsYou => "Needs you",
            Self::Stuck => "Couldn't finish",
            Self::Finished => "Finished",
            Self::Working => "Working",
            Self::Quiet => "Earlier",
        }
    }

    /// Whether the person has something to do or read here.
    pub fn wants_attention(self) -> bool {
        match self {
            Self::NeedsYou | Self::Stuck | Self::Finished => true,
            Self::Working | Self::Quiet => false,
        }
    }
}

/// A file a waiting step would change, for a place that cannot show the change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    pub added: usize,
    pub removed: usize,
}

/// What an agent is waiting for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentAsk {
    /// One step waits on an approval card.
    Step {
        call_id: String,
        /// The step in one line.
        summary: String,
        /// What it will do and where, in one plain sentence to lead with
        /// ([`super::plain::headline`]). The exact step is `request`.
        headline: String,
        /// Everything it asks to do, with its line breaks ([`CodeCall::asks`]).
        request: Request,
        /// The files it would change.
        changes: Vec<ChangedFile>,
        why: Option<String>,
    },
    Question {
        call_id: String,
        questions: Vec<QuestionPrompt>,
    },
}

impl AgentAsk {
    pub fn call_id(&self) -> &str {
        match self {
            Self::Step { call_id, .. } | Self::Question { call_id, .. } => call_id,
        }
    }

    /// Everything that is asked, never shortened: the whole step or every question. For
    /// a place that can wrap and scroll; [`Self::line`] is the one-line form. Why a
    /// step asks is Sovra's own note, so it is apart from it ([`Self::why`]).
    pub fn whole(&self) -> String {
        match self {
            Self::Step { request, .. } => request.shown(MAX_REQUEST_BYTES),
            Self::Question { questions, .. } if questions.is_empty() => {
                "It has a question for you".to_owned()
            }
            Self::Question { questions, .. } => questions
                .iter()
                .map(|question| question.question.trim())
                .collect::<Vec<_>>()
                .join("\n\n"),
        }
    }

    /// Why Sovra asks about a step instead of letting it run.
    pub fn why(&self) -> Option<&str> {
        match self {
            Self::Step { why, .. } => why.as_deref().map(str::trim).filter(|why| !why.is_empty()),
            Self::Question { .. } => None,
        }
    }

    /// [`Self::whole`] when it is short enough to read at a glance in a narrow list.
    /// `None` means a list cannot show all of it, so it must not offer to allow it.
    pub fn brief(&self) -> Option<String> {
        const MAX_CHARS: usize = 200;
        const MAX_LINES: usize = 4;
        if matches!(self, Self::Step { changes, .. } if !changes.is_empty()) {
            return None;
        }
        let whole = self.whole();
        (whole.chars().count() <= MAX_CHARS && whole.lines().count() <= MAX_LINES).then_some(whole)
    }

    /// What is asked, in one plain sentence to lead with.
    pub fn headline(&self) -> String {
        match self {
            Self::Step { headline, .. } => headline.clone(),
            Self::Question { .. } => self.line(),
        }
    }

    /// One line on what is asked.
    pub fn line(&self) -> String {
        match self {
            Self::Step { summary, .. } => short(summary, MAX_LINE),
            Self::Question { questions, .. } => questions.first().map_or_else(
                || "It has a question for you".to_owned(),
                |question| short(&question.question, MAX_LINE),
            ),
        }
    }
}

/// One session on the board.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts, each from its own event; the one state they add up to is `state()`"
)]
pub struct AgentCard {
    pub id: String,
    /// Its own number: given when it first appears, kept while cards re-sort and
    /// across restarts, free again once it is archived. `None` only for an archived
    /// card.
    pub number: Option<u32>,
    pub title: String,
    /// The folder it works in.
    pub folder: String,
    /// The project that folder belongs to: the same for every copy of one project.
    pub project: String,
    /// It works in its own copy (a worktree), so its edits touch nobody else's files.
    pub own_copy: bool,
    pub branch: Option<String>,
    /// Git's last report for this folder, independent of the agent's own file history.
    checkout: Option<String>,
    linked_root: Option<String>,
    /// `None` is Sovra's own helper.
    pub engine: Option<String>,
    pub archived: bool,
    pub state: AgentState,
    /// When it entered that state. For an agent nothing has happened to since Sovra
    /// started this is only when Sovra saw it: never show it as when the agent last
    /// did something, that is [`Self::last_active`].
    pub since: Timestamp,
    /// When the agent itself last did something: worked, wrote or asked. Opening it,
    /// reading it or starting Sovra does not count. `None` when nothing says, and
    /// then nothing is to be said about it.
    pub last_active: Option<Timestamp>,
    /// What it is doing now, or how its last turn ended.
    pub doing: String,
    /// Everything waiting for the person, oldest first.
    pub asks: Vec<AgentAsk>,
    /// Steps finished in this turn.
    pub steps: usize,
    /// Plan items done and in total.
    pub plan: Option<(usize, usize)>,
    /// The overall goal it shares with other agents, when it was started under one.
    pub feature: Option<Feature>,
    /// Files it changed, relative to its folder: in this run of Sovra, and for an
    /// agent in its own copy also what the copy holds that the project does not.
    pub files: BTreeSet<String>,
    /// Whether its folder has a starting point agents can be copied from: `None`
    /// until Sovra has looked.
    pub saved_point: Option<bool>,
    /// Its own copy may hold work the project does not have. Not read from `files`: a
    /// command can change files without Sovra seeing which.
    pub to_bring_in: bool,
    /// Why its work was not brought in the last time **Bring into project** was
    /// pressed, when the person can do something about it. Gone once it works again,
    /// its work is in, or the project's changes were saved.
    pub blocked: Option<Blocked>,
    /// Its own copy was made before work the project has now: **Update this copy
    /// from the project** is offered. As last looked up; `false` until then.
    pub behind: bool,
    /// How the last bring-in, save or request to update its copy went, in the
    /// words the window shows, and whether it went well. A paired phone reads it,
    /// since its request is answered before the work is done. Gone when the agent
    /// starts other work or the next try starts.
    pub copy_note: Option<(String, bool)>,
    /// A bring-in or save runs now: the git failure that ends it is its outcome.
    copy_work: bool,
    /// The model it uses, by its id; `None` follows the project, then the app.
    pub model: Option<String>,
    /// How much it thinks before each step.
    pub thinking: crate::ai_tiers::ThinkingLevel,
    /// The model chosen for it; `None` follows the project, then the app.
    chosen: Option<crate::models::ModelKey>,
    /// What its last request ran on, as Sovra's own helper reported it.
    ran_on: Option<super::RanOn>,
    /// Its model was chosen again since that request started.
    rechosen: bool,
    /// Messages waiting for it that go out by themselves: steered ones at its next
    /// step, queued ones when its turn ends.
    pub waiting: usize,
    /// Messages from other agents held for the person to pass on.
    pub held: usize,
    /// The message a phone's **Send now** sends: the oldest held one, else the oldest
    /// that waits for its turn to end. Never one already going in at its next step
    /// (steered), which sending again would not change.
    pub next_waiting: Option<QueuedMessage>,
    /// The end of its last reply.
    pub last_words: String,
    /// The last thing the person told it, on one line and bounded. Kept here
    /// because a live tail drops old entries. Never another agent's message or a
    /// request Sovra made by itself.
    pub last_said: Option<String>,
    /// The first request it was given, as far as Sovra knows, bounded and cleaned
    /// for telling other agents (`agent_talk::first_request`).
    pub asked: String,
    /// The first items of its plan, bounded and cleaned the same way.
    pub plan_items: Vec<(TodoStatus, String)>,
    /// It has worked since Sovra started, so other agents may be told about it.
    pub active: bool,
    /// Sovra stopped while it was working. It stands under [`AgentState::Stuck`] until
    /// it is carried on or left.
    pub unfinished: Option<Interrupted>,
    /// What is known of programs its interrupted run left going; `None` until Sovra
    /// has looked.
    pub leftovers: Option<Leftovers>,
    /// Its place among the saved sessions, newest first: what orders cards that
    /// nothing has happened to yet.
    place: i64,
    /// What orders it among cards in the same state, latest first: when something last
    /// happened to it. `None`, when nobody knows, comes last.
    moved: Option<Timestamp>,
    /// Steps running now, so `doing` falls back to the right one.
    running: BTreeMap<String, String>,
    /// The group whose notes it was given, or may have read from another agent.
    pub notes_from: Option<crate::chat_group::FromGroup>,
    /// The files each step of the turn that is running changes or asks to change,
    /// by step. Empty outside a turn: see [`Self::changing`].
    claimed: BTreeMap<String, BTreeSet<String>>,
    /// Where its folder lies inside its own copy, `/`-separated: `web` for a
    /// project that is one folder of a larger repository, empty otherwise. What is
    /// reported about the whole copy is named from the copy's top.
    in_copy: String,
    goal_active: bool,
    queued: bool,
    turn: bool,
    /// The words arriving now belong to the reply `last_words` holds.
    replying: bool,
    /// It entered `state` in this run of Sovra, so `since` is a time that was
    /// measured and not only when Sovra first saw the card.
    entered_here: bool,
}

impl AgentCard {
    /// Whether [`Self::said_last`] is only the start of what it said: the board keeps
    /// the beginning of a reply, and a card that shows it says that there is more.
    #[must_use]
    pub fn said_is_cut(&self) -> bool {
        self.last_words.chars().count() >= MAX_WORDS
    }

    /// What it said last, as plain words: cards show it without formatting, so a reply's
    /// marks would only be noise.
    #[must_use]
    pub fn said_last(&self) -> String {
        self.last_words
            .lines()
            // The line that opens or closes a block of code holds no words of its own.
            .filter(|line| !fence(line))
            .map(|line| match line.trim_start_matches('#') {
                // Only a heading's marks: "#12" stays as it is.
                heading if heading.starts_with(' ') && heading.len() < line.len() => heading.trim(),
                _ => line,
            })
            .collect::<Vec<_>>()
            .join("\n")
            .replace("**", "")
            .replace('`', "")
    }

    /// The files it is changing right now, relative to its folder: what the steps of
    /// the turn that is running changed, change or ask to change. Empty as soon as
    /// the turn ends. Another company's tool tells Sovra about a change only when it
    /// asks or reports one, so this can miss files such a tool changes by a command.
    #[must_use]
    pub fn changing(&self) -> BTreeSet<&str> {
        self.claimed
            .values()
            .flatten()
            .map(String::as_str)
            .collect()
    }

    /// It is not working, and its own copy is known to hold files the project does
    /// not have yet: "finished, not yet in the project". Other agents are still told
    /// about it, also after Sovra restarted.
    #[must_use]
    pub fn waits_to_be_brought_in(&self) -> bool {
        self.own_copy && self.to_bring_in && !self.turn && !self.files.is_empty()
    }

    fn new(session: &CodeSessionSummary, now: Timestamp) -> Self {
        let mut card = Self {
            id: session.id.clone(),
            since: session.last_active.unwrap_or(now),
            moved: session.last_active,
            ..Self::default()
        };
        card.describe(session);
        // What it did before this run of Sovra is not known, so it can be offered.
        card.to_bring_in = card.own_copy;
        card
    }

    fn describe(&mut self, session: &CodeSessionSummary) {
        super::title::display(&session.title).clone_into(&mut self.title);
        let project = project_of(session);
        if self.folder != session.folder || self.project != project {
            self.linked_root = None;
            self.checkout = None;
            self.branch = None;
            self.saved_point = None;
        }
        self.folder.clone_from(&session.folder);
        self.project = project;
        let made = sovra_worktree(std::path::Path::new(&session.folder));
        self.own_copy = session.worktree_root.is_some() || made.is_some();
        let top = session
            .worktree_root
            .clone()
            .or_else(|| made.map(|(_, copy)| copy.to_string_lossy().into_owned()));
        self.in_copy = match top.map(|top| resolve(&top, &session.folder)) {
            Some(ProjectPath::Inside(inside)) => inside,
            Some(ProjectPath::Outside(_)) | None => String::new(),
        };
        self.engine.clone_from(&session.engine);
        self.model = session.model.as_ref().map(|key| key.model_id.clone());
        self.chosen.clone_from(&session.model);
        self.thinking = session.thinking;
        self.feature.clone_from(&session.feature);
        self.archived = session.archived;
        self.number = session.number.filter(|_| !session.archived);
        self.last_active = self.last_active.max(session.last_active);
    }

    /// The project's folder name, as people call it.
    pub fn project_name(&self) -> &str {
        folder_name(&self.project)
    }

    /// A display hint only. Even a stale or malformed Git reply can name
    /// only a directory in the current agent's already-known folder path.
    pub(crate) fn linked_root(&self) -> Option<&str> {
        self.linked_root.as_deref().filter(|root| {
            super::valid_worktree_root(&self.folder, root)
                && matches!(resolve(root, &self.folder), ProjectPath::Inside(_))
        })
    }

    /// A short line that identifies the working folder even while the agent is busy.
    pub fn workspace_label(&self) -> String {
        match (self.own_copy, self.checkout.as_deref()) {
            (true, Some(name)) => format!("Own copy · {name}"),
            (true, None) => "Own copy".to_owned(),
            (false, Some(name)) if self.linked_root().is_some() => format!("Worktree · {name}"),
            (false, Some(name)) => format!("Project · {name}"),
            (false, None) => "Project folder".to_owned(),
        }
    }

    /// The complete working location, including the feature the agent belongs to.
    pub fn workspace_details(&self) -> String {
        let mut words = self.workspace_label();
        if let Some(feature) = &self.feature {
            words.push_str("\nGoal · ");
            words.push_str(&feature.heading());
        }
        words.push('\n');
        if let Some(root) = self.linked_root() {
            words.push_str("Worktree · ");
            words.push_str(&visible(root));
            if !same_folder(root, &self.folder) {
                words.push_str("\nFolder · ");
                words.push_str(&visible(&self.folder));
            }
        } else {
            words.push_str(&visible(&self.folder));
        }
        words
    }

    /// Who does the work here: `Claude`, `Codex`, `Sovra`.
    pub fn helper(&self) -> &str {
        self.engine.as_deref().map_or(engine::BUILT_IN_NAME, |id| {
            engine::engine(id).map_or(id, |known| known.name)
        })
    }

    /// `my-app · feat/login · Claude`: where and who, for the line under the title.
    pub fn place(&self) -> String {
        self.place_with(self.helper())
    }

    /// Where it works, then `who`: `my-app · main · Sovra · Claude Haiku 5.5`.
    pub fn place_with(&self, who: &str) -> String {
        let mut parts = vec![self.project_name().to_owned()];
        parts.extend(self.branch.clone());
        parts.push(who.to_owned());
        parts.join(" · ")
    }

    /// When it entered its state, only when that happened in this run of Sovra.
    /// `None` for a card nothing has happened to since Sovra started: how long it
    /// has stood like that is not known, so no waiting time is to be shown.
    #[must_use]
    pub fn waiting_since(&self) -> Option<Timestamp> {
        self.entered_here.then_some(self.since)
    }

    /// The folder it works in, by name, and its branch: what a person tells the
    /// sessions of one project apart by. A session that works in the project's
    /// own folder is named "project folder", since that folder's name is the
    /// project's and says nothing more.
    #[must_use]
    pub fn seat_place(&self) -> super::cockpit::Place {
        let name = if !self.own_copy && same_folder(&self.folder, &self.project) {
            super::cockpit::PROJECT_FOLDER.to_owned()
        } else {
            // A project that is one folder of a larger repository works in that
            // folder of its copy: the copy's own name is what tells copies apart.
            let folder = self.folder.trim_end_matches(['/', '\\']);
            let top = folder
                .replace('\\', "/")
                .strip_suffix(self.in_copy.as_str())
                .filter(|_| !self.in_copy.is_empty())
                // Both separators are one byte, so the lengths agree.
                .map_or(folder, |top| &folder[..top.len()]);
            visible(folder_name(top)).into_owned()
        };
        super::cockpit::Place {
            name,
            branch: self.branch.clone(),
            own_copy: self.own_copy,
        }
    }

    /// Notes what the person just told it. A message from another agent is not
    /// the person's voice, and neither is a request Sovra made by itself.
    fn told(&mut self, prompt: &str, from_agent: bool) {
        if !from_agent && let Some(said) = said_by_person(prompt) {
            self.last_said = Some(said);
        }
    }

    /// What Sovra's own helper runs on now: while it works, what the running
    /// request was started on, even when another model was chosen meanwhile (that
    /// one takes hold from its next step). Otherwise what its next request will
    /// use: the chosen model, else what it last ran on when it follows the project
    /// or the app. `None` for another helper, and when Sovra cannot tell.
    pub fn runs_on(&self) -> Option<super::RanOn> {
        if self.engine.is_some() {
            return None;
        }
        if self.turn {
            return self
                .ran_on
                .clone()
                .or_else(|| self.chosen.clone().map(super::RanOn::Model));
        }
        match &self.chosen {
            Some(key) => Some(super::RanOn::Model(key.clone())),
            // Chosen back to "follow the project" since: what that is shows once it runs.
            None if self.rechosen => None,
            None => self.ran_on.clone(),
        }
    }

    fn enter(&mut self, state: AgentState, now: Timestamp) {
        if self.state != state {
            self.state = state;
            self.since = now;
            self.moved = Some(now);
            self.entered_here = true;
        }
    }

    /// Where the card stands once its asks or turn changed.
    fn settle(&mut self, now: Timestamp) {
        if !self.asks.is_empty() {
            self.doing = self.asks.first().map(AgentAsk::line).unwrap_or_default();
            self.enter(AgentState::NeedsYou, now);
        } else if self.turn {
            self.doing = self
                .running
                .values()
                .next_back()
                .cloned()
                .unwrap_or_else(|| "Thinking…".to_owned());
            self.enter(AgentState::Working, now);
        }
    }

    fn started(&mut self, now: Timestamp) {
        self.to_bring_in = self.own_copy;
        // It is at work on it: what stopped its work last time may be settled now.
        self.blocked = None;
        self.copy_note = None;
        self.turn = true;
        self.active = true;
        self.last_active = Some(now);
        self.replying = false;
        self.asks.clear();
        self.running.clear();
        self.claimed.clear();
        self.steps = 0;
        self.settle(now);
    }

    fn call(&mut self, call: &CodeCall, now: Timestamp) {
        self.replying = false;
        // Being declined or stopped is done to it; so is being asked about again. A step
        // that failed by itself is followed by the agent saying something.
        let asked = self.asks.iter().any(|ask| ask.call_id() == call.call_id);
        if match call.state {
            CallState::Asking => !asked,
            CallState::Running | CallState::Background | CallState::Done => true,
            CallState::Declined | CallState::Refused | CallState::Failed => false,
        } {
            self.last_active = Some(now);
        }
        self.asks.retain(
            |ask| !matches!(ask, AgentAsk::Step { call_id, .. } if *call_id == call.call_id),
        );
        let running = self.running.remove(&call.call_id).is_some();
        self.claim(call);
        match call.state {
            CallState::Asking => self.asks.push(AgentAsk::Step {
                call_id: call.call_id.clone(),
                summary: visible(&call.summary).into_owned(),
                headline: visible(&super::plain::headline(call, self.project_name())).into_owned(),
                request: call.asks(),
                changes: call
                    .changes()
                    .map(|change| ChangedFile {
                        path: visible(&change.path).into_owned(),
                        added: change.added,
                        removed: change.removed,
                    })
                    .collect(),
                why: call.note.clone(),
            }),
            CallState::Running => {
                self.running
                    .insert(call.call_id.clone(), short(&call.summary, MAX_LINE));
            }
            CallState::Done => {
                for change in call.changes() {
                    if self.files.len() < MAX_FILES {
                        self.files.insert(claim_path(&self.folder, &change.path));
                    }
                }
            }
            CallState::Background
            | CallState::Declined
            | CallState::Refused
            | CallState::Failed => {}
        }
        if call.state.settled() && (running || call.state == CallState::Done) {
            self.steps += 1;
        }
        // A step outside a turn (a background command ending) changes nothing here.
        if self.turn || !self.asks.is_empty() {
            self.settle(now);
        }
    }

    /// Notes the files a step changes while its turn runs, and forgets them when the
    /// step came to nothing. A step that is done keeps them until the turn ends: the
    /// agent is most likely still working on those files.
    fn claim(&mut self, call: &CodeCall) {
        match call.state {
            CallState::Asking | CallState::Running | CallState::Background | CallState::Done => {
                let held: usize = self.claimed.values().map(BTreeSet::len).sum();
                let paths: BTreeSet<String> = call
                    .changes()
                    .map(|change| claim_path(&self.folder, &change.path))
                    .filter(|path| !path.is_empty())
                    .take(MAX_FILES.saturating_sub(held))
                    .collect();
                // Only in a turn, or waiting on a card: a background command that
                // ends later changes nothing here.
                if !paths.is_empty() && (self.turn || call.state == CallState::Asking) {
                    self.claimed.insert(call.call_id.clone(), paths);
                }
            }
            CallState::Declined | CallState::Refused | CallState::Failed => {
                self.claimed.remove(&call.call_id);
            }
        }
    }

    fn ended(&mut self, error: Option<&str>, now: Timestamp) {
        // Stopping it, or closing Sovra, is not something the agent did. What could not
        // be saved may be told on the lines after.
        let stopped = error
            .and_then(|error| error.lines().next())
            .is_some_and(|words| matches!(words, STOPPED | STOPPED_BY_CLOSING));
        if !stopped {
            self.last_active = Some(now);
        }
        self.turn = false;
        self.asks.clear();
        self.running.clear();
        self.claimed.clear();
        match error {
            Some(STOPPED) => {
                "Stopped by you".clone_into(&mut self.doing);
                self.enter(AgentState::Quiet, now);
            }
            Some(STOPPED_BY_CLOSING) => {
                "Stopped".clone_into(&mut self.doing);
                self.enter(AgentState::Quiet, now);
            }
            Some(error) => {
                self.doing = short(error, MAX_LINE);
                self.enter(AgentState::Stuck, now);
            }
            // The goal's review or the next queued message follows at once: saying
            // "Finished" now would call the person over for nothing.
            None if self.goal_active || self.queued => {
                "Carrying on…".clone_into(&mut self.doing);
                self.enter(AgentState::Working, now);
            }
            None => self.finish(now),
        }
        // A command the person ran themselves does not carry the agent on.
        self.interrupted(now);
    }

    /// Stands as interrupted, if it is and nothing runs.
    fn interrupted(&mut self, now: Timestamp) {
        if let Some(interrupted) = &self.unfinished
            && !self.turn
        {
            self.doing = interrupted.line();
            self.enter(AgentState::Stuck, now);
        }
    }

    fn finish(&mut self, now: Timestamp) {
        self.doing = first_line(&self.last_words).unwrap_or_else(|| "Finished".to_owned());
        self.enter(AgentState::Finished, now);
    }

    /// Where the program in a terminal session stands. It reports no steps and no
    /// questions, so the state is taken as told: quiet long enough means it waits
    /// for the person.
    fn terminal(&mut self, state: TerminalState, working_on: &str, now: Timestamp) {
        let line = short(working_on, MAX_LINE);
        let otherwise = state.words();
        let stands = match state {
            TerminalState::Starting | TerminalState::Working => AgentState::Working,
            TerminalState::Waiting { .. } => AgentState::NeedsYou,
            TerminalState::Ended { ok: true } => AgentState::Finished,
            TerminalState::Ended { ok: false } => AgentState::Stuck,
        };
        self.turn = match state {
            TerminalState::Starting | TerminalState::Working => true,
            TerminalState::Waiting { .. } | TerminalState::Ended { .. } => false,
        };
        // Told again in the same state (only its line changed) is no new activity,
        // and waiting is the program doing nothing.
        if self.turn || self.state != stands {
            self.last_active = Some(now);
        }
        if self.turn {
            self.active = true;
            // It is at work again: what stopped its work last time may be settled.
            self.to_bring_in = self.own_copy;
            self.blocked = None;
        }
        self.doing = if line.is_empty() {
            otherwise.to_owned()
        } else {
            line
        };
        self.enter(stands, now);
    }

    fn said(&mut self, text: &str) {
        if !self.replying {
            self.last_words.clear();
            self.replying = true;
        }
        // The start of the closing reply is its point; the rest is in the session.
        let room = MAX_WORDS.saturating_sub(self.last_words.chars().count());
        self.last_words.extend(text.chars().take(room));
    }
}

/// Every session's card.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentBoard {
    pub terminal: std::sync::Arc<super::terminal_agents::Snapshot>,
    /// Latest review or progress, shared with paired devices. Never stores instructions.
    pub integration: Option<std::sync::Arc<super::integration::Report>>,
    cards: BTreeMap<String, AgentCard>,
    /// The runtime's saved sessions arrived; until then an empty board means
    /// "not looked yet", not "no agents".
    pub loaded: bool,
    /// The other helpers installed on this computer, by id.
    pub helpers: Vec<String>,
    /// Those of them nobody is signed in to, as far as Sovra has heard.
    pub signed_out: BTreeSet<String>,
    /// Every name a session has had in this run, as a letter writes it. A message
    /// from a session that was renamed or removed since still carries its old name.
    names: BTreeSet<String>,
}

impl AgentBoard {
    pub fn get(&self, id: &str) -> Option<&AgentCard> {
        self.cards.get(id)
    }

    /// A refresh can observe edits made outside Sovra. Refresh only display
    /// labels. The bounded preview cannot establish authorship, a worktree
    /// boundary or the full set of files to commit.
    pub(super) fn refresh_checkout_labels(
        &mut self,
        project: &str,
        repo: &super::git_map::Repository,
    ) {
        for (index, row) in repo.rows.iter().take(repo.worktrees).enumerate() {
            let (Some(status), Some(tree)) = (&row.status, &row.worktree) else {
                continue;
            };
            let checkout = status.checkout_label();
            for card in self.cards.values_mut().filter(|card| {
                same_folder(&card.folder, &tree.path)
                    || (index == 0 && same_folder(&card.folder, project))
            }) {
                card.branch.clone_from(&status.branch);
                card.checkout = Some(checkout.clone());
            }
        }
    }

    /// The same board with only the agents of `project`; all of them for `None`.
    /// The Code page shows one project at a time ([`super::projects`]).
    #[must_use]
    pub fn in_project(&self, project: Option<&str>) -> Self {
        let Some(project) = project else {
            return self.clone();
        };
        Self {
            cards: self
                .cards
                .iter()
                .filter(|(_, card)| same_folder(&card.project, project))
                .map(|(id, card)| (id.clone(), card.clone()))
                .collect(),
            integration: self
                .integration
                .clone()
                .filter(|r| same_folder(&r.project, project)),
            terminal: self.terminal.in_project(project),
            loaded: self.loaded,
            helpers: self.helpers.clone(),
            signed_out: self.signed_out.clone(),
            // All of them: the project of a removed session is no longer known.
            names: self.names.clone(),
        }
    }

    /// The cards a person sees: what needs them first, then newest first.
    pub fn cards(&self) -> Vec<&AgentCard> {
        let mut cards: Vec<&AgentCard> =
            self.cards.values().filter(|card| !card.archived).collect();
        cards.sort_by(|a, b| {
            a.state
                .cmp(&b.state)
                // Whoever has waited longest is asked about first; elsewhere the
                // latest change is the interesting one.
                .then_with(|| match a.state {
                    AgentState::NeedsYou => a.since.cmp(&b.since),
                    _ => b.moved.cmp(&a.moved),
                })
                .then_with(|| a.place.cmp(&b.place))
        });
        cards
    }

    /// The same cards in an order that never changes while they work: by their own
    /// number. What the Agents page lays its panes out in, so nothing moves when an
    /// agent starts needing the person.
    pub fn by_number(&self) -> Vec<&AgentCard> {
        let mut cards: Vec<&AgentCard> =
            self.cards.values().filter(|card| !card.archived).collect();
        cards.sort_by(|a, b| {
            // A card without a number (a session list from before numbers) goes last.
            (a.number.is_none(), a.number, a.place, &a.id).cmp(&(
                b.number.is_none(),
                b.number,
                b.place,
                &b.id,
            ))
        });
        cards
    }

    /// Agents Sovra stopped in the middle of their work that are offered Carry on,
    /// by number.
    pub fn interrupted(&self) -> Vec<&AgentCard> {
        self.by_number()
            .into_iter()
            .filter(|card| {
                !card.turn
                    && card
                        .unfinished
                        .as_ref()
                        .is_some_and(|interrupted| !interrupted.dismissed())
            })
            .collect()
    }

    /// The interrupted agents that **Carry on all** carries on: none was in the middle
    /// of a step, and none is known to have left a program going. The others are for
    /// the person to look at one by one.
    pub fn carry_on_together(&self) -> Vec<&AgentCard> {
        self.interrupted()
            .into_iter()
            .filter(|card| {
                card.unfinished
                    .as_ref()
                    .is_some_and(Interrupted::nothing_unfinished)
                    && card
                        .leftovers
                        .as_ref()
                        .is_none_or(|leftovers| leftovers.programs().is_empty())
            })
            .collect()
    }

    /// The agents that get a pane on the Agents page, in number order: the first
    /// `always` of them whatever they are doing, and of the rest those something
    /// is happening to, and the one being attended to. An agent's place among the
    /// first `always` depends on the numbers alone, so their panes never move
    /// because another agent starts or stops working.
    pub fn paned(&self, attended: Option<&str>, always: usize) -> Vec<&AgentCard> {
        self.by_number()
            .into_iter()
            .enumerate()
            .filter(|(place, card)| {
                *place < always
                    || card.state != AgentState::Quiet
                    || attended == Some(card.id.as_str())
            })
            .map(|(_, card)| card)
            .collect()
    }

    /// The agent with this number, for "go to agent 3".
    pub fn numbered(&self, number: u32) -> Option<&AgentCard> {
        self.cards
            .values()
            .find(|card| !card.archived && card.number == Some(number))
    }

    /// The agent after `id` in number order (before it when `forward` is false),
    /// going round at the ends. With no `id`, or one that is not on the board, the
    /// first (or last) agent.
    pub fn neighbour(&self, id: Option<&str>, forward: bool) -> Option<&AgentCard> {
        let cards = self.by_number();
        let at = id.and_then(|id| cards.iter().position(|card| card.id == id));
        let next = match (at, forward) {
            (Some(at), true) => (at + 1) % cards.len(),
            (Some(at), false) => (at + cards.len() - 1) % cards.len(),
            (None, true) => 0,
            (None, false) => cards.len().checked_sub(1)?,
        };
        cards.get(next).copied()
    }

    /// The next agent waiting for the person after `id` in number order, going
    /// round; `id` itself only when it is the only one waiting. An agent that was
    /// interrupted and not yet carried on or left waits too: it is in the count
    /// that sends the person looking ([`Self::wants_a_look`]).
    pub fn next_needing_you(&self, id: Option<&str>) -> Option<&AgentCard> {
        let cards = self.by_number();
        let start = id
            .and_then(|id| cards.iter().position(|card| card.id == id))
            .map_or(0, |at| at + 1);
        (0..cards.len())
            .map(|step| cards[(start + step) % cards.len()])
            .find(|card| card.state == AgentState::NeedsYou || card.unfinished.is_some())
    }

    /// Every project with an agent on the board, by name.
    pub fn projects(&self) -> Vec<String> {
        let mut projects: Vec<String> = self
            .cards
            .values()
            .filter(|card| !card.archived)
            .map(|card| card.project.clone())
            .collect();
        projects.sort_by(|a, b| folder_name(a).cmp(folder_name(b)).then_with(|| a.cmp(b)));
        projects.dedup();
        projects
    }

    /// Whether an agent can be given its own copy of the project at `folder` right
    /// now, without anything being asked first. `None` when Sovra has not looked,
    /// or has no agent working in that folder itself to look through.
    pub fn can_copy(&self, folder: &str) -> Option<bool> {
        let mut known = None;
        for card in self.cards.values().filter(|card| !card.archived) {
            if !same_folder(&card.project, folder) {
                continue;
            }
            // A copy exists only of a project that has something to copy.
            if card.own_copy {
                return Some(true);
            }
            if same_folder(&card.folder, folder) && card.saved_point.is_some() {
                known = card.saved_point;
            }
        }
        known
    }

    /// The other helpers that can be given work now: here and signed in.
    pub fn ready_helpers(&self) -> impl Iterator<Item = &'static engine::CodeEngine> {
        engine::ENGINES.iter().filter(|known| {
            self.helpers.iter().any(|id| id == known.id) && !self.signed_out.contains(known.id)
        })
    }

    /// The helpers that need something first, with what: `needs_sign_in` or
    /// `not_installed`.
    pub fn helpers_to_set_up(
        &self,
    ) -> impl Iterator<Item = (&'static engine::CodeEngine, engine::HelperState)> {
        engine::ENGINES.iter().filter_map(|known| {
            if !self.helpers.iter().any(|id| id == known.id) {
                Some((known, engine::HelperState::NotInstalled))
            } else if self.signed_out.contains(known.id) {
                Some((known, engine::HelperState::NeedsSignIn))
            } else {
                None
            }
        })
    }

    /// Agents the person should look at: waiting for an answer, or interrupted when
    /// Sovra stopped and not yet carried on or left. The mark beside Code shows it,
    /// so someone who opens Sovra after a crash sees it from any page.
    pub fn wants_a_look(&self) -> usize {
        self.cards
            .values()
            .filter(|card| !card.archived)
            .filter(|card| card.state == AgentState::NeedsYou || card.unfinished.is_some())
            .count()
    }

    pub fn count(&self, state: AgentState) -> usize {
        self.cards
            .values()
            .filter(|card| !card.archived && card.state == state)
            .count()
    }

    /// Every other agent in the same project, for `list_agents` and for deciding
    /// whether a new one should get its own copy.
    pub fn others_in_project<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a AgentCard> {
        let project = self.cards.get(id).map(|card| card.project.as_str());
        self.cards.values().filter(move |card| {
            !card.archived
                && card.id != id
                && project.is_some_and(|project| card.project == project)
        })
    }

    /// The group whose notes this agent was given, or may have read from another one.
    /// What it writes can hold them.
    pub fn notes_from(&self, id: &str) -> Option<crate::chat_group::FromGroup> {
        self.cards.get(id)?.notes_from
    }

    /// Whether an unarchived agent already works in this project's own folder.
    pub fn folder_in_use(&self, folder: &str) -> bool {
        self.cards.values().any(|card| {
            !card.archived
                && same_folder(&card.folder, folder)
                && matches!(card.state, AgentState::Working | AgentState::NeedsYou)
        })
    }

    /// Files `id` changed that another agent in its project changed too, each with
    /// that agent's title. Copies are separate, so nothing is lost; the two changes
    /// have to be put together at the end, and it is better to know early.
    pub fn overlaps(&self, id: &str) -> Vec<(String, String)> {
        let card = self.cards.get(id);
        card.into_iter()
            .flat_map(|card| self.overlapping(card))
            .map(|(path, other)| (path.clone(), other.title.clone()))
            .collect()
    }

    /// How many [`Self::overlaps`] there are for one of the board's cards.
    pub fn overlap_count(&self, card: &AgentCard) -> usize {
        self.overlapping(card).count()
    }

    fn overlapping<'a>(
        &'a self,
        card: &'a AgentCard,
    ) -> impl Iterator<Item = (&'a String, &'a AgentCard)> {
        self.others_in_project(&card.id)
            // One that finished before Sovra restarted still holds its changes.
            .filter(|other| other.state != AgentState::Quiet || other.waits_to_be_brought_in())
            // Two agents in one copy (a fork of an agent shares its copy) hold the
            // same files there: nothing of theirs has to be put together.
            .filter(move |other| {
                !(card.own_copy && other.own_copy && same_folder(&other.folder, &card.folder))
            })
            .flat_map(move |other| {
                let shared = card.files.intersection(&other.files);
                shared.map(move |path| (path, other))
            })
    }

    /// The other agents started under the same overall goal as `id`.
    pub fn others_on_feature<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a AgentCard> {
        let feature = self
            .cards
            .get(id)
            .and_then(|card| card.feature.as_ref())
            .map(|feature| feature.id.as_str());
        self.cards.values().filter(move |card| {
            !card.archived
                && card.id != id
                && feature.is_some_and(|feature| {
                    card.feature
                        .as_ref()
                        .is_some_and(|other| other.id == feature)
                })
        })
    }

    /// The first of `paths` that another agent is changing right now in the very
    /// folder `id` works in, with who has it. Agents in separate copies cannot
    /// overwrite each other, so they are never in each other's way here: their
    /// changes meet when they are brought into the project ([`Self::overlaps`]).
    pub fn held_by_another<'p>(
        &self,
        id: &str,
        paths: impl IntoIterator<Item = &'p str>,
    ) -> Option<Held> {
        let me = self.cards.get(id)?;
        paths.into_iter().find_map(|path| {
            let path = claim_path(&me.folder, path);
            self.cards
                .values()
                .filter(|other| {
                    !other.archived && other.id != id && same_folder(&other.folder, &me.folder)
                })
                .find(|other| {
                    other
                        .claimed
                        .values()
                        .flatten()
                        .any(|held| same_file(held, &path, NAMES_IGNORE_CASE))
                })
                .map(|other| Held {
                    path: visible(&path).into_owned(),
                    number: other.number,
                    title: visible(&other.title).into_owned(),
                    helper: other.helper().to_owned(),
                })
        })
    }

    fn card(&mut self, id: &str) -> Option<&mut AgentCard> {
        self.cards.get_mut(id)
    }

    /// Folds one event. Returns the session whose card may have changed.
    pub fn apply<'e>(&mut self, event: &'e CodeEvent, now: Timestamp) -> Option<&'e str> {
        match event {
            CodeEvent::TerminalAgents(snapshot) => {
                self.terminal = snapshot.clone();
                None
            }
            CodeEvent::Integration(report) => {
                self.integration = Some(report.clone());
                None
            }
            CodeEvent::Loaded { sessions, .. } => {
                self.loaded = true;
                self.cards
                    .retain(|id, _| sessions.iter().any(|session| session.id == *id));
                for (place, session) in (0i64..).zip(sessions) {
                    self.describe(session, now);
                    if let Some(card) = self.card(&session.id) {
                        card.place = place;
                    }
                }
                None
            }
            CodeEvent::Opened(session) => {
                let new = !self.cards.contains_key(&session.id);
                self.describe(session, now);
                // Just opened, so it is the one the person is looking for.
                if new && let Some(card) = self.card(&session.id) {
                    card.moved = Some(now);
                }
                Some(&session.id)
            }
            CodeEvent::Renamed { session_id, title } => {
                self.card(session_id)?.title.clone_from(title);
                self.names.insert(letter_name(title));
                Some(session_id)
            }
            CodeEvent::TerminalAgent {
                session_id,
                state,
                working_on,
            } => {
                let card = self.card(session_id)?;
                // A late word from a program that is being ended with its session.
                if !card.archived {
                    card.terminal(*state, working_on, now);
                }
                Some(session_id)
            }
            CodeEvent::EngineChanged { session_id, engine } => {
                self.card(session_id)?.engine.clone_from(engine);
                Some(session_id)
            }
            CodeEvent::Archived { session_id } => {
                let card = self.card(session_id)?;
                card.archived = true;
                card.number = None;
                card.turn = false;
                card.asks.clear();
                card.claimed.clear();
                card.enter(AgentState::Quiet, now);
                Some(session_id)
            }
            CodeEvent::Git { session_id, status } => {
                // A switch changes the checkout for every agent sharing that
                // folder. Other worktrees of the project keep their own status.
                let folder = self.get(session_id)?.folder.clone();
                let checkout = status.as_ref().map(super::GitStatus::checkout_label);
                let branch = status.as_ref().and_then(|git| git.branch.clone());
                let linked_root = status.as_ref().and_then(|git| git.linked_root.clone());
                for other in self
                    .cards
                    .values_mut()
                    .filter(|c| same_folder(&c.folder, &folder))
                {
                    other.branch.clone_from(&branch);
                    other.checkout.clone_from(&checkout);
                    other.linked_root.clone_from(&linked_root);
                    other.saved_point =
                        Some(status.as_ref().is_some_and(|git| git.commit.is_some()));
                }
                let card = self.card(session_id)?;
                // What is changed in its own copy is its own work. In a folder
                // agents share, nothing says whose a changed file is.
                if card.own_copy {
                    // The status names files from the top of the copy; the card
                    // names them from its folder, as its steps do.
                    let inside: Vec<String> = status
                        .iter()
                        .flat_map(|status| &status.files)
                        .filter_map(|file| within(&card.in_copy, &file.path))
                        .map(|path| claim_path(&card.folder, path))
                        .filter(|path| !path.is_empty())
                        .collect();
                    for path in inside {
                        if card.files.len() < MAX_FILES {
                            card.files.insert(path);
                        }
                    }
                }
                Some(session_id)
            }
            CodeEvent::StartingPointSaved { folder, .. } => {
                for card in self.cards.values_mut() {
                    if same_folder(&card.folder, folder) || same_folder(&card.project, folder) {
                        card.saved_point = Some(true);
                    }
                }
                None
            }
            CodeEvent::EngineSignIn { engine, sign_in } => {
                if sign_in.is_some() {
                    self.signed_out.insert(engine.clone());
                } else {
                    self.signed_out.remove(engine);
                }
                None
            }
            CodeEvent::ConversationRestored {
                session_id,
                transcript,
            }
            | CodeEvent::Peeked {
                session_id,
                transcript: Some(transcript),
                ..
            } => {
                // Only when nothing was said in this run: that would be later than
                // anything saved.
                let said = self
                    .get(session_id)
                    .filter(|card| card.last_said.is_none())
                    .and_then(|_| self.last_said_in(transcript));
                let card = self.card(session_id)?;
                if said.is_some() {
                    card.last_said = said;
                }
                if card.last_words.is_empty() {
                    card.last_words = last_reply(transcript);
                }
                // A peek is only the end of a conversation; its first words are not
                // the first request.
                if card.asked.is_empty() && matches!(event, CodeEvent::ConversationRestored { .. })
                {
                    card.asked = super::agent_talk::first_request_in(transcript);
                }
                Some(session_id)
            }
            CodeEvent::TurnStarted { session_id, prompt } => {
                let from_agent = self.is_from_an_agent(prompt);
                let card = self.card(session_id)?;
                card.told(prompt, from_agent);
                if card.asked.is_empty() {
                    card.asked = super::agent_talk::first_request(prompt);
                }
                card.started(now);
                // Sovra's own request about its copy: the conversation shows this
                // line for it, and so does the card until the agent answers.
                if [bring_in::FIT_SHOWN, bring_in::UPDATE_SHOWN].contains(&prompt.as_str()) {
                    card.copy_note = Some((prompt.clone(), true));
                }
                Some(session_id)
            }
            CodeEvent::Steered { session_id, prompt } => {
                let from_agent = self.is_from_an_agent(prompt);
                self.card(session_id)?.told(prompt, from_agent);
                Some(session_id)
            }
            CodeEvent::CompactionStarted { session_id }
            | CodeEvent::ContinuationStarted { session_id } => {
                self.card(session_id)?.started(now);
                Some(session_id)
            }
            CodeEvent::Delta {
                session_id,
                thinking,
                text,
            } => {
                let card = self.card(session_id)?;
                card.last_active = Some(now);
                if !thinking {
                    card.said(text);
                }
                Some(session_id)
            }
            CodeEvent::Call { session_id, call } => {
                self.card(session_id)?.call(call, now);
                Some(session_id)
            }
            CodeEvent::Todos { session_id, items } => {
                let done = items
                    .iter()
                    .filter(|item| item.status == TodoStatus::Completed)
                    .count();
                let card = self.card(session_id)?;
                card.plan = (!items.is_empty()).then_some((done, items.len()));
                card.plan_items = super::agent_talk::plan_items(items);
                Some(session_id)
            }
            CodeEvent::Question {
                session_id,
                call_id,
                questions,
            } => {
                let card = self.card(session_id)?;
                let asked = card.asks.iter().any(|ask| ask.call_id() == call_id);
                card.asks.retain(|ask| ask.call_id() != call_id);
                if let Some(questions) = questions {
                    if !asked {
                        card.last_active = Some(now);
                    }
                    card.asks.push(AgentAsk::Question {
                        call_id: call_id.clone(),
                        questions: questions.clone(),
                    });
                }
                card.settle(now);
                Some(session_id)
            }
            CodeEvent::Inbox {
                session_id,
                messages,
            } => {
                let card = self.card(session_id)?;
                let held = |message: &&QueuedMessage| message.delivery == Delivery::Held;
                card.held = messages.iter().filter(held).count();
                card.waiting = messages.len() - card.held;
                card.queued = card.waiting > 0;
                card.next_waiting = messages
                    .iter()
                    .find(held)
                    .or_else(|| {
                        messages
                            .iter()
                            .find(|message| message.delivery == Delivery::Queue)
                    })
                    .cloned();
                Some(session_id)
            }
            CodeEvent::GoalChanged { session_id, goal } => {
                let card = self.card(session_id)?;
                let was = card.goal_active;
                card.goal_active = goal
                    .as_ref()
                    .is_some_and(|goal| goal.status == GoalStatus::Active);
                // The review that follows a goal's last turn is what finishes it.
                if was && !card.goal_active && !card.turn && card.state == AgentState::Working {
                    match goal {
                        Some(goal) if goal.status == GoalStatus::Paused => {
                            card.doing = short(
                                goal.reason.as_deref().unwrap_or("The goal is paused."),
                                MAX_LINE,
                            );
                            card.enter(AgentState::Stuck, now);
                        }
                        _ => card.finish(now),
                    }
                }
                Some(session_id)
            }
            CodeEvent::TurnEnded {
                session_id, error, ..
            } => {
                self.card(session_id)?.ended(error.as_deref(), now);
                Some(session_id)
            }
            CodeEvent::Unfinished {
                session_id,
                interrupted,
            } => {
                let card = self.card(session_id)?;
                let was = card.unfinished.is_some();
                card.unfinished.clone_from(interrupted);
                if interrupted.is_none() {
                    card.leftovers = None;
                }
                card.interrupted(now);
                if was && interrupted.is_none() && !card.turn && card.state == AgentState::Stuck {
                    "Stopped".clone_into(&mut card.doing);
                    card.enter(AgentState::Quiet, now);
                }
                Some(session_id)
            }
            CodeEvent::Leftovers {
                session_id,
                leftovers,
            } => {
                self.card(session_id)?.leftovers = Some(leftovers.clone());
                Some(session_id)
            }
            CodeEvent::Seen { session_id } => {
                let card = self.card(session_id)?;
                if matches!(card.state, AgentState::Finished | AgentState::Stuck)
                    && card.unfinished.is_none()
                {
                    card.enter(AgentState::Quiet, now);
                }
                Some(session_id)
            }
            CodeEvent::CopyChanges { session_id, files } => {
                let card = self.card(session_id)?;
                let folder = card.folder.clone();
                let known = files
                    .iter()
                    .map(|path| claim_path(&folder, path))
                    .filter(|path| !path.is_empty())
                    .take(MAX_FILES);
                if card.turn {
                    // It is at work: what it changes meanwhile is told by its steps.
                    card.files.extend(known);
                } else {
                    card.files = known.collect();
                    // This was looked up, not guessed: nothing there, nothing to offer.
                    card.to_bring_in = card.own_copy && !card.files.is_empty();
                }
                Some(session_id)
            }
            // Its changes are in the project now; they overlap with nobody.
            CodeEvent::BroughtIn { session_id, .. } => {
                let card = self.card(session_id)?;
                card.files.clear();
                card.to_bring_in = false;
                card.blocked = None;
                card.copy_work = false;
                card.copy_note = Some((bring_in::BROUGHT_IN.to_owned(), true));
                Some(session_id)
            }
            CodeEvent::NotBroughtIn {
                session_id,
                blocked,
            } => {
                let card = self.card(session_id)?;
                card.copy_work = false;
                card.copy_note = Some((blocked.words(&card.title), false));
                card.blocked = Some(blocked.clone());
                Some(session_id)
            }
            CodeEvent::CopyWorkStarted { session_id } => {
                let card = self.card(session_id)?;
                card.copy_work = true;
                card.copy_note = None;
                Some(session_id)
            }
            CodeEvent::CopyBehind { session_id, behind } => {
                self.card(session_id)?.behind = *behind;
                Some(session_id)
            }
            // What stood in the way is saved now: it can be brought in.
            CodeEvent::ProjectChangesSaved { session_id, .. } => {
                let card = self.card(session_id)?;
                if matches!(card.blocked, Some(Blocked::Unsaved { .. })) {
                    card.blocked = None;
                }
                card.copy_work = false;
                card.copy_note = Some((bring_in::CHANGES_SAVED.to_owned(), true));
                Some(session_id)
            }
            // Everything it made is in the project already: stop offering it.
            CodeEvent::GitFailed {
                session_id,
                message,
            } if message == NOTHING_TO_BRING_IN => {
                let card = self.card(session_id)?;
                card.to_bring_in = false;
                card.blocked = None;
                card.copy_work = false;
                card.copy_note = Some((NOTHING_TO_BRING_IN.to_owned(), true));
                Some(session_id)
            }
            // How a bring-in or save ended: the words the window shows for it, which
            // are Sovra's own (git's own output goes to the log). Other git actions
            // are not about its copy.
            CodeEvent::GitFailed {
                session_id,
                message,
            } if self
                .cards
                .get(session_id)
                .is_some_and(|card| card.copy_work) =>
            {
                let card = self.card(session_id)?;
                card.copy_work = false;
                card.copy_note = Some((message.clone(), false));
                Some(session_id)
            }
            CodeEvent::ModelChanged { session_id, model } => {
                let card = self.card(session_id)?;
                card.model = model.as_ref().map(|key| key.model_id.clone());
                card.chosen.clone_from(model);
                card.rechosen = true;
                Some(session_id)
            }
            CodeEvent::ModelInUse { session_id, on } => {
                let card = self.card(session_id)?;
                card.ran_on = Some(on.clone());
                card.rechosen = false;
                Some(session_id)
            }
            CodeEvent::NotesFrom { session_id, from } => {
                self.card(session_id)?.notes_from = Some(*from);
                Some(session_id)
            }
            CodeEvent::ThinkingChanged { session_id, level } => {
                self.card(session_id)?.thinking = *level;
                Some(session_id)
            }
            CodeEvent::EnginesFound { engines } => {
                self.helpers.clone_from(engines);
                None
            }
            CodeEvent::GoalAccepted { .. }
            | CodeEvent::SubagentCounts(_)
            | CodeEvent::GitMap(_)
            | CodeEvent::Projects(_)
            | CodeEvent::FolderMissing { .. }
            | CodeEvent::Peeked { .. }
            | CodeEvent::AgentNotStarted { .. }
            | CodeEvent::AgentsTold { .. }
            | CodeEvent::AgentFolderMissing { .. }
            | CodeEvent::StartingPointNeeded { .. }
            | CodeEvent::CopyNotPossible { .. }
            | CodeEvent::FolderSuggested { .. }
            | CodeEvent::InstructionsLoaded { .. }
            | CodeEvent::ModeChanged { .. }
            | CodeEvent::LanguageChanged { .. }
            | CodeEvent::AgentChanged { .. }
            | CodeEvent::Console { .. }
            | CodeEvent::LiveOutput { .. }
            | CodeEvent::AskedByPhone
            | CodeEvent::OpenedByPhone { .. }
            | CodeEvent::SuggestedServices { .. }
            | CodeEvent::Reviewed { .. }
            | CodeEvent::Attached { .. }
            | CodeEvent::Redone { .. }
            | CodeEvent::RedoAvailable { .. }
            | CodeEvent::AgentsListed { .. }
            | CodeEvent::EngineOptions { .. }
            | CodeEvent::ChoicesHeld { .. }
            | CodeEvent::EngineInstall { .. }
            | CodeEvent::DraftSaved { .. }
            | CodeEvent::DraftFailed { .. }
            | CodeEvent::SessionIdle { .. }
            | CodeEvent::Usage { .. }
            | CodeEvent::Preparing { .. }
            | CodeEvent::Undone { .. }
            | CodeEvent::DeviceChanged { .. }
            | CodeEvent::Committed { .. }
            | CodeEvent::GitFailed { .. }
            | CodeEvent::ApprovalSaved { .. }
            | CodeEvent::ApprovalsCleared { .. }
            | CodeEvent::SlashCommandsLoaded { .. }
            | CodeEvent::Notice { .. }
            | CodeEvent::UnusedSettings { .. }
            | CodeEvent::Error(_)
            | CodeEvent::BoardAccess { .. }
            | CodeEvent::Folder { .. }
            | CodeEvent::FileOpened { .. }
            | CodeEvent::FileClosed { .. }
            | CodeEvent::FileSaved { .. }
            | CodeEvent::FilesFound { .. }
            | CodeEvent::FileFailed { .. } => None,
        }
    }

    /// Whether `prompt` is a message from another agent as the conversation shows
    /// it (`From <its name>: …`, [`super::agent_talk::shown`]). Only a name a
    /// session has had in this run counts, so the person's own "From now on: …"
    /// is theirs. A name the sender no longer has counts too: it wrote under it.
    #[must_use]
    pub fn is_from_an_agent(&self, prompt: &str) -> bool {
        let Some(rest) = prompt.trim_start().strip_prefix(LETTER_LEAD) else {
            return false;
        };
        self.names.iter().any(|name| {
            !name.is_empty()
                && rest
                    .strip_prefix(name.as_str())
                    .is_some_and(|after| after.starts_with(':'))
        })
    }

    /// The last thing the person said in a saved conversation.
    ///
    /// A saved conversation does not record who wrote a request, and a letter in
    /// it may carry a name its sender had before Sovra was last started, which
    /// nothing here remembers. So anything shaped like a letter is passed over:
    /// showing an older message of the person's is a smaller mistake than telling
    /// them they said what another session wrote.
    fn last_said_in(&self, transcript: &CodeTranscript) -> Option<String> {
        transcript
            .entries
            .iter()
            .rev()
            .find_map(|entry| match entry {
                super::CodeEntry::Prompt(prompt)
                    if !self.is_from_an_agent(prompt) && !letter_shaped(prompt) =>
                {
                    said_by_person(prompt)
                }
                super::CodeEntry::Prompt(_)
                | super::CodeEntry::Reply { .. }
                | super::CodeEntry::Call(_)
                | super::CodeEntry::Notice { .. } => None,
            })
    }

    fn describe(&mut self, session: &CodeSessionSummary, now: Timestamp) {
        self.cards
            .entry(session.id.clone())
            .and_modify(|card| card.describe(session))
            .or_insert_with(|| AgentCard::new(session, now));
        if let Some(card) = self.cards.get(&session.id) {
            self.names.insert(letter_name(&card.title));
        }
    }
}

/// A file another agent is changing right now, in the folder both work in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub path: String,
    /// The agent that has it.
    pub number: Option<u32>,
    pub title: String,
    pub helper: String,
}

impl Held {
    fn who(&self, label: &str) -> String {
        let title = self.title.replace('"', "'");
        match self.number {
            Some(number) => format!("{label} {number} \"{title}\" ({})", self.helper),
            None => format!("{label} \"{title}\" ({})", self.helper),
        }
    }

    /// What the person reads on the step that was not made.
    pub fn note(&self) -> String {
        let who = self.who("Session");
        format!(
            "Not changed: {} is being changed in another session right now. {who} has it.",
            self.path
        )
    }

    /// What the helper that wanted the file is told. It is Sovra's own words about
    /// another agent, so it says it gives no instruction of that agent's.
    pub fn told(&self) -> String {
        format!(
            "Sovra did not make this change: {} is changing {} right now, in this same folder, and two agents writing one file would overwrite each other. Do not write it another way, and not with a command either. Work on something else first, or tell that agent what you need with message_agent. When it has finished, read the file again before you change it.",
            self.who("agent"),
            self.path
        )
    }
}

/// A path as files are compared between agents: relative to the agent's `folder`
/// and `/`-separated, worked out the way the file layer itself finds the file
/// ([`super::resolve`]), so `src/./app.rs`, `src//app.rs`, `lib/../src/app.rs` and
/// the full path all name `src/app.rs`. A file outside the folder keeps its whole
/// normalised path: it is no file of it.
pub fn claim_path(folder: &str, path: &str) -> String {
    let path = path.trim();
    match resolve(folder.trim(), path) {
        ProjectPath::Inside(inside) => inside,
        ProjectPath::Outside(_) if !is_absolute(folder) => {
            // A folder that is not a full path says nothing about where a full
            // path lies; the spelling is still made one.
            match resolve("/", path) {
                ProjectPath::Inside(inside) if is_absolute(path) => format!("/{inside}"),
                ProjectPath::Inside(inside) | ProjectPath::Outside(inside) => inside,
            }
        }
        ProjectPath::Outside(outside) => outside,
    }
}

fn is_absolute(path: &str) -> bool {
    matches!(resolve(path.trim(), ""), ProjectPath::Inside(_))
}

/// Whether this computer's disks take `App.rs` and `app.rs` for one file, as they
/// do on a Mac and on Windows unless set up otherwise.
const NAMES_IGNORE_CASE: bool = cfg!(any(target_os = "macos", target_os = "windows"));

/// Whether two compared paths name one file.
fn same_file(a: &str, b: &str, ignore_case: bool) -> bool {
    a == b || (ignore_case && a.to_lowercase() == b.to_lowercase())
}

/// A file's path in the repository that holds an agent's folder, as the agent's
/// folder names it: without `prefix`, the folder's own place in that repository.
/// `None` for a file that is not in the folder.
fn within<'p>(prefix: &str, path: &'p str) -> Option<&'p str> {
    if prefix.is_empty() {
        return Some(path);
    }
    path.strip_prefix(prefix)?.strip_prefix('/')
}

/// Gives every open session its own number and takes it back from archived ones.
/// A number a session already has is never changed; a session without one gets the
/// lowest number nobody holds, so 1 to 9 stay in use. Returns whether anything
/// changed, so the caller knows to save.
///
/// `sessions` is newest first, as the session book keeps it. Sessions that have no
/// number yet are numbered oldest first, so a list saved before numbers existed
/// reads 1, 2, 3 in the order the agents were started. Should two sessions hold the
/// same number (a damaged file), the newer one is given another.
pub fn number_sessions(sessions: &mut [CodeSessionSummary]) -> bool {
    let mut changed = false;
    let mut taken = BTreeSet::new();
    for session in sessions.iter_mut().rev() {
        let keeps = !session.archived
            && session
                .number
                .is_some_and(|number| number > 0 && taken.insert(number));
        if !keeps && session.number.take().is_some() {
            changed = true;
        }
    }
    let mut free = 1u32..;
    for session in sessions.iter_mut().rev() {
        if session.archived || session.number.is_some() {
            continue;
        }
        session.number = free.by_ref().find(|number| !taken.contains(number));
        changed = true;
    }
    changed
}

/// The folder every copy of one project shares.
pub fn project_of(session: &CodeSessionSummary) -> String {
    session.project.clone().unwrap_or_else(|| {
        sovra_worktree(std::path::Path::new(&session.folder)).map_or_else(
            || session.folder.clone(),
            |(main, _)| main.to_string_lossy().into_owned(),
        )
    })
}

/// A session name from its first request: a few of its own words, whole, without
/// the politeness around them. `Could you please change the colour of the h1
/// heading to green?` becomes `Change the colour of the h1`. Every helper's agent
/// is named this way; Sovra's own helper may later name it better
/// ([`super::title`]).
pub fn title_for(prompt: &str) -> String {
    let line = first_line(prompt).unwrap_or_default();
    // The first sentence or clause says what the work is.
    let mut text = line.as_str();
    for stop in [
        ". ", "? ", "! ", "; ", " — ", " - ", ": ", ", and ", ", then ",
    ] {
        if let Some((head, _)) = text.split_once(stop)
            && !head.trim().is_empty()
        {
            text = head;
        }
    }
    let mut words: Vec<&str> = text.split_whitespace().collect();
    // Politeness and filler at the start name nothing.
    while let Some(skip) = POLITE_LEADS.iter().find_map(|lead| {
        let said = words.len() > lead.len()
            && words.iter().zip(lead.iter()).all(|(word, polite)| {
                word.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'')
                    .eq_ignore_ascii_case(polite)
            });
        said.then_some(lead.len())
    }) {
        words.drain(..skip);
    }
    // A few whole words, never one cut in half.
    let mut kept: Vec<&str> = Vec::new();
    let mut length = 0;
    for word in words {
        let added = word.chars().count() + usize::from(!kept.is_empty());
        if kept.len() == MAX_TITLE_WORDS || (length + added > MAX_TITLE && !kept.is_empty()) {
            break;
        }
        kept.push(word);
        length += added;
    }
    // Ending on "the" or "to" reads as cut off.
    while kept.len() > 1
        && kept.last().is_some_and(|word| {
            matches!(
                word.to_lowercase().as_str(),
                "a" | "an"
                    | "the"
                    | "to"
                    | "of"
                    | "and"
                    | "or"
                    | "in"
                    | "on"
                    | "at"
                    | "for"
                    | "with"
                    | "from"
                    | "by"
                    | "my"
                    | "our"
                    | "your"
                    | "its"
                    | "into"
                    | "so"
                    | "that"
                    | "this"
                    | "it"
                    | "please"
            )
        })
    {
        kept.pop();
    }
    let joined = kept.join(" ");
    let joined = joined.trim_end_matches(|c: char| {
        matches!(
            c,
            '.' | ',' | ';' | ':' | '!' | '?' | '…' | '-' | '—' | '(' | '"' | '\''
        )
    });
    let mut chars = joined.chars();
    let title: String = chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default();
    let title = if title.chars().count() > MAX_TITLE {
        short(&title, MAX_TITLE)
    } else {
        title
    };
    super::normalize_session_title(&title).unwrap_or_else(|| super::NEW_AGENT_TITLE.to_owned())
}

/// The name a checkpoint is saved under for an agent's work: its title, or, when
/// that title was shortened with "…", the whole first line of the request it
/// came from, so the saved name is never cut off.
pub fn checkpoint_name(title: &str, first_request: Option<&str>) -> String {
    const MAX_NAME: usize = 200;
    let Some(start) = title.strip_suffix('…') else {
        return title.to_owned();
    };
    let whole = first_request
        .and_then(|request| {
            request
                .lines()
                .map(|line| line.trim().trim_start_matches(['#', '*', '-', '>', ' ']))
                .find(|line| !line.is_empty())
        })
        .map(|line| line.replace(['*', '`'], ""))
        .filter(|line| line.starts_with(start.trim_end()));
    match whole {
        Some(line) if line.chars().count() <= MAX_NAME => line,
        _ => start.trim_end().to_owned(),
    }
}

/// A branch name from a request: `Fix the login page` becomes
/// `sovra/fix-the-login-page`.
pub fn branch_for(prompt: &str) -> String {
    let mut slug = String::new();
    for word in first_line(prompt)
        .unwrap_or_default()
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(6)
    {
        if slug.len() + word.len() > MAX_SLUG {
            break;
        }
        if !slug.is_empty() {
            slug.push('-');
        }
        slug.push_str(&word.to_ascii_lowercase());
    }
    if slug.is_empty() {
        slug.push_str("agent");
    }
    format!("sovra/{slug}")
}

/// The last part of a path, written either way round.
pub fn folder_name(folder: &str) -> &str {
    let trimmed = folder.trim_end_matches(['/', '\\']);
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(folder)
}

fn same_folder(a: &str, b: &str) -> bool {
    a.trim_end_matches(['/', '\\']) == b.trim_end_matches(['/', '\\'])
}

fn last_reply(transcript: &CodeTranscript) -> String {
    transcript
        .entries
        .iter()
        .rev()
        .find_map(|entry| match entry {
            super::CodeEntry::Reply { text, .. } if !text.trim().is_empty() => {
                Some(text.chars().take(MAX_WORDS).collect())
            }
            _ => None,
        })
        .unwrap_or_default()
}

/// How the conversation starts a message from another agent
/// ([`super::agent_talk::shown`]).
const LETTER_LEAD: &str = "From ";

/// A session's name as a letter writes it: without double quotes
/// ([`super::agent_talk::letter`]).
fn letter_name(title: &str) -> String {
    title.replace('"', "'")
}

/// Whether `prompt` starts the way a letter is shown, `From <a name>: …`,
/// whoever the name is.
fn letter_shaped(prompt: &str) -> bool {
    prompt
        .trim_start()
        .strip_prefix(LETTER_LEAD)
        .and_then(|rest| rest.lines().next())
        .and_then(|line| line.split_once(':'))
        .is_some_and(|(name, _)| !name.trim().is_empty())
}

/// Whether `prompt`, as a conversation keeps it, is something the person wrote:
/// not shaped like a letter from another session, and not a request Sovra made
/// by itself or a button they pressed. Nothing records who wrote a message, so
/// the doubtful ones are not called theirs ([`AgentBoard::is_from_an_agent`]).
pub(crate) fn written_by_person(prompt: &str) -> bool {
    !letter_shaped(prompt) && said_by_person(prompt).is_some()
}

/// `prompt` as a card keeps it for "You last said": the person's own words on
/// one line, nothing hidden, bounded. `None` when it has no words, is Sovra's own
/// request about a copy, or is a button they pressed and not something they said.
fn said_by_person(prompt: &str) -> Option<String> {
    if [
        bring_in::FIT_SHOWN,
        bring_in::UPDATE_SHOWN,
        super::unfinished::CARRY_ON_SHOWN,
    ]
    .contains(&prompt.trim())
    {
        return None;
    }
    // A request about a goal is shown in Sovra's wording around what they typed.
    let prompt = super::goal::own_words(prompt).unwrap_or(prompt);
    let shown = visible(prompt);
    let mut words = shown.split_whitespace();
    let mut said = words.next()?.to_owned();
    for word in words {
        said.push(' ');
        said.push_str(word);
    }
    if said.chars().count() > MAX_SAID {
        said = said.chars().take(MAX_SAID).collect::<String>();
        said.truncate(said.trim_end().len());
        said.push('…');
    }
    Some(said)
}

/// The first line with words on it, without Markdown's marks, shortened.
///
/// A line that only opens or closes a block of code is passed over: its one word
/// names a language ("text", "sh"), and is not something the helper said.
fn first_line(text: &str) -> Option<String> {
    lines_said(text)
        .map(|line| line.trim_start_matches(['#', '*', '-', '>', ' ']))
        .find(|line| !line.is_empty())
        .map(|line| short(&line.replace(['*', '`'], ""), MAX_LINE))
}

/// The first line of `text` that says something, as it was written: blank
/// lines are passed over, and so is a line that only opens or closes a block
/// of code, so a reply that is nothing but a block is told by what is in it.
/// Everything that shows "the first line" of what was said takes it from here.
pub(crate) fn line_said(text: &str) -> Option<&str> {
    lines_said(text).next()
}

/// The lines of `text` that say something ([`line_said`]).
fn lines_said(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .filter(|line| !fence(line))
        .map(str::trim)
        .filter(|line| !line.is_empty())
}

/// Whether `line` only opens or closes a block of code in Markdown.
fn fence(line: &str) -> bool {
    let line = line.trim();
    line.starts_with("```") || line.starts_with("~~~")
}

fn short(text: &str, max: usize) -> String {
    let text = text.lines().next().unwrap_or_default().trim();
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let cut: String = text.chars().take(max).collect();
    format!("{}…", cut.trim_end())
}

#[cfg(test)]
#[path = "board_tests.rs"]
pub(crate) mod tests;
