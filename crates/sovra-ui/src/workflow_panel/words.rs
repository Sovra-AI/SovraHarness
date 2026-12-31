//! The plain words the Workflows page and the Workflow pane say about a
//! workflow: when it ran and for how long, a kept version, and what goes when
//! it is deleted.
//!
//! Nothing here is about what a workflow does. Those words (the sentences, the
//! card, a refusal, what a change lets the workflow do) are written by
//! `sovra_core::workflows` and shown as they are. These are only the words
//! around them, kept in one place and free of any view so they are tested
//! without a window.

use std::fmt::Write as _;

pub(crate) use sovra_core::shown_words::{has_hidden, visible};
use sovra_core::workflow_desk::{Authors, KeptWhy, VersionRow};
use sovra_core::workflows::{StartedBy, Who, in_quotes, time_on_the_clock};
use sovra_core::{LocalZone, Timestamp};

/// What is gone for good when the workflow called `title` is deleted. Said
/// wherever one can be, before the last press.
pub(crate) fn what_goes(title: &str) -> String {
    format!(
        "“{title}”, all its versions and the history of its runs will be deleted. They cannot be \
         brought back."
    )
}

/// What a person need not fear for then. It stands beside [`what_goes`].
pub(crate) const WHAT_STAYS: &str =
    "The files, folders and notes its runs made stay, and so does its chat.";

/// What there is to say about how a run started: that it did so by itself, or
/// that somebody pressed **Run** elsewhere. `None` for the usual case, that the
/// person pressed it here.
pub(crate) fn started_words(
    started_by: &StartedBy,
    started_at: Option<Timestamp>,
    zone: &LocalZone,
) -> Option<String> {
    match started_by {
        StartedBy::ByHand {
            by: Who::Me, from, ..
        } if from.words().is_none() => None,
        StartedBy::ByHand { .. } => Some(started_by.words()),
        StartedBy::AtATime { due_at, .. } => Some(match started_at {
            // The time stands beside it. One that was late says so in full.
            Some(started) if started.0.div_euclid(60_000) != due_at.0.div_euclid(60_000) => {
                started_by.words_at(started, zone)
            }
            Some(_) | None => "Started by itself".to_owned(),
        }),
    }
}

/// When something ran and for how long: "20 December, 9:01, 3 minutes".
pub(crate) fn ran_words(
    started_at: Timestamp,
    ended_at: Option<Timestamp>,
    zone: &LocalZone,
    now: Timestamp,
) -> String {
    let when = when_words(zone, started_at, now);
    match ended_at {
        Some(ended) => format!("{when}, {}", took_words(started_at, ended)),
        None => when,
    }
}

/// "26 December, changed by Sovra": what a kept version is known by. Two of
/// one day have their number as well. A person counts from one.
pub(crate) fn version_title(
    row: &VersionRow,
    all: &[VersionRow],
    zone: &LocalZone,
    now: Timestamp,
) -> String {
    let day = |at| zone.near_day_words(at, now);
    let mut title = first_capital(&day(row.kept_at));
    if all
        .iter()
        .any(|other| other.version != row.version && day(other.kept_at) == day(row.kept_at))
    {
        // Writing into a string cannot fail.
        let _ = write!(title, ", version {}", u64::from(row.version) + 1);
    }
    let who = match row.proposed_by {
        Some(Authors {
            person: true,
            helper: true,
        }) => "you and Sovra",
        Some(Authors {
            person: true,
            helper: false,
        }) => "you",
        Some(Authors {
            person: false,
            helper: true,
        }) => "Sovra",
        Some(Authors {
            person: false,
            helper: false,
        })
        | None => return title,
    };
    format!("{title}, changed by {who}")
}

/// Why and when a version was kept, and on which phones it was changed. It is
/// what a person sees who looks into one.
pub(crate) fn about_version(row: &VersionRow, zone: &LocalZone) -> String {
    let mut said = vec![
        match row.why {
            Some(KeptWhy::Asked) => "You saved this version",
            Some(KeptWhy::TurnedOn) => "Saved when the workflow was put to use",
            Some(KeptWhy::BeforeRestore) => "Saved before an earlier version was brought back",
            Some(KeptWhy::BeforeHelper) => "Saved before Sovra changed it",
            None => "Saved",
        }
        .to_owned()
            + &format!(", at {}.", time_on_the_clock(row.kept_at, zone)),
    ];
    // The person's phones: they made the change there, or said yes to the
    // helper's. A phone says itself what it is called.
    let named: Vec<String> = row.phones.iter().map(|phone| in_quotes(phone)).collect();
    let on = named.join(" and ");
    let by_person = row.proposed_by.is_some_and(|by| by.person);
    match (on.is_empty(), by_person) {
        (true, _) => {}
        (false, true) => said.push(format!("Also changed from {on}.")),
        (false, false) => said.push(format!("You said yes to it from {on}.")),
    }
    said.join(" ")
}

pub(crate) fn first_capital(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + letters.as_str()
    })
}

/// A day and a time on the person's own clock: "Today, 8:05".
pub(crate) fn when_words(zone: &LocalZone, at: Timestamp, now: Timestamp) -> String {
    format!(
        "{}, {}",
        first_capital(&zone.near_day_words(at, now)),
        time_on_the_clock(at, zone)
    )
}

/// The same inside a sentence: "today at 8:05", "20 December at 8:05".
pub(crate) fn moment_words(zone: &LocalZone, at: Timestamp, now: Timestamp) -> String {
    format!(
        "{} at {}",
        zone.near_day_words(at, now),
        time_on_the_clock(at, zone)
    )
}

