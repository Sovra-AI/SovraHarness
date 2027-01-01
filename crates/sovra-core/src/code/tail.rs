//! The live tail: the last things one agent wrote and did, as plain text.
//!
//! The Agents page shows several agents working side by side. Each pane needs the
//! end of that agent's conversation in a form that is cheap to keep for every agent
//! and cheap to draw many times over: its reply as it streams, one line per step
//! with how the step stands, its questions, and what the person or another agent
//! told it. The full conversation, with formatting and changes, stays in
//! [`CodeTranscript`]; this is the short form beside it, folded from the same
//! events and bounded in both length and size.
//!
//! Pure. [`super::CodeState`] keeps one per session and feeds it.

use std::collections::VecDeque;

use super::question::QuestionPrompt;
use super::{CallState, CodeCall, CodeEntry, CodeTranscript};
use crate::Timestamp;

/// Entries one tail keeps; older ones are dropped for good.
pub const MAX_TAIL_ENTRIES: usize = 200;
/// The most text one entry holds. A streamed reply keeps its end, where the agent
/// is writing now; everything else keeps its start.
pub const MAX_TAIL_ENTRY_BYTES: usize = 4 * 1024;
/// The most a step's one line, or the few words on how it ended, holds.
pub const MAX_TAIL_LINE_BYTES: usize = 512;

/// What a step that was cut short says, as the conversation does.
const STOPPED_EARLY: &str = "Stopped before it finished.";

/// How one step stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StepState {
    /// It waits for the person to allow it.
    Waiting,
    Running,
    Done,
    /// It ran and did not work, or was cut short.
    Failed,
    /// The person, a rule or the mode said no, so it never ran.
    NotRun,
}

impl StepState {
    /// The state in plain words, for the line and for screen readers.
    pub fn label(self) -> &'static str {
        match self {
            Self::Waiting => "Waiting for you",
            Self::Running => "Running",
            Self::Done => "Done",
            Self::Failed => "Didn't work",
            Self::NotRun => "Not run",
        }
    }

    /// Whether the step is over.
    pub fn settled(self) -> bool {
        match self {
            Self::Waiting | Self::Running => false,
            Self::Done | Self::Failed | Self::NotRun => true,
        }
    }
}

impl From<CallState> for StepState {
    fn from(state: CallState) -> Self {
        match state {
            CallState::Asking => Self::Waiting,
            CallState::Running | CallState::Background => Self::Running,
            CallState::Done => Self::Done,
            CallState::Failed => Self::Failed,
            CallState::Declined | CallState::Refused => Self::NotRun,
        }
    }
}

/// What one entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TailKind {
    /// Something the agent was told: by the person, or by another agent (whose
    /// words begin `From <its name>:`, exactly as the conversation shows them).
    Message,
    /// The agent's own reply, one entry per message however many pieces it
    /// arrived in.
    Reply,
    /// One step it takes: a file it reads or changes, a command it runs.
    Step(StepState),
    /// A question it asks the person; `waiting` until it is answered or the turn
    /// ends.
    Question { waiting: bool },
    /// A line from Sovra itself: a retry, a summary, how a turn ended.
    Note { error: bool },
}

/// One entry of a tail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TailEntry {
    pub kind: TailKind,
    pub text: String,
    /// For a step that is over: a few words on how it ended (`exit 0`, why it
    /// was not run).
    pub detail: Option<String>,
    /// Some of the text is left out: the start of a long reply, the end of
    /// anything else. The whole of it is in the agent's conversation.
    pub clipped: bool,
    /// When it first appeared: a step keeps the time it started, a reply the
    /// time of its first words. `None` when that was not recorded (an entry of
    /// a conversation saved before times were kept): then nothing is to be said
    /// about its time, and no time is to be made up for it.
    pub at: Option<Timestamp>,
    /// Its place among every entry of every session this run of Sovra has
    /// seen, rising as they appear: what tells two entries of one moment
    /// apart. 0 for an entry nothing has numbered yet.
    pub seq: u64,
    /// The step or question this entry follows.
    call_id: Option<String>,
    /// A command the session keeps running after its step returned; the end of
    /// a turn does not stop it.
    background: bool,
}

