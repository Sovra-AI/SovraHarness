//! A date and a time as a person types them into a box: "tomorrow 9:00",
//! "8 Dec 9am", "2026-12-08 09:00".
//!
//! A schedule is read out of a whole sentence, and words it does not know are
//! passed over. In a box for a time the words are all there is, so each of
//! them has to be understood. Nothing is made up either: a time that was left
//! out is asked for, and is not nine in the morning.

use super::start_time::ClockTime;
use crate::schedules::{Weekday, day_of_month, month_number, weekday_name};
use crate::time_zone::{LocalTime, civil_from_days, days_from_civil};

/// Why what was typed is no date and time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MomentFault {
    NotRead,
    /// There is a day, and no time of day.
    NoTime,
    /// There is a time of day, and no day.
    NoDay,
    /// 30 February, or a year Sovra does not know.
    NoSuchDate,
}

impl MomentFault {
    /// What to do about it, for beside the box.
    pub const fn words(self) -> &'static str {
        match self {
            Self::NotRead => {
                "Write the date and the time, like \"8 Dec 9:00\", \"tomorrow 9am\" or \
                 \"2026-12-08 09:00\"."
            }
            Self::NoTime => "Add the time of day too, like \"8 Dec 9:00\".",
            Self::NoDay => "Say which day too, like \"tomorrow 9:00\".",
            Self::NoSuchDate => "That is not a date Sovra can use.",
        }
    }
}

/// Reads a time of day: "9:00", "14:30", "9", "9am", "9.30 pm", "noon".
pub fn typed_clock(text: &str) -> Option<(u8, u8)> {
    let text = text.trim().to_lowercase().replace([' ', '\u{a0}'], "");
    match text.as_str() {
        "noon" | "midday" => return Some((12, 0)),
        "midnight" => return Some((0, 0)),
        _ => {}
    }
    let half = |ending: &str| {
        text.strip_suffix(ending)
            .or_else(|| text.strip_suffix(&ending.replace('m', ".m.")))
    };
    let (digits, later) = if let Some(rest) = half("am") {
        (rest, Some(false))
    } else if let Some(rest) = half("pm") {
        (rest, Some(true))
    } else {
        (text.as_str(), None)
    };
    let (hour, minute) = digits.split_once([':', '.']).unwrap_or((digits, "0"));
    // `parse` alone would take a sign.
    let number = |part: &str| -> Option<u8> {
        let only_digits = !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
        only_digits.then(|| part.parse().ok())?
    };
    let (hour, minute) = (number(hour)?, number(minute)?);
    let hour = match later {
        None => hour,
        // Twelve is the first hour of each half of the day.
        Some(later) => {
            if !(1..=12).contains(&hour) {
                return None;
            }
            hour % 12 + if later { 12 } else { 0 }
        }
    };
    (hour <= 23 && minute <= 59).then_some((hour, minute))
}

/// Reads a date and a time of day. `now` is the time on the person's own
/// clock: "tomorrow" is the day after it, and "8 Dec" the next one there is.
///
/// # Errors
///
/// Returns what is missing or cannot be read.
pub fn typed_moment(text: &str, now: LocalTime) -> Result<ClockTime, MomentFault> {
    // As it is saved, and as a calendar gives it.
    if let Some(found) = ClockTime::parse(text.trim()) {
        return found
            .local_time()
            .map(|_| found)
            .ok_or(MomentFault::NoSuchDate);
    }
    let words = in_words(text);
    if words.is_empty() {
        return Err(MomentFault::NotRead);
    }
    // One word is the time of day. It is looked for from the end, where most
    // people write it, and first among those that can be nothing else.
    let mut places: Vec<usize> = (0..words.len()).rev().collect();
    places.sort_by_key(|at| words.get(*at).is_some_and(|word| is_day_number(word)));
    let mut fault = MomentFault::NotRead;
    for at in places {
        let Some((hour, minute)) = words.get(at).and_then(|word| typed_clock(word)) else {
            continue;
        };
        let rest: Vec<&str> = words
            .iter()
            .enumerate()
            .filter_map(|(place, word)| (place != at).then_some(word.as_str()))
            .collect();
        if rest.is_empty() {
            return Err(MomentFault::NoDay);
        }
        match day(&rest, now.days) {
            Day::Is(days) => {
                return ClockTime::from_local_time(LocalTime::new(days, hour, minute))
                    .ok_or(MomentFault::NoSuchDate);
            }
            Day::NoSuch => fault = MomentFault::NoSuchDate,
            Day::NotRead => {}
        }
    }
    let all: Vec<&str> = words.iter().map(String::as_str).collect();
    Err(match day(&all, now.days) {
        Day::Is(_) => MomentFault::NoTime,
        Day::NoSuch => MomentFault::NoSuchDate,
        Day::NotRead => fault,
    })
}