/// The same with the time first, for a line that may be cut at its end: "8:05 today",
/// "8:05 on 20 December".
pub(crate) fn time_first_words(zone: &LocalZone, at: Timestamp, now: Timestamp) -> String {
    let (time, day) = (time_on_the_clock(at, zone), zone.near_day_words(at, now));
    if day.starts_with(|first: char| first.is_ascii_digit()) {
        format!("{time} on {day}")
    } else {
        format!("{time} {day}")
    }
}

/// How long something took, in the two largest parts that say it: "3
/// seconds", "1 hour and 5 minutes".
pub(crate) fn took_words(from: Timestamp, to: Timestamp) -> String {
    let seconds = to.0.saturating_sub(from.0) / 1000;
    if seconds < 1 {
        return "less than a second".to_owned();
    }
    let parts = [
        (seconds / 86_400, "day"),
        (seconds / 3_600 % 24, "hour"),
        (seconds / 60 % 60, "minute"),
        (seconds % 60, "second"),
    ];
    let first = parts.iter().position(|(count, _)| *count > 0);
    let said: Vec<String> = parts
        .iter()
        .skip(first.unwrap_or(0))
        .take(2)
        .filter(|(count, _)| *count > 0)
        .map(|(count, unit)| {
            let many = if *count == 1 { "" } else { "s" };
            format!("{count} {unit}{many}")
        })
        .collect();
    said.join(" and ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::workflows::ActedFrom;

    #[test]
    fn how_long_a_run_took_is_said_in_its_two_largest_parts() {
        for (ms, said) in [
            (-5, "less than a second"),
            (999, "less than a second"),
            (1_000, "1 second"),
            (61_000, "1 minute and 1 second"),
            (120_000, "2 minutes"),
            (3_600_000 + 5 * 60_000 + 9_000, "1 hour and 5 minutes"),
            (3_605_000, "1 hour"),
            (2 * 86_400_000 + 3_600_000, "2 days and 1 hour"),
        ] {
            assert_eq!(took_words(Timestamp(100), Timestamp(100 + ms)), said);
        }
    }

    const NOW: Timestamp = Timestamp(1_798_416_000_000); // 28 December 2026, 0:00
    const HOUR: i64 = 3_600_000;

    fn ago(hours: i64) -> Timestamp {
        Timestamp(NOW.0 - hours * HOUR)
    }

    #[test]
    fn a_day_close_by_is_named_and_the_year_goes_unsaid_when_it_is_this_one() {
        let zone = LocalZone::utc();
        for (hours, said) in [
            (0, "Today, 0:00"),
            (15, "Yesterday, 9:00"),
            (24 * 8 - 9, "20 December, 9:00"),
            (24 * 365, "28 December 2025, 0:00"),
        ] {
            assert_eq!(when_words(&zone, ago(hours), NOW), said);
        }
        assert_eq!(moment_words(&zone, ago(-33), NOW), "tomorrow at 9:00");
        assert_eq!(time_first_words(&zone, ago(-33), NOW), "9:00 tomorrow");
        assert_eq!(
            moment_words(&zone, ago(-24 * 7), NOW),
            "4 January 2027 at 0:00"
        );
    }

    #[test]
    fn who_started_a_run_is_said_only_when_it_was_not_the_person_here() {
        let zone = LocalZone::utc();
        let here = StartedBy::ByHand {
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            chat: None,
        };
        assert_eq!(started_words(&here, Some(NOW), &zone), None);
        let phone = StartedBy::ByHand {
            by: Who::Me,
            from: ActedFrom::phone("Kitchen"),
            chat: None,
        };
        assert!(
            started_words(&phone, Some(NOW), &zone).is_some_and(|said| said.contains("Kitchen"))
        );
        let itself = StartedBy::AtATime {
            due_at: ago(9),
            held: None,
        };
        assert_eq!(
            started_words(&itself, Some(ago(9)), &zone).as_deref(),
            Some("Started by itself")
        );
        assert!(
            started_words(&itself, Some(ago(1)), &zone).is_some_and(|said| said.contains("due"))
        );
        assert_eq!(
            ran_words(ago(9), Some(Timestamp(ago(9).0 + 180_000)), &zone, NOW),
            "Yesterday, 15:00, 3 minutes"
        );
    }

    #[test]
    fn a_version_is_known_by_its_day_and_who_changed_it() {
        let zone = LocalZone::utc();
        let row = |version, kept_at, person, helper| VersionRow {
            version,
            kept_at,
            hash: None,
            proposed_by: Some(Authors { person, helper }),
            phones: Vec::new(),
            why: Some(KeptWhy::TurnedOn),
            widened: Vec::new(),
            in_use: true,
        };
        let mut all = [
            row(2, ago(9), true, true),
            row(1, ago(48), false, true),
            row(0, ago(50), true, false),
        ];
        let title = |all: &[VersionRow], at: usize| version_title(&all[at], all, &zone, NOW);
        assert_eq!(title(&all, 0), "Yesterday, changed by you and Sovra");
        // Kept on 26 and 25 December.
        assert_eq!(title(&all, 1), "26 December, changed by Sovra");
        assert_eq!(title(&all, 2), "25 December, changed by you");
        all[2].kept_at = ago(47);
        assert_eq!(title(&all, 1), "26 December, version 2, changed by Sovra");
        assert_eq!(title(&all, 2), "26 December, version 1, changed by you");
        all[0].proposed_by = None;
        assert_eq!(title(&all, 0), "Yesterday");
        assert_eq!(
            about_version(&all[0], &zone),
            "Saved when the workflow was put to use, at 15:00."
        );
        all[1].phones = vec!["Kitchen phone".to_owned()];
        assert_eq!(
            about_version(&all[1], &zone),
            "Saved when the workflow was put to use, at 0:00. You said yes to it from \
             \"Kitchen phone\"."
        );
    }
}
