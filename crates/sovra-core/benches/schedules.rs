//! Schedule hot paths on a full book: the idle tick the runtime runs at least
//! once a minute, the Schedules page figures, and cadence parsing.

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use sovra_core::{
    LocalZone, ScheduleBook, TimelineRange, Timestamp, WebLookups, complete_run, compute_stats,
    create_in_book, parse_cadence, snapshot_event, tick, timeline_marks,
};

const HOUR: i64 = 3_600_000;
const SCHEDULES: usize = 100;

/// Dubai: the zone the benchmarks were first measured in.
fn zone() -> LocalZone {
    LocalZone::fixed_offset(240)
}

/// 100 tasks and a full 200-run history spread over the last week.
fn full_book() -> (ScheduleBook, Timestamp) {
    let mut book = ScheduleBook::default();
    let start = Timestamp(1_800_000_000_000);
    let cadences = [
        "every hour",
        "every day at 9",
        "weekdays at 8:30",
        "Fridays at 4pm",
    ];
    for index in 0..SCHEDULES {
        create_in_book(
            &mut book,
            &format!("Task {index}"),
            cadences[index % cadences.len()],
            "Give me a short briefing",
            None,
            start,
            &zone(),
        )
        .expect("create");
    }
    let mut now = start;
    while book.runs.len() < 200 {
        now = Timestamp(now.0 + HOUR);
        let effect = tick(&mut book, now, &zone(), WebLookups::On);
        for fire in effect.fire {
            complete_run(&mut book, &fire.session_id, true, None, now);
        }
    }
    (book, now)
}

fn schedules(c: &mut Criterion) {
    let (book, now) = full_book();
    let mut group = c.benchmark_group("schedules");
    group.bench_function("idle_tick_full_book", |b| {
        b.iter_batched_ref(
            || book.clone(),
            |book| tick(book, black_box(now), &zone(), WebLookups::On),
            criterion::BatchSize::SmallInput,
        );
    });
    group.bench_function("stats_full_book", |b| {
        b.iter(|| compute_stats(black_box(&book), now, &zone()));
    });
    group.bench_function("timeline_30_days_full_book", |b| {
        b.iter(|| timeline_marks(black_box(&book), now, TimelineRange::Days30));
    });
    group.bench_function("snapshot_full_book", |b| {
        b.iter(|| snapshot_event(black_box(&book), &zone()));
    });
    group.bench_function("save_json_full_book", |b| {
        b.iter(|| serde_json::to_vec_pretty(black_box(&book)).expect("json"));
    });
    group.bench_function("parse_cadence_mix", |b| {
        b.iter(|| {
            for phrase in [
                "every day at 9 pm",
                "weekdays at 8:30",
                "tomorrow at 9",
                "every 4 hours",
                "every 30 minutes",
            ] {
                let _ = black_box(parse_cadence(black_box(phrase), now, &zone()));
            }
        });
    });
    group.finish();
}

criterion_group!(benches, schedules);
criterion_main!(benches);
