//! Infer table profiles from observed column traits, retaining ambiguous matches.
//! Quoted fields and embedded newlines follow CSV rules. Never sort source rows in place.

use super::{Finding, FindingKind, measurement::Quantity, topology};
use crate::{
    LocalTime, LocalZone, Timestamp,
    time_zone::{civil_from_days, days_from_civil, offset_words},
};
use rust_decimal::Decimal;
use std::collections::BTreeMap;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 86_400_000;

/// When a dated cell happened. A timestamp with an offset or `Z` keeps its
/// instant. A date alone (`2026-12-07`) is that date's first moment on the
/// person's clock, and a time with no offset (`2026-12-07T09:30`) is read on
/// their clock too, so a dated row lands on its own day wherever they are.
pub(super) fn timestamp(value: &str, zone: &LocalZone) -> Option<Timestamp> {
    if let Ok(at) = OffsetDateTime::parse(value, &Rfc3339) {
        let millis = at.unix_timestamp_nanos().div_euclid(1_000_000);
        return i64::try_from(millis).ok().map(Timestamp);
    }
    if !value.is_ascii() || ![10, 16, 19].contains(&value.len()) {
        return None;
    }
    let number = |range: std::ops::Range<usize>| -> Option<i64> {
        let digits = value.get(range)?;
        digits
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| digits.parse().ok())?
    };
    let bytes = value.as_bytes();
    if bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let days = days_from_civil(year, month, day);
    if civil_from_days(days) != (year, month, day) {
        return None;
    }
    if value.len() == 10 {
        return zone.start_of_day(year, month, day);
    }
    if bytes[10] != b'T' || bytes[13] != b':' || (value.len() == 19 && bytes[16] != b':') {
        return None;
    }
    let (hour, minute) = (number(11..13)?, number(14..16)?);
    let second = if value.len() == 19 {
        number(17..19)?
    } else {
        0
    };
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let start = zone.instant(LocalTime::new(
        days,
        u8::try_from(hour).ok()?,
        u8::try_from(minute).ok()?,
    ));
    Some(Timestamp(start.0 + second * 1_000))
}

/// Whether `value` is a date or a date and time at all; where it falls does
/// not matter here.
pub(super) fn is_date(value: &str) -> bool {
    timestamp(value, &LocalZone::utc()).is_some()
}

/// The window a reading at `at` falls in, on the person's clock: its first
/// instant and the clock's offset there (minutes east of UTC).
///
/// Whole days run from local midnight to local midnight by the zone's rules,
/// so a day the clocks change is 23 or 25 hours. Shorter windows follow the
/// wall clock from local midnight, keyed by the offset too, so the hour the
/// clocks repeat is two windows. Longer, uneven windows count from 1970.
fn window_of(at: Timestamp, seconds: u32, zone: &LocalZone) -> (i64, i32) {
    let length = i64::from(seconds) * 1_000;
    if length % DAY_MS == 0 {
        let days = length / DAY_MS;
        let first = zone.local(at).days.div_euclid(days) * days;
        let start = zone.instant(LocalTime::new(first, 0, 0));
        return (start.0, zone.offset_minutes_at(start));
    }
    if length < DAY_MS {
        let offset = zone.offset_minutes_at(at);
        let local = at.0 + i64::from(offset) * MINUTE_MS;
        let of_day = local.rem_euclid(DAY_MS);
        let start = local - of_day + of_day / length * length;
        return (start - i64::from(offset) * MINUTE_MS, offset);
    }
    let start = at.0.div_euclid(length) * length;
    (start, zone.offset_minutes_at(Timestamp(start)))
}

