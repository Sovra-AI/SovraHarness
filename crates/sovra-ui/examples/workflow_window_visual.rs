//! Pictures of the whole window with a workflow in it, drawn off screen from
//! made-up workflows and never from anybody's own. They are how its look is
//! judged: nothing here opens a window on the screen or moves the pointer.
//!
//! `SOVRA_WORKFLOW_VISUAL_OUTPUT=/a/folder cargo run -p sovra-ui --example
//! workflow_window_visual [part of a name]`

#[path = "../src/assets.rs"]
mod assets;
#[path = "support/workflows.rs"]
mod sample;

use std::cell::RefCell;
use std::sync::Arc;

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, ElementId, Entity, HeadlessAppContext, ScrollDelta, point,
    px, size,
};
use sample::{Drawn, NOW, built, frames, id, notion, output, ran, text, weekly};
use sovra_core::artifacts::ArtifactVersion;
use sovra_core::group::ContentHash;
use sovra_core::mcp::{McpEvent, McpState};
use sovra_core::models::{
    Appearance, InterfaceScale, ModelConnection, ModelEvent, ModelKey, ModelPreferences,
    ProviderKind,
};
use sovra_core::skills::{SkillEvent, builtin_skills};
use sovra_core::workflow_builder::{BuildReply, Plan, PlanCard, PlanEvent, PlanId, PlanStanding};
use sovra_core::workflow_chat::{
    answer_line_id, workflow_chat_line, workflow_chat_thread, workflow_line_events,
};
use sovra_core::workflow_desk::{
    DeskCommand, DeskEvent, DeskRecord, KeptWhy, PersonAt, Proposer, ViewParts, WorkflowRow,
    WorkflowView, evaluate_proposal, helper_request_id, saved_text, view, widened_words,
};
use sovra_core::workflow_runs::{
    LatestRun, MadeFrom, QuestionKind, QuestionRow, RunRow, RunWatch, WorkflowCommand,
    WorkflowEvent, WorkflowRuns,
};
use sovra_core::workflows::{
    ActedFrom, ActionCatalogue, BuiltinAction, Definition, Edit, FieldKind, FormField, Gave, NO,
    Occurrence, RunId, SequenceRef, StartTime, StartedBy, StepState, WaitAbout, WaitId, When,
    WhenExpired, Who, WorkflowId, YES, apply_edits, check,
};
use sovra_core::{AgUiWidget, ChatMessage, Command, Event, LocalZone, Timestamp};
use sovra_ui::workflow_panel::WorkflowApps;

/// What an AI answers with, which is more than has room on a card.
const LONG_RESULT: &str = "The workshop takes the longest. Its date is a month away, and it needs \
                           a room, a list of who comes and something to eat, which three people \
                           have to agree on. The invoice is written and only has to be sent. The \
                           train is booked in a few minutes, once you know the day.";
const MINUTE: i64 = 60_000;
const DAY: i64 = 24 * 60 * MINUTE;

/// A workflow as the desk keeps it.
struct Kept {
    changed_at: Timestamp,
    definition: Definition,
    record: DeskRecord,
    versions: Vec<ArtifactVersion>,
}

impl Kept {
    fn view(&self, catalogue: &ActionCatalogue) -> Box<WorkflowView> {
        Box::new(view(
            &ViewParts {
                definition: &self.definition,
                record: &self.record,
                versions: &self.versions,
                proposals: &self
                    .record
                    .proposals
                    .iter()
                    .filter_map(|stored| {
                        evaluate_proposal(stored, &self.definition, catalogue, &LocalZone::utc())
                            .ok()
                    })
                    .collect::<Vec<_>>(),
                can_undo: true,
                can_redo: false,
                created_at: Timestamp(NOW - 9 * DAY),
                updated_at: self.changed_at,
                now: Timestamp(NOW),
            },
            catalogue,
            &LocalZone::utc(),
        ))
    }

