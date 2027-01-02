//! What an agent was in the middle of, as Sovra last wrote it down.
//!
//! A conversation is saved every few seconds while an agent works. This small record
//! beside it is written at once when a step that can change something begins, so after a
//! crash or a quit Sovra knows what may already have happened. It is kept apart from
//! the saved conversation because an older Sovra refuses a conversation with a field it
//! does not know.
//!
//! Pure. The runtime writes and reads the files; the window and the prompt that carries
//! an agent on read this.

use serde::{Deserialize, Serialize};

use super::inbox::{MAX_WAITING, QueuedMessage};
use super::turns::{
    ENDED_NOTE, MAX_PROMPT_BYTES, NOT_ALLOWED_NOTE, NOT_ANSWERED_NOTE, RUNNING_NOTE,
};
use super::{CallKind, CallState, CodeCall, CodeEntry, CodeTranscript};

const VERSION: u32 = 1;
/// The most steps one record keeps: every open one first, then the latest.
const MAX_STEPS: usize = 100;
const MAX_STEP_CHARS: usize = 500;
/// Finished background results that went into the request.
const MAX_NOTICES: usize = 20;
const MAX_NOTICE_BYTES: usize = 16 * 1024;
/// Earlier runs whose programs may still be going, besides the one that wrote it.
const MAX_EARLIER_RUNS: usize = 4;
/// The most steps listed in what an agent is told; the latest are kept.
const MAX_TOLD_STEPS: usize = 40;
/// The most programs from an earlier run kept, and the longest name shown for one.
pub const MAX_EARLIER_PROGRAMS: usize = 20;
const MAX_PROGRAM_NAME: usize = 120;

/// The environment variable every engine and command Sovra starts for an agent gets:
/// `<run id>:<session id>`. What is left of a run that died is found by it.
pub const RUN_MARK: &str = "SOVRA_RUN";

/// The value of [`RUN_MARK`] for one agent in one run.
pub fn run_mark(run: &RunId, session_id: &str) -> String {
    format!("{}:{session_id}", run.0)
}

/// One run of Sovra, so what is left from a run that died is told from a live one.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RunId(String);

impl RunId {
    /// `None` unless `text` is 32 to 64 hexadecimal digits.
    pub fn new(text: &str) -> Option<Self> {
        ((32..=64).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for RunId {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::new(&text).ok_or("not a run id")
    }
}

impl From<RunId> for String {
    fn from(run: RunId) -> Self {
        run.0
    }
}

impl std::fmt::Debug for RunId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RunId")
    }
}

/// How the run that wrote a record came to an end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ended {
    /// Nobody said: the agent was working when this was written.
    Unknown,
    /// Sovra was closed in order and stopped the agent.
    Closed,
    /// The turn is over and its conversation is being saved. Once that is done the
    /// record goes, so this is only ever read after a crash in between.
    Finished,
}

/// How much of the turn the agent itself will remember.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum History {
    /// Sovra's own helper, saved as it was before the turn began.
    BeforeTurn,
    /// Sovra's own helper, saved after it stopped.
    Complete,
    /// Another engine keeps its own conversation and is asked to reopen it.
    WithEngine,
}

/// One step of the turn. A step that only looks at something is not recorded unless it
/// waits for the person.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub call_id: String,
    pub kind: CallKind,
    /// `Run git push`.
    pub summary: String,
    pub state: CallState,
    /// It is a question for the person, so nothing runs while it waits.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub question: bool,
}

impl std::fmt::Debug for Step {
    /// Without the person's words: this must be safe in a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Step")
            .field("kind", &self.kind)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

impl Step {
    fn new(call: &CodeCall, question: bool) -> Self {
        Self {
            call_id: call.call_id.clone(),
            kind: call.kind,
            summary: cut_chars(&super::visible::visible(&call.summary), MAX_STEP_CHARS),
            state: call.state,
            question,
        }
    }

    /// Not run yet: it waits for the person.
    pub fn waiting(&self) -> bool {
        self.question || self.state == CallState::Asking
    }