pub(super) struct Table {
    pub header: csv::StringRecord,
    pub rows: Vec<csv::StringRecord>,
    first: u32,
    limited: bool,
}
pub(super) fn parse(text: &str) -> Option<Table> {
    let mut iter = text.lines().enumerate().peekable();
    let (header_at, first) =
        iter.find(|(_, line)| !line.trim().is_empty() && !line.trim_start().starts_with("```"))?;
    let mut rows = Vec::new();
    let header = if first.contains('|')
        && iter.peek().is_some_and(|(_, line)| {
            line.contains('-') && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
        }) {
        let split = |line: &str| {
            csv::StringRecord::from_iter(line.trim().trim_matches('|').split('|').map(str::trim))
        };
        let header = split(first);
        iter.next();
        for (at, line) in iter.take_while(|(_, line)| line.contains('|')).take(1025) {
            let mut row = split(line);
            if row.len() != header.len() {
                return None;
            }
            row.set_position(Some(csv::Position::new().set_line((at + 1) as u64).clone()));
            rows.push(row);
        }
        header
    } else {
        let delimiter = if first.contains('\t') {
            b'\t'
        } else if first.contains(',') {
            b','
        } else {
            return None;
        };
        let start = first.as_ptr().addr() - text.as_ptr().addr();
        let mut body = &text[start..];
        if header_at > 0
            && let Some((data, _)) = body.split_once("\n```")
        {
            body = data;
        }
        let mut reader = csv::ReaderBuilder::new()
            .delimiter(delimiter)
            .trim(csv::Trim::All)
            .from_reader(body.as_bytes());
        let header = reader.headers().ok()?.clone();
        for row in reader.records().take(1025) {
            let mut row = row.ok()?;
            if let Some(mut position) = row.position().cloned() {
                position.set_line(position.line() + header_at as u64);
                row.set_position(Some(position));
            }
            rows.push(row);
        }
        header
    };
    if !(2..=64).contains(&header.len()) || header.iter().any(str::is_empty) || rows.is_empty() {
        return None;
    }
    let limited = rows.len() > 1024;
    rows.truncate(1024);
    Some(Table {
        header,
        rows,
        first: u32::try_from(header_at + 1).ok()?,
        limited,
    })
}
pub(super) fn inspect(
    table: &Table,
    options: &super::AnalysisOptions,
    output: &mut Vec<Finding>,
    quantities: &mut Vec<super::MeasuredQuantity>,
    scope: super::AnalysisScope,
    zone: &LocalZone,
) {
    let window_seconds = options.window_seconds;
    let Table {
        header,
        rows,
        first,
        limited,
    } = table;
    let last = rows
        .last()
        .and_then(csv::StringRecord::position)
        .and_then(|p| u32::try_from(p.line()).ok())
        .unwrap_or(1);
    let mut add = |kind, detail: String| {
        output.push(Finding {
            kind,
            from: *first,
            to: last,
            detail,
        });
    };
    let column = |names: &[&str]| {
        header
            .iter()
            .position(|h| names.iter().any(|name| h.eq_ignore_ascii_case(name)))
    };
    let dates = column(&["date", "time", "timestamp", "event_time", "valid_at"]);
    let value = column(&["value", "reading", "measurement"]);
    let unit = column(&["unit", "units"]);
    let mut profiles = Vec::new();
    let numeric: Vec<usize> = header
        .iter()
        .enumerate()
        .filter(|(i, _)| {
            rows.iter()
                .all(|r| r[*i].parse::<f64>().is_ok_and(f64::is_finite))
        })
        .map(|(i, _)| i)
        .collect();
    if dates.is_some_and(|col| rows.iter().all(|r| is_date(&r[col]))) {
        profiles.push("dated observations");
    }
    if value
        .zip(unit)
        .is_some_and(|(v, u)| rows.iter().all(|r| Quantity::parse(&r[v], &r[u]).is_some()))
    {
        profiles.push("measured quantities");
    }
    let axes: Vec<_> = numeric
        .iter()
        .copied()
        .filter(|i| {
            let name = header[*i].to_ascii_lowercase();
            matches!(name.as_str(), "x" | "y" | "z")
                || name.strip_prefix("dim").is_some_and(|tail| {
                    !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit())
                })
        })
        .collect();
    if (2..=16).contains(&axes.len()) {
        profiles.push("coordinate samples");
    }
    let blanks: usize = rows
        .iter()
        .map(|r| r.iter().filter(|v| v.is_empty()).count())
        .sum();
    let mut matches = Vec::new();
    for rule in &options.profiles {
        if rule
            .required_columns
            .iter()
            .all(|name| column(&[name]).is_some())
            && rule
                .numeric_columns
                .iter()
                .all(|name| column(&[name]).is_some_and(|i| numeric.contains(&i)))
        {
            matches.push(rule.name.as_str());
        }
    }
    let matching_profiles = match matches.as_slice() {
        [] => String::new(),
        [name] => format!(" · profile {name}"),
        _ => format!(" · equally matching profiles: {}", matches.join(", ")),
    };
    let names = if profiles.is_empty() {
        "Table".into()
    } else {
        profiles.join(", ")
    };
    add(
        FindingKind::Profile,
        format!(
            "{names} · {} row{} and {} columns · {} with numbers · {blanks} empty cell{}{matching_profiles}{}",
            rows.len(),
            if rows.len() == 1 { "" } else { "s" },
            header.len(),
            numeric.len(),
            if blanks == 1 { "" } else { "s" },
            if *limited {
                " in the first 1,024 rows"
            } else {
                ""
            }
        ),
    );
    if (2..=16).contains(&axes.len()) {
        let points: Vec<Vec<f64>> = rows
            .iter()
            .take(topology::MAX_POINTS)
            .map(|r| axes.iter().filter_map(|i| r[*i].parse().ok()).collect())
            .collect();
        if let Ok(bars) = topology::persistence(&points) {
            let axes = axes
                .iter()
                .map(|i| &header[*i])
                .collect::<Vec<_>>()
                .join(", ");
            let separation = bars.component_deaths.last().copied().unwrap_or(0.);
            let mut detail = format!(
                "Euclidean distances on {axes}, first {} points. All components join at distance {separation:.5}. {} positive-length loops.",
                bars.points,
                bars.loops.len()
            );
            if let Some(bar) = bars.loops.first() {
                use std::fmt::Write as _;
                let _ = write!(
                    detail,
                    " Longest loop persists from {:.5} to {:.5}.",
                    bar.birth, bar.death
                );
            }
            let mut scales = vec![0., separation];
            if let Some(bar) = bars.loops.first() {
                scales.push(bar.birth + (bar.death - bar.birth) / 2.0);
                scales.push(bar.death);
            } else if let Some(&first) = bars.component_deaths.first() {
                scales.push(first);
            }
            scales.sort_by(f64::total_cmp);
            scales.dedup();
            for scale in scales {
                use std::fmt::Write as _;
                let (components, loops) = bars.at(scale);
                let _ = write!(
                    detail,
                    " At {scale:.5}: {components} components, {loops} loops."
                );
            }
            add(FindingKind::Topology, detail);
        }
    }
    let Some((v, u)) = value.zip(unit) else {
        return;
    };
    let instrument = column(&["instrument", "sensor"]);
    let calibration = column(&["calibration_date", "calibrated_at"]);
    let reference = column(&["reference", "calibration_reference"]);
    let uncertainty = column(&["uncertainty"]);
    let reference_value = column(&["reference_value", "expected_value"]);
    let reference_unit = column(&["reference_unit", "expected_unit"]);
    let tolerance = column(&["tolerance"]);
    let mut windows = BTreeMap::new();
    for row in rows {
        let Some(q) = Quantity::parse(&row[v], &row[u]) else {
            continue;
        };
        if let Some(at) = dates.and_then(|i| timestamp(&row[i], zone)) {
            let window = window_of(at, window_seconds, zone);
            let series = instrument.map_or("", |i| &row[i]);
            let entry = windows
                .entry((window, q.dimension, q.unit, series))
                .or_insert((Decimal::ZERO, 0_u32, false));
            if let Some(sum) = entry.0.checked_add(q.value) {
                entry.0 = sum;
            } else {
                entry.2 = true;
            }
            entry.1 += 1;
        }
        if output.len() < scope.limit(32) {
            let comparable = format!("{} {}", q.value.normalize(), q.unit);
            let mut parts = vec![if comparable == q.original {
                comparable
            } else {
                format!("{} (the same as {comparable})", q.original)
            }];
            for (label, col) in [
                ("measured with", instrument),
                ("calibrated", calibration),
                ("reference", reference),
            ] {
                if let Some(i) = col.filter(|&i| !row[i].is_empty()) {
                    parts.push(format!("{label} {}", &row[i]));
                }
            }
            if let Some((r, t)) = reference_value.zip(tolerance) {
                let reference_symbol = reference_unit.map_or(&row[u], |col| &row[col]);
                let checked = Quantity::parse(&row[r], reference_symbol)
                    .zip(q.uncertainty(&row[t], &row[u]))
                    .and_then(|(reference, tolerance)| {
                        q.against_reference(&reference, tolerance)
                            .map(|(delta, within)| (delta, within, tolerance))
                    });
                parts.push(checked.map_or_else(||"Reference comparison unavailable for these values or units".into(),|(delta,within,tolerance)|format!("reference {} {reference_symbol} · error {} {} · {} tolerance of ±{} {}",&row[r],delta.normalize(),q.unit,if within{"within"}else{"outside"},tolerance.normalize(),q.unit)));
            }
            if let Some(i) = uncertainty
                && !row[i].is_empty()
            {
                let delta = q.uncertainty(&row[i], &row[u]);
                parts.push(delta.map_or_else(
                    || "invalid stated uncertainty".into(),
                    |d| format!("uncertainty ±{} {}", d.normalize(), q.unit),
                ));
            }
            let line = row
                .position()
                .and_then(|p| u32::try_from(p.line()).ok())
                .unwrap_or(1);
            output.push(Finding {
                kind: FindingKind::Measurement,
                from: line,
                to: line,
                detail: parts.join(" · "),
            });
            quantities.push(super::MeasuredQuantity { quantity: q, line });
        }
    }
    for ((window, _, unit, series), (sum, count, overflow)) in windows.iter().take(scope.limit(12))
    {
        let mean = if *overflow {
            None
        } else {
            sum.checked_div(Decimal::from(*count))
        };
        if let Some(mean) = mean {
            let label = if series.is_empty() {
                String::new()
            } else {
                format!("{series} · ")
            };
            output.push(Finding {
                kind: FindingKind::Chronology,
                from: *first,
                to: last,
                detail: format!(
                    "{label}{} · {} reading{} · average {} {unit}",
                    window_phrase(*window, window_seconds, zone),
                    count,
                    if *count == 1 { "" } else { "s" },
                    mean.normalize()
                ),
            });
        }
    }
    if windows.len() > 12 {
        output.push(Finding {
            kind: FindingKind::Coverage,
            from: *first,
            to: last,
            detail: format!("Showing the earliest 12 of {} time windows.", windows.len()),
        });
    }
}
/// A time window in words, on the person's clock: "the day of 2 March 2026
/// (Dubai time)", "the hour from 01:00 on 1 November 2026 (New York time,
/// UTC-4)". Shorter windows give the offset, so the hour the clocks repeat
/// reads as two different hours; a day the clocks change says its length.
fn window_phrase((start, offset): (i64, i32), seconds: u32, zone: &LocalZone) -> String {
    // The window's own offset, which tells the two repeated hours apart.
    let clock = LocalZone::fixed_offset(offset);
    let date = clock.day_words(Timestamp(start));
    let place = zone.label(Timestamp(start));
    let length = i64::from(seconds) * 1_000;
    if length % DAY_MS == 0 {
        let days = length / DAY_MS;
        let end = zone.instant(LocalTime::new(
            clock.local(Timestamp(start)).days + days,
            0,
            0,
        ));
        let lasted = end.0 - start;
        let changed = match (lasted == length, lasted % HOUR_MS / MINUTE_MS) {
            (true, _) => String::new(),
            (false, 0) => format!("; {} hours, as the clocks changed", lasted / HOUR_MS),
            (false, minutes) => format!(
                "; {} hours {minutes} minutes, as the clocks changed",
                lasted / HOUR_MS
            ),
        };
        return if days == 1 {
            format!("the day of {date} ({place}{changed})")
        } else {
            format!("{days} days from {date} ({place}{changed})")
        };
    }
    let local = clock.local(Timestamp(start));
    let time = format!("{:02}:{:02}", local.hour, local.minute);
    let offset = offset_words(offset);
    let zone_words = if place == offset {
        place
    } else {
        format!("{place}, {offset}")
    };
    match seconds {
        3_600 => format!("the hour from {time} on {date} ({zone_words})"),
        60 => format!("the minute from {time} on {date} ({zone_words})"),
        seconds => format!("{seconds} seconds from {time} on {date} ({zone_words})"),
    }
}