    fn keep(&mut self, at: i64, why: KeptWhy, catalogue: &ActionCatalogue) -> Drawn<()> {
        let version = u32::try_from(self.versions.len())?;
        let before = match self.versions.last() {
            Some(kept) => Definition::from_json(&kept.content)?,
            None => Definition::draft(self.definition.id.clone(), ""),
        };
        let widened = widened_words(&before, &self.definition, catalogue);
        self.versions.push(ArtifactVersion {
            content: saved_text(&self.definition)?,
            saved_at: Timestamp(at),
        });
        self.record
            .note_version(version, Timestamp(at), self.definition.hash(), widened, why);
        Ok(())
    }
}

/// The workflow of the pictures, and the two others in the list.
fn workflows(catalogue: &ActionCatalogue) -> Drawn<Vec<Kept>> {
    let steps = weekly();
    let first = built(steps[..1].to_vec(), catalogue)?;
    let whole = built(steps, catalogue)?;
    let mut check_in = Kept {
        changed_at: Timestamp(NOW),
        definition: first,
        record: DeskRecord::default(),
        versions: Vec::new(),
    };
    check_in.keep(NOW - 8 * DAY, KeptWhy::Asked, catalogue)?;
    check_in.definition = whole;
    check_in
        .record
        .note_change(Proposer::Helper, &PersonAt::ThisComputer);
    check_in.keep(NOW - 2 * DAY, KeptWhy::Asked, catalogue)?;

    let timed = |name: &str, title: &str, hour: u8, steps| -> Drawn<Kept> {
        let mut definition = Definition::draft(WorkflowId::from(name), title);
        let mut edits: Vec<Edit> = steps;
        edits.push(Edit::SetWhen {
            when: When::AtATime {
                cadence: StartTime::Daily { hour, minute: 0 },
            },
        });
        definition = apply_edits(&definition, &edits, catalogue)
            .map_err(|refused| format!("{refused:?}"))?
            .definition;
        let mut kept = Kept {
            changed_at: Timestamp(NOW - i64::from(hour) * MINUTE),
            definition,
            record: DeskRecord::default(),
            versions: Vec::new(),
        };
        kept.keep(NOW - 3 * DAY, KeptWhy::TurnedOn, catalogue)?;
        kept.record.turn_on(
            kept.definition.hash(),
            0,
            PersonAt::ThisComputer,
            Timestamp(NOW - 3 * DAY),
        );
        Ok(kept)
    };
    let add = |at, step| Edit::AddStep {
        at: sovra_core::workflows::Slot::new(SequenceRef::Top, at),
        step,
    };
    let due = timed(
        "due",
        "Tasks due this week",
        9,
        vec![
            add(0, weekly_app()),
            add(
                1,
                sample::act(
                    "tell",
                    BuiltinAction::ChatSay,
                    &[("text", text("Here is what is due"))],
                ),
            ),
        ],
    )?;
    let invoices = timed(
        "invoices",
        "File my invoices",
        18,
        vec![
            add(
                0,
                sample::act(
                    "list",
                    BuiltinAction::FilesList,
                    &[("folder", text("/home/sam/Inbox"))],
                ),
            ),
            add(
                1,
                sample::act(
                    "note",
                    BuiltinAction::NoteSave,
                    &[("title", text("Invoices")), ("text", text("Filed"))],
                ),
            ),
        ],
    )?;
    let mut tea = timed(
        "tea",
        "Weekly tea notes",
        16,
        vec![
            add(0, weekly_app()),
            add(
                1,
                sample::act(
                    "note",
                    BuiltinAction::NoteSave,
                    &[("title", text("Tea")), ("text", text("Black, green"))],
                ),
            ),
        ],
    )?;
    tea.record
        .turn_off(PersonAt::ThisComputer, Timestamp(NOW - DAY));
    Ok(vec![check_in, due, invoices, tea])
}

fn weekly_app() -> sovra_core::workflows::Step {
    let mut steps = weekly();
    let Some(sovra_core::workflows::Step::If(mut fork)) = steps.pop() else {
        return steps.remove(0);
    };
    fork.then.remove(0)
}