    /// Begun, and nobody saw it end.
    pub fn in_flight(&self) -> bool {
        !self.question && matches!(self.state, CallState::Running | CallState::Background)
    }

    /// It ran to an end, well or badly.
    fn ran(&self) -> bool {
        matches!(self.state, CallState::Done | CallState::Failed)
    }
}

/// Whether a step of this kind can change something, here or elsewhere.
pub fn can_change(kind: CallKind) -> bool {
    match kind {
        CallKind::Change | CallKind::Command | CallKind::Service => true,
        // The helper's own calls record any changes individually.
        CallKind::Look | CallKind::Subagent | CallKind::Todos => false,
    }
}

/// The steps of a turn worth recording: what is still open anywhere in the
/// conversation, and what can have changed something since position `since`.
/// `question` is the call of the question card that is open.
pub fn steps(transcript: &CodeTranscript, since: usize, question: Option<&str>) -> Vec<Step> {
    let mut steps: Vec<Step> = transcript
        .entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            let CodeEntry::Call(call) = entry else {
                return None;
            };
            let asked = question == Some(call.call_id.as_str()) && !call.state.settled();
            let recent = transcript.removed_entries.saturating_add(index) >= since;
            let kept = asked
                || call.state == CallState::Asking
                || (can_change(call.kind) && (recent || !call.state.settled()));
            kept.then(|| Step::new(call, asked))
        })
        .collect();
    let mut extra = steps.len().saturating_sub(MAX_STEPS);
    steps.retain(|step| {
        let drop = extra > 0 && step.state.settled();
        extra -= usize::from(drop);
        !drop
    });
    steps.truncate(MAX_STEPS);
    steps
}

/// What may already have happened when an agent was interrupted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Risk {
    /// Sovra saw no step that could have changed something and is not accounted for.
    /// Never to be told as "nothing happened".
    NothingSeen,
    /// These may have happened, and the agent may not know it.
    MayHaveHappened(Vec<Step>),
}

/// The record of one agent's unfinished work.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Unfinished {
    pub version: u32,
    pub session_id: String,
    /// The number of the request it was working on.
    pub turn: u32,
    /// What the agent was asked, as it was sent.
    pub request: String,
    /// What the conversation shows instead, when that differs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<String>,
    /// The skills kept for the developer that they named in it themselves. The request
    /// alone does not say who wrote which word. Empty in a record of an earlier
    /// version: they name the skill once more.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub named: Vec<String>,
    pub ended: Ended,
    pub history: History,
    /// This turn's steps, oldest first.
    pub steps: Vec<Step>,
    /// What may have happened in an interrupted turn before this one, while this one
    /// has not ended either.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier: Vec<Step>,
    /// Messages that were waiting for the agent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queued: Vec<QueuedMessage>,
    /// Background results that went into the request and nowhere else.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<String>,
    /// The engine and its own name for the conversation, to reopen it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_session: Option<(String, String)>,
    /// The next number for a step, so a new one never takes the name of an old one.
    pub next_call: u64,
    pub run: RunId,
    /// Runs before `run` that ended in the middle of this work, newest last, whose
    /// programs may still be going.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier_runs: Vec<RunId>,
    /// What the agent was on when an interruption came before this turn, if this
    /// turn's request is another one: it may not remember either.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_request: Option<String>,
    /// The person chose Leave it, or stopped the agent: nothing is offered any more.
    /// Kept for as long as a step may have happened or a message still waits.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dismissed: bool,
}

impl std::fmt::Debug for Unfinished {
    /// Without the person's words: this must be safe in a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Unfinished")
            .field("turn", &self.turn)
            .field("ended", &self.ended)
            .field("history", &self.history)
            .field("steps", &self.steps)
            .field("queued", &self.queued.len())
            .field("dismissed", &self.dismissed)
            .finish_non_exhaustive()
    }
}