#[cfg(test)]
mod tests {
    use crate::{LocalZone, knowledge_analysis::FindingKind};
    use jiff::tz::TimeZone;

    fn dubai() -> LocalZone {
        LocalZone::new(TimeZone::posix("<+04>-4").expect("rules"))
    }

    fn new_york() -> LocalZone {
        LocalZone::new(TimeZone::posix("EST5EDT,M3.2.0,M11.1.0").expect("rules"))
    }

    /// The time windows found for `readings` (one `timestamp` per row, all 1 kg).
    fn windows(readings: &[&str], window_seconds: u32, zone: &LocalZone) -> Vec<String> {
        let csv: String = std::iter::once("timestamp,value,unit\n".to_owned())
            .chain(readings.iter().map(|at| format!("{at},1,kg\n")))
            .collect();
        let options = super::super::AnalysisOptions {
            window_seconds,
            ..Default::default()
        };
        super::super::analyze(&csv, &options, zone)
            .expect("analysis")
            .findings
            .into_iter()
            .filter(|f| f.kind == FindingKind::Chronology)
            .map(|f| f.detail)
            .collect()
    }

    /// 22:00 UTC on 7 December is already the 8th in Dubai and still the 7th
    /// in New York: a reading counts on the person's own day.
    #[test]
    fn a_reading_counts_on_the_persons_own_day() {
        let at = ["2026-12-07T22:00:00Z"];
        let dubai = windows(&at, 86_400, &dubai());
        assert_eq!(dubai.len(), 1, "{dubai:?}");
        assert!(
            dubai[0].starts_with("the day of 8 December 2026"),
            "{dubai:?}"
        );
        assert!(!dubai[0].contains("(UTC)"), "{dubai:?}");
        let new_york = windows(&at, 86_400, &new_york());
        assert!(
            new_york[0].starts_with("the day of 7 December 2026"),
            "{new_york:?}"
        );
    }

