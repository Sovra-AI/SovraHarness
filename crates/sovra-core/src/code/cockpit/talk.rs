//! The conversation under the card, as compact rows.
//!
//! A session takes many steps between two things worth reading. A run of steps
//! that are over folds into one row, so the person reads what was said and what
//! was asked, never a console.

use std::collections::{BTreeMap, VecDeque};

use super::bands::Seat;
use crate::code::board::line_said;
use crate::code::tail::{LiveTail, StepState, TailEntry, TailKind};
use crate::{LocalZone, Timestamp};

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
/// "· 2 failed" when some did not work. One step reads in the same shape:
/// "Took 1 step · last: Ran a command (exit 0)". `last` is the last step's words
/// ([`TalkRow::Steps`]); that it is done goes without saying.
#[must_use]
pub fn steps_words(count: usize, last: &str, failed: usize) -> String {
    steps_line(&format!("Took {}", steps(count)), last, failed)
}

/// The same run as one line among every session's: "4 steps so far · last:
/// Edited tokens.css". Another session's steps are not over for good as the
/// ones above a reply are, so the line does not say they were all it took.
#[must_use]
pub fn steps_so_far(count: usize, last: &str, failed: usize) -> String {
    steps_line(&format!("{} so far", steps(count)), last, failed)
}

/// "1 step", "11 steps".
fn steps(count: usize) -> String {
    match count {
        1 => "1 step".to_owned(),
        count => format!("{count} steps"),
    }
}

fn steps_line(lead: &str, last: &str, failed: usize) -> String {
    let done = format!("{}: ", StepState::Done.label());
    let last = last.strip_prefix(&done).unwrap_or(last);
    let mut words = format!("{lead} · last: {last}");
    if failed > 0 {
        words = format!("{words} · {failed} failed");
    }
    words
}

/// One row of the conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TalkRow<'a> {
    /// A message, a reply, a note, or a step that is not over.
    Entry(&'a TailEntry),
    /// The steps that are over, one or a run of them: "Took 11 steps · last:
    /// Ran npm test".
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
        // One step reads in the same shape as several ("Took 1 step · last:
        // …"), so a finished step looks the same in every conversation.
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

/// The choice that shows every session of the project.
pub const EVERYONE: &str = "Everyone";
/// Said beside the heading while every session is shown.
pub const EVERY_SESSION: &str = "every session, in time order";
/// Said over the rows whose time was not recorded: conversations saved before
/// Sovra kept times. They are grouped by session, in each session's own order,
/// and no order between sessions is claimed for them.
pub const UNTIMED: &str = "Earlier, time not recorded";
/// The most rows of other sessions [`timeline`] gives when the page does not
/// ask for fewer; the oldest are left out first. Each tail already keeps at
/// most `MAX_TAIL_ENTRIES` entries, so the session in front is never cut here.
pub const MAX_OTHER_ROWS: usize = 200;

/// "Only #3": the choice that shows the session in front alone.
#[must_use]
pub fn only_label(seat: &Seat) -> String {
    match seat.number {
        Some(number) => format!("Only #{number}"),
        None => format!("Only {}", seat.name),
    }
}

/// "only #3 Grok · Grok 4": said beside the heading while one session is shown
/// alone, by its whole name as the heading of the session in front says it.
#[must_use]
pub fn only_words(seat: &Seat) -> String {
    format!("only {}", seat.who)
}

/// A time on the clock as the conversation writes it: "09:05", "17:40", on the
/// person's own clock (`zone`, which whoever draws hands over).
#[must_use]
pub fn clock(at: Timestamp, zone: &LocalZone) -> String {
    let local = zone.local(at);
    format!("{:02}:{:02}", local.hour, local.minute)
}

/// Another session's entry, or run of steps, in one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherRow<'a> {
    /// Whose it is: its mark, its number and the name of its work
    /// ([`Seat::tag`]). Pressing the row shows this session.
    pub seat: &'a Seat,
    /// The person wrote it to that session: "You to #5 dark-mode".
    pub from_you: bool,
    /// What was said or done, on one line.
    pub line: String,
    /// When, if that was recorded. With `None` the row shows no time.
    pub at: Option<Timestamp>,
    /// Its number among every entry of this run ([`TailEntry::seq`]): with the
    /// session's id it names the row for as long as it is shown.
    pub seq: u64,
}

/// One row of the conversation of every session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row<'a> {
    /// A row of the session in front, in full, and when it began if that was
    /// recorded.
    Own {
        row: TalkRow<'a>,
        at: Option<Timestamp>,
    },
    /// A row of another session, in one line.
    Other(OtherRow<'a>),
    /// Words over the rows that follow ([`UNTIMED`]).
    Divider(&'static str),
}

/// The conversation of every session, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timeline<'a> {
    pub rows: Vec<Row<'a>>,
    /// Rows of other sessions that were left out to keep within the limit: the
    /// oldest ones. Each is still in its own session's conversation.
    pub left_out: usize,
}

/// The session in front alone: its rows as [`fold`] gives them, each with its
/// time.
#[must_use]
pub fn only(tail: &LiveTail) -> Vec<Row<'_>> {
    placed(tail)
        .into_iter()
        .map(|(row, at, _)| Row::Own { row, at })
        .collect()
}

