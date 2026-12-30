//! The dates in a text, each with the day it is, counted from today.
//!
//! An AI reads well and counts badly. Asked which of five tasks are due this week, the
//! one on Saturday the 2nd of January is missed, because it is in another month and
//! another year. Which day a date is, and whether that is this week, can be worked out
//! exactly. So Sovra writes it beside the date before an AI reads the text.
//!
//! Only dates that can be read in one way get a note: `2026-12-30`, `30 December 2026`
//! and `December 30, 2026`. `01/02/2027` is January in one country and February in
//! another, so it stays as it is.

use crate::Timestamp;
use crate::time_zone::{LocalZone, civil_from_days, days_from_civil, month_name};
use crate::web_search::civil_date_from_unix_days;

/// A list this long is not read better with more notes, and each one takes room.
const MOST_NOTES: usize = 400;
/// Dates outside these years are not days anybody has something to do on.
const YEARS: std::ops::RangeInclusive<i64> = 1900..=2200;

/// `text` with a note after each date, such as `2027-01-02 [Saturday, in 5 days, this
/// week]`, and whether there is any.
pub(super) fn with_days(text: &str, now: Timestamp, zone: &LocalZone) -> (String, bool) {
    let today = zone.local(now).days;
    let mut noted = String::with_capacity(text.len() + text.len() / 8);
    let mut copied = 0;
    let mut notes = 0;
    let mut at = 0;
    while at < text.len() && notes < MOST_NOTES {
        let rest = &text[at..];
        let begins = !text[..at].ends_with(joins);
        if begins && let Some((days, long)) = date_at(rest, zone) {
            let end = at + long;
            noted.push_str(&text[copied..end]);
            noted.push_str(" [");
            noted.push_str(&day_words(days, today));
            noted.push(']');
            copied = end;
            at = end;
            notes += 1;
        } else {
            at += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    noted.push_str(&text[copied..]);
    (noted, notes > 0)
}

/// "This week is Monday 2026-12-28 to Sunday 2027-01-03. …": what "this week" and "next
/// week" are, which an AI otherwise ends with the month.
pub(super) fn weeks_words(now: Timestamp, zone: &LocalZone) -> String {
    let monday = monday_of(zone.local(now).days);
    let date = |days| {
        let (year, month, day) = civil_from_days(days);
        format!("{year:04}-{month:02}-{day:02}")
    };
    format!(
        "This week is Monday {} to Sunday {}, both included. Next week is Monday {} to \
         Sunday {}.",
        date(monday),
        date(monday + 6),
        date(monday + 7),
        date(monday + 13)
    )
}

/// The Monday on or before a day. 1970-01-01 was a Thursday.
fn monday_of(days: i64) -> i64 {
    days - (days + 3).rem_euclid(7)
}

/// "Saturday, in 5 days, this week".
fn day_words(days: i64, today: i64) -> String {
    let (_, _, _, weekday) = civil_date_from_unix_days(days);
    let away = days - today;
    let when = match away {
        0 => "today".to_owned(),
        1 => "tomorrow".to_owned(),
        -1 => "yesterday".to_owned(),
        2.. => format!("in {away} days"),
        _ => format!("{} days ago", -away),
    };
    let week = match (monday_of(days) - monday_of(today)) / 7 {
        0 => ", this week",
        1 => ", next week",
        -1 => ", last week",
        _ => "",
    };
    format!("{weekday}, {when}{week}")
}

/// Whether a letter beside a date makes it a part of something else, such as a file's
/// name or a number.
fn joins(letter: char) -> bool {
    letter.is_alphanumeric() || matches!(letter, '-' | '_' | '/')
}

/// The day `text` begins with and how much of the text says it.
fn date_at(text: &str, zone: &LocalZone) -> Option<(i64, usize)> {
    let first = text.chars().next()?;
    let (days, long) = if first.is_ascii_digit() {
        numbers_only(text, zone).or_else(|| day_first(text))?
    } else if first.is_ascii_alphabetic() {
        month_first(text)?
    } else {
        return None;
    };
    (!text[long..].starts_with(joins)).then_some((days, long))
}

/// `2026-12-30`, alone or with a time after it.
fn numbers_only(text: &str, zone: &LocalZone) -> Option<(i64, usize)> {
    let date = text.get(..10)?;
    let bytes = date.as_bytes();
    if bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let days = real_day(
        number(&date[..4])?,
        number(&date[5..7])?,
        number(&date[8..])?,
    )?;
    let after = &text[10..];
    if !after.starts_with('T') {
        return Some((days, 10));
    }
    let clock = after[1..]
        .find(|letter: char| {
            !letter.is_ascii_digit() && !matches!(letter, ':' | '.' | '+' | '-' | 'Z')
        })
        .map_or(text.len(), |end| 11 + end);
    // "…." ends a sentence, not a time.
    let whole = text[..clock].trim_end_matches(['.', ':']);
    if whole.len() < 16 {
        return None;
    }
    // Late on Monday in one place is Tuesday in another, and it is the day here that
    // counts. A time with no place is the day it says.
    let here = whole
        .parse::<jiff::Timestamp>()
        .map_or(days, |at| zone.local(Timestamp(at.as_millisecond())).days);
    Some((here, whole.len()))
}

/// `30 December 2026`, `30th Dec 2026`.
fn day_first(text: &str) -> Option<(i64, usize)> {
    let mut words = Words::of(text);
    let day = words.day()?;
    let month = words.month()?;
    let year = words.year()?;
    Some((real_day(year, month, day)?, words.at))
}

/// `December 30, 2026`, `Dec 30 2026`.
fn month_first(text: &str) -> Option<(i64, usize)> {
    let mut words = Words::of(text);
    let month = words.month()?;
    let day = words.day()?;
    let year = words.year()?;
    Some((real_day(year, month, day)?, words.at))
}

/// Reads one word after another.
struct Words<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Words<'a> {
    fn of(text: &'a str) -> Self {
        Self { text, at: 0 }
    }

    /// The next letters or digits, after at most a comma or a dot and one space.
    fn next(&mut self) -> Option<&'a str> {
        let mut rest = &self.text[self.at..];
        if self.at > 0 {
            rest = rest
                .strip_prefix(", ")
                .or_else(|| rest.strip_prefix(". "))
                .or_else(|| rest.strip_prefix(' '))?;
        }
        let from = self.text.len() - rest.len();
        let long = rest
            .find(|letter: char| !letter.is_ascii_alphanumeric())
            .unwrap_or(rest.len());
        self.at = from + long;
        (long > 0).then(|| &rest[..long])
    }

    fn day(&mut self) -> Option<i64> {
        let word = self.next()?;
        let digits = ["st", "nd", "rd", "th"]
            .iter()
            .find_map(|end| word.strip_suffix(end))
            .unwrap_or(word);
        (digits.len() <= 2).then(|| number(digits)).flatten()
    }

    fn month(&mut self) -> Option<i64> {
        let word = self.next()?;
        (1..=12).find(|month| {
            let name = month_name(*month);
            word.eq_ignore_ascii_case(name)
                || word.eq_ignore_ascii_case(&name[..3])
                || (*month == 9 && word.eq_ignore_ascii_case("Sept"))
        })
    }

    fn year(&mut self) -> Option<i64> {
        let word = self.next()?;
        (word.len() == 4).then(|| number(word)).flatten()
    }
}