impl Unfinished {
    /// A turn that is about to begin, with nothing done yet.
    pub fn new(
        session_id: String,
        turn: u32,
        request: &str,
        shown: Option<&str>,
        history: History,
        run: RunId,
    ) -> Self {
        Self {
            version: VERSION,
            session_id,
            turn,
            request: cut_bytes(request, MAX_PROMPT_BYTES),
            shown: shown.map(|shown| cut_bytes(shown, MAX_PROMPT_BYTES)),
            named: Vec::new(),
            ended: Ended::Unknown,
            history,
            steps: Vec::new(),
            earlier: Vec::new(),
            queued: Vec::new(),
            notices: Vec::new(),
            engine_session: None,
            next_call: 1,
            run,
            earlier_runs: Vec::new(),
            first_request: None,
            dismissed: false,
        }
    }

    /// Keeps the background results that went into the request, the latest of them.
    #[must_use]
    pub fn with_notices(mut self, notices: &[String]) -> Self {
        let from = notices.len().saturating_sub(MAX_NOTICES);
        self.notices = notices[from..]
            .iter()
            .map(|notice| cut_bytes(notice, MAX_NOTICE_BYTES))
            .collect();
        self
    }

    /// Whether a record read from disk can be relied on.
    pub fn validate(&self, session_id: &str) -> Result<(), String> {
        if self.version != VERSION {
            return Err("It was written by a newer Sovra.".into());
        }
        if self.session_id != session_id
            || self.request.len() > MAX_PROMPT_BYTES
            || self.steps.len() > MAX_STEPS
            || self.earlier.len() > MAX_STEPS
            || self.queued.len() > MAX_WAITING + 1
            || self.notices.len() > MAX_NOTICES
            || self.earlier_runs.len() > MAX_EARLIER_RUNS
            || self
                .first_request
                .as_ref()
                .is_some_and(|request| request.len() > MAX_PROMPT_BYTES)
        {
            return Err("It is damaged.".into());
        }
        Ok(())
    }

    /// What the conversation shows as the request.
    pub fn asked(&self) -> &str {
        self.shown.as_deref().unwrap_or(&self.request)
    }

    /// Steps that had begun and that nobody saw end, background commands included.
    pub fn in_flight(&self) -> impl Iterator<Item = &Step> {
        self.steps.iter().filter(|step| step.in_flight())
    }

    /// Steps and questions that waited for the person, so they did not run.
    pub fn waiting(&self) -> impl Iterator<Item = &Step> {
        self.steps.iter().filter(|step| step.waiting())
    }

    /// The steps that may have happened without the agent knowing. `remembers` is
    /// whether the agent still has its own memory of this turn: without it, even a step
    /// that ended is news to it.
    pub fn may_have_happened(&self, remembers: bool) -> Vec<Step> {
        self.earlier
            .iter()
            .chain(self.steps.iter().filter(|step| {
                can_change(step.kind) && (step.in_flight() || (!remembers && step.ran()))
            }))
            .cloned()
            .collect()
    }

    pub fn risk(&self) -> Risk {
        let steps = self.may_have_happened(self.history != History::BeforeTurn);
        if steps.is_empty() {
            Risk::NothingSeen
        } else {
            Risk::MayHaveHappened(steps)
        }
    }

    /// For the next turn's record: what may have happened before it, the latest first
    /// to stay when there is no room for all.
    pub fn carried(&self) -> Vec<Step> {
        let mut steps = self.may_have_happened(self.history != History::BeforeTurn);
        steps.drain(..steps.len().saturating_sub(MAX_STEPS));
        steps
    }

    /// What is left of it once its turn is over: background commands that still run and
    /// messages that wait. `None` when there is neither.
    #[must_use]
    pub fn over(mut self) -> Option<Self> {
        self.steps
            .retain(|step| step.state == CallState::Background);
        self.dismissed |= self.steps.is_empty();
        (!self.steps.is_empty() || !self.queued.is_empty()).then_some(self)
    }

    /// The person chose to leave it, or went back to before it. Nothing is offered or
    /// added to the conversation any more; what may have happened is still known.
    pub fn dismiss(&mut self) {
        self.earlier = self.carried();
        // An engine that cannot reopen its conversation will not know of these, so
        // they are kept until it is known whether it can.
        let engine = self.history == History::WithEngine;
        self.steps
            .retain(|step| engine && can_change(step.kind) && step.ran());
        self.dismissed = true;
    }