/// The words of `text` that say something, with "9 am" as one of them.
fn in_words(text: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for word in text.to_lowercase().split([' ', ',', '\t', '\u{a0}']) {
        match word {
            "" | "at" | "on" | "the" | "of" => {}
            "am" | "pm" | "a.m." | "p.m." => match words.last_mut() {
                Some(last) => last.push_str(word),
                None => words.push(word.to_owned()),
            },
            word => words.push(word.to_owned()),
        }
    }
    words
}

/// Whether `word` could as well be the day of a month.
fn is_day_number(word: &str) -> bool {
    word.bytes().all(|byte| byte.is_ascii_digit())
}

enum Day {
    Is(i64),
    /// It is written as a date, and there is none like it.
    NoSuch,
    NotRead,
}

fn day(words: &[&str], today: i64) -> Day {
    match words {
        ["today"] => Day::Is(today),
        ["tomorrow"] => Day::Is(today + 1),
        ["day", "after", "tomorrow"] => Day::Is(today + 2),
        ["next" | "this", word] | [word] if weekday_name(word).is_some() => {
            // The first one after today: "Monday" on a Monday is in a week.
            (1..=7)
                .map(|ahead| today + ahead)
                .find(|days| Some(Weekday::from_unix_days(*days)) == weekday_name(word))
                .map_or(Day::NotRead, Day::Is)
        }
        [date] => written_date(date),
        [first, second] => day_and_month(first, second)
            .map_or(Day::NotRead, |(day, month)| next_such(day, month, today)),
        [first, second, year] => match (day_and_month(first, second), full_year(year)) {
            (Some((day, month)), Some(year)) => date(year, month, day),
            (Some(_) | None, Some(_) | None) => Day::NotRead,
        },
        _ => Day::NotRead,
    }
}

/// "8 Dec" and "Dec 8" as the day and the month.
fn day_and_month(first: &str, second: &str) -> Option<(i64, i64)> {
    let pair = |day: &str, month: &str| Some((day_of_month(day)?, month_number(month)?));
    pair(first, second).or_else(|| pair(second, first))
}

fn full_year(word: &str) -> Option<i64> {
    let four = word.len() == 4 && word.bytes().all(|byte| byte.is_ascii_digit());
    four.then(|| word.parse().ok())?
}

/// "2026-12-08". Dates with "/" or "." are not read: people disagree about
/// which number is the month.
fn written_date(word: &str) -> Day {
    let parts: Vec<&str> = word.split('-').collect();
    let [year, month, day] = parts.as_slice() else {
        return Day::NotRead;
    };
    let two = |part: &str| -> Option<i64> {
        let digits =
            (1..=2).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit());
        digits.then(|| part.parse().ok())?
    };
    match (full_year(year), two(month), two(day)) {
        (Some(year), Some(month), Some(day)) => date(year, month, day),
        (Some(_) | None, Some(_) | None, Some(_) | None) => Day::NotRead,
    }
}

/// The next `day` of `month`, today included. 29 February may be years away.
fn next_such(day: i64, month: i64, today: i64) -> Day {
    let (this_year, ..) = civil_from_days(today);
    (this_year..=this_year + 8)
        .find_map(|year| match date(year, month, day) {
            Day::Is(days) if days >= today => Some(Day::Is(days)),
            Day::Is(_) | Day::NoSuch | Day::NotRead => None,
        })
        .unwrap_or(Day::NoSuch)
}