    /// A date with no time is that calendar date on the person's clock, so it
    /// lands on its own day east and west of UTC; a wall-clock time with no
    /// offset is the person's too.
    #[test]
    fn a_date_without_a_time_is_the_persons_own_date() {
        for zone in [dubai(), new_york()] {
            let days = windows(&["2026-12-07", "2026-12-07T23:30"], 86_400, &zone);
            assert_eq!(days.len(), 1, "{days:?}");
            assert!(
                days[0].starts_with("the day of 7 December 2026"),
                "{days:?}"
            );
            assert!(days[0].contains("2 readings"), "{days:?}");
            let hours = windows(&["2026-12-07"], 3_600, &zone);
            assert!(
                hours[0].starts_with("the hour from 00:00 on 7 December 2026"),
                "{hours:?}"
            );
        }
        assert_eq!(
            super::timestamp("2026-12-07", &dubai()),
            Some(crate::Timestamp(1_796_587_200_000))
        );
        assert_eq!(super::timestamp("2026-02-30", &dubai()), None);
        assert_eq!(super::timestamp("2026-12-07T24:00", &dubai()), None);
    }

    /// A day runs from local midnight to the next: 23 hours when the clocks
    /// go forward, 25 when they go back.
    #[test]
    fn a_day_when_the_clocks_change_is_23_or_25_hours() {
        let spring = windows(
            &[
                "2026-03-08T00:30:00-05:00",
                "2026-03-08T23:30:00-04:00",
                "2026-03-09T00:30:00-04:00",
            ],
            86_400,
            &new_york(),
        );
        assert_eq!(spring.len(), 2, "{spring:?}");
        assert!(
            spring[0].starts_with("the day of 8 March 2026"),
            "{spring:?}"
        );
        assert!(spring[0].contains("23 hours"), "{spring:?}");
        assert!(spring[0].contains("2 readings"), "{spring:?}");
        assert!(!spring[1].contains("hours"), "{spring:?}");
        let autumn = windows(
            &["2026-11-01T00:30:00-04:00", "2026-11-01T23:30:00-05:00"],
            86_400,
            &new_york(),
        );
        assert_eq!(autumn.len(), 1, "{autumn:?}");
        assert!(autumn[0].contains("25 hours"), "{autumn:?}");
    }