fn row(run: &str, at: i64, took: i64, status: &str) -> RunRow {
    RunRow {
        run: RunId::from(run),
        status: status.to_owned(),
        started_by: Some(StartedBy::ByHand {
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            chat: None,
        }),
        started_at: Some(Timestamp(at)),
        ended_at: (took > 0).then_some(Timestamp(at + took)),
        in_progress: took == 0,
        trial: false,
        waiting_its_turn: false,
        needs_you: false,
    }
}

const FINISHED: &str = "It finished. Every step that should run has run.";

fn watched(of: &Definition, states: &[(&str, StepState)], going: bool) -> RunWatch {
    RunWatch {
        run: RunId::from("r9"),
        workflow: Some(of.id.clone()),
        title: of.title.clone(),
        definition: Some(of.hash()),
        status: if going { "Running." } else { FINISHED }.to_owned(),
        in_progress: going,
        steps: ran(of, states, true),
        entries: 1,
        started_by: row("r9", NOW, 0, "").started_by,
        started_at: Some(Timestamp(NOW)),
        ended_at: (!going).then_some(Timestamp(NOW + 4_000)),
        waiting_its_turn: false,
        damage: None,
        set_aside: None,
        trial: false,
        trial_result: None,
        trial_notes: Vec::new(),
    }
}

fn question(of: &Definition) -> QuestionRow {
    QuestionRow {
        run: RunId::from("r9"),
        workflow: of.id.clone(),
        title: of.title.clone(),
        wait: WaitId {
            step: id("ask"),
            occurrence: Occurrence::default(),
            about: WaitAbout::Question { round: 1 },
        },
        words: "Do you want me to look for tasks that are due this week?".to_owned(),
        kind: QuestionKind::Choice {
            options: vec![YES.to_owned(), NO.to_owned()],
        },
        covers: None,
        expires_at: Some(Timestamp(NOW + DAY)),
        when_expired: Some(WhenExpired::Refuse),
        answer_goes_to: None,
        who: vec![Who::Me],
        asked_next: Vec::new(),
        content: ContentHash([7; 32]),
        trial: false,
        chat: None,
    }
}

struct Window {
    handle: AnyWindowHandle,
    shell: Entity<sovra_ui::Shell>,
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
    kept: Vec<Kept>,
    catalogue: ActionCatalogue,
    /// The run of the first workflow that goes, or has just ended.
    live: RefCell<Option<(RunRow, RunWatch)>>,
}

impl Window {
    fn tell(&self, cx: &mut HeadlessAppContext, event: Event) -> Drawn<()> {
        self.events.send_blocking(event)?;
        cx.run_until_parked();
        self.answer(cx)
    }

    /// Answers what the window asked for, as Sovra would.
    fn answer(&self, cx: &mut HeadlessAppContext) -> Drawn<()> {
        for _ in 0..4 {
            frames(cx, self.handle)?;
            while let Ok(command) = self.commands.try_recv() {
                let event = match command {
                    Command::WorkflowDesk(DeskCommand::List) => {
                        Event::WorkflowDesk(DeskEvent::Listed {
                            workflows: self
                                .kept
                                .iter()
                                .map(|one| WorkflowRow::of(&one.view(&self.catalogue)))
                                .collect(),
                        })
                    }
                    Command::WorkflowDesk(DeskCommand::Open { id }) => {
                        let Some(one) = self.kept.iter().find(|one| one.definition.id == id) else {
                            continue;
                        };
                        Event::WorkflowDesk(DeskEvent::Opened {
                            view: one.view(&self.catalogue),
                        })
                    }
                    Command::Workflow(WorkflowCommand::ListRuns { workflow }) => {
                        Event::Workflow(self.listed(workflow))
                    }
                    Command::Workflow(WorkflowCommand::OpenRun { run }) => {
                        let of = &self.kept[0].definition;
                        let live = self.live.borrow().clone();
                        let watched = match live {
                            Some((_, watched)) if watched.run == run => watched,
                            _ => RunWatch {
                                run,
                                ..watched(of, &DONE, false)
                            },
                        };
                        Event::Workflow(WorkflowEvent::Run {
                            run: Box::new(watched),
                            made_from: Some(MadeFrom::Kept(of.clone().into())),
                        })
                    }
                    _ => continue,
                };
                self.events.send_blocking(event)?;
                cx.run_until_parked();
            }
        }
        Ok(())
    }

