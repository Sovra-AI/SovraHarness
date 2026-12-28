//! How long the desk takes for each thing a person does with a workflow, and
//! how many times it writes for it. Not run with the others: it needs a quiet
//! computer and says numbers instead of yes or no.
//!
//! `cargo nextest run -p sovra-runtime --test integration --run-ignored only
//! --no-capture workflow_desk_timings::`

#![expect(clippy::print_stdout, reason = "what it says is what it is run for")]

use std::path::Path;
use std::time::{Duration, Instant};

use sovra_core::artifacts::{
    Artifact, ArtifactDraft, ArtifactKind, ArtifactSource, ArtifactVersion,
};
use sovra_core::workflow_desk::{
    Authors, DeskCommand, DeskEvent, DeskRecord, KeptWhy, PersonAt, Proposer, Tried, WorkflowView,
    saved_text,
};
use sovra_core::workflow_runs::{WorkflowCommand, WorkflowEvent};
use sovra_core::workflows::{
    ActionName, Comparison, Definition, DoStep, Edit, IfStep, Input, Part, Place, Reference,
    SequenceRef, Slot, Step, StepId, Template, Value, WorkflowId,
};
use sovra_core::{Command, Event, MemoryStore, Timestamp};
use sovra_runtime::Client;

use crate::workflow_desk::{DiskStore, Events, recv, something_to_try_with, stop, wait_ready};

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

/// A workflow as people make them, the same as in the core's own benchmark.
pub(crate) fn workflow(id: &str, title: &str, steps: usize) -> Definition {
    let mut definition = Definition::draft(WorkflowId::from(id), title);
    definition.limits.max_steps = 200;
    definition.limits.budgets.calls_per_action = 100;
    let mut left = steps;
    let mut round = 0;
    while left > 0 {
        let say = format!("say-{round}");
        let one_round = [
            act(say.clone(), "chat.say", [("text", text("Good morning"))]),
            act(
                format!("note-{round}"),
                "note.save",
                [
                    ("title", text(&format!("Paper {round}"))),
                    (
                        "text",
                        text("A few lines about what was in the paper this morning."),
                    ),
                ],
            ),
        ];
        let taken = left.min(one_round.len());
        definition.steps.extend(one_round.into_iter().take(taken));
        left -= taken;
        if left >= 2 {
            let note = format!("note-{round}");
            definition.steps.push(Step::If(IfStep {
                id: StepId::new(format!("if-{round}")),
                left: Reference::new(&note, ["note"]),
                test: Comparison::Contains {
                    value: text("urgent"),
                },
                then: vec![act(
                    format!("tell-{round}"),
                    "notify.show",
                    [
                        ("title", text("Urgent")),
                        (
                            "text",
                            Input::Template(Template(vec![
                                Part::Text("Look at ".into()),
                                Part::From(Reference::new(&note, ["note"])),
                            ])),
                        ),
                    ],
                )],
                otherwise: Vec::new(),
            }));
            left -= 2;
        }
        round += 1;
    }
    definition
}

/// Puts `count` workflows on the disk, each with `versions` kept ones, tried
/// and on, as the desk itself would have left them.
pub(crate) fn seed(store: &DiskStore, count: usize, steps: usize, versions: usize) {
    let at = Timestamp(1_700_000_000_000);
    futures::executor::block_on(async {
        for index in 0..count {
            let id = format!("art-{}-{index}", at.0);
            let made = workflow(&id, &format!("Papers {index}"), steps);
            let content = saved_text(&made).expect("written");
            let mut artifact = Artifact::from_draft(
                id.clone(),
                ArtifactDraft {
                    title: made.title.clone(),
                    kind: ArtifactKind::Workflow,
                    language: "json".into(),
                    content: content.clone(),
                    source: ArtifactSource::default(),
                },
                at,
            );
            let mut record = DeskRecord::default();
            for version in 0..versions {
                let mut old = made.clone();
                if version + 1 < versions {
                    old.description = format!("As it was the {version}. time");
                }
                artifact.versions.push(ArtifactVersion {
                    content: saved_text(&old).expect("written"),
                    saved_at: at,
                });
                record.note_version(
                    u32::try_from(version).expect("few"),
                    at,
                    old.hash(),
                    Vec::new(),
                    KeptWhy::TurnedOn,
                );
            }
            record.since_version = Authors::default();
            record.note_try(Tried::new(made.hash(), at, true, None));
            if versions > 0 {
                record.turn_on(
                    made.hash(),
                    u32::try_from(versions - 1).expect("few"),
                    PersonAt::ThisComputer,
                    at,
                );
            }
            record.revision = 1;
            store.save_artifact(&artifact).await.expect("saved");
            let row = record.row(&made.id).expect("a row");
            store.save_record(&row, 0).await.expect("saved");
        }
    });
}

