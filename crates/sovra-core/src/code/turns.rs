//! What a Code session shows while the helper works: the conversation, each tool
//! call with its approval state, changes and output, and the todo list. Folded from
//! runtime events. Runtime persistence and the UI fold the same pure reducer
//! independently; they never share mutable view state.

use super::diff::FileChange;
use super::tools::{TodoItem, TodoStatus};
use crate::Timestamp;
use serde::{Deserialize, Serialize};

/// Entries one session keeps on screen; older ones scroll away for good.
pub const MAX_ENTRIES: usize = 600;
/// Command output kept per call (the tail, where errors usually are).
pub const MAX_OUTPUT_CHARS: usize = 12_000;
/// A prompt is one message, bounded like a draft.
pub const MAX_PROMPT_BYTES: usize = super::MAX_DRAFT_BYTES;

/// How a step stood when Sovra stopped, told once the conversation is opened again.
/// Only what is known is said: a step that had begun may have done all of its work.
pub(super) const RUNNING_NOTE: &str =
    "Sovra stopped during this step. It may or may not have finished.";
pub(super) const NOT_ALLOWED_NOTE: &str = "This step was not allowed yet, so it did not run.";
pub(super) const NOT_ANSWERED_NOTE: &str = "Sovra stopped before you answered this.";
pub(super) const ENDED_NOTE: &str =
    "This ended just before Sovra stopped. What it printed was not saved.";
/// Last saved while it waited, with no record of what came after.
const ASKED_NOTE: &str =
    "Sovra stopped around the time this step asked for your OK. It may or may not have run.";

/// The developer's answer on an approval card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeAnswer {
    /// Run this one call.
    Allow,
    /// Run it and switch the session to Accept edits, so later edits don't ask.
    AllowEdits,
    /// Run it and save the rule `proposal` suggests, so the same kind of call never
    /// asks again in this project.
    AllowAlways,
    Decline,
    /// Decline, and tell the helper what to do instead; it continues from that.
    Instead(String),
}

/// What kind of tool call a row shows; picks its icon and how it expands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CallKind {
    /// Reading, listing, finding or searching.
    Look,
    /// A delegated task. Its own tool calls still go through the parent.
    Subagent,
    /// Editing or writing a file.
    Change,
    Command,
    Todos,
    /// A tool of a connected service.
    Service,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CallState {
    /// Waiting on the approval card.
    Asking,
    Running,
    /// Owned by the session after the model's tool call has returned.
    Background,
    Done,
    Declined,
    /// A rule or the mode refused it without asking.
    Refused,
    Failed,
}

impl CallState {
    /// A short status for the step or delegated task.
    pub fn label(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Declined => "declined",
            Self::Failed => "didn't work",
            Self::Refused => "refused",
            Self::Running => "running",
            Self::Background => "running in the background",
            Self::Asking => "waiting for you",
        }
    }

    pub fn settled(self) -> bool {
        !matches!(self, Self::Asking | Self::Running | Self::Background)
    }
}

/// One tool call as the transcript shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeCall {
    pub call_id: String,
    pub kind: CallKind,
    /// `Edit src/lib.rs`, `Run the tests: cargo test`.
    pub summary: String,
    pub state: CallState,
    /// Why it asks, or why it was refused or failed.
    pub note: Option<String>,
    /// Command output (bounded tail) or a short result.
    pub output: String,
    pub change: Option<FileChange>,
    /// The other files a multi-file change (`patch`) touches, after `change`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more_changes: Vec<FileChange>,
    /// The whole of what the person is asked to allow, with its line breaks, while the
    /// step waits and `summary` does not already say it all. Read it through
    /// [`Self::asked`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<Request>,
}

/// The most of one request the person is shown, far more than anyone writes by hand.
/// Past it the request says that it was cut and by how much ([`Request::shown`]).
pub const MAX_REQUEST_BYTES: usize = 64 * 1024;

/// What a person is asked to allow. Kept as it was written, with how much of it there
/// was no room for, so however often it is cut again the number stays true.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    text: String,
    /// Characters of the request after `text` that are not kept.
    #[serde(default)]
    missing: usize,
}

impl Request {
    /// Every line of `text`, up to [`MAX_REQUEST_BYTES`].
    pub fn new(text: &str) -> Self {
        // A line break from Windows is a line break; a lone one is something hidden.
        let mut text = text.trim().replace("\r\n", "\n");
        let end = text.floor_char_boundary(MAX_REQUEST_BYTES);
        let missing = text[end..].chars().count();
        text.truncate(end);
        Self { text, missing }
    }

    /// The request as a person reads it, with at most `max` bytes of it. Sovra's own
    /// words about it (that some is missing, that it hides something) come first, where
    /// nothing written by a model can stand in for them.
    pub fn shown(&self, max: usize) -> String {
        let (shown, cut) = super::visible::visible_start(&self.text, max);
        let missing = self.missing + cut;
        let mut notes = Vec::new();
        if missing > 0 {
            notes.push(format!(
                "Too long to show whole: {missing} more characters are not shown. You have not seen all of it."
            ));
        }
        if super::visible::hides_something(&self.text) {
            notes.push(super::visible::HIDDEN.to_owned());
        }
        if notes.is_empty() {
            return shown;
        }
        format!("{}\n\n{shown}", notes.join("\n"))
    }
}

impl CodeCall {
    /// What the person is asked to allow.
    pub fn asks(&self) -> Request {
        self.request
            .clone()
            .unwrap_or_else(|| Request::new(&self.summary))
    }

    /// Everything the person is asked to allow, never shortened to a line. For a place
    /// that can wrap and scroll; `summary` is the one-line form.
    pub fn asked(&self) -> String {
        self.asks().shown(MAX_REQUEST_BYTES)
    }

    /// The whole request does not fit a row: it has several lines or is long, so it
    /// needs room of its own where it can wrap and scroll.
    pub fn asks_at_length(&self) -> bool {
        const ROW: usize = 160;
        let asked = self.summary.trim();
        self.request.is_some() || asked.contains('\n') || asked.chars().count() > ROW
    }

