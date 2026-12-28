//! What one look at a workflow and one change of it cost, for a small, an
//! ordinary and the largest workflow Sovra takes: reading it, naming it by its
//! hash, checking it, its sentences, its card, what a screen shows, one edit,
//! and the page a phone is sent.
//!
//! The app is developed with this repository's own crates not optimised, and
//! that is what a person on `cargo xtask dev` feels. For those numbers run it
//! with `cargo bench -p sovra-core --bench workflows --profile dev`. It counts
//! the time the processor worked on it and not what the clock says, so a busy
//! computer does not change the numbers much.

use std::collections::BTreeMap;
use std::hint::black_box;
use std::time::Duration;

use cpu_time::ThreadTime;
use criterion::measurement::{Measurement, ValueFormatter, WallTime};
use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use sovra_core::artifacts::{
    Artifact, ArtifactDraft, ArtifactKind, ArtifactSource, ArtifactVersion,
};
use sovra_core::mcp::{McpService, parse_tool_list};
use sovra_core::remote_control::workflow_pages::{self as pages, RunsBeside, RunsNow};
use sovra_core::workflow_desk::{
    Decision, DeskRecord, Proposer, ViewParts, WorkflowView, decide, saved_text, view,
};
use sovra_core::workflows::{
    ActionCatalogue, ActionName, Comparison, Definition, DoStep, Edit, IfStep, Input, Part,
    Reference, Step, StepId, Template, Value, WorkflowId, builtin_actions, can_do_card, check,
    sentences, with_connected,
};
use sovra_core::{LocalZone, Timestamp};

/// What this thread worked, whatever else the computer is busy with.
struct CpuTime;

impl Measurement for CpuTime {
    type Intermediate = ThreadTime;
    type Value = Duration;

    fn start(&self) -> ThreadTime {
        ThreadTime::now()
    }

    fn end(&self, start: ThreadTime) -> Duration {
        start.elapsed()
    }

    fn add(&self, one: &Duration, other: &Duration) -> Duration {
        *one + *other
    }

    fn zero(&self) -> Duration {
        Duration::ZERO
    }

    fn to_f64(&self, value: &Duration) -> f64 {
        WallTime.to_f64(value)
    }

    fn formatter(&self) -> &dyn ValueFormatter {
        static AS_TIME: WallTime = WallTime;
        AS_TIME.formatter()
    }
}

/// How many steps the three workflows have. 200 is the most a workflow may.
const SIZES: [usize; 3] = [5, 50, 200];
const NOW: Timestamp = Timestamp(1_800_000_000_000);

fn text(words: &str) -> Input {
    Input::Value(Value::text(words))
}

