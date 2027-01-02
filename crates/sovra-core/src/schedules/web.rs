//! What the Web search switch means for a task that looks something up and
//! sends it. While the switch is off the task neither looks up nor sends: it
//! waits, and it treats its missed times like those it slept through with Sovra
//! closed. Within the hour it runs once when the switch comes back; later than
//! that it goes on with its next time. Neither is a failure.

use super::{
    BTreeSet, LocalZone, MESSAGE_GRACE_MS, RunOutcome, ScheduleBook, ScheduleCadence,
    ScheduleError, ScheduleItem, ScheduleRun, ScheduleStatus, TickEffect, Timestamp,
    follow_on_after_run, ran_on,
};
use crate::capabilities::{Capability, required_capabilities};
use crate::chrome_helper::{begins_with_a_page, route_web_request};
use crate::skills::Skill;
use crate::web_search::{WEB_SEARCH_AGENT_ID, is_explicit_web_search};

/// Whether a task may look something up online right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WebLookups {
    /// The saved settings have not been read, so the person's choice is not
    /// known. Nothing is looked up, and nothing is given up either.
    #[default]
    NotKnownYet,
    Off,
    On,
}

impl WebLookups {
    /// The person's switch, once their settings have been read.
    pub fn from_switch(on: bool) -> Self {
        if on { Self::On } else { Self::Off }
    }

    pub fn allowed(self) -> bool {
        self == Self::On
    }
}

/// Shown on a task that waits for the switch.
pub const WAITING_FOR_WEB_SEARCH: &str = "Waiting: web search is off";
/// Said when a look-up task is made while the switch is off.
pub const MADE_WHILE_WEB_SEARCH_IS_OFF: &str = "The task is saved, but web search is off, so it waits: it looks nothing up and sends nothing until the person turns on Web search, with the button beside the task in Schedules or in Settings under Memory & tools.";
/// Why a task let its time pass.
pub(super) const WEB_SEARCH_WAS_OFF: &str = "Web search was off.";

impl ScheduleItem {
    /// Why this task will not run as things are, or `None` when it will.
    pub fn waiting_label(&self, web: WebLookups) -> Option<&'static str> {
        (self.research.is_some() && self.status == ScheduleStatus::Active && web == WebLookups::Off)
            .then_some(WAITING_FOR_WEB_SEARCH)
    }
}

/// A due look-up task while the switch is off. A time more than an hour gone is
/// given up, and so is one whose next time has come as well: switched on again,
/// the task runs once and not once for every time it missed.
pub(super) fn wait_for_switch(
    book: &mut ScheduleBook,
    id: &str,
    now: Timestamp,
    zone: &LocalZone,
    effect: &mut TickEffect,
) {
    let ran: BTreeSet<i64> = ran_on(&book.runs, id, zone);
    let Some(item) = book.schedules.iter_mut().find(|item| item.id == id) else {
        return;
    };
    let mut gave_up = false;
    while item.status == ScheduleStatus::Active && item.next_run_at.0 <= now.0 {
        let replaced = match item.cadence {
            ScheduleCadence::EveryFor { every_ms, .. } => {
                item.next_run_at.0.saturating_add(every_ms.max(1)) <= now.0
            }
            // These go straight to their next time after `now`.
            ScheduleCadence::EveryHours { .. }
            | ScheduleCadence::EveryMinutes { .. }
            | ScheduleCadence::Once { .. }
            | ScheduleCadence::OnceAt { .. }
            | ScheduleCadence::Daily { .. }
            | ScheduleCadence::Weekdays { .. }
            | ScheduleCadence::Weekly { .. } => false,
        };
        if !replaced && now.0.saturating_sub(item.next_run_at.0) <= MESSAGE_GRACE_MS {
            break;
        }
        follow_on_after_run(item, zone, now, &ran);
        gave_up = true;
    }
    if gave_up {
        effect.web_off.push(id.to_owned());
        note_given_up(book, id, now);
    }
}

/// One line in the history until the task runs again. A switch left off for a
/// month must not push every other task's results out of it.
fn note_given_up(book: &mut ScheduleBook, id: &str, now: Timestamp) {
    let already = book
        .runs
        .iter()
        .rev()
        .find(|run| run.schedule_id == id)
        .is_some_and(|run| {
            run.outcome == Some(RunOutcome::Skipped)
                && run.error.as_deref() == Some(WEB_SEARCH_WAS_OFF)
        });
    if already {
        return;
    }
    let run_id = book.alloc_id("sched-run");
    book.push_run(ScheduleRun {
        id: run_id,
        schedule_id: id.to_owned(),
        session_id: String::new(),
        started_at: now,
        finished_at: Some(now),
        outcome: Some(RunOutcome::Skipped),
        error: Some(WEB_SEARCH_WAS_OFF.to_owned()),
        attempt: 0,
        retry_at: None,
        pending: None,
        planned_at: None,
    });
}

