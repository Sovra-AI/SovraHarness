//! CPU-time control for wall-clock noise from other builds. Audited reference
//! kernels are fixture-specific baselines, never used by the application.

use std::{hint::black_box, time::Duration};

use cpu_time::ProcessTime;
use criterion::{
    Criterion, criterion_group, criterion_main,
    measurement::{Measurement, ValueFormatter, WallTime},
};
use sovra_core::code::{
    CheckContext, PermissionMode, PermissionRule, PermissionSet, RuleEffect, RuleTarget,
    ToolAction, apply_edit, decide,
};
use sovra_core::terminal::HostOs;

struct CpuTime;

impl Measurement for CpuTime {
    type Intermediate = ProcessTime;
    type Value = Duration;
    fn start(&self) -> ProcessTime {
        ProcessTime::now()
    }
    fn end(&self, start: ProcessTime) -> Duration {
        start.elapsed()
    }
    fn add(&self, a: &Duration, b: &Duration) -> Duration {
        *a + *b
    }
    fn zero(&self) -> Duration {
        Duration::ZERO
    }
    fn to_f64(&self, value: &Duration) -> f64 {
        value.as_secs_f64() * 1e9
    }
    fn formatter(&self) -> &dyn ValueFormatter {
        static FORMAT: WallTime = WallTime;
        FORMAT.formatter()
    }
}

// This is the audited exact-match branch, including its original normalization
// and duplicate scan. The fixture is required to have one match and LF endings.
fn audited_exact_edit(content: &str, old: &str, new: &str) -> String {
    let (old, new) = if content.contains("\r\n") {
        (
            old.replace("\r\n", "\n").replace('\n', "\r\n"),
            new.replace("\r\n", "\n").replace('\n', "\r\n"),
        )
    } else {
        (old.replace("\r\n", "\n"), new.replace("\r\n", "\n"))
    };
    assert_eq!(
        content.matches(old.as_str()).count(),
        1,
        "exact-match fixture"
    );
    content.replacen(old.as_str(), &new, 1)
}

fn audited_wildcard(pattern: &str, text: &str) -> bool {
    fn walk(pattern: &[char], text: &[char]) -> bool {
        match pattern.split_first() {
            None => text.is_empty(),
            Some(('*', rest)) => (0..=text.len()).any(|skip| walk(rest, &text[skip..])),
            Some(('?', rest)) => !text.is_empty() && walk(rest, &text[1..]),
            Some((first, rest)) => text.first() == Some(first) && walk(rest, &text[1..]),
        }
    }
    walk(
        &pattern.chars().collect::<Vec<_>>(),
        &text.chars().collect::<Vec<_>>(),
    )
}

fn cpu_comparison(c: &mut Criterion<CpuTime>) {
    let mut group = c.benchmark_group("code_cpu_time");
    let content = format!(
        "{}\nunique marker\n{}",
        "line of code\n".repeat(10_000),
        "more code\n".repeat(10_000)
    );
    let old = "unique marker";
    let new = "updated marker";
    assert_eq!(
        apply_edit(&content, old, new, false).expect("fixture edit"),
        audited_exact_edit(&content, old, new)
    );
    group.bench_function("edit_audited", |b| {
        b.iter(|| audited_exact_edit(black_box(&content), black_box(old), black_box(new)));
    });
    group.bench_function("edit_current", |b| {
        b.iter(|| {
            apply_edit(black_box(&content), black_box(old), black_box(new), false)
                .expect("fixture edit")
        });
    });
    let pattern = "*a*a*a*a*a*a*a*a*b";
    let resource = "aaaaaaaaaaaaaaaaaa";
    group.bench_function("wildcard_audited", |b| {
        b.iter(|| audited_wildcard(black_box(pattern), black_box(resource)));
    });
    let rules = PermissionSet {
        rules: vec![PermissionRule {
            effect: RuleEffect::Deny,
            target: RuleTarget::Tool {
                action: "webfetch".into(),
                pattern: pattern.into(),
            },
        }],
        approvals: Vec::new(),
    };
    let action = ToolAction::Tool {
        action: "webfetch".into(),
        resource: resource.into(),
        read_only: true,
    };
    let context = CheckContext {
        mode: PermissionMode::Manual,
        sandboxed: false,
        os: HostOs::Linux,
    };
    group.bench_function("wildcard_current_with_policy", |b| {
        b.iter(|| decide(black_box(&rules), black_box(&action), context));
    });
    group.finish();
}

criterion_group! {
    name = benches;
    config = Criterion::default().with_measurement(CpuTime).sample_size(30).warm_up_time(Duration::from_secs(1)).measurement_time(Duration::from_secs(2));
    targets = cpu_comparison
}
criterion_main!(benches);
