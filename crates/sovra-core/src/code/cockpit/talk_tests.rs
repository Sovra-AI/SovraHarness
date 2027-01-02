//! Every session of a project in one conversation: in time order, the session
//! in front whole, and no time or order made up for what has none.

use super::super::tests::numbered;
use super::super::{Seat, seats};
use super::*;
use crate::code::board::tests::{call, ended};
use crate::code::{CallState, CodeEntry, CodeEvent, CodeState, CodeTranscript};
use proptest::prelude::*;

/// Sessions `a`, `b`, `c`… of one project, numbered from 1.
fn desk(count: u32) -> CodeState {
    let mut state = CodeState::default();
    state.apply(&CodeEvent::Loaded {
        sessions: (1..=count)
            .zip('a'..='z')
            .map(|(number, id)| numbered(&id.to_string(), number))
            .collect(),
        sandboxed: false,
    });
    state
}

/// Folds `event` at `clock`; 0 is a clock nobody set.
fn at(state: &mut CodeState, clock: i64, event: &CodeEvent) {
    state.clock = Timestamp(clock);
    state.apply(event);
}

fn told(id: &str, prompt: &str) -> CodeEvent {
    CodeEvent::TurnStarted {
        session_id: id.into(),
        prompt: prompt.into(),
    }
}

fn says(id: &str, text: &str) -> CodeEvent {
    CodeEvent::Delta {
        session_id: id.into(),
        thinking: false,
        text: text.into(),
    }
}

/// A conversation saved before times were kept.
fn old(prompt: &str, reply: &str) -> CodeTranscript {
    CodeTranscript {
        entries: vec![
            CodeEntry::Prompt(prompt.into()),
            CodeEntry::Reply {
                text: reply.into(),
                thinking: String::new(),
            },
        ],
        ..CodeTranscript::default()
    }
}

fn seats_of(state: &CodeState) -> Vec<Seat> {
    seats(&state.board.by_number(), &[], &|_| None, None)
}

