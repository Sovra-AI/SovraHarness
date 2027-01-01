//! When each entry of a conversation first appeared: kept beside the entries
//! through everything that changes them, and never made up.

use super::{CodeEntry, CodeTranscript, MAX_ENTRIES};
use crate::Timestamp;
use proptest::prelude::*;

/// A conversation of `count` requests, each stamped with its own number as its
/// time, from 1.
fn stamped(count: usize) -> CodeTranscript {
    let mut transcript = CodeTranscript::default();
    for n in 1..=count {
        say(&mut transcript, &format!("request {n}"), Some(n));
    }
    transcript
}

/// Adds a request, at time `at` when one is given.
fn say(transcript: &mut CodeTranscript, prompt: &str, at: Option<usize>) {
    let from = transcript.cursor();
    transcript.start(prompt);
    if let Some(at) = at {
        transcript.stamp_from(from, time(at));
    }
}

fn time(at: usize) -> Timestamp {
    Timestamp(i64::try_from(at).unwrap())
}

fn times(transcript: &CodeTranscript) -> Vec<Option<i64>> {
    (0..transcript.entries.len())
        .map(|index| transcript.time(index).map(Timestamp::millis))
        .collect()
}

#[test]
fn an_entry_is_stamped_once_and_a_reply_keeps_its_first_time() {
    let mut transcript = stamped(1);
    let from = transcript.cursor();
    transcript.delta(false, "Hel");
    transcript.stamp_from(from, Timestamp(20));
    // The rest of the reply adds no entry, so nothing is stamped again.
    let from = transcript.cursor();
    transcript.delta(false, "lo");
    transcript.stamp_from(from, Timestamp(30));
    assert_eq!(times(&transcript), [Some(1), Some(20)]);
}

#[test]
fn a_conversation_nobody_stamped_keeps_no_times() {
    let mut transcript = CodeTranscript::default();
    say(&mut transcript, "one", None);
    say(&mut transcript, "two", None);
    assert_eq!(transcript.times, []);
    assert_eq!(times(&transcript), [None, None]);
    // It is saved exactly as before times were kept.
    let saved = serde_json::to_value(&transcript).unwrap();
    assert!(saved.get("times").is_none(), "{saved}");
    // An entry stamped after unstamped ones: only it has a time.
    say(&mut transcript, "three", Some(7));
    assert_eq!(times(&transcript), [None, None, Some(7)]);
}

#[test]
fn times_stay_aligned_through_keep_last() {
    let mut transcript = stamped(5);
    transcript.keep_last(2);
    assert_eq!(times(&transcript), [Some(4), Some(5)]);
    transcript.keep_last(0);
    assert_eq!(transcript.times, []);
}

#[test]
fn times_stay_aligned_through_followed_by() {
    let mut later = CodeTranscript::default();
    say(&mut later, "noted since", Some(9));
    let joined = stamped(2).followed_by(later.clone());
    assert_eq!(times(&joined), [Some(1), Some(2), Some(9)]);
    // Saved before times were kept, then noted about with a time.
    let mut old = CodeTranscript::default();
    say(&mut old, "old", None);
    assert_eq!(times(&old.clone().followed_by(later)), [None, Some(9)]);
    // And the other way round: nothing is given a time it did not have.
    assert_eq!(times(&stamped(1).followed_by(old)), [Some(1), None]);
}

#[test]
fn times_stay_aligned_through_going_back() {
    let transcript = stamped(4);
    let back = transcript.rewound(2, Vec::new()).unwrap();
    assert_eq!(times(&back), [Some(1), Some(2)]);
}

#[test]
fn times_stay_aligned_when_the_oldest_entry_expires() {
    let mut transcript = stamped(MAX_ENTRIES);
    say(&mut transcript, "one more", Some(MAX_ENTRIES + 1));
    assert_eq!(transcript.entries.len(), MAX_ENTRIES);
    assert_eq!(transcript.time(0), Some(Timestamp(2)));
    assert_eq!(
        transcript.time(MAX_ENTRIES - 1),
        Some(time(MAX_ENTRIES + 1))
    );
}