pub(crate) fn started_on(store: &std::sync::Arc<DiskStore>) -> (Client, Events) {
    let store = std::sync::Arc::clone(store);
    let memory: sovra_runtime::MemoryFactory = Box::new(move || {
        let store = std::sync::Arc::clone(&store);
        Box::pin(async move { Ok(store as std::sync::Arc<dyn MemoryStore>) })
    });
    let client = sovra_runtime::start_with_services(
        "9.9.9",
        sovra_core::AgentConfig::default(),
        sovra_runtime::RuntimeServices {
            memory: Some(memory),
            workflows: Some(something_to_try_with()),
            ..sovra_runtime::RuntimeServices::default()
        },
    )
    .expect("runtime starts");
    let events = client.events();
    (client, events)
}

/// The next answer of the desk. That a try ended is news and no answer.
fn next(events: &Events) -> DeskEvent {
    loop {
        match recv(events) {
            Event::WorkflowDesk(DeskEvent::Tried { .. }) => {}
            Event::WorkflowDesk(event) => return event,
            _ => {}
        }
    }
}

/// The time from the press to the answer, and the answer.
fn timed(client: &Client, events: &Events, command: DeskCommand) -> (Duration, DeskEvent) {
    while events.try_recv().is_ok() {}
    let began = Instant::now();
    client
        .send(Command::WorkflowDesk(command))
        .expect("the runtime takes it");
    let event = next(events);
    (began.elapsed(), event)
}

fn view_of(event: DeskEvent) -> Box<WorkflowView> {
    match event {
        DeskEvent::Opened { view }
        | DeskEvent::Changed { view, .. }
        | DeskEvent::TurnedOn { view }
        | DeskEvent::PutToUse { view }
        | DeskEvent::TurnedOff { view } => view,
        other => panic!("a workflow: {other:?}"),
    }
}

/// The quickest and the middle one. On a busy computer the quickest says more
/// about the work itself.
fn milliseconds(mut times: Vec<Duration>) -> String {
    times.sort();
    let of = |time: Duration| time.as_secs_f64() * 1_000.0;
    format!(
        "{:>8.2} ms at best {:>8.2} ms in the middle",
        of(times[0]),
        of(times[times.len() / 2])
    )
}

struct Desk<'a> {
    client: &'a Client,
    events: &'a Events,
    store: &'a DiskStore,
    label: String,
}

impl Desk<'_> {
    /// Does `command` eleven times and says how long the middle one took.
    fn say<T>(
        &self,
        what: &str,
        mut command: impl FnMut(usize) -> T,
        mut each: impl FnMut(T) -> (Duration, DeskEvent),
    ) {
        const TIMES: usize = 11;
        let before = self.store.written();
        let times: Vec<Duration> = (0..TIMES)
            .map(|index| {
                let (took, event) = each(command(index));
                assert!(
                    !matches!(event, DeskEvent::Refused { .. } | DeskEvent::Failed { .. }),
                    "{what}: {event:?}"
                );
                took
            })
            .collect();
        let after = self.store.written();
        println!(
            "{:<34} {what:<16} {}   {:>4.1} writes  {:>9} bytes each time",
            self.label,
            milliseconds(times),
            f64::from(u32::try_from(after.0 - before.0).unwrap_or(u32::MAX)) / 11.0,
            (after.1 - before.1) / 11,
        );
    }

    fn simply(&self, what: &str, command: impl FnMut(usize) -> DeskCommand) {
        self.say(what, command, |command| {
            timed(self.client, self.events, command)
        });
    }
}

fn change(id: &WorkflowId, edit: Edit) -> DeskCommand {
    DeskCommand::ApplyEdits {
        id: id.clone(),
        edits: vec![edit],
        by: Proposer::Person,
        from: PersonAt::ThisComputer,
    }
}

/// How long it takes from the press until the run or the try is there.
fn started(client: &Client, events: &Events, id: &WorkflowId, tries: bool) -> Duration {
    let view = view_of(timed(client, events, DeskCommand::Open { id: id.clone() }).1);
    while events.try_recv().is_ok() {}
    let (workflow, seen, by) = (id.clone(), view.hash, PersonAt::ThisComputer);
    let press = format!("press-{id}");
    let command = if tries {
        WorkflowCommand::TryNow {
            workflow,
            seen,
            press,
            by,
        }
    } else {
        WorkflowCommand::RunNow {
            workflow,
            seen,
            press,
            by,
            scheduled_too: false,
            agreed: false,
            chat: None,
        }
    };
    let began = Instant::now();
    client
        .send(Command::Workflow(command))
        .expect("the runtime takes it");
    loop {
        match recv(events) {
            Event::Workflow(
                WorkflowEvent::StartAnswered { .. } | WorkflowEvent::TryAnswered { .. },
            ) => return began.elapsed(),
            Event::Workflow(WorkflowEvent::Refused(refusal)) => {
                panic!("it starts: {refusal:?}")
            }
            _ => {}
        }
    }
}