    /// The person went back to before this turn: what it asked is behind them, and
    /// whatever of it may have happened is still known.
    pub fn put_behind(&mut self, turn: u32) {
        let mut doubt = self.may_have_happened(false);
        doubt.drain(..doubt.len().saturating_sub(MAX_STEPS));
        self.earlier = doubt;
        self.steps.clear();
        self.history = History::Complete;
        self.first_request = None;
        self.turn = turn;
        self.dismissed = true;
    }

    /// Sets up the record of the turn after this interrupted one: what may have
    /// happened, which runs may have left programs, and the request it was on.
    pub fn hand_on(&self, next: &mut Self) {
        next.earlier = self.carried();
        next.earlier_runs = self
            .earlier_runs
            .iter()
            .chain(std::iter::once(&self.run))
            .filter(|run| **run != next.run)
            .cloned()
            .collect();
        next.earlier_runs
            .drain(..next.earlier_runs.len().saturating_sub(MAX_EARLIER_RUNS));
        if !self.dismissed && self.history != History::Complete && next.request != self.request {
            next.first_request = Some(
                self.first_request
                    .clone()
                    .unwrap_or_else(|| self.request.clone()),
            );
        }
    }

    /// Every run that may have left programs of this agent going.
    pub fn runs(&self) -> impl Iterator<Item = &RunId> {
        self.earlier_runs.iter().chain(std::iter::once(&self.run))
    }

    /// Notes that a step has begun, after the record was made.
    pub fn began(&mut self, call: &CodeCall) {
        if let Some(step) = self
            .steps
            .iter_mut()
            .find(|step| step.call_id == call.call_id)
        {
            if step.state == CallState::Asking {
                step.state = call.state;
            }
        } else if can_change(call.kind) && self.steps.len() < MAX_STEPS {
            self.steps.push(Step::new(call, false));
        }
    }

    /// Whether there is anything left to know: an offer, a doubt or a message.
    pub fn matters(&self) -> bool {
        !self.dismissed
            || !self.queued.is_empty()
            || !self.earlier.is_empty()
            || !self.steps.is_empty()
            // Its own helper has nothing of the turn: its next request is told.
            || self.history == History::BeforeTurn
    }

    /// What still holds of a record found at start, beside a conversation saved at
    /// request `saved_turn`, in the middle of it when `running`. `None` when the
    /// conversation has gone on without it.
    #[must_use]
    pub fn still_holds(mut self, saved_turn: u32, running: bool) -> Option<Self> {
        if saved_turn > self.turn {
            return None;
        }
        if self.ended == Ended::Finished {
            if saved_turn == self.turn && !running {
                return self.over();
            }
            // The last save did not happen.
            self.ended = Ended::Unknown;
        }
        self.matters().then_some(self)
    }

    /// Where the agent stood, in a line.
    pub fn line(&self) -> String {
        const SHORT: usize = 120;
        let open: Vec<&Step> = self
            .in_flight()
            .filter(|step| can_change(step.kind))
            .collect();
        if let Some(last) = open.last() {
            let step = cut_chars(&last.summary, SHORT);
            return match open.len() {
                1 => {
                    format!("Sovra stopped during this step: {step}. It may already have happened.")
                }
                n => format!(
                    "Sovra stopped during {n} steps, the last one: {step}. They may already have happened."
                ),
            };
        }
        match self.risk() {
            Risk::MayHaveHappened(steps) => format!(
                "Sovra stopped while it was working. It may not remember its last steps, such as: {}.",
                steps
                    .last()
                    .map(|step| cut_chars(&step.summary, SHORT))
                    .unwrap_or_default()
            ),
            Risk::NothingSeen => {
                "Sovra stopped while it was working. Sovra saw no unfinished step.".to_owned()
            }
        }
    }

