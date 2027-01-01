//! The conversation under the card, as compact rows.
//!
//! A session takes many steps between two things worth reading. A run of steps
//! that are over folds into one row, so the person reads what was said and what
//! was asked, never a console.

use crate::code::tail::{LiveTail, StepState, TailEntry, TailKind};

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
