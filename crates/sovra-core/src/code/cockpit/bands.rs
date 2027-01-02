//! What the presence bar and the focus band say about a session.
//!
//! A seat is one session in the presence bar; seats stay in number order so nothing
//! moves when one starts needing the person. The focus band is the session in
//! front: who it is, where it works, what it is for and what was last said.

use super::{Item, Need, Waiting, pill_words, position};
use crate::Timestamp;
use crate::code::board::{AgentAsk, AgentCard, AgentState};
use crate::code::goal::{self, GoalState, GoalStatus};
use crate::code::tail::{LiveTail, TailKind};
use crate::code::terminal_agents::Provider;

/// What a session that works in the project's own folder is called: that folder
/// is named after the project, which every seat already shares.
pub const PROJECT_FOLDER: &str = "project folder";
/// What the line of a session says that does nothing and has nothing to say.
pub const READY_FOR_A_TASK: &str = "Ready for a task";

/// The first words of a step Sovra's own helper asks for, as its summary
/// writes them (`tools::ToolAction::summary`): after one of these the line
/// reads "Asks to run …". Anything else is said after "Asks:".
const ASKED_VERBS: [&str; 11] = [
    "Run", "Edit", "Write", "Read", "Patch", "List", "Find", "Search", "Fetch", "Load", "Update",
];

const MS_PER_MINUTE: i64 = 60_000;
const MINUTES_PER_HOUR: u32 = 60;
const HOURS_PER_DAY: u32 = 24;

/// How long a session has waited, in words, from the whole minutes of
/// [`Focus::pill`]: "4 min", "3 hours", "2 days". Whole hours from an hour on
/// and whole days from a day on, since nobody reads "600 min" as ten hours.
#[must_use]
pub fn waited(minutes: u32) -> String {
    let hours = minutes / MINUTES_PER_HOUR;
    let days = hours / HOURS_PER_DAY;
    match (days, hours) {
        (0, 0) => format!("{minutes} min"),
        (0, 1) => "1 hour".to_owned(),
        (0, hours) => format!("{hours} hours"),
        (1, _) => "1 day".to_owned(),
        (days, _) => format!("{days} days"),
    }
}

/// Where a session works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The folder by name, or [`PROJECT_FOLDER`].
    pub name: String,
    pub branch: Option<String>,
    /// It is the session's own copy, so its edits touch nobody else's files.
    pub own_copy: bool,
}

/// One session in the presence bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seat {
    pub id: String,
    pub number: Option<u32>,
    /// The name of the work ([`title`]): what tells this seat from the others.
    pub title: String,
    /// [`Place::name`]: where it works, whatever the seat is titled.
    pub place: String,
    /// `#3 Grok · Grok 4`, `#7 Sovra`, `#2 Codex`: `name`, then `model`.
    pub who: String,
    /// `#3 Grok`: its number and the program, without the model.
    pub name: String,
    /// What it runs on, when that is known. Apart from `name` so it can be
    /// drawn quieter.
    pub model: Option<String>,
    /// The program that does the work, by its id ([`AgentCard::engine`]). `None`
    /// is Sovra's own helper. Its letters are [`monogram`].
    pub engine: Option<String>,
    /// What it waits for, else what it is doing, as one line ([`doing`]):
    /// "Asks to run npm test", "Stuck: …", "Finished: 3 files changed".
    pub doing: String,
    /// How many files it changed, as far as Sovra knows ([`AgentCard::files`]).
    pub files: usize,
    /// Why it waits. While this is set, it says how the seat looks and reads:
    /// an interrupted session is a request here and stuck in `state`.
    pub need: Option<Need>,
    /// The state pill in words, the same as the focus band's ([`Focus::pill`]).
    pub pill: &'static str,
    /// Where it stands on the board, for a seat that does not wait.
    pub state: AgentState,
    /// It is the one in front.
    pub front: bool,
}

/// A seat per card, in the order given: number order, never re-sorted. `model`
/// names what a session runs on when that is known.
#[must_use]
pub fn seats(
    cards: &[&AgentCard],
    queue: &[Waiting],
    model: &dyn Fn(&AgentCard) -> Option<String>,
    front: Option<&Item>,
) -> Vec<Seat> {
    cards
        .iter()
        .map(|card| {
            let item = Item::Session(card.id.clone());
            let need = need_of(queue, &item);
            let model = known(model(card));
            Seat {
                number: card.number,
                title: title(card),
                place: card.seat_place().name,
                who: who(card, model.as_deref()),
                name: name(card),
                model,
                engine: card.engine.clone(),
                doing: doing(card, need),
                files: card.files.len(),
                need,
                pill: pill_words(card),
                state: card.state,
                front: front == Some(&item),
                id: card.id.clone(),
            }
        })
        .collect()
}