/// A number written with digits only. `parse` alone would also take a sign.
fn number(digits: &str) -> Option<i64> {
    digits
        .bytes()
        .all(|digit| digit.is_ascii_digit())
        .then(|| digits.parse().ok())
        .flatten()
}

fn real_day(year: i64, month: i64, day: i64) -> Option<i64> {
    let days = days_from_civil(year, month, day);
    (YEARS.contains(&year) && civil_from_days(days) == (year, month, day)).then_some(days)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Monday 28 December 2026, 5:31 in the morning, in Dubai.
    fn monday() -> (Timestamp, LocalZone) {
        let zone = LocalZone::fixed_offset(240);
        let at = zone.start_of_day(2026, 12, 28).expect("a real day");
        (Timestamp(at.0 + 5 * 3_600_000 + 31 * 60_000), zone)
    }

    fn noted(text: &str) -> String {
        let (now, zone) = monday();
        let (noted, any) = with_days(text, now, &zone);
        assert_eq!(any, noted != text, "{text}");
        noted
    }

    #[test]
    fn a_date_says_which_day_it_is_counted_from_today() {
        for (date, day) in [
            ("2026-12-28", "Monday, today, this week"),
            ("2026-12-29", "Tuesday, tomorrow, this week"),
            ("2027-01-02", "Saturday, in 5 days, this week"),
            ("2027-01-03", "Sunday, in 6 days, this week"),
            ("2027-01-04", "Monday, in 7 days, next week"),
            ("2027-01-11", "Monday, in 14 days"),
            ("2026-12-27", "Sunday, yesterday, last week"),
            ("2026-12-20", "Sunday, 8 days ago"),
            ("30 December 2026", "Wednesday, in 2 days, this week"),
            ("30th Dec 2026", "Wednesday, in 2 days, this week"),
            ("December 30, 2026", "Wednesday, in 2 days, this week"),
            ("jan 2 2027", "Saturday, in 5 days, this week"),
            ("Sept 1st, 2026", "Tuesday, 118 days ago"),
        ] {
            assert_eq!(noted(date), format!("{date} [{day}]"));
        }
    }

    #[test]
    fn a_time_counts_as_the_day_it_is_here() {
        // 22:00 in London is already the next day in Dubai.
        assert_eq!(
            noted("due 2026-12-28T22:00:00Z."),
            "due 2026-12-28T22:00:00Z [Tuesday, tomorrow, this week]."
        );
        assert_eq!(
            noted("2026-12-29T09:30:00.000+04:00"),
            "2026-12-29T09:30:00.000+04:00 [Tuesday, tomorrow, this week]"
        );
        // No place is given, so it is the day that is written.
        assert_eq!(
            noted("2026-12-28T22:00"),
            "2026-12-28T22:00 [Monday, today, this week]"
        );
    }

    #[test]
    fn the_rest_of_the_text_stays_as_it_is() {
        assert_eq!(
            noted("{\"title\":\"Größe – 5 ä\",\"due\":\"2027-01-02\"}\nand 30 December 2026, too"),
            "{\"title\":\"Größe – 5 ä\",\"due\":\"2027-01-02 [Saturday, in 5 days, this \
             week]\"}\nand 30 December 2026 [Wednesday, in 2 days, this week], too"
        );
        for untouched in [
            "",
            "no dates here",
            "01/02/2027",
            "2026-13-01 and 2026-02-30 and 31 June 2026",
            "report-2026-12-29.pdf",
            "2026-12-29-minutes",
            "id 12026-12-291",
            "30 December",
            "May 2027",
            "in 2026",
            "2026-12-29T",
            "9999-01-01",
            "+026-12-29",
            "2026-12-2ä",
            "30 December 20267",
        ] {
            assert_eq!(noted(untouched), untouched);
        }
    }

    #[test]
    fn a_very_long_list_gets_no_more_notes_than_help() {
        let text = "2026-12-29\n".repeat(MOST_NOTES + 50);
        let noted = noted(&text);
        assert_eq!(noted.matches('[').count(), MOST_NOTES);
        assert_eq!(noted.matches("2026-12-29").count(), MOST_NOTES + 50);
    }

    #[test]
    fn a_week_goes_on_into_the_next_year() {
        let (now, zone) = monday();
        let said = "This week is Monday 2026-12-28 to Sunday 2027-01-03, both included. Next \
                    week is Monday 2027-01-04 to Sunday 2027-01-10.";
        assert_eq!(weeks_words(now, &zone), said);
        let sunday = Timestamp(now.0 + 6 * 86_400_000);
        assert_eq!(weeks_words(sunday, &zone), said);
        assert!(weeks_words(Timestamp(-1), &zone).starts_with("This week is Monday 1969-12-29"));
    }
}