    /// Presses `id` as a person would: brought into sight first.
    fn click(&self, cx: &mut HeadlessAppContext, id: impl Into<ElementId>) -> Drawn<()> {
        frames(cx, self.handle)?;
        let id = id.into();
        cx.update_window(self.handle, |_, window, cx| {
            bring_into_sight(window, &id, cx);
            window.click(id, cx);
        })?;
        self.answer(cx)
    }

    /// Rests the mouse on `id`, where the window has it.
    fn points_at(&self, cx: &mut HeadlessAppContext, id: impl Into<ElementId>) -> Drawn<()> {
        frames(cx, self.handle)?;
        let id = id.into();
        cx.update_window(self.handle, |_, window, cx| {
            bring_into_sight(window, &id, cx);
            if let Some(there) = window.try_find(id) {
                window.pointer_move(there.bounds().center(), None, cx);
            }
        })?;
        self.answer(cx)
    }

    /// Sends `words` from the chat on screen, and gives back which chat that is.
    fn says(&self, cx: &mut HeadlessAppContext, words: &str) -> Drawn<String> {
        cx.update_window(self.handle, |_, window, cx| {
            self.shell
                .update(cx, |shell, cx| shell.send_prompt_text(words, window, cx));
        })?;
        self.answer(cx)?;
        Ok(cx.update(|cx| self.shell.read(cx).workspace().session_id.clone()))
    }

    /// The helper answers with a plan, about `apps` when it needs some.
    fn plans(&self, cx: &mut HeadlessAppContext, apps: &[&str]) -> Drawn<()> {
        let chat = self.says(
            cx,
            "Every Monday morning, look up what is due this week and tell me.",
        )?;
        let words = |text: &[&str]| text.iter().map(|one| (*one).to_owned()).collect::<Vec<_>>();
        let plan = PlanId::new("a");
        let card = PlanCard::new(
            plan.clone(),
            Plan::checked(
                &words(&[
                    "Every Monday at 9:00",
                    "Look up the tasks that are due this week",
                    "Tell you which ones there are",
                ]),
                &words(&["Your tasks are in Notion", "You want this in the chat"]),
            )
            .map_err(|refused| format!("{refused:?}"))?,
        )
        .about(words(apps));
        for event in [
            Event::WorkflowPlan(PlanEvent {
                session_id: chat.clone(),
                plan,
                standing: PlanStanding::Waiting,
                assumptions: None,
            }),
            Event::AgUiSurface {
                session_id: chat.clone(),
                widget: AgUiWidget::WorkflowPlan(card),
            },
            Event::AgentCompleted { session_id: chat },
        ] {
            self.tell(cx, event)?;
        }
        Ok(())
    }

    /// The helper is in the middle of building the first workflow.
    fn builds(&self, cx: &mut HeadlessAppContext) -> Drawn<()> {
        let chat = self.says(
            cx,
            "Say good morning and ask if I want to see what is due. If I say yes, look it up in \
             Notion and tell me.",
        )?;
        let mut steps = weekly();
        if let Some(sovra_core::workflows::Step::If(fork)) = steps.last_mut() {
            fork.then.truncate(1);
            fork.otherwise.clear();
        }
        let mut record = DeskRecord::default();
        record.note_change(Proposer::Helper, &PersonAt::ThisComputer);
        let mut kept = Kept {
            changed_at: Timestamp(NOW),
            definition: built(Vec::new(), &self.catalogue)?,
            record,
            versions: Vec::new(),
        };
        self.tell(
            cx,
            Event::WorkflowDesk(DeskEvent::Created {
                request_id: helper_request_id(1),
                by: Proposer::Helper,
                view: kept.view(&self.catalogue),
            }),
        )?;
        self.tell(
            cx,
            Event::WorkflowPlan(PlanEvent {
                session_id: chat,
                plan: PlanId::new("none"),
                standing: PlanStanding::Built {
                    workflow: kept.definition.id.clone(),
                    reply: BuildReply::Going,
                },
                assumptions: None,
            }),
        )?;
        let opened = |kept: &Kept| DeskEvent::Opened {
            view: kept.view(&self.catalogue),
        };
        self.tell(cx, Event::WorkflowDesk(opened(&kept)))?;
        kept.definition = built(steps, &self.catalogue)?;
        self.tell(cx, Event::WorkflowDesk(opened(&kept)))
    }

