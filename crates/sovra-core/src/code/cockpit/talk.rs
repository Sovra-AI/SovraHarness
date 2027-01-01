//! The conversation under the card, as compact rows.
//!
//! A session takes many steps between two things worth reading. A run of steps
//! that are over folds into one row, so the person reads what was said and what
//! was asked, never a console.

use crate::code::tail::{LiveTail, StepState, TailEntry, TailKind};

/// Said in place of the step or question the card is showing.
pub const WAITING_ABOVE: &str = "Waiting for your answer above";
/// Said first when older entries are no longer kept here.
pub const EARLIER: &str = "Earlier messages are in the full conversation";
/// Said under an entry that is kept only in part, on the button that does it.
pub const CLIPPED: &str = "Open the full conversation to read all of it";
/// Said while what was saved for the session is being read.
pub const LOADING: &str = "Loading the conversation…";
/// Said for a session that was told nothing and wrote nothing.
pub const NOTHING_SAID: &str = "Nothing said yet.";
/// Said before the reason when what was saved for the session could not be read.
pub const NOT_LOADED: &str = "Sovra could not load this conversation.";

/// A run of steps in one line: "Took 11 steps · last: Ran npm test", and
/// "· 2 failed" when some did not work. `last` is the last step's words
/// ([`TalkRow::Steps`]); that it is done goes without saying.
#[must_use]
pub fn steps_words(count: usize, last: &str, failed: usize) -> String {
    let done = format!("{}: ", StepState::Done.label());
    let last = last.strip_prefix(&done).unwrap_or(last);
    let mut words = format!("Took {count} steps · last: {last}");
    if failed > 0 {
        words = format!("{words} · {failed} failed");
    }
    words
}

/// One row of the conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TalkRow<'a> {
    /// A message, a reply, a note, or a step that stands alone.
    Entry(&'a TailEntry),
    /// A run of steps that are over: "Took 11 steps · last: Ran npm test".
    Steps {
        /// The first step's number among everything the tail has seen
        /// ([`LiveTail::dropped`] plus its index), so an opened fold stays open
        /// while older entries leave the tail.
        first: usize,
        count: usize,
        /// The last step, in words.
        last: String,
        /// How many of them did not work.
        failed: usize,
    },
    /// The step or question the card is showing: it is answered there, not here.
    WaitingAbove(&'a TailEntry),
}

/// The rows of `tail`, oldest first.
#[must_use]
pub fn fold(tail: &LiveTail) -> Vec<TalkRow<'_>> {
    let mut rows = Vec::new();
    // The run of finished steps that is open, and the index of its first.
    let mut run: Vec<&TailEntry> = Vec::new();
    let mut run_start = 0;
    for (index, entry) in tail.entries().enumerate() {
        let row = match entry.kind {
            // The steps that are over ([`StepState::settled`]).
            TailKind::Step(StepState::Done | StepState::Failed | StepState::NotRun) => {
                if run.is_empty() {
                    run_start = index;
                }
                run.push(entry);
                continue;
            }
            TailKind::Step(StepState::Waiting) | TailKind::Question { waiting: true } => {
                TalkRow::WaitingAbove(entry)
            }
            TailKind::Step(StepState::Running)
            | TailKind::Question { waiting: false }
            | TailKind::Message
            | TailKind::Reply
            | TailKind::Note { .. } => TalkRow::Entry(entry),
        };
        close(&mut run, tail.dropped() + run_start, &mut rows);
        rows.push(row);
    }
    close(&mut run, tail.dropped() + run_start, &mut rows);
    rows
}

/// Ends the open run of steps, whose first is number `first`, as one row.
fn close<'a>(run: &mut Vec<&'a TailEntry>, first: usize, rows: &mut Vec<TalkRow<'a>>) {
    match run.as_slice() {
        [] => {}
        // One step is said as itself: a fold of one would only hide it.
        [only] => rows.push(TalkRow::Entry(only)),
        [.., last] => rows.push(TalkRow::Steps {
            first,
            count: run.len(),
            last: last.words(),
            failed: run
                .iter()
                .filter(|entry| entry.kind == TailKind::Step(StepState::Failed))
                .count(),
        }),
    }
    run.clear();
}