    /// Asks the person about the whole of `text`.
    pub fn ask_about(&mut self, text: &str) {
        self.state = CallState::Asking;
        let request = Request::new(text);
        self.request = (request.shown(MAX_REQUEST_BYTES) != self.summary).then_some(request);
    }

    /// What the change on the screen leaves out or writes out, for beside the answers.
    pub fn change_notes(&self) -> Vec<String> {
        let (mut lines, mut chars, mut hidden) = (0, 0, false);
        for change in self.changes() {
            lines += change.lines_left_out();
            chars += change.cut;
            hidden |= change.hidden || super::visible::hides_something(&change.path);
        }
        let mut notes = Vec::new();
        match lines {
            0 => {}
            1 => notes.push("1 more changed line is not shown.".to_owned()),
            _ => notes.push(format!("{lines} more changed lines are not shown.")),
        }
        match chars {
            0 => {}
            1 => notes.push("A long line is cut: 1 more character is not shown.".to_owned()),
            _ => notes.push(format!(
                "Long lines are cut: {chars} more characters are not shown."
            )),
        }
        if hidden {
            notes.push(super::visible::HIDDEN.to_owned());
        }
        notes
    }

    /// Every file this call changes (or would change), in order.
    pub fn changes(&self) -> impl Iterator<Item = &FileChange> {
        self.change.iter().chain(&self.more_changes)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeEntry {
    /// The developer's message.
    Prompt(String),
    /// The helper's streamed reply; `thinking` is shown only on request.
    Reply {
        text: String,
        thinking: String,
    },
    Call(CodeCall),
    /// How a turn ended when it didn't finish normally.
    Notice {
        text: String,
        error: bool,
    },
}

/// One session's live transcript.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeTranscript {
    pub entries: Vec<CodeEntry>,
    /// Absolute positions remain stable when the bounded visible prefix expires.
    #[serde(default)]
    pub removed_entries: usize,
    pub running: bool,
    pub todos: Vec<TodoItem>,
    /// Whether the latest turn changed files that Undo can restore.
    pub undoable: bool,
    /// Tokens and cost so far, as `OpenCode` shows a session's usage.
    #[serde(default)]
    pub usage: super::usage::SessionUsage,
    /// Absolute positions of the prompts that started a request: the points the
    /// conversation can go back to.
    #[serde(default)]
    pub request_starts: Vec<usize>,
    /// When each entry first appeared, in the order of `entries`: a step keeps
    /// the time it started, a reply the time of its first words. Either empty,
    /// when no entry has a time (a conversation saved before times were kept),
    /// or one per entry. Read it through [`Self::time`]; only the methods here
    /// that change `entries` change it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub times: Vec<Option<Timestamp>>,
    /// What the model's stream was last doing, for the status while it works.
    /// Never saved: a restored session is waiting, not mid-stream.
    #[serde(skip)]
    pub live: Live,
}

/// What the helper's stream was last doing between tool calls.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Live {
    /// Waiting for the model's next move (its first, or after a tool call).
    #[default]
    Deciding,
    Thinking,
    Writing,
    /// Spelling out a file change or command (tool-call arguments on the wire).
    Preparing,
}

/// What the helper is doing right now, in plain words, for the status that replaces a
/// bare spinner: the person sees the step, the latest thought or output line, and how
/// much this turn has done so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activity {
    /// `Thinking…`, `Writing the reply…`, `Now: Run the tests: cargo test`.
    pub headline: String,
    /// The latest line of thought or of the running command's output.
    pub detail: Option<String>,
    /// Tool calls finished this turn.
    pub steps_done: usize,
    pub files_changed: usize,
    pub commands_run: usize,
    /// Plan items done and in total, when the helper keeps a plan.
    pub plan: Option<(usize, usize)>,
}

impl Activity {
    /// `3 steps done · 2 files changed · 1 command run`, or what is true so far.
    pub fn progress(&self) -> String {
        fn count(n: usize, one: &str, many: &str) -> String {
            if n == 1 {
                format!("1 {one}")
            } else {
                format!("{n} {many}")
            }
        }
        let mut parts = Vec::new();
        if let Some((done, total)) = self.plan {
            parts.push(format!("Plan {done} of {total} done"));
        }
        if self.steps_done == 0 {
            parts.push("Nothing run yet".to_owned());
        } else {
            parts.push(count(self.steps_done, "step done", "steps done"));
            if self.files_changed > 0 {
                parts.push(count(self.files_changed, "file changed", "files changed"));
            }
            if self.commands_run > 0 {
                parts.push(count(self.commands_run, "command run", "commands run"));
            }
        }
        parts.join(" · ")
    }
}

/// How much of a thought or an output line the status shows.
const DETAIL_CHARS: usize = 160;

/// What every note about `OpenCode` settings Sovra does not use says, between the
/// file and the settings.
pub const UNUSED_SETTINGS: &str = " don't apply in Sovra: ";

/// The note on `OpenCode` settings Sovra does not use, naming the file they are in:
/// the person's own (`global`) file or the project's.
pub fn unused_settings_note(file: &str, global: bool, keys: &[String]) -> String {
    let whose = if global {
        "your OpenCode file"
    } else {
        "this project's OpenCode file"
    };
    format!(
        "Some settings in {whose} ({file}){UNUSED_SETTINGS}{}.",
        keys.join(", ")
    )
}

/// Whether `text` is such a note.
pub fn is_unused_settings_note(text: &str) -> bool {
    text.starts_with("Some settings in ") && text.contains(UNUSED_SETTINGS)
}

/// Shown when the model returns without a word or a step.
const SILENT_TURN_NOTICE: &str = "The helper finished without answering or doing anything. Send the request again, or pick another model under More.";