    /// A test run of the first workflow, which looks for a very long text.
    fn asks_to_try(&self, cx: &mut HeadlessAppContext) -> Drawn<()> {
        let first = &self.kept[0];
        let long = "every task that is due this week and belongs to me, ".repeat(30);
        let definition = apply_edits(
            &first.definition,
            &[Edit::SetInput {
                step: sovra_core::workflows::StepId::from("find"),
                input: "query".to_owned(),
                give: text(&long),
            }],
            &self.catalogue,
        )
        .map_err(|refused| format!("{refused:?}"))?
        .definition;
        let changed = Kept {
            changed_at: first.changed_at,
            definition,
            record: DeskRecord::default(),
            versions: Vec::new(),
        };
        self.tell(
            cx,
            Event::WorkflowDesk(DeskEvent::Opened {
                view: changed.view(&self.catalogue),
            }),
        )?;
        self.click(cx, "workflow-more")?;
        self.click(cx, "workflow-try")
    }

    /// The helper suggests something that lets the first workflow do more.
    fn suggests(&self, cx: &mut HeadlessAppContext) -> Drawn<()> {
        let first = &self.kept[0];
        let mut kept = Kept {
            changed_at: first.changed_at,
            definition: first.definition.clone(),
            record: first.record.clone(),
            versions: first.versions.clone(),
        };
        let proposal = kept.record.add_proposal(
            vec![Edit::AddStep {
                at: sovra_core::workflows::Slot::new(SequenceRef::Top, 3),
                step: sample::act(
                    "keep",
                    BuiltinAction::FilesCopy,
                    &[
                        ("file", text("tasks.txt")),
                        ("from", text("/home/sam/Documents")),
                        ("into", text("/home/sam/Documents/Weekly")),
                        ("name", text("tasks this week.txt")),
                    ],
                ),
            }],
            Timestamp(NOW),
        );
        self.tell(
            cx,
            Event::WorkflowDesk(DeskEvent::ProposalWaiting {
                view: kept.view(&self.catalogue),
                proposal,
            }),
        )
    }

    /// What the run said and was told, in the chat beside the workflow.
    fn talks(&self, cx: &mut HeadlessAppContext) -> Drawn<()> {
        let of = &self.kept[0].definition;
        let asks = question(of);
        let answered = |step: &str| {
            let wait = WaitId {
                step: id(step),
                ..asks.wait.clone()
            };
            answer_line_id(&asks.run, &wait)
        };
        for (id, words) in [
            (
                "t1".to_owned(),
                "Good morning. This is your weekly check-in.",
            ),
            ("t2".to_owned(), asks.words.as_str()),
            (answered("ask"), "You said yes."),
            ("t4".to_owned(), "What do you want to know about them?"),
            (
                answered("why"),
                "You said \"Which of them takes the longest, and why.\".",
            ),
            ("t5".to_owned(), LONG_RESULT),
        ] {
            let line = workflow_chat_line(&of.id, id, words, Timestamp(NOW));
            let known = workflow_chat_thread(&of.id, &of.title, Timestamp(NOW - DAY));
            for event in workflow_line_events(known, &line, None) {
                self.tell(cx, event)?;
            }
        }
        Ok(())
    }

    fn listed(&self, workflow: WorkflowId) -> WorkflowEvent {
        let live = self.live.borrow();
        let mut runs: Vec<RunRow> = live
            .iter()
            .filter(|_| workflow == self.kept[0].definition.id)
            .map(|(row, _)| row.clone())
            .collect();
        runs.extend([
            row("r8", NOW - 7 * DAY, 41_000, FINISHED),
            row(
                "r7",
                NOW - 8 * DAY,
                3 * MINUTE,
                "It ended because a step could not be done. Notion did not answer.",
            ),
            row("r6", NOW - 9 * DAY, 38_000, FINISHED),
            row("r5", NOW - 9 * DAY - MINUTE, 9_000, "You stopped it."),
        ]);
        WorkflowEvent::Runs {
            runs: Box::new(WorkflowRuns {
                workflow,
                runs,
                older: 0,
                not_run: Vec::new(),
            }),
        }
    }