impl Seat {
    /// `#5 dark-mode`: what a line about this session calls it in the
    /// conversation and on the message box ("To #5 dark-mode", "You to #5
    /// dark-mode"). A session with no name of its own work is called by its
    /// program: `#7 Sovra`.
    #[must_use]
    pub fn tag(&self) -> String {
        if self.title == PROJECT_FOLDER {
            return self.name.clone();
        }
        match self.number {
            Some(number) => format!("#{number} {}", self.title),
            None => self.title.clone(),
        }
    }
}

/// The name of the work a session does, for the first line of its seat: its
/// own copy's folder when it has one, else the name the session has, and the
/// plain "project folder" only for a session that was never named. Where it
/// works is still [`AgentCard::seat_place`].
#[must_use]
pub fn title(card: &AgentCard) -> String {
    let place = card.seat_place().name;
    if place != PROJECT_FOLDER {
        return place;
    }
    let own = card.title.trim();
    if own.is_empty() || crate::code::title::is_untitled(own, &card.folder) {
        place
    } else {
        own.to_owned()
    }
}

/// What a session waits for or is doing, in one line that says which: "Asks to
/// run npm test", "Asks: freeze the clock, or fix the cause?", "Stuck: the
/// model could not be reached", "Finished: 3 files changed". A session at work
/// says what it does with nothing before it, and one with nothing to say is
/// "Ready for a task". `need` is why it waits ([`super::queue`]).
#[must_use]
pub fn doing(card: &AgentCard, need: Option<Need>) -> String {
    let said = card.doing.trim();
    let led = |lead: &str| {
        if said.is_empty() || said == lead {
            lead.to_owned()
        } else {
            format!("{lead}: {said}")
        }
    };
    match need {
        // An interrupted session asks nothing yet: its line is already a
        // sentence on where Sovra stopped.
        Some(Need::Request) if card.unfinished.is_some() => said.to_owned(),
        Some(Need::Request) => card.asks.first().map_or_else(|| led("Asks"), asked),
        Some(Need::Stuck) => led("Stuck"),
        Some(Need::CheckFailing) => led(Need::CheckFailing.pill()),
        // How much it changed says more than the first words of its reply,
        // which the card shows in full. Whether tests pass is not known here.
        Some(Need::Ready) => match card.files.len() {
            0 => led("Finished"),
            1 => "Finished: 1 file changed".to_owned(),
            files => format!("Finished: {files} files changed"),
        },
        None if said.is_empty() && card.state == AgentState::Quiet => READY_FOR_A_TASK.to_owned(),
        // Dealt with here and not yet moved on: what it asked still stands,
        // and is still said as something asked. While an answer is held the
        // seat keeps its lead ("Asks to run …"), never the bare step.
        None => card.asks.first().map_or_else(|| said.to_owned(), asked),
    }
}

/// What `ask` asks, as the line of a seat: "Asks to run npm test" for a step,
/// "Asks: freeze the clock, or fix the cause?" for a question.
fn asked(ask: &AgentAsk) -> String {
    match ask {
        AgentAsk::Step { .. } => asks_to(&ask.line()),
        AgentAsk::Question { .. } => format!("Asks: {}", ask.line()),
    }
}

/// "Asks to run npm test" for a step whose line starts with a verb Sovra
/// wrote, "Asks: …" for any other, so no program's own wording is bent into a
/// sentence it does not fit.
fn asks_to(line: &str) -> String {
    match asked_verb(line) {
        Some((verb, rest)) => format!("Asks to {verb} {rest}"),
        None => format!("Asks: {}", line.trim()),
    }
}

/// The verb Sovra wrote first in a step's `line`, in small letters, and the
/// step without it: `("run", "npm test")` for "Run npm test". `None` for a
/// line in any other wording. Every place that says the verb itself ("Asks to
/// run", "Wants to run") takes the rest from here, so the verb is said once.
pub(super) fn asked_verb(line: &str) -> Option<(String, &str)> {
    let line = line.trim();
    ASKED_VERBS.iter().find_map(|verb| {
        let rest = line.strip_prefix(verb)?;
        let bare = rest.trim_start();
        // A whole word, with something after it.
        (bare.len() < rest.len() && !bare.is_empty()).then(|| (verb.to_lowercase(), bare))
    })
}