/// The last non-empty line of `text`, shortened to `DETAIL_CHARS`.
fn last_line(text: &str) -> Option<String> {
    let line = text.lines().rev().find(|line| !line.trim().is_empty())?;
    let line = line.trim();
    Some(if line.chars().count() > DETAIL_CHARS {
        let cut: String = line.chars().take(DETAIL_CHARS).collect();
        format!("{}…", cut.trim_end())
    } else {
        line.to_owned()
    })
}

impl CodeCall {
    /// A few words on what a finished call came back with, for its row: how much a
    /// look read or found, how a command ended. Edits already show their +/− counts.
    pub fn result_hint(&self) -> Option<String> {
        if !self.state.settled() {
            return None;
        }
        match self.kind {
            CallKind::Look | CallKind::Subagent | CallKind::Service => {
                let lines = self.output.lines().filter(|l| !l.trim().is_empty()).count();
                (lines > 0).then(|| {
                    if lines == 1 {
                        "1 line".to_owned()
                    } else {
                        format!("{lines} lines")
                    }
                })
            }
            CallKind::Command => Some(match (&self.note, self.state) {
                (Some(note), _) => note.clone(),
                (None, CallState::Done) => "exit 0".to_owned(),
                (None, _) => self.state.label().to_owned(),
            }),
            CallKind::Change | CallKind::Todos => None,
        }
    }
}

/// Every session's transcript, each behind a shared handle.
///
/// The Code page draws from the transcript on every frame and cannot hold the
/// state borrowed while it builds its rows, so it used to copy the whole
/// conversation (every prompt, reply, tool output and diff line) once per
/// event. It now takes [`Self::shared`], which copies nothing. A change copies
/// the transcript only if a reader still holds the old one, so a reader lets
/// go of its handle before the next event is folded in.
///
/// Reads and writes look like the map this replaced.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Transcripts(std::collections::BTreeMap<String, std::sync::Arc<CodeTranscript>>);

impl Transcripts {
    pub fn get(&self, session_id: &str) -> Option<&CodeTranscript> {
        self.0.get(session_id).map(std::sync::Arc::as_ref)
    }

    /// The session's transcript to keep across a frame without copying it.
    pub fn shared(&self, session_id: &str) -> Option<std::sync::Arc<CodeTranscript>> {
        self.0.get(session_id).cloned()
    }

    pub fn insert(
        &mut self,
        session_id: String,
        transcript: CodeTranscript,
    ) -> Option<CodeTranscript> {
        self.0
            .insert(session_id, std::sync::Arc::new(transcript))
            .map(std::sync::Arc::unwrap_or_clone)
    }

    pub fn remove(&mut self, session_id: &str) -> Option<CodeTranscript> {
        self.0
            .remove(session_id)
            .map(std::sync::Arc::unwrap_or_clone)
    }

    /// The session's transcript to change, made empty first when it is new.
    /// Copies it only while a reader still holds a handle from [`Self::shared`].
    pub fn entry_mut(&mut self, session_id: &str) -> &mut CodeTranscript {
        if !self.0.contains_key(session_id) {
            self.0
                .insert(session_id.to_owned(), std::sync::Arc::default());
        }
        let shared = self
            .0
            .get_mut(session_id)
            .expect("the transcript was added just above when it was missing");
        std::sync::Arc::make_mut(shared)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &CodeTranscript)> {
        self.0
            .iter()
            .map(|(session_id, transcript)| (session_id.as_str(), transcript.as_ref()))
    }
}

impl std::ops::Index<&str> for Transcripts {
    type Output = CodeTranscript;

    /// Panics when the session has no transcript, as a map does; tests use it.
    fn index(&self, session_id: &str) -> &CodeTranscript {
        &self.0[session_id]
    }
}

impl CodeTranscript {
    /// Only a typed delegation creates a subagent. Prompts and tool output
    /// can include names or task labels without representing another helper.
    pub fn subagents(&self) -> impl DoubleEndedIterator<Item = &CodeCall> {
        self.entries.iter().filter_map(|entry| match entry {
            CodeEntry::Call(call) if call.kind == CallKind::Subagent => Some(call),
            _ => None,
        })
    }

    /// Whether the helper said anything in this turn's latest reply.
    fn last_reply_has_text(&self) -> bool {
        self.this_turn().iter().rev().any(|entry| match entry {
            CodeEntry::Reply { text, .. } => !text.trim().is_empty(),
            CodeEntry::Prompt(_) | CodeEntry::Call(_) | CodeEntry::Notice { .. } => false,
        })
    }

    /// The entries since the latest prompt.
    fn this_turn(&self) -> &[CodeEntry] {
        let start = self
            .entries
            .iter()
            .rposition(|entry| matches!(entry, CodeEntry::Prompt(_)))
            .map_or(0, |index| index + 1);
        &self.entries[start..]
    }

    /// What the helper is doing right now (see `Activity`).
    pub fn activity(&self) -> Activity {
        let turn = self.this_turn();
        let mut steps_done = 0;
        let mut commands_run = 0;
        let mut running = None;
        let mut last_done = None;
        for entry in turn {
            if let CodeEntry::Call(call) = entry {
                if call.state.settled() {
                    steps_done += 1;
                    last_done = Some(call);
                    if call.kind == CallKind::Command {
                        commands_run += 1;
                    }
                } else if call.state != CallState::Background {
                    // A background command belongs to the session, not this step.
                    running = Some(call);
                }
            }
        }
        let (headline, detail) = match running {
            Some(call) if call.state == CallState::Asking => {
                ("Waiting for your answer".to_owned(), None)
            }
            Some(call) => (format!("Now: {}", call.summary), last_line(&call.output)),
            None => match self.live {
                Live::Thinking => {
                    let thought = turn.iter().rev().find_map(|entry| match entry {
                        CodeEntry::Reply { thinking, .. } => Some(thinking.as_str()),
                        _ => None,
                    });
                    ("Thinking…".to_owned(), thought.and_then(last_line))
                }
                Live::Writing => ("Writing the reply…".to_owned(), None),
                // Tool-call arguments stream without anything to show until the step
                // ends; a long file looked like a stall before this state existed.
                Live::Preparing => (
                    "Preparing the next step…".to_owned(),
                    Some("Writing out a file change or a command to run".to_owned()),
                ),
                Live::Deciding if turn.is_empty() => {
                    ("Reading your request and planning…".to_owned(), None)
                }
                // Between steps the model is silent; the step just finished says
                // where things stand.
                Live::Deciding => (
                    "Deciding what to do next…".to_owned(),
                    last_done.map(|call| format!("Just finished: {}", call.summary)),
                ),
            },
        };
        let plan = (!self.todos.is_empty()).then(|| {
            let done = self
                .todos
                .iter()
                .filter(|item| item.status == TodoStatus::Completed)
                .count();
            (done, self.todos.len())
        });
        Activity {
            headline,
            detail,
            steps_done,
            files_changed: self.changes_this_turn().len(),
            commands_run,
            plan,
        }
    }

