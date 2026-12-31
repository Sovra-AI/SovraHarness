//! Project reminders follow the desktop clock, just like the schedules page.
use super::{ProjectError, refuse};
use crate::{LocalTime, LocalZone, Timestamp, schedules::Weekday};

const HINT: &str = "Choose a time like 14:30, tomorrow at 9am, Friday at 10 or 2027-05-14 09:00.";
const PAST: &str = "Choose a time in the future.";

/// How many days from `today` the next day of that name is. Today counts.
fn days_until(today: i64, name: &str) -> Option<i64> {
    (0..7).find(|ahead| {
        Weekday::from_unix_days(today + ahead)
            .label()
            .eq_ignore_ascii_case(name)
    })
}

/// Whether a task ends in a day that can't be told here, such as "next week" or
/// "on 3 January". Its hour alone would set a reminder for the wrong day.
fn names_another_day(before: &str) -> bool {
    const MONTHS: [&str; 12] = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    let mut last = before.split_whitespace().rev();
    let (word, earlier) = (last.next().unwrap_or(""), last.next().unwrap_or(""));
    let day = word.trim_end_matches([',', '.']);
    MONTHS.contains(&day)
        || MONTHS.contains(&earlier) && day.starts_with(|c: char| c.is_ascii_digit())
        || matches!(day, "week" | "weekend" | "month" | "year")
        || matches!(earlier, "next" | "last") && days_until(0, day).is_some()
}

fn clock(text: &str) -> Option<(u8, u8)> {
    let (clock, period) = if let Some(s) = text.strip_suffix("pm") {
        (s.trim(), Some(12))
    } else if let Some(s) = text.strip_suffix("am") {
        (s.trim(), Some(0))
    } else {
        (text, None)
    };
    let (hour, minute) = clock.split_once(':').unwrap_or((clock, "00"));
    if !(1..=2).contains(&hour.len())
        || minute.len() != 2
        || !hour
            .bytes()
            .chain(minute.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let mut h = hour.parse::<u8>().ok()?;
    let m = minute.parse::<u8>().ok()?;
    if let Some(offset) = period {
        if !(1..=12).contains(&h) {
            return None;
        }
        h = h % 12 + offset;
    }
    (h < 24 && m < 60).then_some((h, m))
}

pub fn parse_reminder(
    input: &str,
    now: Timestamp,
    zone: &LocalZone,
) -> Result<LocalTime, ProjectError> {
    let input = input.trim().to_ascii_lowercase();
    let text = ["at ", "on "]
        .iter()
        .find_map(|word| input.strip_prefix(word))
        .unwrap_or(&input);
    let today = zone.local(now).days;
    // The last part is how many days later it is meant when the time has passed.
    let (day, time, later) = if let Some(t) = text.strip_prefix("tomorrow ") {
        (today + 1, t, None)
    } else if let Some(t) = text.strip_prefix("today ") {
        (today, t, None)
    } else if text.starts_with("yesterday") {
        return refuse(PAST);
    } else if let Some((name, t)) = text.split_once(' ')
        && let Some(ahead) = days_until(today, name)
    {
        (today + ahead, t, Some(7))
    } else if let Some((date, t)) = text.split_once(' ')
        && date.contains('-')
    {
        if date.len() != 10 || !date.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
            return refuse(HINT);
        }
        let midnight = format!("{date}T00:00");
        let at = LocalTime::try_from(midnight.clone()).map_err(|_| ProjectError(HINT.into()))?;
        if String::from(at) != midnight {
            return refuse(HINT);
        }
        (at.days, t, None)
    } else {
        (today, text, Some(1))
    };
    let (hour, minute) = clock(time.trim().strip_prefix("at ").unwrap_or(time.trim()))
        .ok_or_else(|| ProjectError(HINT.into()))?;
    let mut local = LocalTime::new(day, hour, minute);
    if zone.instant(local) <= now {
        local.days += later.unwrap_or(0);
    }
    if zone.instant(local) <= now {
        return refuse(PAST);
    }
    if zone.local(zone.instant(local)) != local {
        return refuse("The clocks change at that time. Choose a different time.");
    }
    Ok(local)
}