/// `model` when it says something.
pub(super) fn known(model: Option<String>) -> Option<String> {
    model
        .map(|model| model.trim().to_owned())
        .filter(|model| !model.is_empty())
}

/// The letters a program is known by on its round mark: `Cl` for Claude, `Cx` for
/// Codex, `Gk` for Grok, `Oc` for `OpenCode`, `Ag` for Antigravity and `S` for
/// Sovra's own helper (`None`). A program Sovra has no letters for shows the
/// first two letters of its id, so two unknown programs are still told apart.
#[must_use]
pub fn monogram(engine: Option<&str>) -> String {
    let known = match engine {
        None => "S",
        Some("claude") => "Cl",
        Some("codex") => "Cx",
        Some("grok") => "Gk",
        Some("opencode") => "Oc",
        Some("antigravity") => "Ag",
        Some(other) => {
            let mut letters = other.chars().filter(|letter| letter.is_alphanumeric());
            let first = letters.next().map(|letter| letter.to_ascii_uppercase());
            let second = letters.next().map(|letter| letter.to_ascii_lowercase());
            let own: String = first.into_iter().chain(second).collect();
            return if own.is_empty() { "?".to_owned() } else { own };
        }
    };
    known.to_owned()
}

/// The engine id a program run in its own terminal is known by, for its round
/// mark ([`monogram`]). It is the id a managed session of the same program has,
/// so both wear the same letters: the command that starts Antigravity is `agy`,
/// its engine is `antigravity`.
#[must_use]
pub const fn provider_engine(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "claude",
        Provider::Codex => "codex",
        Provider::Grok => "grok",
        Provider::Antigravity => "antigravity",
        Provider::Gemini => "gemini",
        Provider::OpenCode => "opencode",
    }
}

fn need_of(queue: &[Waiting], item: &Item) -> Option<Need> {
    queue
        .iter()
        .find(|waiting| waiting.item == *item)
        .map(|waiting| waiting.need)
}

/// `#3 Grok`: what a session is called in a line about it ("Allow once for #3
/// Grok"), the same as the reducer says it aloud.
#[must_use]
pub fn name(card: &AgentCard) -> String {
    who(card, None)
}

/// `#3 Grok · Grok 4`: its number, the program, and the model only when one is
/// known. A session whose program has not run in this run of Sovra is `#3 Grok`.
pub(super) fn who(card: &AgentCard, model: Option<&str>) -> String {
    let mut who = card
        .number
        .map_or_else(String::new, |number| format!("#{number} "));
    who.push_str(card.helper());
    if let Some(model) = model.map(str::trim).filter(|model| !model.is_empty()) {
        who.push_str(" · ");
        who.push_str(model);
    }
    who
}

/// What the session is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoalLine {
    /// Its own goal, else the goal it shares with other sessions.
    Goal(String),
    /// No goal was set: the first thing it was asked.
    FirstRequest(String),
    /// "No goal yet. Give it something to do."
    None,
}

impl GoalLine {
    /// The words, when there are any.
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Goal(text) | Self::FirstRequest(text) => Some(text),
            Self::None => None,
        }
    }
}

/// The line under the goal: the latest thing worth knowing before deciding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Context {
    YouLastSaid(String),
    LastStep(String),
    ItSaid(String),
    Nothing,
}

/// The header of the session in front.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Focus {
    /// `name`, then `model`: the whole heading, for a label read aloud.
    pub who: String,
    /// `#3 Grok`: its number and the program.
    pub name: String,
    /// What it runs on, when that is known: drawn quieter after the name.
    pub model: Option<String>,
    /// The program that does the work, by its id; `None` is Sovra's own
    /// helper. Its letters are [`monogram`].
    pub engine: Option<String>,
    /// The name of the work ([`title`]).
    pub title: String,
    pub place: Place,
    /// The state in words, and whole minutes waited when that was measured:
    /// `("Needs you", Some(4))` reads "Needs you · waiting 4 min" ([`waited`]).
    pub pill: (&'static str, Option<u32>),
    pub goal: GoalLine,
    pub context: Context,
    /// Its place among what waits and how many wait ([`position`]).
    pub position: (Option<usize>, usize),
}

/// The focus band for `card`. `goal` is the session's own goal, `tail` its live
/// conversation and `model` what it runs on, each when known.
#[must_use]
pub fn focus(
    card: &AgentCard,
    goal: Option<&GoalState>,
    tail: Option<&LiveTail>,
    model: Option<&str>,
    queue: &[Waiting],
    now: Timestamp,
) -> Focus {
    let item = Item::Session(card.id.clone());
    let goal = goal_line(card, goal);
    let model = known(model.map(str::to_owned));
    Focus {
        who: who(card, model.as_deref()),
        name: name(card),
        model,
        engine: card.engine.clone(),
        title: title(card),
        place: card.seat_place(),
        pill: pill(card, need_of(queue, &item), now),
        context: context(card, &goal, tail),
        goal,
        position: position(queue, Some(&item)),
    }
}