    /// A run of the first workflow with its steps as `states`.
    fn runs(
        &self,
        cx: &mut HeadlessAppContext,
        states: &[(&str, StepState)],
        going: bool,
    ) -> Drawn<()> {
        let of = &self.kept[0].definition;
        let mut last = row("r9", NOW, if going { 0 } else { 4_000 }, FINISHED);
        let needs_you = states
            .iter()
            .any(|(_, state)| *state == StepState::NeedsYou);
        last.needs_you = needs_you;
        let watched = watched(of, states, going);
        *self.live.borrow_mut() = Some((last.clone(), watched.clone()));
        self.tell(
            cx,
            Event::Workflow(WorkflowEvent::Questions {
                questions: needs_you.then(|| question(of)).into_iter().collect(),
                more: 0,
            }),
        )?;
        self.tell(
            cx,
            Event::Workflow(WorkflowEvent::Latest {
                rows: vec![LatestRun {
                    workflow: of.id.clone(),
                    last,
                    going: usize::from(going),
                    needs_you,
                }],
                all: false,
            }),
        )?;
        self.tell(cx, Event::Workflow(self.listed(of.id.clone())))?;
        self.tell(
            cx,
            Event::Workflow(WorkflowEvent::Run {
                run: Box::new(watched),
                made_from: Some(MadeFrom::Kept(of.clone().into())),
            }),
        )
    }
}

const WAITS: [(&str, StepState); 2] = [("hello", StepState::Done), ("ask", StepState::NeedsYou)];
const DONE: [(&str, StepState); 6] = [
    ("hello", StepState::Done),
    ("ask", StepState::Done),
    ("which", StepState::Done),
    ("find", StepState::Done),
    ("tell", StepState::Done),
    ("fine", StepState::Skipped),
];

fn open(
    cx: &mut HeadlessAppContext,
    (width, height, scale): (f32, f32, u16),
    mode: ThemeMode,
) -> Drawn<Window> {
    let apps = WorkflowApps::with(&McpState {
        services: vec![notion()],
        ..McpState::default()
    });
    let catalogue = ActionCatalogue::clone(apps.actions());
    let (client, commands, events) = sovra_runtime::Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        Theme::change(mode, None, cx);
        sovra_ui::design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
    });
    let mut shell = None;
    let handle = cx.open_window(size(px(width), px(height)), |window, cx| {
        let view = cx.new(|cx| sovra_ui::Shell::new(0, window, cx));
        shell = Some(view.clone());
        cx.new(|cx| Root::new(view, window, cx))
    })?;
    let window = Window {
        handle: handle.into(),
        shell: shell.ok_or("the window has a shell")?,
        commands,
        events,
        kept: workflows(&catalogue)?,
        catalogue,
        live: RefCell::default(),
    };
    let mut connection = ModelConnection::new("test", ProviderKind::OpenRouter);
    connection.has_credential = true;
    let definition = &window.kept[0].definition;
    let mut chat = workflow_chat_thread(&definition.id, &definition.title, Timestamp(NOW - DAY));
    chat.messages = vec![
        ChatMessage::user(
            "m1",
            "Every week, say good morning and ask if I want to see what is due. If I say yes, \
             look it up in Notion and tell me.",
            "9:01",
        ),
        ChatMessage::assistant(
            "m2",
            "Done. It says good morning and asks if you want to see your tasks. If you say yes, \
             it finds them in Notion and tells you.\n\nWhat should it do if you say no?",
            "9:01",
            Vec::new(),
        ),
        ChatMessage::user("m3", "Say you will ask again next Monday.", "9:02"),
        ChatMessage::assistant("m4", "Done. I added that under No.", "9:02", Vec::new()),
    ];
    for event in [
        Event::Skills(SkillEvent::Loaded {
            skills: builtin_skills(),
            issues: Vec::new(),
        }),
        Event::Mcp(McpEvent::Loaded(McpState {
            services: vec![notion()],
            ..McpState::default()
        })),
        Event::Models(ModelEvent::Loaded {
            connections: vec![connection],
            preferences: ModelPreferences {
                onboarding_completed: true,
                active: Some(ModelKey {
                    connection_id: "test".into(),
                    model_id: "saved-chat-ai".into(),
                }),
                appearance: if mode.is_dark() {
                    Appearance::Dark
                } else {
                    Appearance::Light
                },
                interface_scale: InterfaceScale::from_percent(scale),
                ..ModelPreferences::default()
            },
        }),
        Event::Models(ModelEvent::ActiveModelStatus { problem: None }),
        Event::ChatHistoryLoaded {
            threads: vec![chat],
        },
    ] {
        window.tell(cx, event)?;
    }
    Ok(window)
}