#[test]
fn a_conversation_saved_before_times_loads_without_them() {
    let mut saved = serde_json::to_value(stamped(2)).unwrap();
    assert_eq!(saved["times"], serde_json::json!([1, 2]));
    // What an older build wrote has no such field.
    saved.as_object_mut().unwrap().remove("times");
    let old: CodeTranscript = serde_json::from_value(saved).unwrap();
    assert_eq!(old.entries.len(), 2);
    assert_eq!(times(&old), [None, None]);
}

#[test]
fn times_that_do_not_fit_the_entries_are_not_read() {
    // Whatever changed the entries without their times, no entry is then said
    // to be as old as another one was.
    let mut transcript = stamped(3);
    transcript.entries.remove(0);
    assert_eq!(times(&transcript), [None, None]);
    say(&mut transcript, "after", Some(8));
    assert_eq!(times(&transcript), [None, None, Some(8)]);
}

#[derive(Debug, Clone)]
enum Change {
    Say(Option<usize>),
    Reply(Option<usize>),
    Note(Option<usize>),
    KeepLast(usize),
    GoBack(usize),
    Follow(usize),
}

fn changes() -> impl Strategy<Value = Vec<Change>> {
    let at = || proptest::option::of(1..1_000_usize);
    proptest::collection::vec(
        prop_oneof![
            at().prop_map(Change::Say),
            at().prop_map(Change::Reply),
            at().prop_map(Change::Note),
            (0..6_usize).prop_map(Change::KeepLast),
            (0..6_usize).prop_map(Change::GoBack),
            (0..3_usize).prop_map(Change::Follow),
        ],
        0..40,
    )
}

proptest! {
    #![proptest_config(ProptestConfig {
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Whatever is done to a conversation, it has one time per entry or none
    /// at all, and an entry that stays keeps the time it was given.
    #[test]
    fn times_and_entries_have_one_length(changes in changes()) {
        let mut transcript = CodeTranscript::default();
        // What each entry still kept should say, by its position for good.
        let mut expected: Vec<(usize, Option<Timestamp>)> = Vec::new();
        for change in changes {
            let from = transcript.cursor();
            let mut stamp = None;
            match change {
                Change::Say(at) => {
                    transcript.start("go");
                    stamp = at;
                }
                Change::Reply(at) => {
                    transcript.delta(false, "words");
                    stamp = at;
                }
                Change::Note(at) => {
                    transcript.push(CodeEntry::Notice { text: "note".into(), error: false });
                    stamp = at;
                }
                Change::KeepLast(keep) => transcript.keep_last(keep),
                Change::GoBack(back) => {
                    let cursor = transcript.cursor().saturating_sub(back);
                    if let Ok(rewound) = transcript.rewound(cursor, Vec::new()) {
                        transcript = rewound;
                        expected.retain(|(position, _)| *position < cursor);
                    }
                }
                Change::Follow(count) => {
                    let later = stamped(count);
                    let start = transcript.cursor();
                    transcript = transcript.followed_by(later);
                    expected.extend((0..count).map(|n| (start + n, Some(time(n + 1)))));
                }
            }
            if let Some(at) = stamp {
                transcript.stamp_from(from, time(at));
            }
            for position in from..transcript.cursor() {
                if !expected.iter().any(|(known, _)| *known == position) {
                    expected.push((position, stamp.map(time)));
                }
            }
            prop_assert!(
                transcript.times.is_empty() || transcript.times.len() == transcript.entries.len(),
                "{} times for {} entries",
                transcript.times.len(),
                transcript.entries.len()
            );
            for (position, at) in &expected {
                if let Some(index) = position.checked_sub(transcript.removed_entries)
                    && index < transcript.entries.len()
                {
                    prop_assert_eq!(transcript.time(index), *at, "entry {}", position);
                }
            }
        }
    }
}