impl TailEntry {
    fn new(kind: TailKind, text: &str, max: usize) -> Self {
        let (text, clipped) = start_of(text, max);
        Self {
            kind,
            text,
            detail: None,
            clipped,
            at: None,
            seq: 0,
            call_id: None,
            background: false,
        }
    }

    fn step(call: &CodeCall) -> Self {
        let mut entry = Self::new(TailKind::Step(call.state.into()), "", MAX_TAIL_LINE_BYTES);
        entry.call_id = Some(call.call_id.clone());
        entry.show(call);
        entry
    }

    /// Takes the step's words and state from `call`.
    fn show(&mut self, call: &CodeCall) {
        // A waiting step is said exactly, since the person answers it; any other in a
        // few plain words. The conversation keeps the exact step.
        let words = if call.state == CallState::Asking {
            call.summary.clone()
        } else {
            super::plain::step_words(call)
        };
        let (text, clipped) = one_line(&words);
        self.text = text;
        self.clipped = clipped;
        self.kind = TailKind::Step(call.state.into());
        self.background = call.state == CallState::Background;
        self.detail = call
            .state
            .settled()
            .then(|| call.note.clone().or_else(|| call.result_hint()))
            .flatten()
            .map(|detail| one_line(&detail).0);
    }
}

impl TailEntry {
    /// The step or question this entry follows, if it is one.
    pub fn call_id(&self) -> Option<&str> {
        self.call_id.as_deref()
    }

    /// The entry as one piece of plain text a person reads in a pane: a step says how
    /// it stands in words (never by colour alone), a question says it is one, and
    /// text that was left out is marked with `…`.
    pub fn words(&self) -> String {
        let text = self.text.trim();
        let mut words = match self.kind {
            TailKind::Note { error: true } => format!("Problem: {text}"),
            // A long reply keeps its end, so what is missing is before it.
            TailKind::Reply if self.clipped => format!("… {text}"),
            TailKind::Message | TailKind::Reply | TailKind::Note { error: false } => {
                text.to_owned()
            }
            TailKind::Step(state) => format!("{}: {text}", state.label()),
            TailKind::Question { waiting: true } => format!("Asks you: {text}"),
            TailKind::Question { waiting: false } => format!("Asked: {text}"),
        };
        if self.clipped && self.kind != TailKind::Reply {
            words.push_str(" …");
        }
        if let Some(detail) = self.detail.as_deref().map(str::trim)
            && !detail.is_empty()
        {
            words.push_str(" (");
            words.push_str(detail);
            words.push(')');
        }
        words
    }
}

/// What a pane's text view is given for one entry. What people and agents write
/// (a reply, a message, a question) is shown as the Markdown it is written in, as
/// the conversation shows it: headings, lists, bold, tables and code. Steps and
/// Sovra's own notes are names and commands, so they stay exactly as written.
pub fn pane_markdown(kind: TailKind, words: &str) -> String {
    match kind {
        TailKind::Message | TailKind::Reply | TailKind::Question { .. } => balanced_fences(words),
        TailKind::Step(_) | TailKind::Note { .. } => plain_markdown(words),
    }
}

/// A tail keeps only part of a long reply, and the cut can fall inside a code
/// block. An unclosed fence would turn everything after it into code, so the
/// missing fence is put back: before the text when its start was cut (`… `),
/// otherwise after it.
pub(crate) fn balanced_fences(words: &str) -> String {
    let fences = words
        .lines()
        .filter(|line| line.trim_start().starts_with("```"))
        .count();
    if fences % 2 == 0 {
        words.to_owned()
    } else if let Some(rest) = words.strip_prefix("… ") {
        format!("… \n```\n{rest}")
    } else {
        format!("{words}\n```")
    }
}