/// Treat an ordinary phrase like “meet at reception” as part of the task.
pub fn task_with_reminder<'a>(
    title: &'a str,
    now: Timestamp,
    zone: &LocalZone,
) -> Result<(&'a str, Option<LocalTime>), ProjectError> {
    let lower = title.to_ascii_lowercase();
    for marker in [
        " tomorrow at ",
        " today at ",
        " at ",
        " tomorrow ",
        " today ",
    ] {
        if let Some((before, after)) = lower.rsplit_once(marker) {
            let date = marker.split_whitespace().next().unwrap_or("");
            let mut split = before.len();
            if marker == " at "
                && let Some((rest, day)) = before.rsplit_once(' ')
                && day.len() == 10
                && day.as_bytes().get(4) == Some(&b'-')
            {
                split = rest.len();
            } else if marker == " at " && !after.starts_with(|c: char| c.is_ascii_digit()) {
                continue;
            } else if marker == " at " && names_another_day(before) {
                return refuse(HINT);
            } else if marker == " at "
                && let Some((rest, day)) = before.rsplit_once(' ')
                && (day == "yesterday" || days_until(0, day).is_some())
            {
                split = rest.strip_suffix(" on").unwrap_or(rest).len();
            }
            if date != "at"
                && !after.starts_with(|c: char| c.is_ascii_digit())
                && !marker.ends_with("at ")
            {
                continue;
            }
            let time = lower[split..].trim().trim_end_matches(['.', '!']);
            let reminder = parse_reminder(time, now, zone)?;
            if title[..split].trim().is_empty() {
                return refuse("Write a to-do before the reminder time.");
            }
            return Ok((title[..split].trim(), Some(reminder)));
        }
    }
    Ok((title, None))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn project_times_respect_the_computers_clock_without_guessing_invalid_dates() {
        let z = LocalZone::fixed_offset(240);
        let now = Timestamp(0);
        for (input, output) in [
            ("tomorrow at 9am", "1970-01-02T09:00"),
            ("15:20", "1970-01-01T15:20"),
            ("12 am", "1970-01-02T00:00"),
            ("today at 12pm", "1970-01-01T12:00"),
            ("2028-02-29 09:00", "2028-02-29T09:00"),
            // The clock says four in the morning, on a Thursday.
            ("on Friday at 10", "1970-01-02T10:00"),
            ("Thursday at 9am", "1970-01-01T09:00"),
            ("thursday 3:00", "1970-01-08T03:00"),
            ("Wednesday 9pm", "1970-01-07T21:00"),
        ] {
            assert_eq!(
                String::from(parse_reminder(input, now, &z).unwrap()),
                output
            );
        }
        for bad in [
            "2027-02-29 12:00",
            "today at 3am",
            "25:99",
            "00:30pm",
            "tomorrow at seven",
            "2027-12-31 9:12:34",
            "yesterday at 9am",
            "next Friday at 9am",
        ] {
            assert!(parse_reminder(bad, now, &z).is_err(), "{bad}");
        }
        // A day that is not understood never becomes today or tomorrow.
        for bad in [
            "Call yesterday at 9am",
            "Call next week at 9am",
            "Call next Friday at 9am",
            "Call on 3 January at 9am",
            "Call on January 3 at 9am",
        ] {
            assert!(task_with_reminder(bad, now, &z).is_err(), "{bad}");
        }
        for input in [
            "Call tomorrow at 9am",
            "Call at 1970-01-02 09:00",
            "Call 1970-01-02 at 9 am",
            "Call on Friday at 9am",
            "Call friday at 9:00.",
        ] {
            let (title, at) = task_with_reminder(input, now, &z).unwrap();
            assert_eq!(title, "Call");
            assert_eq!(String::from(at.unwrap()), "1970-01-02T09:00");
        }
        assert_eq!(
            task_with_reminder("Meet at school", now, &z).unwrap().1,
            None
        );
    }
}