/// The rows of `tail` with when each began and its number: those of its first
/// entry, so a run of steps stands where it started.
fn placed(tail: &LiveTail) -> Vec<(TalkRow<'_>, Option<Timestamp>, u64)> {
    fold(tail)
        .into_iter()
        .map(|row| {
            let entry = match &row {
                TalkRow::Entry(entry) | TalkRow::WaitingAbove(entry) => Some(*entry),
                TalkRow::Steps { first, .. } => first
                    .checked_sub(tail.dropped())
                    .and_then(|index| tail.entries().nth(index)),
            };
            let (at, seq) = entry.map_or((None, 0), |entry| (entry.at, entry.seq));
            (row, at, seq)
        })
        .collect()
}

/// Every session of one project in one conversation, in time order.
///
/// `seats` are the project's sessions ([`super::seats`]) and `tails` every
/// session's live conversation; `front` is the session in front, whose rows
/// stay whole ([`Row::Own`]), while every other session's are one line each
/// ([`Row::Other`]) and a run of its steps is one line ("4 steps so far · last:
/// …").
///
/// Rows are merged by when they began, then by their number. Each session's
/// own rows always keep their order, whatever a clock did. A row with no time
/// is never given one: those that open a session's conversation come first,
/// grouped by session in seat order under [`UNTIMED`], and one that follows a
/// timed row of its session stays right after it, since only its place in its
/// own session is known.
///
/// At most `limit` rows of other sessions are given, the newest; how many older
/// ones were left out is [`Timeline::left_out`]. The session in front is never
/// cut. With one session only, the rows are exactly [`only`].
#[must_use]
pub fn timeline<'a>(
    tails: &'a BTreeMap<String, LiveTail>,
    seats: &'a [Seat],
    front: Option<&str>,
    limit: usize,
) -> Timeline<'a> {
    // Per session, in seat order: the rows with no time that open it, then the
    // rest in its own order.
    let mut untimed: Vec<Row<'a>> = Vec::new();
    let mut timed: Vec<VecDeque<Keyed<'a>>> = Vec::new();
    let mut sessions = 0;
    for seat in seats {
        let Some(tail) = tails.get(&seat.id) else {
            continue;
        };
        let own = front == Some(seat.id.as_str());
        let mut rest = VecDeque::new();
        for (row, at, seq) in placed(tail) {
            let row = if own {
                Row::Own { row, at }
            } else {
                Row::Other(other(seat, &row, at, seq))
            };
            if at.is_none() && rest.is_empty() {
                untimed.push(row);
            } else {
                rest.push_back((row, at.map(|at| (at, seq))));
            }
        }
        sessions += usize::from(!tail.is_empty());
        timed.push(rest);
    }
    // The merge: always the session whose next row began first. Ties go to the
    // earlier seat, so the order is the same on every look.
    let mut merged: Vec<Row<'a>> = Vec::new();
    loop {
        let next = timed
            .iter()
            .enumerate()
            .filter_map(|(index, rows)| Some((rows.front()?.1, index)))
            .min();
        let Some((_, index)) = next else {
            break;
        };
        let rows = &mut timed[index];
        if let Some((row, _)) = rows.pop_front() {
            merged.push(row);
        }
        // What follows it with no time is only known to follow it.
        while let Some((row, None)) = rows.front().map(|(row, key)| (row, *key)) {
            merged.push(row.clone());
            rows.pop_front();
        }
    }
    let others = |rows: &[Row<'_>]| {
        rows.iter()
            .filter(|row| matches!(row, Row::Other(_)))
            .count()
    };
    let mut left_out = (others(&untimed) + others(&merged)).saturating_sub(limit);
    let cut = left_out;
    for rows in [&mut untimed, &mut merged] {
        rows.retain(|row| {
            let leave = left_out > 0 && matches!(row, Row::Other(_));
            left_out -= usize::from(leave);
            !leave
        });
    }
    let mut rows = Vec::with_capacity(untimed.len() + merged.len() + 1);
    // One session's conversation is in its own order with or without times:
    // there is nothing the rows could be out of order with.
    if !untimed.is_empty() && sessions > 1 {
        rows.push(Row::Divider(UNTIMED));
    }
    rows.append(&mut untimed);
    rows.append(&mut merged);
    Timeline {
        rows,
        left_out: cut,
    }
}

/// A row and what it is merged by: when it began and its number. `None` for a
/// row with no time, which is only known to follow the row before it.
type Keyed<'a> = (Row<'a>, Option<(Timestamp, u64)>);

/// `row` of another session (`seat`) in one line.
fn other<'a>(seat: &'a Seat, row: &TalkRow<'_>, at: Option<Timestamp>, seq: u64) -> OtherRow<'a> {
    let (line, from_you) = match row {
        TalkRow::Entry(entry) | TalkRow::WaitingAbove(entry) => (
            one_line(&entry.words()),
            entry.kind == TailKind::Message && crate::code::board::written_by_person(&entry.text),
        ),
        TalkRow::Steps {
            count,
            last,
            failed,
            ..
        } => (steps_so_far(*count, last, *failed), false),
    };
    OtherRow {
        seat,
        from_you,
        line,
        at,
        seq,
    }
}

/// The first line of `words` that says something ([`line_said`]): never the
/// line that opens a block of code. A reply kept only by its end says so first
/// ("… "), and that mark stays before the line.
fn one_line(words: &str) -> String {
    const CUT: &str = "… ";
    let (cut, rest) = match words.strip_prefix(CUT) {
        Some(rest) => (CUT, rest),
        None => ("", words),
    };
    format!("{cut}{}", line_said(rest).unwrap_or_default())
}

#[cfg(test)]
#[path = "talk_tests.rs"]
mod tests;