    /// Brings the conversation, as last saved, up to what this record knows: the
    /// request and steps it was saved too early for, and how each open step stood.
    /// `saved_turn` is the last request the conversation has.
    pub fn rejoin(&self, saved_turn: u32, transcript: &mut CodeTranscript) {
        if saved_turn < self.turn {
            transcript.start(self.asked());
        }
        // Steps missing before one that is there have scrolled away; those after it
        // came later than the save.
        let known = self
            .steps
            .iter()
            .rposition(|step| find(transcript, &step.call_id).is_some());
        for (index, step) in self.steps.iter().enumerate() {
            if let Some(call) = find(transcript, &step.call_id) {
                // Closing Sovra settles every open step with it, so then the record,
                // written before that, is the one to believe.
                let closed = self.ended == Ended::Closed && !step.state.settled();
                if !call.state.settled() || closed {
                    settle(call, step);
                }
            } else if known.is_none_or(|known| index > known) {
                let mut call = CodeCall {
                    call_id: step.call_id.clone(),
                    kind: step.kind,
                    summary: step.summary.clone(),
                    state: step.state,
                    note: None,
                    output: String::new(),
                    change: None,
                    more_changes: Vec::new(),
                    request: None,
                };
                settle(&mut call, step);
                transcript.push(CodeEntry::Call(call));
            }
        }
        transcript.recover();
    }
}

fn find<'t>(transcript: &'t mut CodeTranscript, call_id: &str) -> Option<&'t mut CodeCall> {
    transcript
        .entries
        .iter_mut()
        .rev()
        .find_map(|entry| match entry {
            CodeEntry::Call(call) if call.call_id == call_id => Some(call),
            _ => None,
        })
}

/// Shows how `step` stood when Sovra stopped.
fn settle(call: &mut CodeCall, step: &Step) {
    let (state, note) = if step.question {
        (CallState::Failed, NOT_ANSWERED_NOTE)
    } else {
        match step.state {
            // The conversation saw it run after the record last saw it wait.
            CallState::Asking if call.state == CallState::Running => {
                (CallState::Failed, RUNNING_NOTE)
            }
            CallState::Asking => (CallState::Failed, NOT_ALLOWED_NOTE),
            CallState::Running | CallState::Background => (CallState::Failed, RUNNING_NOTE),
            ended @ (CallState::Done
            | CallState::Declined
            | CallState::Refused
            | CallState::Failed) => (ended, ENDED_NOTE),
        }
    };
    call.state = state;
    call.request = None;
    call.note = match state {
        // Its own words say it: a declined step has nothing more to tell.
        CallState::Declined | CallState::Refused => call.note.take(),
        _ => Some(note.to_owned()),
    };
}

/// What Sovra knows of an agent that was interrupted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Interrupted {
    Known(Box<Unfinished>),
    /// There is a record, and this is why it cannot be read. Its file is kept.
    Unreadable(String),
}

impl Interrupted {
    /// With no record to go by, anything may have happened.
    pub fn risk(&self) -> Risk {
        match self {
            Self::Known(unfinished) => unfinished.risk(),
            Self::Unreadable(_) => Risk::MayHaveHappened(vec![unreadable_step()]),
        }
    }

    pub fn line(&self) -> String {
        match self {
            Self::Known(unfinished) => unfinished.line(),
            Self::Unreadable(why) => format!(
                "Sovra stopped while it was working and can't read its note about the last step. {why} The last step may already have happened."
            ),
        }
    }

    /// See [`Unfinished::carried`].
    pub fn carried(&self) -> Vec<Step> {
        match self {
            Self::Known(unfinished) => unfinished.carried(),
            Self::Unreadable(_) => vec![unreadable_step()],
        }
    }
}

/// The most steps the person is shown on an interrupted agent; the latest are kept.
pub const MAX_SHOWN_STEPS: usize = 5;
/// A step that may have happened before an earlier stop, still not accounted for.
pub const EARLIER_NOTE: &str =
    "Sovra also stopped during this step before. It may or may not have finished.";
/// A change that ended before Sovra stopped: the agent may not know.
pub const FINISHED_NOTE: &str = "This finished before Sovra stopped.";
/// A change that ended badly before Sovra stopped.
pub const FAILED_NOTE: &str = "This ended with a problem before Sovra stopped.";

