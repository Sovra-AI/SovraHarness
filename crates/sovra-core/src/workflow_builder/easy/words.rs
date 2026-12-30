//! The texts of the easy form: earlier results in braces, a length of time
//! and a start time in a few words. Each is read here, and written here.

use serde_json::Value as Json;

use crate::Timestamp;
use crate::schedules::parse_cadence;
use crate::time_zone::LocalZone;
use crate::workflows::{Part, Reference, StartDay, StartTime, Template, When, in_quotes};

// ---------------------------------------------------------------------------
// Earlier results in a text
// ---------------------------------------------------------------------------

/// Reads `text`: `{list.count}` is what an earlier step gave back, `{{` is a
/// plain brace, and everything else is as it stands. `named` says which result
/// a pair of braces names, or why it names none.
///
/// Only what a model writes in a call is read here. What a step reads while a
/// workflow runs goes into a text whole and is never looked at for braces.
pub(super) fn pieces(
    text: &str,
    named: &dyn Fn(&str) -> Result<Reference, String>,
) -> Result<Template, String> {
    let mut parts: Vec<Part> = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('{') {
        plain.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let doubled = rest.strip_prefix('{');
        let (inside, after) = match doubled {
            // Two on each side, as other tools write it, around something
            // that is there. Anything else after two is a plain brace.
            Some(inner) => match inner.split_once("}}") {
                Some((inside, after)) if named(inside.trim()).is_ok() => (inside, after),
                Some(_) | None => {
                    plain.push('{');
                    rest = inner;
                    continue;
                }
            },
            None => rest
                .split_once('}')
                .ok_or("has a \"{\" that is never closed. Write {{ for a plain brace.")?,
        };
        let from = named(inside.trim())?;
        if !plain.is_empty() {
            parts.push(Part::Text(std::mem::take(&mut plain)));
        }
        parts.push(Part::From(from));
        rest = after;
    }
    plain.push_str(rest);
    if !plain.is_empty() || parts.is_empty() {
        parts.push(Part::Text(plain));
    }
    Ok(Template(parts))
}

