//! Project reminders follow the desktop clock, just like the schedules page.
use super::{ProjectError, refuse};
use crate::{LocalTime, LocalZone, Timestamp};

const HINT: &str = "Choose a time like 14:30, tomorrow at 9am or 2027-05-14 09:00.";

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
    let text = input.strip_prefix("at ").unwrap_or(&input);
    let today = zone.local(now).days;
    let (day, time, implicit) = if let Some(t) = text.strip_prefix("tomorrow ") {
        (today + 1, t, false)
    } else if let Some(t) = text.strip_prefix("today ") {
        (today, t, false)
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
        (at.days, t, false)
    } else {
        (today, text, true)
    };
    let (hour, minute) = clock(time.trim().strip_prefix("at ").unwrap_or(time.trim()))
        .ok_or_else(|| ProjectError(HINT.into()))?;
    let mut local = LocalTime::new(day, hour, minute);
    if zone.instant(local) <= now && implicit {
        local.days += 1;
    }
    if zone.instant(local) <= now {
        return refuse("Choose a time in the future.");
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
        ] {
            assert!(parse_reminder(bad, now, &z).is_err(), "{bad}");
        }
        for input in [
            "Call tomorrow at 9am",
            "Call at 1970-01-02 09:00",
            "Call 1970-01-02 at 9 am",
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