/// One step as the person is shown it on an interrupted agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownStep {
    /// `Run git push`.
    pub summary: String,
    /// How it stood, in a sentence that never says nothing happened.
    pub how: &'static str,
}

impl Interrupted {
    /// The steps the person should know of before carrying on, oldest first: the
    /// latest [`MAX_SHOWN_STEPS`] of them, and how many more there are. A step that
    /// was refused or declined, or only looked at something, is not news.
    pub fn shown_steps(&self) -> (Vec<ShownStep>, usize) {
        let Self::Known(unfinished) = self else {
            return (Vec::new(), 0);
        };
        let earlier = unfinished.earlier.iter().map(|step| ShownStep {
            summary: step.summary.clone(),
            how: EARLIER_NOTE,
        });
        let now = unfinished.steps.iter().filter_map(|step| {
            let how = if step.question {
                NOT_ANSWERED_NOTE
            } else {
                match step.state {
                    CallState::Asking => NOT_ALLOWED_NOTE,
                    CallState::Running | CallState::Background if can_change(step.kind) => {
                        RUNNING_NOTE
                    }
                    CallState::Done if can_change(step.kind) => FINISHED_NOTE,
                    CallState::Failed if can_change(step.kind) => FAILED_NOTE,
                    CallState::Running
                    | CallState::Background
                    | CallState::Done
                    | CallState::Failed
                    | CallState::Declined
                    | CallState::Refused => return None,
                }
            };
            Some(ShownStep {
                summary: step.summary.clone(),
                how,
            })
        });
        let mut shown: Vec<ShownStep> = earlier.chain(now).collect();
        let more = shown.len().saturating_sub(MAX_SHOWN_STEPS);
        shown.drain(..more);
        (shown, more)
    }

    /// Whether it can be carried on together with others, without the person
    /// looking first: Sovra has its note, no step was under way or waiting, and
    /// nothing it may not remember can have changed anything.
    pub fn nothing_unfinished(&self) -> bool {
        match self {
            Self::Known(unfinished) => {
                unfinished.risk() == Risk::NothingSeen
                    && unfinished.in_flight().next().is_none()
                    && unfinished.waiting().next().is_none()
            }
            Self::Unreadable(_) => false,
        }
    }
}

/// A program that an earlier run of Sovra started for an agent and that is still
/// going. Found by [`RUN_MARK`] on Linux only.
#[derive(Clone, PartialEq, Eq)]
pub struct EarlierProgram {
    pub pid: u32,
    /// When it started, in the system's own clock ticks since the computer started:
    /// with `pid`, what tells it from a later program that got the same number.
    pub started: u64,
    /// What it runs, shortened: `npm run dev`.
    pub name: String,
}

impl std::fmt::Debug for EarlierProgram {
    /// Without its command line, which may hold a password: this must be safe in a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EarlierProgram")
            .field("pid", &self.pid)
            .finish_non_exhaustive()
    }
}

impl EarlierProgram {
    /// What a program runs, from its arguments: the command a shell was given rather
    /// than the shell, on one line and shortened.
    pub fn name_of(arguments: &[String]) -> String {
        const SHELLS: [&str; 6] = ["sh", "bash", "zsh", "dash", "fish", "ksh"];
        let program = arguments.first().map_or("", |first| {
            first.rsplit(['/', '\\']).next().unwrap_or(first)
        });
        let words = match arguments.iter().position(|word| word == "-c") {
            Some(at) if SHELLS.contains(&program) && at + 1 < arguments.len() => {
                &arguments[at + 1..=at + 1]
            }
            _ => arguments,
        };
        let joined = words.join(" ");
        let shown = super::visible::visible(&joined);
        let line = shown.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            "a program".to_owned()
        } else {
            cut_chars(&line, MAX_PROGRAM_NAME)
        }
    }
}

/// What is known of programs an earlier run started for an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leftovers {
    /// Sovra looked and found none still going.
    NoneFound,
    Found(Vec<EarlierProgram>),
    /// Sovra cannot look on this computer (macOS, Windows): one could still be going.
    CannotTell,
    /// Sovra could look, but its note of which run to look for can't be read: one
    /// could still be going.
    NoNote,
}