    pub fn cursor(&self) -> usize {
        self.removed_entries.saturating_add(self.entries.len())
    }

    /// Rewinds only a prefix still present in the bounded transcript. Older model
    /// history remains durable, but a missing visible boundary must not be guessed.
    pub fn rewound(&self, cursor: usize, todos: Vec<TodoItem>) -> Result<Self, String> {
        let length = cursor
            .checked_sub(self.removed_entries)
            .filter(|length| *length <= self.entries.len())
            .ok_or("That request is outside the retained transcript; its files were preserved.")?;
        Ok(Self {
            entries: self.entries[..length].to_vec(),
            times: settled(if self.timed() {
                self.times[..length].to_vec()
            } else {
                Vec::new()
            }),
            removed_entries: self.removed_entries,
            todos,
            running: false,
            undoable: false,
            // Tokens already spent stay spent.
            usage: self.usage.clone(),
            request_starts: self
                .request_starts
                .iter()
                .copied()
                .filter(|start| *start < cursor)
                .collect(),
            live: Live::Deciding,
        })
    }

    /// Drops all but the last `keep` entries, as the bounded prefix expires: the
    /// positions of what stays are unchanged. For a reader that only shows the end
    /// of a conversation, so the whole of a long one is not sent and kept for it.
    pub fn keep_last(&mut self, keep: usize) {
        let extra = self.entries.len().saturating_sub(keep);
        if extra > 0 {
            let times = if self.timed() {
                self.times.split_off(extra)
            } else {
                Vec::new()
            };
            self.times = settled(times);
            self.entries.drain(..extra);
            self.removed_entries = self.removed_entries.saturating_add(extra);
        }
    }

    /// Whether `times` says something: it has one place per entry. Anything
    /// else is a conversation without times, and is never read as one with them.
    fn timed(&self) -> bool {
        !self.times.is_empty() && self.times.len() == self.entries.len()
    }

    /// When the entry at `index` of `entries` first appeared. `None` when that
    /// was not recorded: nothing is to be said about its time then.
    #[must_use]
    pub fn time(&self, index: usize) -> Option<Timestamp> {
        self.timed()
            .then(|| self.times.get(index).copied().flatten())
            .flatten()
    }

    /// Gives every entry from position `from` on ([`Self::cursor`] before they
    /// were added) the time `at`. The reducer calls it after each change, so an
    /// entry is stamped once, when it appears, and a step or a reply that grows
    /// afterwards keeps that time.
    pub(super) fn stamp_from(&mut self, from: usize, at: Timestamp) {
        let first = from.saturating_sub(self.removed_entries);
        if first >= self.entries.len() {
            return;
        }
        if !self.timed() {
            self.times = vec![None; self.entries.len()];
        }
        for time in &mut self.times[first..] {
            *time = Some(at);
        }
    }

    /// This saved conversation with what was noted about the session since, before
    /// it was started again: `later`'s lines follow the saved ones.
    pub(super) fn followed_by(mut self, later: Self) -> Self {
        let times: Vec<_> = (0..later.entries.len())
            .map(|index| later.time(index))
            .collect();
        for (entry, at) in later.entries.into_iter().zip(times) {
            let from = self.cursor();
            self.push(entry);
            if let Some(at) = at {
                self.stamp_from(from, at);
            }
        }
        self.running = later.running;
        self.live = later.live;
        if !later.todos.is_empty() {
            self.todos = later.todos;
        }
        self
    }

    /// Processes and approval waiters are not durable. Preserve their visible
    /// output while making interruption explicit when loading saved history. That a
    /// waiting step did not run is only known from the record beside the conversation
    /// (`unfinished::Unfinished::rejoin`), so it is not claimed here.
    pub fn recover(&mut self) {
        self.running = false;
        for entry in &mut self.entries {
            if let CodeEntry::Call(call) = entry
                && !call.state.settled()
            {
                call.note = Some(
                    if call.state == CallState::Asking {
                        ASKED_NOTE
                    } else {
                        RUNNING_NOTE
                    }
                    .to_owned(),
                );
                call.state = CallState::Failed;
                call.request = None;
            }
        }
    }

    pub fn asking(&self) -> impl Iterator<Item = &CodeCall> {
        self.entries.iter().filter_map(|entry| match entry {
            CodeEntry::Call(call) if call.state == CallState::Asking => Some(call),
            _ => None,
        })
    }

    /// Files changed since the last prompt, with their running line counts.
    pub fn changes_this_turn(&self) -> Vec<&FileChange> {
        let start = self
            .entries
            .iter()
            .rposition(|entry| matches!(entry, CodeEntry::Prompt(_)))
            .map_or(0, |index| index + 1);
        self.entries[start..]
            .iter()
            .filter_map(|entry| match entry {
                CodeEntry::Call(CodeCall {
                    state: CallState::Done,
                    change: Some(change),
                    ..
                }) => Some(change),
                _ => None,
            })
            .collect()
    }