/// When the scheduler must look at this task next. A task that waits for the
/// switch is looked at again when its time is given up, or when the switch
/// changes, and not every moment in between.
pub fn next_look_at(item: &ScheduleItem, now: Timestamp, web: WebLookups) -> Option<Timestamp> {
    if item.status != ScheduleStatus::Active {
        return None;
    }
    if item.research.is_none() || web.allowed() || item.next_run_at.0 > now.0 {
        return Some(item.next_run_at);
    }
    if web == WebLookups::NotKnownYet {
        return None;
    }
    let given_up = item.next_run_at.0.saturating_add(MESSAGE_GRACE_MS + 1);
    Some(Timestamp(match item.cadence {
        ScheduleCadence::EveryFor { every_ms, .. } => {
            given_up.min(item.next_run_at.0.saturating_add(every_ms.max(1)))
        }
        ScheduleCadence::EveryHours { .. }
        | ScheduleCadence::EveryMinutes { .. }
        | ScheduleCadence::Once { .. }
        | ScheduleCadence::OnceAt { .. }
        | ScheduleCadence::Daily { .. }
        | ScheduleCadence::Weekdays { .. }
        | ScheduleCadence::Weekly { .. } => given_up,
    }))
}

/// Why a task that asks the AI to search or to open a page did not run.
pub const TASK_NEEDS_WEB_SEARCH: &str = "Web search is off, so this task can’t look anything up. Turn it on in Settings under Memory & tools.";
/// Said before the answer of a task that may have needed the internet. It does not say that
/// nothing was looked up: the task can have asked a service the person connected.
pub const ANSWERED_WITHOUT_WEB_SEARCH: &str = "Web search is off, so this was answered without it. You can turn it on in Settings under Memory & tools.\n\n";

/// What a task that asks the AI by itself needs from the internet, going by its words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskNeedsWeb {
    No,
    /// It can be about something current, or only about the person's own things. The AI
    /// does what it can without, and the answer says so.
    Perhaps,
    /// It is a search or a page to open, so without the internet nothing of it can be done.
    Yes,
}

impl TaskNeedsWeb {
    /// `skill` is the one the task starts with, and `prompt` is what the AI is sent.
    pub fn of(prompt: &str, skill: Option<&Skill>) -> Self {
        // The name of a task stands in front of its words, and says nothing by itself.
        let prompt = (prompt.strip_prefix("[Schedule: "))
            .and_then(|named| named.split_once("] "))
            .map_or(prompt, |(_, words)| words);
        if let Some(skill) = skill {
            let searches = |tool: &String| tool == "web_search" || tool == WEB_SEARCH_AGENT_ID;
            if crate::is_deep_research_skill(&skill.name)
                || crate::skill_requests_deep_research(&skill.tools)
                || !skill.tools.is_empty() && skill.tools.iter().all(searches)
            {
                return Self::Yes;
            }
            let asks_the_web =
                |tool: &String| required_capabilities(tool).contains(&Capability::WebSearch);
            if (skill.tools.iter()).any(|tool| searches(tool) || asks_the_web(tool)) {
                return Self::Perhaps;
            }
        }
        // "Remind me to check the weather" only has to say so.
        let reminds = (prompt.to_lowercase().split(|c: char| !c.is_alphanumeric()))
            .any(|word| matches!(word, "remind" | "reminder"));
        let searches = is_explicit_web_search(prompt) || begins_with_a_page(prompt);
        if searches && !reminds {
            Self::Yes
        } else if searches || !reminds && route_web_request(prompt).is_some() {
            Self::Perhaps
        } else {
            Self::No
        }
    }
}

/// Refuses "run now" for a task that looks something up while it may not.
pub fn check_may_look_up(
    book: &ScheduleBook,
    id: &str,
    web: WebLookups,
) -> Result<(), ScheduleError> {
    let looks_up = book
        .schedules
        .iter()
        .any(|item| item.id == id && item.research.is_some());
    match web {
        WebLookups::Off if looks_up => Err(ScheduleError(
            "Web search is off, so this task can’t look anything up. Turn on Web search first."
                .into(),
        )),
        WebLookups::NotKnownYet if looks_up => Err(ScheduleError(
            "Sovra is still reading your settings. Try again in a moment.".into(),
        )),
        WebLookups::Off | WebLookups::NotKnownYet | WebLookups::On => Ok(()),
    }
}