/// `text` written so that a Markdown renderer shows it exactly as it is: no word
/// turns bold, no line becomes a heading or a list, and every line break and
/// indent stays. Panes draw their plain tail through the same selectable text
/// view as the conversation, which reads Markdown.
pub fn plain_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    for (index, line) in text.lines().enumerate() {
        if index > 0 {
            // Two spaces before the break keep it a line break, not a paragraph.
            out.push_str("  \n");
        }
        let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
        for space in line[..indent].chars() {
            // An indent of four spaces would start a code block; these hold their width.
            out.push_str(if space == '\t' {
                "\u{a0}\u{a0}\u{a0}\u{a0}"
            } else {
                "\u{a0}"
            });
        }
        for character in line[indent..].chars() {
            if character.is_ascii_punctuation() {
                out.push('\\');
            }
            out.push(character);
        }
    }
    out
}

/// One agent's live tail, oldest entry first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LiveTail {
    entries: VecDeque<TailEntry>,
    /// Entries that scrolled away, so a place in the tail can be told from the
    /// same place after older entries left.
    dropped: usize,
    /// Goes up with every change, so a pane redraws only when its tail changed.
    revision: u64,
    /// Whatever was saved for this agent before Sovra last closed is in here
    /// (or there was nothing saved). Until then a pane says it is loading.
    pub restored: bool,
    /// Why the saved conversation could not be read, when it could not.
    pub problem: Option<String>,
    /// How many answers to "what was saved for it?" arrived. Whoever asks again
    /// after a `problem` knows by this that the new answer is in, even when it
    /// is the same problem.
    pub peeks: u32,
}

impl LiveTail {
    /// The tail of a saved conversation.
    pub fn from_transcript(transcript: &CodeTranscript) -> Self {
        let mut tail = Self::default();
        let skip = transcript.entries.len().saturating_sub(MAX_TAIL_ENTRIES);
        for (index, entry) in transcript.entries.iter().enumerate().skip(skip) {
            let seen = tail.seen();
            tail.fold_saved(entry);
            // What this entry added is as old as the conversation says it is.
            if let Some(at) = transcript.time(index) {
                for added in tail.since(seen) {
                    added.at = Some(at);
                }
            }
        }
        tail
    }

    /// One entry of a saved conversation.
    fn fold_saved(&mut self, entry: &CodeEntry) {
        match entry {
            CodeEntry::Prompt(prompt) => self.message(prompt),
            CodeEntry::Reply { text, .. } => {
                if !text.trim().is_empty() {
                    self.said(text);
                    // The next reply in the conversation is another message.
                    self.close_reply();
                }
            }
            CodeEntry::Call(call) => self.call(call),
            // A conversation saved before stops were said plainly still reads so.
            CodeEntry::Notice { text, error: true } => {
                let (text, error) = super::plain::turn_end(text);
                self.note(&text, error);
            }
            CodeEntry::Notice { text, error: false } => self.note(text, false),
        }
    }

    /// How many entries this tail has ever been given. Taken before a change,
    /// it names what the change added ([`Self::stamp_since`]).
    pub(super) fn seen(&self) -> usize {
        self.dropped.saturating_add(self.entries.len())
    }

    /// The entries added since [`Self::seen`] was `seen`.
    fn since(&mut self, seen: usize) -> impl Iterator<Item = &mut TailEntry> {
        let first = seen.saturating_sub(self.dropped);
        self.entries.iter_mut().skip(first)
    }

    /// Gives what was added since [`Self::seen`] was `seen` its time and its
    /// number: `at` is when the reducer folded the event, `sequence` the count
    /// the whole state keeps. An entry is stamped once, when it appears, so a
    /// step that changes state and a reply that grows keep their first time.
    pub(super) fn stamp_since(&mut self, seen: usize, at: Option<Timestamp>, sequence: &mut u64) {
        for entry in self.since(seen) {
            *sequence = sequence.saturating_add(1);
            entry.at = at;
            entry.seq = *sequence;
        }
    }