fn pill(card: &AgentCard, need: Option<Need>, now: Timestamp) -> (&'static str, Option<u32>) {
    let Some(need) = need else {
        // Not in the queue while it still stands so: the person dealt with it
        // here and the board has not caught up. The same words, without a time.
        return (pill_words(card), None);
    };
    (need.pill(), waited_minutes(card, need, now))
}

/// Whole minutes `card` has been kept waiting for `need`, when that was
/// measured in this run of Sovra and is worth saying.
pub(super) fn waited_minutes(card: &AgentCard, need: Need, now: Timestamp) -> Option<u32> {
    match need {
        // How long it has been kept from working. Finished work is not kept from
        // anything, so it is not timed.
        Need::Request | Need::Stuck | Need::CheckFailing => card
            .waiting_since()
            .map(|since| now.millis().saturating_sub(since.millis()) / MS_PER_MINUTE)
            .and_then(|minutes| u32::try_from(minutes).ok())
            // "waiting 0 min" says nothing.
            .filter(|minutes| *minutes > 0),
        Need::Ready => None,
    }
}

/// What `card`'s session is for: its own goal (`goal`) while that stands, else
/// the goal it shares, else the first thing it was asked.
#[must_use]
pub fn goal_line(card: &AgentCard, goal: Option<&GoalState>) -> GoalLine {
    let own = goal
        .filter(|goal| match goal.status {
            GoalStatus::Active | GoalStatus::Paused => true,
            GoalStatus::Complete => false,
        })
        .map(|goal| goal.objective.trim());
    let shared = card.feature.as_ref().map(|feature| feature.goal.trim());
    if let Some(text) = own.or(shared).filter(|text| !text.is_empty()) {
        return GoalLine::Goal(text.to_owned());
    }
    let asked = unquoted(&card.asked);
    if asked.is_empty() {
        GoalLine::None
    } else {
        GoalLine::FirstRequest(asked.to_owned())
    }
}

/// `text` without the quotation marks around the whole of it: the band says whose
/// words they are, so marks would be said twice.
fn unquoted(text: &str) -> &str {
    let text = text.trim();
    [('\'', '\''), ('"', '"'), ('‘', '’'), ('“', '”')]
        .iter()
        .find_map(|(open, close)| text.strip_prefix(*open)?.strip_suffix(*close))
        .map_or(text, str::trim)
}

fn context(card: &AgentCard, goal: &GoalLine, tail: Option<&LiveTail>) -> Context {
    if let Some(said) = card.last_said.as_deref()
        && !goal.text().is_some_and(|goal| says_the_same(said, goal))
    {
        return Context::YouLastSaid(said.to_owned());
    }
    let step = tail.and_then(|tail| {
        tail.entries().rev().find_map(|entry| match entry.kind {
            TailKind::Step(_) => Some(entry.words()),
            TailKind::Message
            | TailKind::Reply
            | TailKind::Question { .. }
            | TailKind::Note { .. } => None,
        })
    });
    if let Some(step) = step {
        return Context::LastStep(step);
    }
    let said = card.said_last();
    if said.trim().is_empty() {
        Context::Nothing
    } else {
        Context::ItSaid(said.trim().to_owned())
    }
}

/// Whether what the person said is only the goal again, so repeating it under the
/// goal would tell them nothing. Spacing, capitals, quotation marks and a leading
/// `/goal` do not count, and either may have been cut short where it is kept.
/// The conversation's own wording around a goal ("Goal: …") is already gone from
/// what the card keeps (`board::said_by_person`).
fn says_the_same(said: &str, goal: &str) -> bool {
    let plain = |text: &str| {
        let text = text.trim().trim_end_matches('…');
        unquoted(text)
            .replace(['"', '“', '”'], "'")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    let cut = |text: &str| text.trim_end().ends_with('…');
    let said_plain = plain(goal::slash_input(said).unwrap_or(said));
    let goal_plain = plain(goal);
    if said_plain.is_empty() || goal_plain.is_empty() {
        return false;
    }
    said_plain == goal_plain
        || (cut(goal) && said_plain.starts_with(&goal_plain))
        || (cut(said) && goal_plain.starts_with(&said_plain))
}