fn act(id: String, action: &str, inputs: impl IntoIterator<Item = (&'static str, Input)>) -> Step {
    Step::Do(DoStep {
        id: StepId::new(id),
        action: ActionName::from(action),
        connection: None,
        inputs: inputs
            .into_iter()
            .map(|(name, input)| (name.to_owned(), input))
            .collect(),
    })
}

/// A workflow as people make them: files are read, their words go into notes,
/// lines and notices, copies are made, and some of it only happens when
/// something was found.
fn workflow(steps: usize) -> Definition {
    let mut definition = Definition::draft(WorkflowId::from("art-1-0"), "Morning papers");
    definition.limits.max_steps = 200;
    definition.limits.budgets.calls_per_action = 100;
    let mut left = steps;
    let mut round = 0;
    while left > 0 {
        let read = format!("read-{round}");
        let words = || {
            Input::Template(Template(vec![
                Part::Text("Today it says: ".into()),
                Part::From(Reference::new(&read, ["text"])),
            ]))
        };
        let one_round = [
            act(
                read.clone(),
                "files.read_text",
                [
                    ("file", text(&format!("paper {round}.txt"))),
                    ("folder", text("/home/sam/Documents/Papers")),
                ],
            ),
            act(format!("say-{round}"), "chat.say", [("text", words())]),
            act(
                format!("note-{round}"),
                "note.save",
                [
                    ("title", text(&format!("Paper {round}"))),
                    ("text", words()),
                ],
            ),
            act(
                format!("copy-{round}"),
                "files.copy",
                [
                    ("file", text(&format!("paper {round}.txt"))),
                    ("from", text("/home/sam/Documents/Papers")),
                    ("into", text("/home/sam/Documents/Read")),
                    ("name", text(&format!("read {round}.txt"))),
                ],
            ),
        ];
        let taken = left.min(one_round.len());
        definition.steps.extend(one_round.into_iter().take(taken));
        left -= taken;
        if left >= 2 {
            definition.steps.push(Step::If(IfStep {
                id: StepId::new(format!("if-{round}")),
                left: Reference::new(&read, ["text"]),
                test: Comparison::Contains {
                    value: text("urgent"),
                },
                then: vec![act(
                    format!("tell-{round}"),
                    "notify.show",
                    [("title", text("Urgent")), ("text", words())],
                )],
                otherwise: Vec::new(),
            }));
            left -= 2;
        }
        round += 1;
    }
    assert_eq!(definition.outline().len(), steps);
    definition
}

fn seen(
    definition: &Definition,
    record: &DeskRecord,
    versions: &[ArtifactVersion],
    catalogue: &ActionCatalogue,
) -> WorkflowView {
    view(
        &ViewParts {
            definition,
            record,
            versions,
            proposals: &[],
            can_undo: true,
            can_redo: false,
            created_at: NOW,
            updated_at: NOW,
            now: NOW,
        },
        catalogue,
        &LocalZone::fixed_offset(240),
    )
}

/// A step's words are changed: the edit a person makes most often.
fn set_a_field() -> Vec<Edit> {
    vec![Edit::SetInput {
        step: StepId::from("say-0"),
        input: "text".into(),
        give: text("Good morning"),
    }]
}

/// Five connected apps that can do forty things each, all of them let into workflows.
fn five_apps() -> Vec<McpService> {
    (0..5)
        .map(|app| {
            let tools: Vec<serde_json::Value> = (0..40)
                .map(|at| {
                    serde_json::json!({
                        "name": format!("look-up-{at}"),
                        "description": "Finds pages by the words in them.",
                        "annotations": { "readOnlyHint": at % 2 == 0 },
                        "inputSchema": { "type": "object", "required": ["query"],
                            "properties": {
                                "query": { "type": "string", "description": "What to find" },
                                "page_size": { "type": "integer" },
                                "sort": { "type": "string", "enum": ["newest", "oldest"] } } },
                    })
                })
                .collect();
            let mut service = McpService {
                id: format!("svc-{app}"),
                name: format!("App {app}"),
                address: format!("https://app{app}.example.com/mcp"),
                tools: parse_tool_list(&serde_json::json!({ "tools": tools })),
                ..McpService::default()
            };
            service.let_workflows(true, true);
            service
        })
        .collect()
}

fn workflows(c: &mut Criterion<CpuTime>) {
    let catalogue = builtin_actions();
    let zone = LocalZone::fixed_offset(240);
    let mut group = c.benchmark_group("workflows");
    group
        .sample_size(10)
        .warm_up_time(Duration::from_millis(200))
        .measurement_time(Duration::from_millis(800));
    group.bench_function("actions", |b| b.iter(builtin_actions));
    // Worked out once each time what an app can do changes, and never on a frame.
    let apps = five_apps();
    group.bench_function("actions_with_five_apps", |b| {
        b.iter(|| with_connected(builtin_actions(), black_box(&apps)));
    });
    for steps in SIZES {
        let definition = workflow(steps);
        let report = check(&definition, &catalogue);
        assert_eq!(report.errors().count(), 0, "{:?}", report.findings);
        let saved = saved_text(&definition).expect("it is written down");
        let id = |name: &str| BenchmarkId::new(name, steps);
        group.bench_function(id("read"), |b| {
            b.iter(|| Definition::from_json(black_box(&saved)));
        });
        group.bench_function(id("write"), |b| {
            b.iter(|| saved_text(black_box(&definition)));
        });
        group.bench_function(id("hash"), |b| b.iter(|| black_box(&definition).hash()));
        group.bench_function(id("outline"), |b| {
            b.iter(|| black_box(&definition).outline().len());
        });
        group.bench_function(id("check"), |b| {
            b.iter(|| check(black_box(&definition), &catalogue));
        });
        group.bench_function(id("sentences"), |b| {
            b.iter(|| sentences(black_box(&definition), &catalogue, &zone));
        });
        group.bench_function(id("card"), |b| {
            b.iter(|| can_do_card(black_box(&definition), &catalogue, &zone));
        });
        group.bench_function(id("one_edit"), |b| {
            b.iter(|| {
                let decided = decide(
                    black_box(&definition),
                    &set_a_field(),
                    Proposer::Person,
                    false,
                    0,
                    &catalogue,
                );
                assert!(matches!(decided, Decision::Apply(_)));
                decided
            });
        });
        let record = DeskRecord::default();
        group.bench_function(id("view"), |b| {
            b.iter(|| seen(&definition, &record, &[], &catalogue));
        });
        let shown = seen(&definition, &record, &[], &catalogue);
        let beside = RunsBeside {
            next_starts: BTreeMap::new(),
            ..RunsBeside::default()
        };
        group.bench_function(id("phone_page"), |b| {
            b.iter(|| {
                pages::workflow(
                    &shown,
                    "Morning papers",
                    RunsNow::Ready(&beside),
                    &catalogue,
                    &zone,
                )
            });
        });
        // What is written for every change: the workflow with all its versions.
        for versions in [1_usize, 100] {
            let kept = Artifact {
                versions: vec![
                    ArtifactVersion {
                        content: saved.clone(),
                        saved_at: NOW,
                    };
                    versions
                ],
                ..Artifact::from_draft(
                    "art-1-0".into(),
                    ArtifactDraft {
                        title: definition.title.clone(),
                        kind: ArtifactKind::Workflow,
                        language: "json".into(),
                        content: saved.clone(),
                        source: ArtifactSource::default(),
                    },
                    NOW,
                )
            };
            group.bench_function(id(&format!("to_keep_with_{versions}_versions")), |b| {
                b.iter(|| serde_json::to_string(black_box(&kept)));
            });
        }
        let page = pages::workflow(
            &shown,
            "Morning papers",
            RunsNow::Ready(&beside),
            &catalogue,
            &zone,
        );
        group.bench_function(id("phone_view_name"), |b| {
            b.iter(|| pages::with_view(page.clone(), Some("0000000000000000")));
        });
    }
    group.finish();
}

criterion_group! {
    name = benches;
    config = Criterion::default().with_measurement(CpuTime);
    targets = workflows
}
criterion_main!(benches);