    pub(super) fn start(&mut self, prompt: &str) {
        // A `!command` is not a request to the helper and has no way back.
        if !prompt.starts_with('!') {
            self.request_starts.push(self.cursor());
        }
        self.push(CodeEntry::Prompt(prompt.to_owned()));
        self.running = true;
        self.undoable = false;
        self.live = Live::Deciding;
    }

    /// A message the developer sent while the helper worked, read mid-turn: the
    /// turn carries on, with the same undo point.
    pub(super) fn steered(&mut self, prompt: &str) {
        self.push(CodeEntry::Prompt(prompt.to_owned()));
        self.live = Live::Deciding;
    }

    pub(super) fn preparing(&mut self) {
        self.live = Live::Preparing;
    }

    pub(super) fn delta(&mut self, thinking: bool, chunk: &str) {
        self.live = if thinking {
            Live::Thinking
        } else {
            Live::Writing
        };
        if !matches!(self.entries.last(), Some(CodeEntry::Reply { .. })) {
            self.push(CodeEntry::Reply {
                text: String::new(),
                thinking: String::new(),
            });
        }
        if let Some(CodeEntry::Reply {
            text,
            thinking: thought,
        }) = self.entries.last_mut()
        {
            if thinking {
                thought.push_str(chunk);
            } else {
                text.push_str(chunk);
            }
        }
    }

    pub(super) fn call(&mut self, call: &CodeCall) {
        // A call means the stream's step ended; the next move is the model's.
        self.live = Live::Deciding;
        let existing = self.entries.iter_mut().rev().find_map(|entry| match entry {
            CodeEntry::Call(existing) if existing.call_id == call.call_id => Some(existing),
            _ => None,
        });
        match existing {
            Some(existing) => {
                if existing.state.settled() && !call.state.settled() {
                    return;
                }
                let background =
                    existing.state == CallState::Background && call.state == CallState::Running;
                existing.clone_from(call);
                if background {
                    existing.state = CallState::Background;
                }
            }
            None => self.push(CodeEntry::Call(call.clone())),
        }
    }

    pub(super) fn end(&mut self, error: Option<&str>, undoable: bool) {
        self.running = false;
        self.undoable = undoable;
        self.live = Live::Deciding;
        // A turn that ends with nothing said and nothing done would leave the person
        // staring at their own message; say so, and what to try.
        let silent = error.is_none()
            && self.this_turn().iter().all(|entry| match entry {
                CodeEntry::Reply { text, .. } => text.trim().is_empty(),
                CodeEntry::Prompt(_) | CodeEntry::Call(_) | CodeEntry::Notice { .. } => false,
            });
        if silent {
            self.push(CodeEntry::Notice {
                text: SILENT_TURN_NOTICE.to_owned(),
                error: true,
            });
        } else if error.is_none() && !self.last_reply_has_text() {
            // The helper stopped with plan items open and no word on why: say how many
            // are left and how to carry on, instead of a plan that just sits there.
            let open = self
                .todos
                .iter()
                .filter(|item| matches!(item.status, TodoStatus::Pending | TodoStatus::InProgress))
                .count();
            if open > 0 {
                self.push(CodeEntry::Notice {
                    text: format!(
                        "Stopped with {open} plan {} still open. Send \"continue\" to carry on, or type /goal and what you want so it keeps going on its own.",
                        if open == 1 { "item" } else { "items" }
                    ),
                    error: false,
                });
            }
        }
        // Background commands belong to the session and have their own completion.
        for entry in &mut self.entries {
            if let CodeEntry::Call(call) = entry
                && matches!(call.state, CallState::Asking | CallState::Running)
            {
                call.state = CallState::Failed;
                call.request = None;
                call.note
                    .get_or_insert_with(|| "Stopped before it finished.".to_owned());
            }
        }
        if let Some(error) = error {
            let (text, error) = super::plain::turn_end(error);
            self.push(CodeEntry::Notice { text, error });
        }
    }

    /// A one-line note from the helper's machinery (a retry, a summary of older
    /// messages), shown in the conversation.
    pub(super) fn notice(&mut self, text: &str) {
        // The settings are read before every request, and say the same each time.
        if is_unused_settings_note(text)
            && self
                .entries
                .iter()
                .any(|entry| matches!(entry, CodeEntry::Notice { text: said, .. } if said == text))
        {
            return;
        }
        self.push(CodeEntry::Notice {
            text: text.to_owned(),
            error: false,
        });
    }

    pub(super) fn undone(&mut self, files: usize) {
        self.undoable = false;
        self.push(CodeEntry::Notice {
            text: match files {
                1 => "Undid the last turn's change to 1 file.".to_owned(),
                n => format!("Undid the last turn's changes to {n} files."),
            },
            error: false,
        });
    }

    pub(super) fn push(&mut self, entry: CodeEntry) {
        let timed = self.timed();
        if !timed {
            self.times.clear();
        }
        if self.entries.len() == MAX_ENTRIES {
            self.entries.remove(0);
            if timed {
                self.times.remove(0);
            }
            self.removed_entries = self.removed_entries.saturating_add(1);
        }
        self.entries.push(entry);
        if timed {
            self.times.push(None);
        }
    }
}

/// `times` in the one form a conversation without times has: empty.
fn settled(times: Vec<Option<Timestamp>>) -> Vec<Option<Timestamp>> {
    if times.iter().all(Option::is_none) {
        Vec::new()
    } else {
        times
    }
}

/// Keeps the end of `output` within [`MAX_OUTPUT_CHARS`], on a character boundary.
pub fn output_tail(output: &str) -> String {
    tail_with_note(output, 0)
}

/// The last [`MAX_OUTPUT_CHARS`] characters of `output`, found from its end, with a
/// note counting what came before: the part of `output` left out plus `earlier`
/// characters already dropped.
fn tail_with_note(output: &str, earlier: usize) -> String {
    let start = output
        .char_indices()
        .rev()
        .nth(MAX_OUTPUT_CHARS - 1)
        .map_or(0, |(offset, _)| offset);
    let skip = earlier + output[..start].chars().count();
    if skip == 0 {
        return output.to_owned();
    }
    format!(
        "… {skip} earlier characters not shown\n{}",
        &output[start..]
    )
}

