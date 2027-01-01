//! When things were saved, in a person's own days, and how much of a long
//! message is shown before all of it is asked for.

use sovra_core::{LocalZone, Timestamp};

const A_DAY: i64 = 24 * 60 * 60 * 1000;

/// The day `stamp` falls on by the person's clock.
pub(super) fn date(stamp: Timestamp, zone: &LocalZone) -> String {
    time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(stamp.millis()) * 1_000_000)
        .map_or_else(|_| "Date unavailable".into(), |_| zone.day_words(stamp))
}

/// "today", "yesterday", "8 December", or with its year when that is another
/// one: how a person says when something was.
pub(super) fn when_words(stamp: Timestamp, now: Timestamp, zone: &LocalZone) -> String {
    let day = date(stamp, zone);
    let today = date(now, zone);
    if day == today {
        return "today".into();
    }
    if day == date(Timestamp(now.millis().saturating_sub(A_DAY)), zone) {
        return "yesterday".into();
    }
    match (day.rsplit_once(' '), today.rsplit_once(' ')) {
        (Some((short, year)), Some((_, this_year))) if year == this_year => short.to_owned(),
        _ => day,
    }
}

/// "Saved 8 December 2026 · dates shown in Dubai time": the day, and the
/// zone every date on the page is in.
pub(super) fn saved_words(stamp: Timestamp, zone: &LocalZone) -> String {
    format!(
        "Saved {} · dates shown in {}",
        date(stamp, zone),
        zone.label(stamp)
    )
}

pub(super) fn source_excerpt(content: &str) -> (String, bool) {
    match content.char_indices().nth(600) {
        Some((end, _)) => (format!("{}…", &content[..end]), true),
        None => (content.to_owned(), false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_source_previews_preserve_unicode_and_short_sources_stay_exact() {
        assert_eq!(
            source_excerpt("An exact quote."),
            ("An exact quote.".into(), false)
        );
        let content = "茶".repeat(601);
        let (excerpt, shortened) = source_excerpt(&content);
        assert!(shortened);
        assert_eq!(excerpt, format!("{}…", "茶".repeat(600)));
        assert!(!source_excerpt(&"茶".repeat(600)).1);
    }

    #[test]
    fn dates_are_readable_and_do_not_expose_epoch_numbers() {
        let utc = LocalZone::utc();
        assert_eq!(date(Timestamp(0), &utc), "1 January 1970");
        assert_eq!(date(Timestamp(-86_400_000), &utc), "31 December 1969");
        assert_eq!(date(Timestamp(i64::MAX), &utc), "Date unavailable");
        // Saved at 22:00 UTC on 7 December: the 8th in Dubai, the 7th in New York.
        let late = Timestamp(1_796_680_800_000);
        assert_eq!(date(late, &LocalZone::fixed_offset(240)), "8 December 2026");
        assert_eq!(
            date(late, &LocalZone::fixed_offset(-300)),
            "7 December 2026"
        );
    }

    #[test]
    fn a_day_is_said_as_people_say_it() {
        let dubai = LocalZone::fixed_offset(240);
        // 01:00 on 10 December 2026 in Dubai, and still the 9th in UTC.
        let now = Timestamp(1_796_850_000_000);
        assert_eq!(date(now, &dubai), "10 December 2026");
        let ago = |days: i64| when_words(Timestamp(now.millis() - days * A_DAY), now, &dubai);
        assert_eq!(ago(0), "today");
        assert_eq!(ago(1), "yesterday");
        assert_eq!(ago(2), "8 December");
        assert_eq!(ago(345), "30 December 2025");
        // Two hours earlier it was the day before there.
        assert_eq!(
            when_words(Timestamp(now.millis() - A_DAY / 12), now, &dubai),
            "yesterday"
        );
        assert_eq!(
            when_words(Timestamp(i64::MAX), now, &dubai),
            "Date unavailable"
        );
    }

    /// The dates are on the person's clock, so the page names their zone,
    /// not UTC.
    #[test]
    fn the_saved_line_names_the_zone_its_dates_are_in() {
        let late = Timestamp(1_796_680_800_000);
        assert_eq!(
            saved_words(late, &LocalZone::fixed_offset(240)),
            "Saved 8 December 2026 · dates shown in UTC+4"
        );
        assert_eq!(
            saved_words(Timestamp(0), &LocalZone::utc()),
            "Saved 1 January 1970 · dates shown in UTC"
        );
    }
}