    /// Numbers every entry that has no number yet, oldest first: a restored
    /// conversation keeps the times that were saved with it and is only given
    /// its place in this run.
    pub(super) fn number(&mut self, sequence: &mut u64) {
        for entry in self.entries.iter_mut().filter(|entry| entry.seq == 0) {
            *sequence = sequence.saturating_add(1);
            entry.seq = *sequence;
        }
    }

    /// The entries, oldest first.
    pub fn entries(&self) -> impl DoubleEndedIterator<Item = &TailEntry> + ExactSizeIterator {
        self.entries.iter()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// How many older entries are gone. The first entry kept is number `dropped()`
    /// of everything this tail has seen, so `dropped() + index` names an entry for
    /// as long as it is kept.
    pub fn dropped(&self) -> usize {
        self.dropped
    }

    /// Changes whenever the tail does.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Something the agent was told.
    pub(super) fn message(&mut self, text: &str) {
        self.push(TailEntry::new(
            TailKind::Message,
            text.trim(),
            MAX_TAIL_ENTRY_BYTES,
        ));
    }

    /// A line from Sovra itself.
    pub(super) fn note(&mut self, text: &str, error: bool) {
        // Sovra repeats some notices on every turn; a pane has room to say each once.
        let text = text.trim();
        // Which project settings Code ignores is about the project, not the agent's
        // work. A card would show it as the agent's latest words; the conversation
        // still says it.
        if super::is_unused_settings_note(text) {
            return;
        }
        if !error
            && self
                .entries
                .iter()
                .any(|entry| entry.kind == TailKind::Note { error: false } && entry.text == text)
        {
            return;
        }
        self.push(TailEntry::new(
            TailKind::Note { error },
            text.trim(),
            MAX_TAIL_ENTRY_BYTES,
        ));
    }

    /// The next piece of the agent's reply. Pieces of one message make one entry.
    pub(super) fn said(&mut self, chunk: &str) {
        if chunk.is_empty() {
            return;
        }
        if !matches!(
            self.entries.back(),
            Some(TailEntry {
                kind: TailKind::Reply,
                call_id: None,
                ..
            })
        ) {
            // A reply opens with words, not with the blank lines before them.
            let chunk = chunk.trim_start();
            if chunk.is_empty() {
                return;
            }
            self.push(TailEntry::new(TailKind::Reply, "", MAX_TAIL_ENTRY_BYTES));
            self.grow(chunk);
            return;
        }
        self.grow(chunk);
    }

    fn grow(&mut self, chunk: &str) {
        let Some(entry) = self.entries.back_mut() else {
            return;
        };
        entry.text.push_str(chunk);
        if entry.text.len() > MAX_TAIL_ENTRY_BYTES {
            // Dropping half at once keeps the cost in step with what arrives,
            // where trimming to the limit would copy the entry for every piece.
            let mut start = entry.text.len() - MAX_TAIL_ENTRY_BYTES / 2;
            while !entry.text.is_char_boundary(start) {
                start += 1;
            }
            entry.text.drain(..start);
            entry.clipped = true;
        }
        self.revision += 1;
    }

    /// Ends the reply being written, so the next words start a new entry.
    fn close_reply(&mut self) {
        if let Some(entry) = self.entries.back_mut()
            && entry.kind == TailKind::Reply
        {
            // Any id marks it closed; replies are never looked up by it.
            entry.call_id = Some(String::new());
        }
    }

    /// A step appeared or changed state. One step is one entry for its whole life.
    pub(super) fn call(&mut self, call: &CodeCall) {
        let existing = self.entries.iter_mut().rev().find(|entry| {
            matches!(entry.kind, TailKind::Step(_))
                && entry.call_id.as_deref() == Some(call.call_id.as_str())
        });
        match existing {
            Some(entry) => {
                let TailKind::Step(state) = entry.kind else {
                    return;
                };
                // A late "running" for a step that is already over changes nothing.
                if state.settled() && !call.state.settled() {
                    return;
                }
                let background = entry.background && call.state == CallState::Running;
                entry.show(call);
                entry.background |= background;
                self.revision += 1;
            }
            // The helper getting itself ready is not news on a card.
            None if super::plain::housekeeping(call) => {}
            None => self.push(TailEntry::step(call)),
        }
    }

    /// The agent's question card opened (`Some`) or closed (`None`).
    pub(super) fn question(&mut self, call_id: &str, questions: Option<&[QuestionPrompt]>) {
        let existing = self.entries.iter_mut().rev().find(|entry| {
            matches!(entry.kind, TailKind::Question { .. })
                && entry.call_id.as_deref() == Some(call_id)
        });
        match (existing, questions) {
            (Some(entry), None) => {
                entry.kind = TailKind::Question { waiting: false };
                self.revision += 1;
            }
            (Some(entry), Some(questions)) => {
                let (text, clipped) = start_of(&asked(questions), MAX_TAIL_ENTRY_BYTES);
                entry.text = text;
                entry.clipped = clipped;
                entry.kind = TailKind::Question { waiting: true };
                self.revision += 1;
            }
            (None, Some(questions)) => {
                let mut entry = TailEntry::new(
                    TailKind::Question { waiting: true },
                    &asked(questions),
                    MAX_TAIL_ENTRY_BYTES,
                );
                entry.call_id = Some(call_id.to_owned());
                self.push(entry);
            }
            (None, None) => {}
        }
    }

    /// The turn ended: nothing waits any more, and what was still running was cut
    /// short. `error` is how it ended when it did not finish normally.
    pub(super) fn ended(&mut self, error: Option<&str>) {
        for entry in &mut self.entries {
            match entry.kind {
                TailKind::Step(StepState::Waiting | StepState::Running) if !entry.background => {
                    entry.kind = TailKind::Step(StepState::Failed);
                    entry.detail.get_or_insert_with(|| STOPPED_EARLY.to_owned());
                }
                TailKind::Question { waiting: true } => {
                    entry.kind = TailKind::Question { waiting: false };
                }
                TailKind::Message
                | TailKind::Reply
                | TailKind::Step(_)
                | TailKind::Question { waiting: false }
                | TailKind::Note { .. } => {}
            }
        }
        self.close_reply();
        self.revision += 1;
        if let Some(error) = error {
            // Said each time, even when an earlier turn ended the same way.
            let (text, error) = super::plain::turn_end(error);
            self.push(TailEntry::new(
                TailKind::Note { error },
                text.trim(),
                MAX_TAIL_ENTRY_BYTES,
            ));
        }
    }

    fn push(&mut self, entry: TailEntry) {
        self.close_reply();
        if self.entries.len() == MAX_TAIL_ENTRIES {
            self.entries.pop_front();
            self.dropped = self.dropped.saturating_add(1);
        }
        self.entries.push_back(entry);
        self.revision += 1;
    }
}

/// Every question on a card, one after another.
fn asked(questions: &[QuestionPrompt]) -> String {
    if questions.is_empty() {
        return "It has a question for you".to_owned();
    }
    questions
        .iter()
        .map(|question| question.question.trim())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The first line of `text` within the line limit, and whether anything was left out.
fn one_line(text: &str) -> (String, bool) {
    let text = text.trim();
    let line = text.lines().next().unwrap_or_default().trim_end();
    let (kept, clipped) = start_of(line, MAX_TAIL_LINE_BYTES);
    (kept, clipped || line.len() < text.len())
}

/// The start of `text` within `max` bytes, cut between characters, and whether
/// anything was left out.
fn start_of(text: &str, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text.to_owned(), false);
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_owned(), true)
}

#[cfg(test)]
#[path = "tail_tests.rs"]
mod tests;