/// Each row in a few words: whose, what, and when.
fn shown(rows: &[Row<'_>]) -> Vec<String> {
    let time = |at: Option<Timestamp>| at.map_or_else(|| "-".to_owned(), |at| at.0.to_string());
    rows.iter()
        .map(|row| match row {
            Row::Own { row, at } => {
                let words = match row {
                    TalkRow::Entry(entry) => entry.words(),
                    TalkRow::Steps {
                        count,
                        last,
                        failed,
                        ..
                    } => steps_words(*count, last, *failed),
                    TalkRow::WaitingAbove(entry) => format!("above: {}", entry.words()),
                };
                format!("own | {words} | {}", time(*at))
            }
            Row::Other(other) => format!(
                "{}{} | {} | {}",
                if other.from_you { "You to " } else { "" },
                other.seat.tag(),
                other.line,
                time(other.at)
            ),
            Row::Divider(words) => format!("-- {words}"),
        })
        .collect()
}

fn everyone(state: &CodeState, front: Option<&str>) -> Vec<String> {
    let seats = seats_of(state);
    shown(&timeline(&state.tails, &seats, front, MAX_OTHER_ROWS).rows)
}

#[test]
fn timeline_orders_by_time_then_sequence() {
    let mut state = desk(3);
    at(&mut state, 1_000, &told("a", "Fix the login"));
    at(&mut state, 1_500, &told("c", "Speed up search"));
    at(&mut state, 2_000, &says("a", "Looking."));
    // The same moment in two sessions: the one folded first comes first.
    at(&mut state, 2_000, &says("c", "Profiling."));
    at(&mut state, 2_000, &told("b", "Write the docs"));
    at(&mut state, 3_000, &ended("a", None));
    assert_eq!(
        everyone(&state, Some("a")),
        [
            "own | Fix the login | 1000",
            "You to #3 Agent c | Speed up search | 1500",
            "own | Looking. | 2000",
            "#3 Agent c | Profiling. | 2000",
            "You to #2 Agent b | Write the docs | 2000",
        ]
    );
    // With no session in front every row is one line.
    assert_eq!(
        everyone(&state, None)[0],
        "You to #1 Agent a | Fix the login | 1000"
    );
}

#[test]
fn timeline_shows_other_sessions_as_one_line() {
    let mut state = desk(2);
    at(&mut state, 1_000, &told("a", "Go"));
    at(&mut state, 2_000, &told("b", "Rename the env vars"));
    for (step, clock) in ["1", "2", "3"].into_iter().zip([3_000, 4_000, 5_000]) {
        at(&mut state, clock, &call("b", step, CallState::Done, None));
    }
    at(
        &mut state,
        6_000,
        &says("b", "Renamed them all.\n\nHere is the list:\n- A\n- B"),
    );
    // What another session wrote to it is not the person's.
    at(
        &mut state,
        7_000,
        &told("b", "From Agent a: the build is red"),
    );
    let rows = everyone(&state, Some("a"));
    let last = state.tails["b"].entries().nth(3).unwrap().words();
    assert_eq!(
        rows,
        [
            "own | Go | 1000".to_owned(),
            "You to #2 Agent b | Rename the env vars | 2000".to_owned(),
            // A run of steps is one line, at the time it began.
            format!("#2 Agent b | {} | 3000", steps_so_far(3, &last, 0)),
            "#2 Agent b | Renamed them all. | 6000".to_owned(),
            "#2 Agent b | From Agent a: the build is red | 7000".to_owned(),
        ]
    );
    assert!(rows[2].contains("3 steps so far · last: "), "{}", rows[2]);
    assert!(!rows[2].contains("Done: "), "{}", rows[2]);
    // In front, the same session is whole: its steps say they were taken.
    assert!(everyone(&state, Some("b"))[2].starts_with("own | Took 3 steps · last: "));
}

/// A reply that is only a block of code is told by what is in it, never by
/// the line that opens the block.
#[test]
fn another_sessions_line_is_never_the_fence_of_a_code_block() {
    for (reply, line) in [
        (
            "```text\nOn branch main\nnothing to commit\n```",
            "On branch main",
        ),
        ("\n~~~sh\nnpm test\n~~~\nAll passed.", "npm test"),
        ("```\n\n  indented first\n```", "indented first"),
        ("Here it is:\n```text\nOn branch main\n```", "Here it is:"),
        // A block with nothing in it says nothing.
        ("```text\n```", ""),
    ] {
        let mut state = desk(2);
        at(&mut state, 1_000, &told("a", "Go"));
        at(&mut state, 2_000, &told("b", "Run git status"));
        at(&mut state, 3_000, &says("b", reply));
        let rows = everyone(&state, Some("a"));
        assert_eq!(
            rows.last().map(String::as_str),
            Some(format!("#2 Agent b | {line} | 3000").as_str()),
            "{reply:?}"
        );
    }
    // The same rule as a card's own first line and what it said last.
    assert_eq!(one_line("```text\nOn branch main\n```"), "On branch main");
    assert_eq!(
        line_said("```text\nOn branch main\n```"),
        Some("On branch main")
    );
    // A reply kept only by its end says so before the line, fence or not.
    assert_eq!(one_line("… ```text\nlast lines\n```"), "… last lines");
    assert_eq!(one_line("… and so it ends"), "… and so it ends");
}

/// One finished step reads in the same shape as several, in front and as
/// another session's line.
#[test]
fn a_single_finished_step_is_a_run_of_one() {
    let mut state = desk(2);
    at(&mut state, 1_000, &told("a", "Go"));
    at(&mut state, 2_000, &call("a", "1", CallState::Done, None));
    at(&mut state, 3_000, &says("a", "Done."));
    let front = everyone(&state, Some("a"));
    assert!(
        front[1].starts_with("own | Took 1 step · last: "),
        "{front:?}"
    );
    assert!(!front[1].contains("Done: "), "{front:?}");
    let other = everyone(&state, Some("b"));
    assert!(
        other[1].starts_with("#1 Agent a | 1 step so far · last: "),
        "{other:?}"
    );
    // A step that is not over is still said as itself.
    let mut state = desk(1);
    at(&mut state, 1_000, &told("a", "Go"));
    at(&mut state, 2_000, &call("a", "1", CallState::Running, None));
    let rows = everyone(&state, Some("a"));
    assert!(rows[1].starts_with("own | Running: "), "{rows:?}");
}

#[test]
fn untimed_rows_come_first_under_a_divider() {
    let mut state = desk(3);
    at(&mut state, 5_000, &told("a", "Fix the login"));
    // Two conversations saved before times were kept, restored later.
    for (id, clock) in [("c", 6_000), ("b", 7_000)] {
        at(
            &mut state,
            clock,
            &CodeEvent::ConversationRestored {
                session_id: id.into(),
                transcript: old(&format!("old request to {id}"), "old reply"),
            },
        );
    }
    at(&mut state, 8_000, &told("b", "And now this"));
    assert_eq!(
        everyone(&state, Some("a")),
        [
            // Grouped by session, in seat order, each in its own order: no
            // order between the two is claimed, and no time is shown.
            "-- Earlier, time not recorded",
            "You to #2 Agent b | old request to b | -",
            "#2 Agent b | old reply | -",
            "You to #3 Agent c | old request to c | -",
            "#3 Agent c | old reply | -",
            "own | Fix the login | 5000",
            "You to #2 Agent b | And now this | 8000",
        ]
    );
}

#[test]
fn an_untimed_row_after_a_timed_one_stays_behind_it() {
    let mut state = desk(2);
    at(&mut state, 1_000, &told("a", "Go"));
    at(&mut state, 2_000, &told("b", "Go too"));
    // Its time was not recorded: only that it follows b's request is known.
    at(&mut state, 0, &says("b", "On it."));
    at(&mut state, 3_000, &says("a", "Done."));
    assert_eq!(
        everyone(&state, Some("a")),
        [
            "own | Go | 1000",
            "You to #2 Agent b | Go too | 2000",
            "#2 Agent b | On it. | -",
            "own | Done. | 3000",
        ]
    );
}

#[test]
fn timeline_of_one_session_equals_its_fold() {
    let mut state = desk(1);
    at(
        &mut state,
        1_000,
        &CodeEvent::ConversationRestored {
            session_id: "a".into(),
            transcript: old("old request", "old reply"),
        },
    );
    at(&mut state, 2_000, &told("a", "Fix the login"));
    at(&mut state, 3_000, &call("a", "1", CallState::Done, None));
    at(&mut state, 4_000, &call("a", "2", CallState::Done, None));
    at(&mut state, 5_000, &call("a", "3", CallState::Asking, None));
    let seats = seats_of(&state);
    let all = timeline(&state.tails, &seats, Some("a"), MAX_OTHER_ROWS);
    // No divider: one session's rows are in their own order with or without
    // times.
    assert_eq!(all.rows, only(&state.tails["a"]));
    let rows: Vec<_> = all
        .rows
        .iter()
        .map(|row| match row {
            Row::Own { row, .. } => row.clone(),
            other => panic!("not the session's own row: {other:?}"),
        })
        .collect();
    assert_eq!(rows, fold(&state.tails["a"]));
    assert_eq!(all.left_out, 0);
    assert_eq!(
        shown(&all.rows)[2..],
        [
            "own | Fix the login | 2000".to_owned(),
            format!(
                "own | {} | 3000",
                steps_words(2, &state.tails["a"].entries().nth(4).unwrap().words(), 0)
            ),
            format!(
                "own | above: {} | 5000",
                state.tails["a"].entries().nth(5).unwrap().words()
            ),
        ]
    );
}

#[test]
fn the_oldest_rows_of_other_sessions_are_left_out_past_the_limit() {
    let mut state = desk(2);
    at(
        &mut state,
        500,
        &CodeEvent::ConversationRestored {
            session_id: "b".into(),
            transcript: old("old request", "old reply"),
        },
    );
    at(&mut state, 1_000, &told("a", "Go"));
    at(&mut state, 2_000, &told("b", "One"));
    at(&mut state, 3_000, &says("b", "Two"));
    at(&mut state, 4_000, &says("a", "Done."));
    let seats = seats_of(&state);
    let cut = timeline(&state.tails, &seats, Some("a"), 1);
    assert_eq!(cut.left_out, 3);
    assert_eq!(
        shown(&cut.rows),
        [
            // Nothing untimed is left, so nothing is said about it.
            "own | Go | 1000",
            "#2 Agent b | Two | 3000",
            "own | Done. | 4000",
        ]
    );
    // The session in front is whole even with no room for the others.
    let none = timeline(&state.tails, &seats, Some("a"), 0);
    assert_eq!(shown(&none.rows), ["own | Go | 1000", "own | Done. | 4000"]);
    assert_eq!(none.left_out, 4);
}

#[test]
fn the_clock_is_the_persons_own_and_always_four_digits() {
    let five_past_nine = Timestamp((9 * 60 + 5) * 60_000);
    assert_eq!(clock(five_past_nine, &LocalZone::utc()), "09:05");
    assert_eq!(
        clock(five_past_nine, &LocalZone::fixed_offset(4 * 60)),
        "13:05"
    );
    assert_eq!(clock(Timestamp(0), &LocalZone::fixed_offset(-30)), "23:30");
}

#[test]
fn only_is_named_by_the_number_of_the_session_in_front() {
    let mut state = desk(2);
    at(&mut state, 1_000, &told("b", "Go"));
    let seats = seats_of(&state);
    assert_eq!(only_label(&seats[1]), "Only #2");
    assert_eq!(only_words(&seats[1]), "only #2 Sovra");
    // With what it runs on known, the words are its whole name.
    let named = super::super::seats(
        &state.board.by_number(),
        &[],
        &|_| Some("Sonnet".into()),
        None,
    );
    assert_eq!(only_words(&named[1]), "only #2 Sovra · Sonnet");
    assert_eq!(only_label(&named[1]), "Only #2");
    assert_eq!(EVERYONE, "Everyone");
    assert_eq!(EVERY_SESSION, "every session, in time order");
    assert_eq!(
        shown(&only(&state.tails["b"])),
        ["own | Go | 1000".to_owned()]
    );
}

/// One thing that happens in one of three sessions.
#[derive(Debug, Clone)]
struct Happening {
    session: usize,
    kind: u8,
    /// How much later than the one before; 0 is the same moment.
    later: i64,
    /// Folded with a clock nobody set.
    untimed: bool,
}

fn happenings() -> impl Strategy<Value = Vec<Happening>> {
    proptest::collection::vec(
        (
            0..3_usize,
            0..5_u8,
            0..3_i64,
            proptest::bool::weighted(0.15),
        )
            .prop_map(|(session, kind, later, untimed)| Happening {
                session,
                kind,
                later,
                untimed,
            }),
        0..60,
    )
}

/// The state after `happenings`, some sessions restored from before times.
fn after(happenings: &[Happening], restored: &[bool]) -> CodeState {
    const IDS: [&str; 3] = ["a", "b", "c"];
    let mut state = desk(3);
    for (id, restored) in IDS.iter().zip(restored) {
        if *restored {
            state.apply(&CodeEvent::ConversationRestored {
                session_id: (*id).into(),
                transcript: old("before", "before too"),
            });
        }
    }
    let mut clock = 1_000;
    for (step, happening) in happenings.iter().enumerate() {
        clock += happening.later;
        let id = IDS[happening.session];
        let event = match happening.kind {
            0 => told(id, "Go on"),
            1 => says(id, "Some words. "),
            2 => call(id, &step.to_string(), CallState::Done, None),
            3 => call(id, &step.to_string(), CallState::Asking, None),
            _ => ended(id, None),
        };
        at(
            &mut state,
            if happening.untimed { 0 } else { clock },
            &event,
        );
    }
    state
}

proptest! {
    #![proptest_config(ProptestConfig {
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Whatever happened in whichever session: every row is there once, each
    /// session's rows keep their order, the session in front is whole, the
    /// timed rows are in time order, and the same look gives the same rows.
    #[test]
    fn timeline_is_sorted_and_loses_no_entry(
        happenings in happenings(),
        restored in proptest::collection::vec(any::<bool>(), 3),
        front in proptest::option::of(0..3_usize),
    ) {
        let state = after(&happenings, &restored);
        let seats = seats_of(&state);
        let front = front.map(|index| ["a", "b", "c"][index]);
        let all = timeline(&state.tails, &seats, front, usize::MAX);
        prop_assert_eq!(all.left_out, 0);
        prop_assert_eq!(&all, &timeline(&state.tails, &seats, front, usize::MAX));

        // The session in front: exactly its own rows, in its own order.
        let own: Vec<_> = all
            .rows
            .iter()
            .filter(|row| matches!(row, Row::Own { .. }))
            .cloned()
            .collect();
        let whole = front.and_then(|id| state.tails.get(id)).map(only).unwrap_or_default();
        prop_assert_eq!(own, whole);

        // Every other session: each of its rows once, in its own order.
        for seat in &seats {
            if front == Some(seat.id.as_str()) {
                continue;
            }
            let given: Vec<_> = all
                .rows
                .iter()
                .filter_map(|row| match row {
                    Row::Other(other) if other.seat.id == seat.id => Some((other.seq, other.at)),
                    Row::Own { .. } | Row::Other(_) | Row::Divider(_) => None,
                })
                .collect();
            let expected: Vec<_> = state
                .tails
                .get(&seat.id)
                .map(placed)
                .unwrap_or_default()
                .into_iter()
                .map(|(_, at, seq)| (seq, at))
                .collect();
            prop_assert_eq!(given, expected, "rows of {}", &seat.id);
        }

        // Rows that have a time are in time order, whoever they belong to, and
        // no row was given a time its entry does not have.
        let times: Vec<_> = all
            .rows
            .iter()
            .filter_map(|row| match row {
                Row::Own { at, .. } => *at,
                Row::Other(other) => other.at,
                Row::Divider(_) => None,
            })
            .collect();
        prop_assert!(times.windows(2).all(|pair| pair[0] <= pair[1]), "{times:?}");

        // Nothing without a time stands between two sessions' timed rows
        // unless it follows a row of its own session.
        let dividers = all.rows.iter().filter(|row| matches!(row, Row::Divider(_))).count();
        prop_assert!(dividers <= 1);
        if dividers == 1 {
            prop_assert_eq!(&all.rows[0], &Row::Divider(UNTIMED));
        }
    }

    /// Within the limit, only rows of other sessions are left out, the oldest
    /// first, and the count of what is missing is true.
    #[test]
    fn the_limit_never_cuts_the_session_in_front(
        happenings in happenings(),
        limit in 0..12_usize,
    ) {
        let state = after(&happenings, &[false, true, false]);
        let seats = seats_of(&state);
        let all = timeline(&state.tails, &seats, Some("a"), usize::MAX);
        let cut = timeline(&state.tails, &seats, Some("a"), limit);
        let others = |rows: &[Row<'_>]| -> Vec<(String, u64)> {
            rows.iter()
                .filter_map(|row| match row {
                    Row::Other(other) => Some((other.seat.id.clone(), other.seq)),
                    Row::Own { .. } | Row::Divider(_) => None,
                })
                .collect()
        };
        let (every, kept) = (others(&all.rows), others(&cut.rows));
        prop_assert!(kept.len() <= limit);
        prop_assert_eq!(cut.left_out, every.len() - kept.len());
        prop_assert_eq!(&kept[..], &every[every.len() - kept.len()..]);
        let own = |rows: &[Row<'_>]| rows.iter().filter(|row| matches!(row, Row::Own { .. })).count();
        prop_assert_eq!(own(&cut.rows), own(&all.rows));
    }
}