/// A result as a text names it, without the braces.
pub(super) fn name_of(from: &Reference) -> String {
    std::iter::once(from.step.as_str())
        .chain(from.field.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(".")
}

/// `text` as [`pieces`] reads it back.
pub(super) fn plain(text: &str) -> String {
    text.replace('{', "{{")
}

/// `template` as [`pieces`] reads it back.
pub(super) fn braced(template: &Template) -> String {
    template
        .0
        .iter()
        .map(|part| match part {
            Part::Text(text) => plain(text),
            Part::From(from) => format!("{{{}}}", name_of(from)),
        })
        .collect()
}

// ---------------------------------------------------------------------------
// A length of time
// ---------------------------------------------------------------------------

const UNITS: [(u64, &str, &[&str]); 6] = [
    (604_800_000, "week", &["w", "wk", "wks"]),
    (86_400_000, "day", &["d"]),
    (3_600_000, "hour", &["h", "hr", "hrs"]),
    (60_000, "minute", &["m", "min", "mins"]),
    (1_000, "second", &["s", "sec", "secs"]),
    (1, "millisecond", &["ms"]),
];

/// Reads "5 minutes", "1 hour and 30 minutes" or "90 s". `None` for anything
/// else, and for a number with no unit.
pub(super) fn length(text: &str) -> Option<u64> {
    let mut words: Vec<String> = Vec::new();
    let mut digits = false;
    for letter in text.trim().chars() {
        let digit = letter.is_ascii_digit();
        if letter.is_whitespace() || letter == ',' {
            words.push(String::new());
            continue;
        }
        // "5m" is two words.
        if words.is_empty() || digit != digits {
            words.push(String::new());
        }
        digits = digit;
        if let Some(word) = words.last_mut() {
            word.extend(letter.to_lowercase());
        }
    }
    words.retain(|word| !word.is_empty() && word != "and");
    let (pairs, []) = words.as_chunks::<2>() else {
        return None;
    };
    if pairs.is_empty() {
        return None;
    }
    let mut sum = 0u64;
    for [count, unit] in pairs {
        let count: u64 = match count.as_str() {
            "a" | "an" | "one" => 1,
            digits => digits.parse().ok()?,
        };
        let unit = unit.as_str();
        let (size, ..) = UNITS.iter().find(|(_, name, short)| {
            unit == *name || unit.strip_suffix('s') == Some(name) || short.contains(&unit)
        })?;
        sum = sum.checked_add(count.checked_mul(*size)?)?;
    }
    Some(sum)
}

/// `ms` as [`length`] reads it back, to the last millisecond.
pub(super) fn length_words(ms: u64) -> String {
    let mut left = ms;
    let mut said = Vec::new();
    for (size, name, _) in &UNITS[1..] {
        let count = left / size;
        left %= size;
        if count > 0 {
            said.push(format!(
                "{count} {name}{}",
                if count == 1 { "" } else { "s" }
            ));
        }
    }
    if said.is_empty() {
        "0 seconds".to_owned()
    } else {
        said.join(" ")
    }
}

// ---------------------------------------------------------------------------
// What starts a workflow
// ---------------------------------------------------------------------------

pub(super) const BY_HAND: &str = "by hand";
/// How a start is written, for a call that wrote it another way.
pub(super) const STARTS_LIKE: &str = "Write it like \"every weekday at 9:00\", \"every Monday at \
     17:30\", \"every 2 hours\" or \"by hand\".";

/// Reads what starts a workflow: "by hand", the words Schedules read, or the
/// form Sovra saves.
pub(super) fn start(value: &Json, now: Timestamp, zone: &LocalZone) -> Result<When, String> {
    let Json::String(text) = value else {
        return serde_json::from_value(value.clone())
            .map_err(|_| format!("is not a time to start at. {STARTS_LIKE}"));
    };
    let text = text.trim().to_lowercase();
    let words = text.trim_end_matches('.');
    let by_hand = [
        BY_HAND,
        "by_hand",
        "manual",
        "manually",
        "on demand",
        "when i press run",
    ];
    if by_hand.contains(&words) {
        return Ok(When::ByHand);
    }
    let not_read = || {
        format!(
            "is {}, which Sovra cannot read. {STARTS_LIKE}",
            in_quotes(words)
        )
    };
    let words = in_digits(words)
        .filter(|words| !words.is_empty())
        .ok_or_else(not_read)?;
    let cadence = parse_cadence(&words, now, zone)
        .ok()
        .and_then(StartTime::from_cadence)
        .filter(|cadence| says_the_time(&words, *cadence))
        .ok_or_else(not_read)?;
    Ok(When::AtATime { cadence })
}

/// Whether the time of day in `cadence` is one that `words` give. Schedules
/// start at nine when they find no time in what a person typed, who then reads
/// that and can change it. Here nobody would.
fn says_the_time(words: &str, cadence: StartTime) -> bool {
    let (hour, minute) = match cadence {
        StartTime::Daily { hour, minute }
        | StartTime::Weekdays { hour, minute }
        | StartTime::Weekly { hour, minute, .. } => (hour, minute),
        StartTime::EveryHours { .. }
        | StartTime::EveryMinutes { .. }
        | StartTime::EveryFor { .. }
        | StartTime::Once { .. }
        | StartTime::OnceAt { .. } => return true,
    };
    if words.contains("noon") || words.contains("midday") {
        return (hour, minute) == (12, 0);
    }
    if words.contains("midnight") {
        return (hour, minute) == (0, 0);
    }
    let digits = words.split(|letter: char| !letter.is_ascii_digit());
    let mut numbers = digits
        .filter(|digits| !digits.is_empty())
        .map(str::parse::<u8>);
    let said = numbers.next().and_then(Result::ok);
    let minutes = numbers.next().unwrap_or(Ok(0)).ok();
    said.is_some_and(|said| said < 25 && said % 12 == hour % 12) && minutes == Some(minute)
}

/// "at nine" as "at 9". `None` when a number is left in words: Schedules would
/// pass over it and start the workflow at another time.
fn in_digits(words: &str) -> Option<String> {
    const NUMBERS: [&str; 13] = [
        "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
        "eleven", "twelve",
    ];
    let mut before = "";
    let mut said = Vec::new();
    for word in words.split_whitespace() {
        let number = NUMBERS.iter().position(|number| *number == word);
        let written = match number {
            Some(number) if matches!(before, "at" | "every") => number.to_string(),
            Some(_) => return None,
            None if matches!(word, "half" | "quarter" | "past") => return None,
            None => word.to_owned(),
        };
        before = word;
        said.push(written);
    }
    Some(said.join(" "))
}

/// What starts a workflow in words [`start`] reads back, when there are such
/// words.
pub(super) fn start_words(when: When) -> Option<String> {
    let at = |hour: u8, minute: u8| format!("at {hour}:{minute:02}");
    let cadence = match when {
        When::ByHand => return Some(BY_HAND.to_owned()),
        When::AtATime { cadence } => cadence,
    };
    Some(match cadence {
        StartTime::Daily { hour, minute } => format!("every day {}", at(hour, minute)),
        StartTime::Weekdays { hour, minute } => format!("every weekday {}", at(hour, minute)),
        StartTime::Weekly {
            weekday,
            hour,
            minute,
        } => {
            let day = match weekday {
                StartDay::Monday => "Monday",
                StartDay::Tuesday => "Tuesday",
                StartDay::Wednesday => "Wednesday",
                StartDay::Thursday => "Thursday",
                StartDay::Friday => "Friday",
                StartDay::Saturday => "Saturday",
                StartDay::Sunday => "Sunday",
            };
            format!("every {day} {}", at(hour, minute))
        }
        StartTime::EveryHours { hours } => format!("every {hours} hours"),
        StartTime::EveryMinutes { minutes } => format!("every {minutes} minutes"),
        StartTime::EveryFor { .. } | StartTime::Once { .. } | StartTime::OnceAt { .. } => {
            return None;
        }
    })
}