/// The end of a command's output, kept as the output arrives. Gives what
/// [`output_tail`] gives for the whole output without holding the whole output or
/// reading it again for every chunk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutputTail {
    /// At least the last [`MAX_OUTPUT_CHARS`] characters received.
    kept: String,
    /// Characters dropped from the front of `kept`.
    dropped: usize,
}

impl OutputTail {
    /// Adds the next piece of output.
    pub fn push(&mut self, chunk: &str) {
        self.kept.push_str(chunk);
        // Trimming on every chunk would copy the tail each time; letting it grow to
        // a few times the limit first keeps the cost proportional to the output.
        if self.kept.len() > MAX_OUTPUT_CHARS * 8 {
            let start = self
                .kept
                .char_indices()
                .rev()
                .nth(MAX_OUTPUT_CHARS - 1)
                .map_or(0, |(offset, _)| offset);
            self.dropped += self.kept[..start].chars().count();
            self.kept.drain(..start);
        }
    }

    /// What the call's row shows now.
    pub fn shown(&self) -> String {
        tail_with_note(&self.kept, self.dropped)
    }
}

#[cfg(test)]
mod tests {
    use super::{CallKind, CallState, CodeCall, CodeEntry, CodeTranscript, MAX_ENTRIES};
    use crate::code::diff::FileChange;
    use crate::code::tools::{TodoItem, TodoStatus};

    /// 9.2: the Code page shares the transcript instead of copying it, and a
    /// change copies it only while a reader still holds the old one.
    #[test]
    fn a_shared_transcript_is_copied_only_while_a_reader_holds_it() {
        let mut transcripts = super::Transcripts::default();
        assert!(transcripts.is_empty());
        transcripts.entry_mut("s1").start("first");
        let before = std::ptr::from_ref(transcripts.get("s1").unwrap());

        // No reader: the next change is made in place.
        transcripts.entry_mut("s1").delta(false, "reply");
        assert_eq!(std::ptr::from_ref(transcripts.get("s1").unwrap()), before);

        // A reader's handle is the same transcript, not a copy of it.
        let reader = transcripts.shared("s1").unwrap();
        assert_eq!(std::sync::Arc::as_ptr(&reader), before);
        let seen = reader.entries.len();
        // While it is held, a change leaves what the reader sees untouched.
        transcripts.entry_mut("s1").start("second");
        assert_eq!(reader.entries.len(), seen);
        assert!(transcripts["s1"].entries.len() > seen);
        // Let go first, as the page does before an event, and nothing is copied.
        drop(reader);
        let now = std::ptr::from_ref(transcripts.get("s1").unwrap());
        transcripts.entry_mut("s1").delta(false, "more");
        assert_eq!(std::ptr::from_ref(transcripts.get("s1").unwrap()), now);

        // It still reads and writes like the map it replaced.
        assert_eq!(transcripts.len(), 1);
        assert_eq!(
            transcripts.iter().map(|(id, _)| id).collect::<Vec<_>>(),
            ["s1"]
        );
        let taken = transcripts.insert("s1".into(), CodeTranscript::default());
        assert!(taken.is_some_and(|old| !old.entries.is_empty()));
        assert_eq!(transcripts.remove("s1"), Some(CodeTranscript::default()));
        assert_eq!(transcripts.get("s1"), None);
        assert_eq!(transcripts.shared("s1"), None);
    }

    #[test]
    fn keeping_the_end_leaves_every_position_as_it_was() {
        let mut transcript = CodeTranscript::default();
        for n in 0..5 {
            transcript.start(&format!("request {n}"));
        }
        let cursor = transcript.cursor();
        transcript.keep_last(9);
        assert_eq!(
            (transcript.entries.len(), transcript.removed_entries),
            (5, 0)
        );
        transcript.keep_last(2);
        assert_eq!(
            transcript.entries,
            [
                CodeEntry::Prompt("request 3".into()),
                CodeEntry::Prompt("request 4".into())
            ]
        );
        assert_eq!(transcript.removed_entries, 3);
        assert_eq!(transcript.cursor(), cursor);
        transcript.keep_last(0);
        assert_eq!(transcript.entries, [] as [CodeEntry; 0]);
        assert_eq!(transcript.cursor(), cursor);
    }

    #[test]
    fn rewind_uses_absolute_positions_and_refuses_expired_or_future_boundaries() {
        let mut transcript = CodeTranscript::default();
        transcript.start("keep");
        transcript.delta(false, "kept reply");
        let cursor = transcript.cursor();
        transcript.start("discard");
        transcript.delta(false, "discarded reply");
        let rewound = transcript.rewound(cursor, Vec::new()).unwrap();
        assert_eq!(rewound.entries.len(), 2);
        assert!(!rewound.running);
        assert!(transcript.rewound(99, Vec::new()).is_err());
        for _ in 0..MAX_ENTRIES {
            transcript.start("later");
        }
        assert!(transcript.removed_entries > cursor);
        assert!(transcript.rewound(cursor, Vec::new()).is_err());
        assert_eq!(
            transcript
                .rewound(transcript.cursor(), Vec::new())
                .unwrap()
                .entries
                .len(),
            MAX_ENTRIES
        );
    }

    fn call(id: &str, state: CallState) -> CodeCall {
        CodeCall {
            request: None,
            more_changes: Vec::new(),
            call_id: id.into(),
            kind: CallKind::Change,
            summary: "Edit a.rs".into(),
            state,
            note: None,
            output: String::new(),
            change: Some(FileChange::between("a.rs", Some("a\n"), "b\n")),
        }
    }