fn date(year: i64, month: i64, day: i64) -> Day {
    let days = days_from_civil(year, month, day);
    if civil_from_days(days) == (year, month, day) {
        Day::Is(days)
    } else {
        Day::NoSuch
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Saturday 26 December 2026, 16:05.
    fn now() -> LocalTime {
        ClockTime::parse("2026-12-26T16:05")
            .and_then(ClockTime::local_time)
            .unwrap()
    }

    #[test]
    fn a_time_of_day_is_read_as_people_write_it() {
        for (text, read) in [
            ("9:00", (9, 0)),
            ("09:05", (9, 5)),
            ("9", (9, 0)),
            ("0:00", (0, 0)),
            ("14.30", (14, 30)),
            ("9am", (9, 0)),
            ("9 AM", (9, 0)),
            ("9 p.m.", (21, 0)),
            ("9:30pm", (21, 30)),
            ("12am", (0, 0)),
            ("12pm", (12, 0)),
            (" noon ", (12, 0)),
            ("midnight", (0, 0)),
        ] {
            assert_eq!(typed_clock(text), Some(read), "{text:?}");
        }
        for text in [
            "", "25:00", "24:00", "9:60", "13pm", "0am", "+9", "-1", "9:", ":30", "nine",
            "9:00:00", "9h", "am",
        ] {
            assert_eq!(typed_clock(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_date_and_a_time_are_read_as_people_write_them() {
        for (text, read) in [
            ("2026-12-28 09:00", "2026-12-28T09:00"),
            ("2026-12-28T09:00", "2026-12-28T09:00"),
            ("2027-1-5 8:15", "2027-01-05T08:15"),
            ("today 17:00", "2026-12-26T17:00"),
            ("tomorrow 9:00", "2026-12-27T09:00"),
            ("Tomorrow at 9 am", "2026-12-27T09:00"),
            ("9am tomorrow", "2026-12-27T09:00"),
            ("tomorrow 9", "2026-12-27T09:00"),
            ("day after tomorrow, noon", "2026-12-28T12:00"),
            ("Monday 9:00", "2026-12-28T09:00"),
            ("next Saturday 9:00", "2027-01-02T09:00"),
            ("28 Dec 9am", "2026-12-28T09:00"),
            ("28 Dec 9", "2026-12-28T09:00"),
            ("Dec 28, 9:30pm", "2026-12-28T21:30"),
            ("the 28th of December at 9:00", "2026-12-28T09:00"),
            // It is over for this year, so the next one is meant.
            ("8 Dec 9am", "2027-12-08T09:00"),
            // The day itself is not over.
            ("26 Dec 9am", "2026-12-26T09:00"),
            ("8 December 2026 at 9:00", "2026-12-08T09:00"),
            ("29 Feb 10:00", "2028-02-29T10:00"),
        ] {
            assert_eq!(
                typed_moment(text, now()).map(ClockTime::words),
                Ok(read.to_owned()),
                "{text:?}"
            );
        }
    }

    #[test]
    fn what_is_missing_or_unknown_is_said_and_never_made_up() {
        for (text, fault) in [
            ("", MomentFault::NotRead),
            ("soon", MomentFault::NotRead),
            ("9:00", MomentFault::NoDay),
            ("noon", MomentFault::NoDay),
            ("tomorrow", MomentFault::NoTime),
            ("8 Dec", MomentFault::NoTime),
            ("Dec 8", MomentFault::NoTime),
            ("8 Dec 2026", MomentFault::NoTime),
            ("2026-12-08", MomentFault::NoTime),
            ("Monday", MomentFault::NoTime),
            ("30 Feb 9:00", MomentFault::NoSuchDate),
            ("2026-02-30 09:00", MomentFault::NoSuchDate),
            ("2026-02-30T09:00", MomentFault::NoSuchDate),
            ("1066-10-14 09:00", MomentFault::NoSuchDate),
            // Which of the two is the month?
            ("8/12/2026 9:00", MomentFault::NotRead),
            // Every word counts.
            ("tomorrow 9:00 or later", MomentFault::NotRead),
            ("not tomorrow 9:00", MomentFault::NotRead),
            ("tomorrow 9:00 10:00", MomentFault::NotRead),
            ("tomorrow 25:00", MomentFault::NotRead),
        ] {
            assert_eq!(typed_moment(text, now()), Err(fault), "{text:?}");
        }
    }

    /// What the box shows once a moment was taken is read as the same moment.
    #[test]
    fn a_moment_as_it_is_shown_is_read_back() {
        for text in ["2026-12-08T09:00", "2027-01-31T00:00", "9999-12-31T23:59"] {
            let moment = ClockTime::parse(text).unwrap();
            assert_eq!(typed_moment(&moment.said(), now()), Ok(moment), "{text}");
        }
        assert_eq!(
            ClockTime::parse("2026-12-08T09:00").unwrap().said(),
            "8 December 2026 at 9:00"
        );
    }
}