fn main() -> Drawn<()> {
    let output = output()?;
    let only = std::env::args().nth(1).unwrap_or_default();
    let text_system = gpui_kit::platform::current_platform(true).text_system();
    for (name, size) in [
        ("1500", (1500., 940., 100)),
        ("640", (640., 420., 100)),
        ("1000", (1000., 1000., 100)),
        ("2560", (2560., 1400., 100)),
        ("double", (1500., 940., 200)),
        ("tiny", (640., 420., 200)),
    ] {
        for (theme, mode) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
            for scene in [
                "page",
                "board",
                "plus",
                "step",
                "start",
                "menu",
                "run",
                "turn",
                "write",
                "done",
                "old",
                "past",
                "versions",
                "can",
                "plan",
                "needs",
                "build",
                "keep",
                "choice",
                "talk",
                "try",
                "over",
                "over-run",
                "over-words",
            ] {
                let file = format!("window-{name}-{theme}-{scene}");
                if !file.contains(&only) {
                    continue;
                }
                let mut cx = HeadlessAppContext::with_platform(
                    text_system.clone(),
                    Arc::new(assets::Assets),
                    gpui_kit::platform::current_headless_renderer,
                );
                let window = open(&mut cx, size, mode)?;
                window.tell(
                    &mut cx,
                    Event::Workflow(WorkflowEvent::Latest {
                        rows: window
                            .kept
                            .iter()
                            .skip(1)
                            .map(|one| {
                                let asks = one.definition.id.as_str() == "invoices";
                                let took = if asks { 0 } else { 30_000 };
                                LatestRun {
                                    workflow: one.definition.id.clone(),
                                    last: row("r1", NOW - 3 * 60 * MINUTE, took, FINISHED),
                                    going: usize::from(asks),
                                    needs_you: asks,
                                }
                            })
                            .collect(),
                        all: true,
                    }),
                )?;
                draw(&mut cx, &window, scene)?;
                frames(&mut cx, window.handle)?;
                let image = cx.capture_screenshot(window.handle)?;
                image.save(output.join(format!("{file}.png")))?;
            }
        }
    }
    Ok(())
}