    /// When the clocks go back, 01:00–02:00 happens twice. Each is its own
    /// window, told apart by its offset.
    #[test]
    fn the_repeated_hour_is_two_distinct_windows() {
        let hours = windows(
            &["2026-11-01T01:30:00-04:00", "2026-11-01T01:30:00-05:00"],
            3_600,
            &new_york(),
        );
        assert_eq!(hours.len(), 2, "{hours:?}");
        assert!(
            hours[0].starts_with("the hour from 01:00 on 1 November 2026 (UTC-4)"),
            "{hours:?}"
        );
        assert!(
            hours[1].starts_with("the hour from 01:00 on 1 November 2026 (UTC-5)"),
            "{hours:?}"
        );
    }

    /// In a half-hour zone an hour starts at the local :00, not UTC's.
    #[test]
    fn hours_and_minutes_follow_the_local_clock() {
        let kolkata = LocalZone::fixed_offset(330);
        // 10:15 and 10:45 UTC are 15:45 and 16:15 in Kolkata: two local hours.
        let hours = windows(
            &["2026-12-07T10:15:00Z", "2026-12-07T10:45:00Z"],
            3_600,
            &kolkata,
        );
        assert_eq!(hours.len(), 2, "{hours:?}");
        assert!(
            hours[0].starts_with("the hour from 15:00 on 7 December 2026 (UTC+5:30)"),
            "{hours:?}"
        );
        assert!(hours[1].starts_with("the hour from 16:00"), "{hours:?}");
        let minutes = windows(&["2026-12-07T10:15:30Z"], 60, &kolkata);
        assert!(
            minutes[0].starts_with("the minute from 15:45 on 7 December 2026"),
            "{minutes:?}"
        );
        // Late evening UTC is already tomorrow's first hour in Dubai.
        let late = windows(&["2026-12-07T22:00:00Z"], 3_600, &dubai());
        assert!(
            late[0].starts_with("the hour from 02:00 on 8 December 2026"),
            "{late:?}"
        );
    }

    #[test]
    fn known_reference_tolerances_keep_units_and_reject_incompatible_dimensions() {
        let data = "value,unit,reference_value,reference_unit,tolerance\n0.504,kg,500,g,0.005\n0.506,kg,500,g,0.005\n0.501,kg,500,m,0.005";
        let report = super::super::analyze(
            data,
            &super::super::AnalysisOptions::default(),
            &LocalZone::utc(),
        )
        .unwrap();
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.from == 2 && f.detail.contains("within tolerance of ±5 g"))
        );
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.from == 3 && f.detail.contains("outside tolerance of ±5 g"))
        );
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.from == 4 && f.detail.contains("unavailable"))
        );
    }
}