impl Leftovers {
    /// One plain sentence for the card. `None` when nothing is left.
    pub fn line(&self) -> Option<String> {
        match self {
            Self::NoneFound => None,
            Self::Found(programs) => match programs.as_slice() {
                [] => None,
                [one] => Some(format!("{} from the earlier run is still going.", one.name)),
                [first, rest @ ..] => Some(format!(
                    "{} and {} more from the earlier run are still going.",
                    first.name,
                    rest.len()
                )),
            },
            Self::CannotTell => Some(
                "Something this session started before Sovra stopped could still be going. Sovra can't check that on this computer."
                    .to_owned(),
            ),
            Self::NoNote => Some(
                "Something this session started before Sovra stopped could still be going. Sovra can't tell, because its note about the earlier run can't be read."
                    .to_owned(),
            ),
        }
    }

    /// What is known when Sovra did not look: `searchable` is whether this computer
    /// lets it. An orderly quit stopped every program it had started.
    pub fn without_looking(interrupted: &Interrupted, searchable: bool) -> Self {
        match interrupted {
            Interrupted::Unreadable(_) if searchable => Self::NoNote,
            Interrupted::Known(record) if record.ended == Ended::Closed => Self::NoneFound,
            Interrupted::Known(_) | Interrupted::Unreadable(_) => Self::CannotTell,
        }
    }

    pub fn programs(&self) -> &[EarlierProgram] {
        match self {
            Self::Found(programs) => programs,
            Self::NoneFound | Self::CannotTell | Self::NoNote => &[],
        }
    }

    /// For the agent, after what may have happened.
    fn told(&self) -> Option<String> {
        match self {
            Self::NoneFound => None,
            Self::Found(programs) if programs.is_empty() => None,
            Self::Found(programs) => Some(format!(
                "These programs from that earlier run are still going. Do not start another copy of one; use it or ask the person:\n{}",
                programs
                    .iter()
                    .map(|program| format!("- {} (process {})", program.name, program.pid))
                    .collect::<Vec<_>>()
                    .join("\n")
            )),
            Self::CannotTell | Self::NoNote => Some(
                "A program you started before Sovra stopped, such as a server or a long command, could still be going. Check before you start it again."
                    .to_owned(),
            ),
        }
    }
}

/// Said to the agent after the preface when the person presses Carry on.
pub const CARRY_ON: &str = "Carry on with that request from where it stopped. First check what the steps above did, and only then go on.";
/// What the conversation shows for a Carry on.
pub const CARRY_ON_SHOWN: &str = "Carry on";

impl Unfinished {
    /// What the agent is told before its first request after the interruption.
    /// `remembers` is whether it still has its own memory of the interrupted turn;
    /// `asks` is whether its changes ask the person in this request (never in Auto).
    pub fn preface(&self, remembers: bool, asks: bool, leftovers: &Leftovers) -> String {
        let mut parts = vec![
            if self.dismissed {
                "Sovra stopped while you were working on an earlier request. The person chose not to carry on with it, so do not go back to it unless they ask."
            } else {
                "Sovra stopped while you were working on the last request, and has been opened again."
            }
            .to_owned(),
        ];
        if !remembers {
            parts.push(format!(
                "You may not remember that request, so here it is. You were asked:\n{}",
                quoted(&self.request)
            ));
            if let Some(first) = &self.first_request {
                parts.push(format!("Before that you were asked:\n{}", quoted(first)));
            }
        }
        let doubt = self.may_have_happened(remembers);
        if !doubt.is_empty() {
            parts.push(format!(
                "These steps may already have happened. Check what each one did before you do it again, and do not repeat one that has done its work:\n{}",
                listed(&doubt, |step| match step.state {
                    CallState::Running => "it had begun, and Sovra did not see it end",
                    CallState::Background => "it was running in the background",
                    CallState::Done => "it finished",
                    CallState::Failed => "it ended with an error",
                    CallState::Asking | CallState::Declined | CallState::Refused => {
                        "Sovra does not know how it ended"
                    }
                })
            ));
        }
        let waiting: Vec<Step> = self
            .waiting()
            .filter(|step| !step.question)
            .cloned()
            .collect();
        if !waiting.is_empty() && !self.dismissed {
            parts.push(format!(
                "These steps did not run, because the person had not allowed them yet:\n{}",
                listed(&waiting, |_| "not allowed")
            ));
        }
        let questions: Vec<Step> = self
            .waiting()
            .filter(|step| step.question)
            .cloned()
            .collect();
        if !questions.is_empty() && !self.dismissed {
            parts.push(format!(
                "You had asked the person something, and they did not answer:\n{}",
                listed(&questions, |_| "not answered")
            ));
        }
        parts.extend(leftovers.told());
        // Only then does the runtime make every change ask (see `Interrupted::risk_for`),
        // and never in Auto, where the person chose not to be asked.
        if !doubt.is_empty() && asks {
            parts.push(CAREFUL.to_owned());
        }
        parts.join("\n\n")
    }
}