/// Brings the window to `scene` as a person would, by pressing what is there.
fn draw(cx: &mut HeadlessAppContext, window: &Window, scene: &str) -> Drawn<()> {
    match scene {
        "plan" => return window.plans(cx, &[]),
        "needs" => {
            window.tell(cx, Event::Mcp(McpEvent::Loaded(McpState::default())))?;
            return window.plans(cx, &["Notion"]);
        }
        "build" => return window.builds(cx),
        _ => {}
    }
    window.click(cx, "nav-workflows")?;
    if scene == "page" {
        return Ok(());
    }
    if scene == "over-run" {
        return window.points_at(cx, ("workflows-row-run", 0usize));
    }
    window.click(cx, ("workflows-row", 0usize))?;
    debug_assert!(
        check(&window.kept[0].definition, &window.catalogue)
            .errors()
            .next()
            .is_none()
    );
    match scene {
        "plus" => window.click(cx, "workflow-add-top-1"),
        "step" => window.click(cx, "workflow-card-ask"),
        "start" => window.click(cx, "workflow-start"),
        "menu" => window.click(cx, "workflow-more"),
        "run" => window.click(cx, "workflow-run"),
        "try" => window.asks_to_try(cx),
        "turn" => window.runs(cx, &WAITS, true),
        "write" => {
            let mut asks = question(&window.kept[0].definition);
            "What went well this week?".clone_into(&mut asks.words);
            asks.kind = QuestionKind::Form {
                fields: vec![FormField {
                    name: "answer".to_owned(),
                    label: "Your answer".to_owned(),
                    kind: FieldKind::Text,
                }],
            };
            asks.answer_goes_to = Some("Your answer goes to Notion.".to_owned());
            window.runs(cx, &WAITS, true)?;
            window.tell(
                cx,
                Event::Workflow(WorkflowEvent::Questions {
                    questions: vec![asks],
                    more: 0,
                }),
            )
        }
        "choice" => {
            let mut asks = question(&window.kept[0].definition);
            "Which tasks do you want to see?".clone_into(&mut asks.words);
            asks.kind = QuestionKind::Choice {
                options: ["Due today", "Due this week", "Everything that is late"]
                    .map(str::to_owned)
                    .to_vec(),
            };
            window.runs(cx, &WAITS, true)?;
            window.tell(
                cx,
                Event::Workflow(WorkflowEvent::Questions {
                    questions: vec![asks],
                    more: 0,
                }),
            )
        }
        "over" => window.points_at(cx, "workflow-add-top-1"),
        "over-words" => {
            window.suggests(cx)?;
            window.points_at(cx, "workflow-proposal-words-more")
        }
        "keep" => window.suggests(cx),
        "talk" => {
            window.runs(cx, &WAITS, true)?;
            window.talks(cx)?;
            window.runs(cx, &DONE, false)?;
            let mut said = watched(&window.kept[0].definition, &DONE, false);
            for ran in &mut said.steps {
                if ran.step == id("tell") {
                    ran.gave = Some(Gave::Words {
                        text: LONG_RESULT.to_owned(),
                        cut: false,
                    });
                }
            }
            window.tell(
                cx,
                Event::Workflow(WorkflowEvent::Run {
                    run: Box::new(said),
                    made_from: None,
                }),
            )
        }
        "done" => {
            window.runs(cx, &WAITS, true)?;
            window.runs(cx, &DONE, false)
        }
        "old" => {
            window.click(cx, "workflow-more")?;
            window.click(cx, "workflow-past-runs")?;
            window.click(cx, ("workflow-run-row", 0usize))
        }
        "past" | "versions" | "can" => {
            window.click(cx, "workflow-more")?;
            window.click(
                cx,
                match scene {
                    "past" => "workflow-past-runs",
                    "versions" => "workflow-versions",
                    _ => "workflow-can-do",
                },
            )
        }
        _ => Ok(()),
    }
}

/// Opens the Workflows page from the sidebar, or from its narrow form.
/// What scrolls: the sidebar's lists, the page, the board, a sheet and the menu.
const SCROLLERS: [&str; 6] = [
    "chat-history-rail-collapsed",
    "sidebar-nav-scroll",
    "sovra-workflows-view",
    "workflow-board",
    "workflow-page",
    "workflow-menu",
];

fn bring_into_sight(window: &mut gpui_kit::Window, id: &ElementId, cx: &mut gpui_kit::App) {
    for _ in 0..80 {
        window.render_frame(cx);
        let Some(target) = window.try_find(id.clone()) else {
            // The board draws only what is near to what can be seen.
            window.scroll(
                "workflow-board",
                ScrollDelta::Pixels(point(px(0.), px(-40.))),
                cx,
            );
            continue;
        };
        let Some(list) = SCROLLERS
            .iter()
            .rev()
            .find(|list| target.path().contains(&ElementId::Name((**list).into())))
        else {
            return;
        };
        let (area, middle) = (window.find(*list).bounds(), target.bounds().center().y);
        if target.visible() && middle > area.top() && middle < area.bottom() {
            return;
        }
        let by = if middle <= area.top() { 40. } else { -40. };
        window.scroll(*list, ScrollDelta::Pixels(point(px(0.), px(by))), cx);
    }
}
