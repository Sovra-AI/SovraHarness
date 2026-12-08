//! Offline, synthetic Code workloads. Run before and after changes with Criterion baselines.

use std::{hint::black_box, time::Duration};

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use sovra_core::{
    code::{
        CheckContext, PathPattern, PermissionMode, PermissionRule, PermissionSet, RuleEffect,
        RuleTarget, ToolAction, apply_edit, decide, parse_config,
    },
    terminal::HostOs,
};

fn code_hot_paths(c: &mut Criterion) {
    let mut group = c.benchmark_group("code_hot_paths");
    let context = CheckContext {
        mode: PermissionMode::Manual,
        sandboxed: false,
        os: HostOs::Linux,
    };
    for (name, pattern, resource) in [
        (
            "url",
            "https://docs.rs/*",
            "https://docs.rs/criterion/latest/criterion/",
        ),
        ("repeated_stars", "*a*a*a*a*a*a*a*a*b", "aaaaaaaaaaaaaaaaaa"),
    ] {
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
        group.bench_function(BenchmarkId::new("permission", name), |b| {
            b.iter(|| decide(black_box(&rules), black_box(&action), context));
        });
    }
    for (name, pattern, path) in [
        ("rust", "src/**/*.rs", "src/code/permissions.rs"),
        (
            "repeated_globstars",
            "**/**/**/**/**/**/missing",
            "a/b/c/d/e/f/g/h/i/j/k/l",
        ),
    ] {
        let pattern = PathPattern::new(pattern).expect("fixture pattern");
        group.bench_function(BenchmarkId::new("glob", name), |b| {
            b.iter(|| black_box(&pattern).matches(black_box(path)));
        });
    }
    for count in [10, 500] {
        let rules = (0..count)
            .map(|i| {
                serde_json::json!({
                    "action": "read", "resource": format!("private-{i}/*"), "effect": "deny"
                })
            })
            .collect::<Vec<_>>();
        let text = serde_json::json!({"permissions": rules}).to_string();
        group.bench_function(BenchmarkId::new("parse_config", count), |b| {
            b.iter(|| parse_config(black_box(&text)).expect("fixture config"));
        });
    }
    let text = format!(
        "{}\nunique marker\n{}",
        "line of code\n".repeat(10_000),
        "more code\n".repeat(10_000)
    );
    group.bench_function("edit_exact_230kb", |b| {
        b.iter(|| {
            apply_edit(black_box(&text), "unique marker", "updated marker", false)
                .expect("fixture edit")
        });
    });
    group.finish();
}

criterion_group! {
    name = benches;
    config = Criterion::default().sample_size(30).warm_up_time(Duration::from_secs(1)).measurement_time(Duration::from_secs(2));
    targets = code_hot_paths
}
criterion_main!(benches);