fn round(dir: &Path, count: usize, steps: usize, versions: usize) {
    let label = format!("{count} workflows {steps} steps {versions} versions");
    let store = DiskStore::at(dir);
    seed(&store, count, steps, versions);
    // The store reads them once, whoever asks first. That is not the desk's.
    let began = Instant::now();
    let saved = futures::executor::block_on(store.list_artifacts()).expect("they are there");
    let read = began.elapsed();
    assert_eq!(saved.len(), count);
    drop(saved);
    let began = Instant::now();
    let (client, events) = started_on(&store);
    wait_ready(&events);
    let ready = began.elapsed();
    client
        .send(Command::WorkflowDesk(DeskCommand::List))
        .expect("the runtime takes it");
    let DeskEvent::Listed { workflows } = next(&events) else {
        panic!("the list");
    };
    assert_eq!(workflows.len(), count);
    println!(
        "{label:<34} opening: ready {:.0} ms, first list {:.0} ms, {:.0} ms of it the store",
        ready.as_secs_f64() * 1_000.0,
        began.elapsed().as_secs_f64() * 1_000.0,
        read.as_secs_f64() * 1_000.0
    );
    let id = workflows[0].id.clone();
    // Whatever else reads the workflows when Sovra opens has read them by then.
    for _ in 0..50 {
        timed(&client, &events, DeskCommand::List);
    }
    let desk = Desk {
        client: &client,
        events: &events,
        store: &store,
        label,
    };
    desk.simply("list", |_| DeskCommand::List);
    desk.simply("open", |_| DeskCommand::Open { id: id.clone() });
    desk.simply("place a box", |index| {
        change(
            &id,
            Edit::PlaceBox {
                step: StepId::from("say-0"),
                place: Place {
                    x: i32::try_from(index).unwrap_or(0),
                    y: 3,
                },
            },
        )
    });
    desk.simply("set a field", |index| {
        change(
            &id,
            Edit::SetInput {
                step: StepId::from("say-0"),
                input: "text".into(),
                give: text(&format!("Good morning {index}")),
            },
        )
    });
    desk.simply("move a step", |index| {
        change(
            &id,
            Edit::MoveStep {
                step: StepId::from("say-0"),
                to: Slot::new(SequenceRef::Top, if index % 2 == 0 { 2 } else { 0 }),
            },
        )
    });
    desk.simply("undo", |_| DeskCommand::Undo { id: id.clone() });
    desk.simply("redo", |_| DeskCommand::Redo { id: id.clone() });
    if versions > 0 {
        desk.simply("bring back", |index| DeskCommand::RestoreVersion {
            id: id.clone(),
            version: u32::try_from(if index % 2 == 0 { versions - 1 } else { 0 }).expect("few"),
        });
        // The version that was tried is on the table again after the last one.
        desk.simply("turn off", |_| DeskCommand::TurnOff {
            id: id.clone(),
            by: PersonAt::ThisComputer,
        });
        // Bringing a version back takes the try with it, so it is turned on
        // again in the next one, which nobody has touched.
        if let Some(other) = workflows.get(1) {
            let view = view_of(
                timed(
                    &client,
                    &events,
                    DeskCommand::Open {
                        id: other.id.clone(),
                    },
                )
                .1,
            );
            desk.say(
                "off and on",
                |_| (),
                |()| {
                    let (_, off) = timed(
                        &client,
                        &events,
                        DeskCommand::TurnOff {
                            id: view.id.clone(),
                            by: PersonAt::ThisComputer,
                        },
                    );
                    drop(off);
                    timed(
                        &client,
                        &events,
                        DeskCommand::TurnOn {
                            id: view.id.clone(),
                            seen: view.hash,
                            by: PersonAt::ThisComputer,
                            agreed: true,
                        },
                    )
                },
            );
        }
    }
    if workflows.len() > 13 {
        let some = &workflows[2..13];
        // What `/its-name` in a chat sends, and then **Try it**.
        for (what, tries) in [("/its-name", false), ("try", true)] {
            let times = some
                .iter()
                .map(|row| started(&client, &events, &row.id, tries))
                .collect();
            println!("{:<34} {what:<16} {}", desk.label, milliseconds(times));
        }
        // One that is on is not deleted, so each is turned off first.
        let mut last = workflows.iter().rev();
        desk.simply("delete", |_| {
            let id = last.next().expect("more than are deleted").id.clone();
            let by = PersonAt::ThisComputer;
            let off = DeskCommand::TurnOff { id: id.clone(), by };
            timed(&client, &events, off);
            DeskCommand::Delete {
                id,
                by: PersonAt::ThisComputer,
            }
        });
    }
    let made = view_of(timed(&client, &events, DeskCommand::Open { id }).1);
    assert_eq!(
        made.older_versions,
        (made.versions.len() + made.older_versions).saturating_sub(50)
    );
    stop(&client, &events);
}

#[test]
#[ignore = "says how long things take on this computer"]
fn how_long_each_press_takes() {
    for (count, steps, versions) in [
        (1, 5, 1),
        (20, 5, 1),
        (200, 5, 1),
        (20, 50, 1),
        (20, 50, 100),
        (20, 200, 1),
        (200, 50, 5),
    ] {
        let dir = tempfile::tempdir().expect("a folder");
        round(dir.path(), count, steps, versions);
    }
}