    #[test]
    fn the_activity_says_what_the_helper_is_doing_right_now() {
        let mut transcript = CodeTranscript::default();
        transcript.start("fix it");
        let planning = transcript.activity();
        assert_eq!(planning.headline, "Reading your request and planning…");
        assert_eq!(planning.progress(), "Nothing run yet");

        transcript.delta(true, "The build fails in a.rs.\nI should look at the");
        transcript.delta(true, " test first.");
        let thinking = transcript.activity();
        assert_eq!(thinking.headline, "Thinking…");
        assert_eq!(
            thinking.detail.as_deref(),
            Some("I should look at the test first.")
        );

        let mut command = call("1", CallState::Running);
        command.kind = CallKind::Command;
        command.summary = "Run the tests: cargo test".into();
        command.change = None;
        command.output = "Compiling a\nrunning 3 tests\n".into();
        transcript.call(&command);
        let running = transcript.activity();
        assert_eq!(running.headline, "Now: Run the tests: cargo test");
        assert_eq!(running.detail.as_deref(), Some("running 3 tests"));

        command.state = CallState::Done;
        transcript.call(&command);
        transcript.call(&call("2", CallState::Done));
        let deciding = transcript.activity();
        assert_eq!(deciding.headline, "Deciding what to do next…");
        assert_eq!(deciding.detail.as_deref(), Some("Just finished: Edit a.rs"));
        assert_eq!(
            deciding.progress(),
            "2 steps done · 1 file changed · 1 command run"
        );
        // With a plan, its progress leads.
        transcript.todos = vec![
            TodoItem {
                content: "Read the code".into(),
                status: TodoStatus::Completed,
            },
            TodoItem {
                content: "Write the editor".into(),
                status: TodoStatus::InProgress,
            },
        ];
        assert_eq!(
            transcript.activity().progress(),
            "Plan 1 of 2 done · 2 steps done · 1 file changed · 1 command run"
        );
        transcript.todos.clear();

        transcript.preparing();
        let preparing = transcript.activity();
        assert_eq!(preparing.headline, "Preparing the next step…");
        assert_eq!(
            preparing.detail.as_deref(),
            Some("Writing out a file change or a command to run")
        );
        transcript.delta(false, "All green.");
        assert_eq!(transcript.activity().headline, "Writing the reply…");
        transcript.call(&call("3", CallState::Asking));
        assert_eq!(transcript.activity().headline, "Waiting for your answer");

        let long = "x".repeat(400);
        transcript.start("again");
        transcript.delta(true, &long);
        let detail = transcript.activity().detail.expect("shortened thought");
        assert_eq!(detail.chars().count(), 161);
        assert!(detail.ends_with('…'));
    }

    #[test]
    fn deltas_join_one_reply_until_a_tool_call_interrupts_it() {
        let mut transcript = CodeTranscript::default();
        transcript.start("fix it");
        transcript.delta(true, "hmm");
        transcript.delta(false, "Looking");
        transcript.delta(false, " now.");
        transcript.call(&call("1", CallState::Running));
        transcript.delta(false, "Done.");
        assert_eq!(transcript.entries.len(), 4);
        assert_eq!(
            transcript.entries[1],
            CodeEntry::Reply {
                text: "Looking now.".into(),
                thinking: "hmm".into()
            }
        );
    }

    #[test]
    fn a_call_updates_in_place_and_counts_toward_this_turns_changes() {
        let mut transcript = CodeTranscript::default();
        transcript.start("one");
        transcript.call(&call("1", CallState::Asking));
        assert_eq!(transcript.asking().count(), 1);
        transcript.call(&call("1", CallState::Done));
        assert_eq!(transcript.asking().count(), 0);
        assert_eq!(transcript.changes_this_turn().len(), 1);
        transcript.start("two");
        assert_eq!(transcript.changes_this_turn().len(), 0);
    }

    #[test]
    fn stopping_with_plan_items_open_says_how_to_carry_on() {
        let mut transcript = CodeTranscript::default();
        transcript.start("build it");
        transcript.call(&call("1", CallState::Done));
        transcript.todos = vec![
            TodoItem {
                content: "Read".into(),
                status: TodoStatus::Completed,
            },
            TodoItem {
                content: "Write the editor".into(),
                status: TodoStatus::InProgress,
            },
            TodoItem {
                content: "Write tests".into(),
                status: TodoStatus::Pending,
            },
        ];
        transcript.end(None, true);
        assert!(matches!(
            transcript.entries.last(),
            Some(CodeEntry::Notice { text, error: false }) if text.starts_with("Stopped with 2 plan items still open.")
        ));
        // A turn that explains itself, or finishes the plan, adds nothing.
        let mut explained = CodeTranscript::default();
        explained.start("build it");
        explained.call(&call("1", CallState::Done));
        explained.todos = transcript.todos.clone();
        explained.delta(false, "I'll continue with the editor next.");
        explained.end(None, true);
        assert!(!matches!(
            explained.entries.last(),
            Some(CodeEntry::Notice { .. })
        ));
    }

    #[test]
    fn a_finished_row_hints_at_its_result() {
        let mut look = call("1", CallState::Done);
        look.kind = CallKind::Look;
        look.change = None;
        look.output = "1 | fn main() {}\n2 | // end\n\n".into();
        assert_eq!(look.result_hint().as_deref(), Some("2 lines"));
        look.state = CallState::Running;
        assert_eq!(look.result_hint(), None);

        let mut command = call("2", CallState::Done);
        command.kind = CallKind::Command;
        command.change = None;
        assert_eq!(command.result_hint().as_deref(), Some("exit 0"));
        command.state = CallState::Failed;
        command.note = Some("Exited with code 1.".into());
        assert_eq!(
            command.result_hint().as_deref(),
            Some("Exited with code 1.")
        );

        let edit = call("3", CallState::Done);
        assert_eq!(edit.result_hint(), None);
    }