/// Why this request asks more often, for the agent.
const CAREFUL: &str = "For this request, every step that changes something asks the person first, so expect to wait for their OK.";

impl Interrupted {
    /// See [`Unfinished::preface`].
    pub fn preface(&self, remembers: bool, asks: bool, leftovers: &Leftovers) -> String {
        match self {
            Self::Known(unfinished) => unfinished.preface(remembers, asks, leftovers),
            Self::Unreadable(_) => {
                let mut parts = vec![
                    "Sovra stopped while you were working, and its note about where you were can't be read. Steps may have happened that you don't know about: check the state of the project before you change anything."
                        .to_owned(),
                ];
                parts.extend(leftovers.told());
                if asks {
                    parts.push(CAREFUL.to_owned());
                }
                parts.join("\n\n")
            }
        }
    }

    /// The whole request Carry on sends.
    pub fn carry_on_prompt(&self, remembers: bool, asks: bool, leftovers: &Leftovers) -> String {
        format!("{}\n\n{CARRY_ON}", self.preface(remembers, asks, leftovers))
    }

    /// A request the person (or a goal, or a queued message) sends instead.
    pub fn with_request(
        &self,
        remembers: bool,
        asks: bool,
        leftovers: &Leftovers,
        request: &str,
    ) -> String {
        format!(
            "{}\n\nThe person now writes:\n\n{request}",
            self.preface(remembers, asks, leftovers)
        )
    }

    /// What may have happened that an agent with or without its own memory of the
    /// turn does not know about. With no record, anything may have.
    pub fn risk_for(&self, remembers: bool) -> Risk {
        match self {
            Self::Known(unfinished) => {
                let steps = unfinished.may_have_happened(remembers);
                if steps.is_empty() {
                    Risk::NothingSeen
                } else {
                    Risk::MayHaveHappened(steps)
                }
            }
            Self::Unreadable(_) => self.risk(),
        }
    }

    /// The person chose to leave it.
    pub fn dismissed(&self) -> bool {
        matches!(self, Self::Known(unfinished) if unfinished.dismissed)
    }
}

fn quoted(text: &str) -> String {
    text.lines()
        .map(|line| format!("> {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The latest steps, one per line, with how each stood.
fn listed(steps: &[Step], how: impl Fn(&Step) -> &'static str) -> String {
    let from = steps.len().saturating_sub(MAX_TOLD_STEPS);
    let mut lines: Vec<String> = steps[from..]
        .iter()
        .map(|step| format!("- {} ({})", step.summary, how(step)))
        .collect();
    if from > 0 {
        lines.insert(0, format!("- and {from} earlier ones"));
    }
    lines.join("\n")
}

fn unreadable_step() -> Step {
    Step {
        call_id: String::new(),
        kind: CallKind::Command,
        summary: "An earlier step that Sovra could not read about".into(),
        state: CallState::Running,
        question: false,
    }
}

fn cut_bytes(text: &str, max: usize) -> String {
    text[..text.floor_char_boundary(max)].to_owned()
}

fn cut_chars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.to_owned(),
    }
}

#[cfg(test)]
#[path = "unfinished_tests.rs"]
mod tests;
