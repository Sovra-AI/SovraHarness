//! The time a person gave, beside the time a helper wrote.
//!
//! Asked for "every day at 3pm", an AI on the person's own computer wrote "every day at
//! 3:00" each time, which is the middle of the night. Asked for something with no time at
//! all, it made one up. What the person wrote says which it is.

use crate::workflows::{StartTime, When};

/// A time of day in someone's words, on a clock of twelve hours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Clock {
    hour: u8,
    minute: u8,
    /// Whether they said it is after noon. `None` when they did not say.
    after_noon: Option<bool>,
}

/// `when`, in the afternoon or evening when that is where `told`, the person's words, put
/// that very time, and never in the morning.
pub(super) fn as_told(when: When, told: &str) -> When {
    let When::AtATime { mut cadence } = when else {
        return when;
    };
    let (hour, minute) = match &mut cadence {
        StartTime::Daily { hour, minute }
        | StartTime::Weekdays { hour, minute }
        | StartTime::Weekly { hour, minute, .. } => (hour, *minute),
        StartTime::EveryHours { .. }
        | StartTime::EveryMinutes { .. }
        | StartTime::EveryFor { .. }
        | StartTime::Once { .. }
        | StartTime::OnceAt { .. } => return when,
    };
    let said: Vec<bool> = clocks(told)
        .into_iter()
        .filter(|clock| (clock.hour, clock.minute) == (*hour, minute))
        .filter_map(|clock| clock.after_noon)
        .collect();
    if (1..12).contains(hour) && !said.is_empty() && said.iter().all(|after_noon| *after_noon) {
        *hour += 12;
    }
    When::AtATime { cadence }
}

/// Whether `told` can say when something is to happen. A number is enough, so that only
/// words with nothing of the kind in them say no.
pub(in crate::workflow_builder) fn may_say_when(told: &str) -> bool {
    const WORDS: [&str; 34] = [
        "afternoon",
        "always",
        "automatically",
        "daily",
        "each",
        "evening",
        "evenings",
        "every",
        "everyday",
        "friday",
        "fridays",
        "hourly",
        "itself",
        "midday",
        "midnight",
        "monday",
        "mondays",
        "monthly",
        "morning",
        "mornings",
        "night",
        "nightly",
        "noon",
        "once",
        "regularly",
        "saturday",
        "schedule",
        "scheduled",
        "sunday",
        "thursday",
        "tuesday",
        "wednesday",
        "weekdays",
        "weekly",
    ];
    let told = told.to_lowercase();
    told.chars().any(char::is_numeric)
        || words(&told).any(|word| WORDS.contains(&word) || number(word).is_some())
}

fn words(told: &str) -> impl Iterator<Item = &str> {
    told.split(|letter: char| !(letter.is_alphanumeric() || matches!(letter, ':' | '.' | '\'')))
        .map(|word| word.trim_end_matches(['.', ':', '\'']))
        .filter(|word| !word.is_empty())
}

/// "nine" as 9.
fn number(word: &str) -> Option<u8> {
    const NUMBERS: [&str; 12] = [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven",
        "twelve",
    ];
    let at = NUMBERS.iter().position(|number| *number == word)?;
    u8::try_from(at + 1).ok()
}

/// Every number in `told` that can be a time of day.
fn clocks(told: &str) -> Vec<Clock> {
    let told = told.to_lowercase();
    let words: Vec<&str> = words(&told).collect();
    words
        .iter()
        .enumerate()
        .filter_map(|(at, word)| clock(word, &words[at + 1..]))
        .collect()
}

fn clock(word: &str, after: &[&str]) -> Option<Clock> {
    let half = |word: &str| match word {
        "pm" | "p.m" => Some(true),
        "am" | "a.m" => Some(false),
        _ => None,
    };
    let (digits, joined) = ["pm", "p.m", "am", "a.m"]
        .iter()
        .find_map(|end| Some((word.strip_suffix(end)?, half(end))))
        .unwrap_or((word, None));
    let (hour, minute) = match digits.split_once([':', '.']) {
        Some((hour, minute)) => (hour.parse().ok()?, minute.parse().ok()?),
        None => (number(digits).or_else(|| digits.parse().ok())?, 0),
    };
    if !(1..=12).contains(&hour) || minute > 59 {
        return None;
    }
    // "3 o'clock in the afternoon"
    let next = after
        .iter()
        .take(4)
        .find(|word| !["o'clock", "oclock", "in", "the", "at"].contains(word));
    let after_noon = joined.or_else(|| match *next? {
        "afternoon" | "evening" | "evenings" | "afternoons" => Some(true),
        "morning" | "mornings" => Some(false),
        // Nine at night is before midnight, and three is after it.
        "night" => Some(hour >= 6),
        next => half(next),
    });
    // "03:00" is how a clock of 24 hours writes the morning.
    let after_noon = after_noon.or_else(|| digits.starts_with('0').then_some(false));
    Some(Clock {
        hour,
        minute,
        after_noon,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_where_the_person_put_it() {
        for (told, written, meant) in [
            ("remind me to drink water every day at 3pm", (3, 0), 15),
            ("every day at 3 pm, say so", (3, 0), 15),
            ("every day at 3 p.m.", (3, 0), 15),
            ("at three in the afternoon", (3, 0), 15),
            ("at 9 at night", (9, 0), 21),
            ("at 3 o'clock at night", (3, 0), 3),
            ("at 7.30pm", (7, 30), 19),
            ("every monday at 9 tell me", (9, 0), 9),
            ("at 9am", (9, 0), 9),
            // Another time than the one in the call.
            ("not at 5pm but at 3", (3, 0), 3),
            // Both were said, so nobody knows which it is.
            ("at 3pm. No, at 3am", (3, 0), 3),
            ("from 3pm to 03:00", (3, 0), 3),
            ("at 3pm", (15, 0), 15),
            ("at 12 am", (12, 0), 12),
        ] {
            let (hour, minute) = written;
            let when = |hour| When::AtATime {
                cadence: StartTime::Daily { hour, minute },
            };
            assert_eq!(as_told(when(hour), told), when(meant), "{told}");
        }
        assert_eq!(as_told(When::ByHand, "at 3pm"), When::ByHand);
    }

    #[test]
    fn words_that_say_nothing_of_a_time_are_known() {
        for told in [
            "create a workflow that writes hello in the chat",
            "ask me what I had for lunch and save it as a note",
        ] {
            assert!(!may_say_when(told), "{told}");
        }
        for told in [
            "every morning say hello",
            "say hello at nine",
            "um 9 Uhr",
            "daily",
        ] {
            assert!(may_say_when(told), "{told}");
        }
    }
}