    #[test]
    fn a_turn_that_says_and_does_nothing_is_called_out() {
        let mut transcript = CodeTranscript::default();
        transcript.start("finish it");
        transcript.delta(true, "hmm");
        transcript.end(None, false);
        assert_eq!(
            transcript.entries.last(),
            Some(&CodeEntry::Notice {
                text: super::SILENT_TURN_NOTICE.to_owned(),
                error: true
            })
        );
        // A turn that replied, ran a step, or failed is not silent.
        for prepare in [
            (|t: &mut CodeTranscript| t.delta(false, "Done.")) as fn(&mut CodeTranscript),
            |t| t.call(&call("1", CallState::Done)),
        ] {
            let mut transcript = CodeTranscript::default();
            transcript.start("go");
            prepare(&mut transcript);
            transcript.end(None, false);
            assert!(!matches!(
                transcript.entries.last(),
                Some(CodeEntry::Notice { error: true, .. })
            ));
        }
        let mut failed = CodeTranscript::default();
        failed.start("go");
        failed.end(Some("boom"), false);
        assert_eq!(
            failed
                .entries
                .iter()
                .filter(|entry| matches!(entry, CodeEntry::Notice { .. }))
                .count(),
            1
        );
    }

    #[test]
    fn ending_a_turn_settles_waiting_cards_and_reports_errors() {
        let mut transcript = CodeTranscript::default();
        transcript.start("go");
        transcript.call(&call("1", CallState::Asking));
        transcript.end(Some("The model stopped responding."), true);
        assert!(!transcript.running);
        assert!(transcript.undoable);
        assert_eq!(transcript.asking().count(), 0);
        assert!(matches!(
            transcript.entries.last(),
            Some(CodeEntry::Notice { error: true, .. })
        ));
    }

    #[test]
    fn ending_a_turn_keeps_background_jobs_alive_until_their_own_result() {
        let mut transcript = CodeTranscript::default();
        transcript.start("run it");
        transcript.call(&call("background", CallState::Background));
        transcript.end(None, false);
        assert!(
            matches!(&transcript.entries[1], CodeEntry::Call(call) if call.state == CallState::Background)
        );
        // A delayed output notification must not erase the ownership transfer.
        transcript.call(&call("background", CallState::Running));
        assert!(
            matches!(&transcript.entries[1], CodeEntry::Call(call) if call.state == CallState::Background)
        );
        transcript.call(&call("background", CallState::Done));
        // An immediate command can finish before its caller publishes transfer.
        transcript.call(&call("background", CallState::Background));
        assert!(
            matches!(&transcript.entries[1], CodeEntry::Call(call) if call.state == CallState::Done)
        );
    }

    #[test]
    fn restoring_history_reports_jobs_that_cannot_survive_restart() {
        let mut transcript = CodeTranscript::default();
        transcript.call(&call("background", CallState::Background));
        transcript.call(&call("finished", CallState::Done));
        transcript.recover();
        assert!(
            matches!(&transcript.entries[0], CodeEntry::Call(call) if call.state == CallState::Failed)
        );
        assert!(
            matches!(&transcript.entries[1], CodeEntry::Call(call) if call.state == CallState::Done)
        );
        assert!(!transcript.running);
    }

    #[test]
    fn the_transcript_is_bounded() {
        let mut transcript = CodeTranscript::default();
        for n in 0..MAX_ENTRIES + 5 {
            transcript.start(&n.to_string());
        }
        assert_eq!(transcript.entries.len(), MAX_ENTRIES);
        assert_eq!(transcript.entries[0], CodeEntry::Prompt("5".into()));
    }

    #[test]
    fn output_keeps_the_tail() {
        let long = "x".repeat(super::MAX_OUTPUT_CHARS + 10) + "END";
        let tail = super::output_tail(&long);
        assert!(tail.ends_with("END"));
        assert!(tail.starts_with("… 13 earlier"));
    }

    #[test]
    fn a_rolling_tail_shows_what_the_whole_output_would() {
        let piece = "line é of output\n";
        let mut whole = String::new();
        let mut tail = super::OutputTail::default();
        assert_eq!(tail.shown(), "");
        for round in 0..20_000 {
            whole.push_str(piece);
            tail.push(piece);
            if round % 997 == 0 {
                assert_eq!(tail.shown(), super::output_tail(&whole), "{round}");
            }
        }
        assert_eq!(tail.shown(), super::output_tail(&whole));
        assert!(tail.kept.len() <= super::MAX_OUTPUT_CHARS * 8 + piece.len());
        let exact = "y".repeat(super::MAX_OUTPUT_CHARS);
        assert_eq!(super::output_tail(&exact), exact);
        assert!(
            super::output_tail(&format!("é{exact}"))
                .starts_with("… 1 earlier characters not shown\ny")
        );
    }

    #[test]
    fn a_request_too_long_to_show_says_how_much_is_missing() {
        let shown = |text: &str, max| super::Request::new(text).shown(max);
        assert_eq!(shown("ls\r\n\npwd\n", 100), "ls\n\npwd");
        // Never cut inside a character, nor inside one that is written out.
        for (text, max, kept) in [("éééééééééé", 5, "éé"), ("ab\u{200B}ééééééé", 9, "ab")]
        {
            let cut = shown(text, max);
            assert!(cut.starts_with("Too long to show whole: 8 more"), "{cut}");
            assert!(cut.ends_with(&format!("\n\n{kept}")), "{cut}");
        }

        let mut asking = call("1", CallState::Running);
        asking.ask_about(&asking.summary.clone());
        assert_eq!((asking.state, &asking.request), (CallState::Asking, &None));
        asking.ask_about(&"x".repeat(super::MAX_REQUEST_BYTES + 7));
        assert!(asking.asked().contains("7 more characters"));
        asking.request = None;
        assert_eq!(asking.asked(), asking.summary);
    }

    #[test]
    fn a_step_nobody_answered_keeps_only_its_line() {
        let mut transcript = CodeTranscript::default();
        let mut asking = call("1", CallState::Running);
        asking.ask_about("Run a\nb");
        transcript.call(&asking);
        transcript.end(None, false);
        assert!(
            transcript
                .entries
                .iter()
                .all(|entry| !matches!(entry, CodeEntry::Call(call) if call.request.is_some()))
        );
    }
}

#[cfg(test)]
#[path = "turns_times_tests.rs"]
mod times_tests;
