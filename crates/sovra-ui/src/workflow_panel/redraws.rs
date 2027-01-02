//! How often each part of the workflow screens is built, counted in tests.
//!
//! A stopwatch says little on a busy machine. What makes these screens light
//! is that nothing is built again while it looks the same, and that is a
//! number a test can hold.

use std::cell::RefCell;
use std::collections::BTreeMap;

/// A part that counts how often it is built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Built {
    /// The whole window: once for each frame.
    Window,
    /// The pane a workflow opens in.
    Pane,
    /// The board its steps are on.
    Board,
    /// One card on it.
    Card,
}

thread_local! {
    static BUILT: RefCell<BTreeMap<Built, usize>> = const { RefCell::new(BTreeMap::new()) };
}

pub(crate) fn note(part: Built) {
    BUILT.with_borrow_mut(|built| *built.entry(part).or_default() += 1);
}

/// What was built since this was last asked.
fn taken() -> BTreeMap<Built, usize> {
    BUILT.take()
}

// Named `tests` so the styling check lets it open fixed-size test windows.
mod tests {
    use std::collections::BTreeMap;
    use std::time::Duration;

    use gpui_kit::component::{Root, Theme, ThemeMode};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        App, AppContext as _, Entity, Keystroke, TestAppContext, Window, WindowHandle, px, size,
    };
    use sovra_core::code::console::ConsoleScreen;
    use sovra_core::code::{CodeEvent, CodeSessionSummary, PermissionMode};
    use sovra_core::development::{
        DevelopmentCommand, DevelopmentEvent, DevelopmentState, UiRequest,
    };
    use sovra_core::group::{ContentHash, DeviceId};
    use sovra_core::mcp::{McpEvent, McpPhase, McpService, McpState, parse_tool_list};
    use sovra_core::remote_control::RemoteEvent;
    use sovra_core::workflow_builder::{Plan, PlanCard, PlanEvent, PlanId, PlanStanding};
    use sovra_core::workflow_desk::{
        DeskEvent, DeskRecord, Tried, ViewParts, WorkflowRow, WorkflowView, view,
    };
    use sovra_core::workflow_runs::{
        MadeFrom, QuestionKind, QuestionRow, RunRow, RunWatch, WorkflowEvent, WorkflowRuns,
    };
    use sovra_core::workflows::{
        AskKind, AskStep, BuiltinAction, Comparison, Definition, DoStep, Edit, IfStep, Input,
        OnExpiry, Reference, RunId, SequenceRef, Slot, Step, StepId, StepState, StepView, Template,
        Value, WaitId, Who, WorkflowId, apply_edits, builtin_actions,
    };
    use sovra_core::{AgUiWidget, Command, Event, LocalZone, NavTab, Timestamp};
    use sovra_runtime::Client;

    use super::{Built, taken};
    use crate::shell::Shell;

    const START: i64 = 1_800_000_000_000;

    fn text(words: &str) -> Input {
        Input::Value(Value::text(words))
    }

    fn act(id: &str, action: BuiltinAction, inputs: &[(&str, Input)]) -> Step {
        Step::Do(DoStep {
            id: StepId::from(id),
            action: action.action_name(),
            connection: None,
            inputs: inputs
                .iter()
                .map(|(name, input)| ((*name).to_owned(), input.clone()))
                .collect(),
        })
    }

    /// `groups` times the same five steps: a list of files, and an **If** with
    /// a question and a line under Then and a line under Otherwise.
    fn workflow(id: &str, groups: usize) -> Definition {
        let steps = (0..groups).flat_map(|at| {
            let say = |name: &str, words: &str| {
                act(
                    &format!("{name}{at}"),
                    BuiltinAction::ChatSay,
                    &[("text", text(words))],
                )
            };
            [
                act(
                    &format!("list{at}"),
                    BuiltinAction::FilesList,
                    &[
                        ("folder", text("/home/sam/Inbox")),
                        ("ending", text(".pdf")),
                    ],
                ),
                Step::If(IfStep {
                    id: StepId::from(format!("if{at}").as_str()),
                    left: Reference::new(format!("list{at}").as_str(), ["count"]),
                    test: Comparison::IsMoreThan {
                        value: Input::Value(Value::number(3)),
                    },
                    then: vec![
                        Step::AskMeFirst(AskStep {
                            id: StepId::from(format!("ask{at}").as_str()),
                            question: Template::plain("Tell Sam about the new invoices?"),
                            answer: AskKind::Approval,
                            who: vec![Who::Me],
                            expires_after_ms: 600_000,
                            on_expiry: OnExpiry::Refuse,
                        }),
                        say("many", "There are new invoices in the Inbox folder"),
                    ],
                    otherwise: vec![say("few", "There is nothing new today")],
                }),
            ]
        });
        let edits: Vec<Edit> = steps
            .enumerate()
            .map(|(index, step)| Edit::AddStep {
                at: Slot::new(SequenceRef::Top, index),
                step,
            })
            .collect();
        let draft = Definition::draft(WorkflowId::from(id), "Morning invoices");
        if edits.is_empty() {
            return draft;
        }
        apply_edits(&draft, &edits, &builtin_actions())
            .expect("the engine takes these steps")
            .definition
    }

    /// The workflow as the desk sends it.
    fn as_sent(definition: &Definition) -> Box<WorkflowView> {
        let mut record = DeskRecord::default();
        record.note_try(Tried::new(definition.hash(), Timestamp(START), true, None));
        Box::new(view(
            &ViewParts {
                definition,
                record: &record,
                versions: &[],
                proposals: &[],
                can_undo: false,
                can_redo: false,
                created_at: Timestamp(START),
                updated_at: Timestamp(START),
                now: Timestamp(START),
            },
            &builtin_actions(),
            &LocalZone::utc(),
        ))
    }

    /// A run of `definition` with its first `done` steps over and the next one
    /// going, or waiting for an answer.
    fn run(definition: &Definition, done: usize, next: StepState) -> RunWatch {
        RunWatch {
            run: RunId::from("run"),
            workflow: Some(definition.id.clone()),
            title: definition.title.clone(),
            definition: Some(definition.hash()),
            status: "Running.".to_owned(),
            in_progress: true,
            steps: definition
                .outline()
                .into_iter()
                .enumerate()
                .map(|(at, row)| StepView {
                    step: row.step.id().clone(),
                    number: row.number,
                    depth: row.depth,
                    state: match at.cmp(&done) {
                        std::cmp::Ordering::Less => StepState::Done,
                        std::cmp::Ordering::Equal => next,
                        std::cmp::Ordering::Greater => StepState::NotYet,
                    },
                    tries: u32::from(at <= done),
                    started_at: (at <= done).then_some(Timestamp(START)),
                    ended_at: (at < done).then_some(Timestamp(START + 1_000)),
                    would: None,
                    why: None,
                    exchange: None,
                    gave: None,
                })
                .collect(),
            entries: u64::try_from(done).expect("a small number"),
            started_by: None,
            started_at: Some(Timestamp(START)),
            ended_at: None,
            waiting_its_turn: false,
            damage: None,
            set_aside: None,
            trial: false,
            trial_result: None,
            trial_notes: Vec::new(),
        }
    }

    fn run_row(at: usize, in_progress: bool) -> RunRow {
        RunRow {
            run: RunId::from(format!("run{at}").as_str()),
            status: "It went through.".to_owned(),
            started_by: None,
            started_at: Some(Timestamp(START)),
            ended_at: (!in_progress).then_some(Timestamp(START + 60_000)),
            in_progress,
            trial: false,
            waiting_its_turn: false,
            needs_you: false,
        }
    }

    struct Stage {
        window: WindowHandle<Root>,
        shell: Entity<Shell>,
        /// Held open too, so that nothing sent to it fails.
        commands: async_channel::Receiver<Command>,
        events: async_channel::Sender<Event>,
    }

    impl Stage {
        fn open(cx: &mut TestAppContext) -> Self {
            Self::sized(cx, 1600., 1000.)
        }

        fn sized(cx: &mut TestAppContext, width: f32, height: f32) -> Self {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                crate::init(client, cx);
                Theme::change(ThemeMode::Dark, None, cx);
            });
            let mut shell = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let stage = Self {
                window,
                shell: shell.expect("the window holds the workspace"),
                commands,
                events,
            };
            settle(cx);
            stage
        }

        /// One press of a letter key, where the keyboard is.
        fn letter(&self, cx: &mut TestAppContext) {
            cx.dispatch_keystroke(
                self.window.into(),
                Keystroke::parse("a").expect("a key by its name"),
            );
            cx.run_until_parked();
        }

        fn with<R>(
            &self,
            cx: &mut TestAppContext,
            act: impl FnOnce(&mut Shell, &mut Window, &mut gpui_kit::Context<Shell>) -> R,
        ) -> R {
            let shell = self.shell.clone();
            cx.update_window(self.window.into(), |_, window, cx: &mut App| {
                shell.update(cx, |shell, cx| act(shell, window, cx))
            })
            .expect("the window is open")
        }

        /// Another window that is still open goes on turning and blinking.
        fn close(self, cx: &mut TestAppContext) {
            cx.update_window(self.window.into(), |_, window, _| window.remove_window())
                .expect("the window is open");
            cx.run_until_parked();
        }

        fn tell(&self, cx: &mut TestAppContext, event: Event) {
            self.events
                .send_blocking(event)
                .expect("the window listens");
            moment(cx);
        }

        fn desk(&self, cx: &mut TestAppContext, event: DeskEvent) {
            self.tell(cx, Event::WorkflowDesk(event));
        }

        fn hear(&self, cx: &mut TestAppContext, event: WorkflowEvent) {
            self.tell(cx, Event::Workflow(event));
        }

        /// Opens `definition` beside its chat, as its row on the page does.
        fn show(&self, cx: &mut TestAppContext, definition: &Definition) {
            self.show_with(cx, definition, run_row(0, false));
        }

        /// The same, with the one run it has. The pane goes to a run that is
        /// going when the workflow is opened.
        fn show_with(&self, cx: &mut TestAppContext, definition: &Definition, row: RunRow) {
            let sent = as_sent(definition);
            self.desk(
                cx,
                DeskEvent::Listed {
                    workflows: vec![WorkflowRow::of(&sent)],
                },
            );
            self.with(cx, |shell, _, cx| {
                shell.open_workflow(definition.id.clone(), cx);
            });
            self.desk(cx, DeskEvent::Opened { view: sent });
            self.hear(cx, runs(definition, vec![row]));
            settle(cx);
        }

        fn watch(&self, cx: &mut TestAppContext, definition: &Definition, watched: RunWatch) {
            self.hear(cx, news(definition, watched));
        }

        /// Presses what is called `id`, and lets its answer come.
        fn press(&self, cx: &mut TestAppContext, id: &'static str) {
            cx.update_window(self.window.into(), |_, window, cx| {
                window.render_frame(cx);
                window.click(id, cx);
            })
            .expect("the window is open");
            settle(cx);
        }

        /// Whether `id` is on screen, as it was last drawn: nothing is drawn for
        /// this.
        fn there(&self, cx: &mut TestAppContext, id: &'static str) -> bool {
            cx.update_window(self.window.into(), |_, window, _| {
                window.try_find(id).is_some()
            })
            .expect("the window is open")
        }
    }

    /// Lets half a second pass, for everything that is still on its way.
    fn settle(cx: &mut TestAppContext) {
        for _ in 0..30 {
            moment(cx);
        }
    }

    /// Sixty of these are a second. What was told to look different is
    /// drawn, once for each time that happens.
    fn moment(cx: &mut TestAppContext) {
        cx.executor().advance_clock(Duration::from_millis(16));
        cx.run_until_parked();
    }

    /// What is built in a second in which nobody does anything.
    fn quiet_second(cx: &mut TestAppContext) -> BTreeMap<Built, usize> {
        settle(cx);
        built_while(cx, |cx| {
            for _ in 0..63 {
                moment(cx);
            }
        })
    }

    /// What was built while `act` ran.
    fn built_while(
        cx: &mut TestAppContext,
        act: impl FnOnce(&mut TestAppContext),
    ) -> BTreeMap<Built, usize> {
        taken();
        act(cx);
        taken()
    }

    fn news(definition: &Definition, watched: RunWatch) -> WorkflowEvent {
        WorkflowEvent::Run {
            run: Box::new(watched),
            made_from: Some(MadeFrom::Kept(definition.clone().into())),
        }
    }

    /// The run waits for the person's answer to the step `of`.
    fn asked(definition: &Definition, run: &RunId, of: &str) -> WorkflowEvent {
        WorkflowEvent::Questions {
            questions: vec![QuestionRow {
                run: run.clone(),
                workflow: definition.id.clone(),
                title: definition.title.clone(),
                wait: WaitId::question(&StepId::from(of), 1),
                words: "Tell Sam about the new invoices?".to_owned(),
                kind: QuestionKind::YesOrNo,
                covers: None,
                expires_at: Some(Timestamp(START + 600_000)),
                when_expired: None,
                answer_goes_to: None,
                who: vec![Who::Me],
                asked_next: Vec::new(),
                content: ContentHash([7; 32]),
                trial: false,
                chat: None,
            }],
            more: 0,
        }
    }

    fn runs(definition: &Definition, runs: Vec<RunRow>) -> WorkflowEvent {
        WorkflowEvent::Runs {
            runs: Box::new(WorkflowRuns {
                workflow: definition.id.clone(),
                runs,
                older: 0,
                not_run: Vec::new(),
            }),
        }
    }

    /// How often `part` was built.
    fn times(built: &BTreeMap<Built, usize>, part: Built) -> usize {
        built.get(&part).copied().unwrap_or_default()
    }

    /// What a person can have open in the pane, by the presses that open it.
    const OPEN: [(&str, &[&str]); 5] = [
        ("the board", &[]),
        ("a card", &["workflow-card-list0"]),
        ("the list of steps", &["workflow-add-top-0"]),
        ("the menu", &["workflow-more"]),
        ("past runs", &["workflow-more", "workflow-past-runs"]),
    ];

    /// Nothing is built in a second, but for the caret: where a person can type
    /// it goes on or off every half a second, and what is round it is built with it.
    fn is_at_rest(built: &BTreeMap<Built, usize>, open: &str, when: &str) {
        let types = matches!(open, "a card" | "the list of steps");
        let most = if types { 3 } else { 0 };
        assert!(
            times(built, Built::Window) <= most,
            "{open} {when}: {built:?}"
        );
    }

    #[gpui_kit::test]
    fn nothing_is_built_while_nothing_happens(cx: &mut TestAppContext) {
        let definition = workflow("w1", 2);
        for (what, presses) in OPEN {
            let stage = Stage::open(cx);
            stage.show(cx, &definition);
            for press in presses {
                stage.press(cx, press);
            }
            is_at_rest(&quiet_second(cx), what, "at rest");
            stage.close(cx);
        }
        for (what, presses) in OPEN {
            let stage = Stage::open(cx);
            stage.show_with(cx, &definition, run_row(0, true));
            let mut asks = run(&definition, 2, StepState::NeedsYou);
            asks.run = run_row(0, true).run;
            stage.watch(cx, &definition, asks.clone());
            stage.hear(cx, asked(&definition, &asks.run, "ask0"));
            let mut waits = run_row(0, true);
            waits.needs_you = true;
            stage.hear(cx, runs(&definition, vec![waits]));
            settle(cx);
            for press in presses {
                stage.press(cx, press);
            }
            is_at_rest(&quiet_second(cx), what, "beside a question");

            let mut over = run(&definition, usize::MAX, StepState::Done);
            over.run = asks.run;
            over.in_progress = false;
            stage.hear(
                cx,
                WorkflowEvent::Questions {
                    questions: Vec::new(),
                    more: 0,
                },
            );
            stage.hear(cx, runs(&definition, vec![run_row(0, false)]));
            stage.watch(cx, &definition, over);
            is_at_rest(&quiet_second(cx), what, "with a run that is over");
            stage.close(cx);
        }
    }

    /// Five connected apps with forty things each, as they are once `phase` is theirs.
    fn busy_apps(phase: McpPhase) -> Vec<McpService> {
        (0..5)
            .map(|app| {
                let tools: Vec<serde_json::Value> = (0..40)
                    .map(|at| {
                        serde_json::json!({ "name": format!("look-up-{at}"),
                            "annotations": { "readOnlyHint": true } })
                    })
                    .collect();
                let mut service = McpService {
                    id: format!("svc-{app}"),
                    name: format!("App {app}"),
                    address: format!("https://app{app}.example.com/mcp"),
                    phase,
                    tools: parse_tool_list(&serde_json::json!({ "tools": tools })),
                    ..McpService::default()
                };
                service.let_workflows(true, false);
                service
            })
            .collect()
    }

    /// An app that connects, waits or drops out says so many times. The pane is built
    /// once for each, as for all news of the services and AIs a person has, and the board
    /// once with it: GPUI draws what lies in a view that is drawn anew. Never more.
    #[gpui_kit::test]
    fn how_an_app_is_doing_builds_the_board_once_at_most(cx: &mut TestAppContext) {
        let stage = Stage::open(cx);
        let definition = workflow("w1", 2);
        let state = McpState {
            services: busy_apps(McpPhase::Connected),
            ..McpState::default()
        };
        stage.tell(cx, Event::Mcp(McpEvent::Loaded(state)));
        stage.show(cx, &definition);
        settle(cx);
        let built = built_while(cx, |cx| {
            for phase in [
                McpPhase::Connecting,
                McpPhase::NeedsSignIn,
                McpPhase::Connecting,
                McpPhase::Connected,
            ] {
                for service in busy_apps(phase) {
                    stage.tell(cx, Event::Mcp(McpEvent::Upsert(service)));
                }
            }
        });
        assert!(times(&built, Built::Pane) <= 4 * 5, "{built:?}");
        assert!(times(&built, Built::Board) <= 4 * 5, "{built:?}");
        // Nor is what an app can do, when no step is in that app.
        let mut changed = busy_apps(McpPhase::Connected).remove(0);
        changed.enabled = false;
        let built = built_while(cx, |cx| {
            stage.tell(cx, Event::Mcp(McpEvent::Upsert(changed)));
        });
        assert!(times(&built, Built::Pane) <= 1, "{built:?}");
        assert!(times(&built, Built::Board) <= 1, "{built:?}");
    }

    /// A frame of the board costs what is in sight, however long the workflow is.
    #[gpui_kit::test]
    fn a_long_workflow_draws_only_the_cards_that_are_near(cx: &mut TestAppContext) {
        let mut drawn = Vec::new();
        for groups in [5, 40] {
            let stage = Stage::open(cx);
            // Five steps each: the longest is 200.
            let definition = workflow("w1", groups);
            stage.show_with(cx, &definition, run_row(0, true));
            let mut watched = run(&definition, 0, StepState::Running);
            watched.run = run_row(0, true).run;
            stage.watch(cx, &definition, watched);
            let built = quiet_second(cx);
            let frames = times(&built, Built::Window);
            assert!((12..=14).contains(&frames), "{built:?}");
            drawn.push(times(&built, Built::Card) / frames);
            stage.close(cx);
        }
        assert!(drawn[1] <= drawn[0] + 2, "cards in each frame: {drawn:?}");
        assert!(drawn[1] <= 40, "cards in each frame: {drawn:?}");
    }

    #[gpui_kit::test]
    fn the_workflows_page_stands_still(cx: &mut TestAppContext) {
        let stage = Stage::open(cx);
        let rows = (0..100)
            .map(|at| WorkflowRow::of(&as_sent(&workflow(&format!("w{at}"), 1))))
            .collect();
        stage.desk(cx, DeskEvent::Listed { workflows: rows });
        stage.with(cx, |shell, _, cx| {
            shell.select_tab(NavTab::Workflows, cx);
        });
        assert_eq!(quiet_second(cx), BTreeMap::new());
    }

    /// The edge over a running step used to have a time of its own, beside that of the
    /// turning icons: the window was built 44 times a second for a run.
    #[gpui_kit::test]
    fn a_running_step_moves_only_when_the_turning_icons_do(cx: &mut TestAppContext) {
        let stage = Stage::open(cx);
        let definition = workflow("w1", 1);
        stage.show_with(cx, &definition, run_row(0, true));
        let mut watched = run(&definition, 0, StepState::Running);
        watched.run = run_row(0, true).run;
        stage.watch(cx, &definition, watched);
        let built = quiet_second(cx);
        let frames = times(&built, Built::Window);
        assert!((12..=14).contains(&frames), "{built:?}");
        assert_eq!(times(&built, Built::Board), frames, "{built:?}");

        cx.update(|cx| cx.set_reduce_motion(true));
        assert_eq!(quiet_second(cx), BTreeMap::new());
    }

    #[gpui_kit::test]
    fn what_is_written_beside_the_pane_does_not_build_it(cx: &mut TestAppContext) {
        let stage = Stage::open(cx);
        stage.show(cx, &workflow("w1", 2));
        stage.with(cx, |shell, window, cx| {
            shell.return_to_message_box(window, cx);
        });
        settle(cx);
        let sidebar =
            |cx: &mut TestAppContext| stage.with(cx, |shell, _, cx| shell.sidebar.read(cx).renders);

        // The first letter makes a draft of it, which other parts may show.
        stage.letter(cx);
        settle(cx);
        let before = sidebar(cx);
        let built = built_while(cx, |cx| {
            for _ in 0..3 {
                stage.letter(cx);
            }
        });
        assert!(times(&built, Built::Window) >= 3, "{built:?}");
        assert_eq!(times(&built, Built::Pane), 0, "{built:?}");
        assert_eq!(
            sidebar(cx),
            before,
            "the sidebar says nothing about a draft"
        );
        assert!(
            stage.there(cx, "workflow-board"),
            "it is on screen all the same"
        );
        let written = stage.with(cx, |shell, _, cx| shell.composer_input.read(cx).value());
        assert_eq!(written.to_string(), "aaaa");

        let session_id = stage.with(cx, |shell, _, _| shell.state.session_id.clone());
        stage.tell(cx, word(&session_id, "The first "));
        settle(cx);
        let built = built_while(cx, |cx| {
            for _ in 0..3 {
                stage.tell(cx, word(&session_id, "word "));
            }
        });
        assert!(times(&built, Built::Window) >= 3, "{built:?}");
        assert_eq!(times(&built, Built::Pane), 0, "{built:?}");

        // It hears of everything else, and of the AI that answers here.
        let built = built_while(cx, |cx| {
            stage.with(cx, |_, _, cx| cx.notify());
        });
        assert_eq!(times(&built, Built::Pane), 1, "{built:?}");
        let built = built_while(cx, |cx| {
            stage.with(cx, |shell, _, cx| {
                shell.models.update(cx, |_, cx| cx.notify());
            });
        });
        assert_eq!(times(&built, Built::Pane), 1, "{built:?}");
    }

    fn word(session_id: &str, text: &str) -> Event {
        Event::AgentChunk {
            session_id: session_id.to_owned(),
            text: text.to_owned(),
        }
    }

    /// A plan the person approved in the chat on screen.
    fn approve(stage: &Stage, cx: &mut TestAppContext) {
        let session_id = stage.with(cx, |shell, _, _| shell.state.session_id.clone());
        let plan = PlanId::new("a");
        let stands = |standing| {
            Event::WorkflowPlan(PlanEvent {
                session_id: session_id.clone(),
                plan: plan.clone(),
                standing,
                assumptions: None,
            })
        };
        stage.tell(cx, stands(PlanStanding::Waiting));
        let lines = ["Look in the folder".to_owned(), "Say how many".to_owned()];
        let card = PlanCard::new(
            plan.clone(),
            Plan::checked(&lines, &[]).expect("a short plan"),
        );
        stage.tell(
            cx,
            Event::AgUiSurface {
                session_id: session_id.clone(),
                widget: AgUiWidget::WorkflowPlan(card),
            },
        );
        stage.tell(cx, stands(PlanStanding::Approved));
    }

    /// The pane is told of a build while the window is being drawn, when what it shows
    /// in that frame can be settled already.
    #[gpui_kit::test]
    fn a_build_takes_the_place_of_an_open_workflow_at_once(cx: &mut TestAppContext) {
        let stage = Stage::open(cx);
        stage.show(cx, &workflow("w1", 1));
        assert!(!stage.there(cx, "workflow-build-plan"));
        approve(&stage, cx);
        moment(cx);
        assert!(stage.there(cx, "workflow-build-plan"));
        assert!(!stage.there(cx, "workflow-board"));
    }

    /// Nothing turns for a person who asked for reduced motion, so the words have to
    /// be brought by themselves.
    #[gpui_kit::test]
    fn a_pane_over_the_chat_keeps_up_with_its_words(cx: &mut TestAppContext) {
        let stage = Stage::sized(cx, 800., 600.);
        cx.update(|cx| cx.set_reduce_motion(true));
        approve(&stage, cx);
        settle(cx);
        assert!(stage.there(cx, "workflow-build-plan"));
        let session_id = stage.with(cx, |shell, _, _| shell.state.session_id.clone());
        let says = |cx: &mut TestAppContext| {
            cx.update_window(stage.window.into(), |_, window, _| {
                window
                    .try_find("workflow-chat-says")
                    .and_then(|line| line.label().map(str::to_owned))
            })
            .expect("the window is open")
        };
        for words in ["I look at the folder.\n\n", "Now I add a step."] {
            stage.tell(cx, word(&session_id, words));
            for _ in 0..6 {
                moment(cx);
            }
            let said = says(cx).expect("the pane covers the chat");
            assert!(said.contains(words.trim()), "{said}");
        }
        let built = built_while(cx, |cx| {
            for _ in 0..50 {
                stage.tell(cx, word(&session_id, "word "));
            }
        });
        // Fifty words in eight tenths of a second.
        assert!(times(&built, Built::Pane) <= 12, "{built:?}");
    }

    fn screen(words: &str) -> ConsoleScreen {
        ConsoleScreen {
            rows: vec![words.to_owned()],
            cols: 80,
            ..ConsoleScreen::default()
        }
    }

    /// What a terminal shows now. A busy one says so 25 times a second.
    fn console(session: &str, console: u32, screen: Option<ConsoleScreen>) -> Event {
        Event::Code(CodeEvent::Console {
            session_id: session.to_owned(),
            console,
            screen,
        })
    }

    #[gpui_kit::test]
    fn a_busy_terminal_behind_the_chat_builds_nothing(cx: &mut TestAppContext) {
        let stage = Stage::open(cx);
        stage.show(cx, &workflow("w1", 2));
        stage.tell(cx, console("s1", 1, Some(screen("$ "))));
        settle(cx);
        let built = built_while(cx, |cx| {
            for line in 0..25 {
                let shown = screen(&format!("line {line}"));
                stage.tell(cx, console("s1", 1, Some(shown)));
            }
        });
        assert_eq!(built, BTreeMap::new());
        // Whoever looks at it next sees it as it is.
        let kept = stage.with(cx, |shell, _, _| {
            shell.state.code.consoles["s1"][&1].rows.clone()
        });
        assert_eq!(kept, ["line 24"]);
    }

    #[gpui_kit::test]
    fn the_words_of_a_coding_agent_behind_the_chat_build_nothing(cx: &mut TestAppContext) {
        let stage = terminal_on_show(cx);
        stage.with(cx, |shell, _, cx| shell.select_tab(NavTab::Chat, cx));
        settle(cx);
        let says = |text: String| {
            Event::Code(CodeEvent::Delta {
                session_id: "s1".into(),
                thinking: false,
                text,
            })
        };
        let built = built_while(cx, |cx| {
            for word in 0..25 {
                stage.tell(cx, says(format!("word {word} ")));
            }
        });
        assert_eq!(built, BTreeMap::new());
    }

    /// The Code page with one session in front, and its terminal under it.
    fn terminal_on_show(cx: &mut TestAppContext) -> Stage {
        let stage = Stage::open(cx);
        stage.with(cx, |shell, _, cx| shell.select_tab(NavTab::Code, cx));
        for event in [
            CodeEvent::Loaded {
                sessions: Vec::new(),
                sandboxed: false,
            },
            CodeEvent::Opened(CodeSessionSummary {
                feature: None,
                last_active: None,
                number: Some(1),
                thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
                engine: None,
                agent: None,
                id: "s1".into(),
                title: "Garden website".into(),
                folder: "/projects/garden".into(),
                mode: PermissionMode::Manual,
                model: None,
                draft: String::new(),
                archived: false,
                device: None,
                language: None,
                worktree_root: None,
                project: None,
                surface: sovra_core::code::Surface::Transcript,
            }),
        ] {
            stage.tell(cx, Event::Code(event));
        }
        settle(cx);
        stage.press(cx, "code-terminal-tab");
        stage.tell(cx, console("s1", 1, Some(screen("$ "))));
        settle(cx);
        stage
    }

    /// What the control called `id` said when the window was drawn last.
    fn said(stage: &Stage, cx: &mut TestAppContext, id: &'static str) -> Option<String> {
        cx.update_window(stage.window.into(), |_, window, _| {
            window
                .try_find(id)
                .and_then(|there| there.label().map(str::to_owned))
        })
        .expect("the window is open")
    }

    #[gpui_kit::test]
    fn a_terminal_on_show_is_drawn_and_nothing_beside_it(cx: &mut TestAppContext) {
        let stage = terminal_on_show(cx);
        let sidebar =
            |cx: &mut TestAppContext| stage.with(cx, |shell, _, cx| shell.sidebar.read(cx).renders);
        let before = sidebar(cx);
        for line in 0..5 {
            let words = format!("line {line}");
            let built = built_while(cx, |cx| {
                stage.tell(cx, console("s1", 1, Some(screen(&words))));
            });
            assert_eq!(times(&built, Built::Window), 1, "{built:?}");
            assert_eq!(said(&stage, cx, "code-console"), Some(words));
        }
        assert_eq!(sidebar(cx), before, "the sidebar says nothing about it");

        // The same agent's second terminal is behind the first one.
        stage.tell(cx, console("s1", 2, Some(screen("$ "))));
        settle(cx);
        assert!(stage.there(cx, "code-console-tabs"), "it opened");
        let built = built_while(cx, |cx| {
            for line in 0..25 {
                let shown = screen(&format!("line {line}"));
                stage.tell(cx, console("s1", 2, Some(shown)));
            }
        });
        assert_eq!(built, BTreeMap::new());

        // A shell that ends says so, and one that closes is gone, seen or not.
        let ended = ConsoleScreen {
            ended: Some("The shell ended.".to_owned()),
            ..screen("bye")
        };
        stage.tell(cx, console("s1", 1, Some(ended)));
        assert!(stage.there(cx, "code-console-again"), "it ended");
        stage.tell(cx, console("s1", 2, None));
        assert!(!stage.there(cx, "code-console-tabs"), "it closed");
    }

    #[gpui_kit::test]
    fn a_terminal_is_as_it_is_now_when_the_person_comes_back_to_it(cx: &mut TestAppContext) {
        let stage = terminal_on_show(cx);
        stage.with(cx, |shell, _, cx| shell.select_tab(NavTab::Chat, cx));
        settle(cx);
        let built = built_while(cx, |cx| {
            for line in 0..25 {
                let shown = screen(&format!("line {line}"));
                stage.tell(cx, console("s1", 1, Some(shown)));
            }
        });
        assert_eq!(built, BTreeMap::new());
        stage.with(cx, |shell, _, cx| shell.select_tab(NavTab::Code, cx));
        moment(cx);
        assert_eq!(said(&stage, cx, "code-console"), Some("line 24".to_owned()));
    }

    /// The deadline of a request is on the real clock.
    fn soon() -> std::time::Instant {
        std::time::Instant::now() + Duration::from_secs(30)
    }

    fn asked_by_a_tool(request: UiRequest) -> Event {
        Event::Development(DevelopmentEvent::UiRequest {
            generation: "one".into(),
            request_id: 1,
            request,
            deadline: soon(),
        })
    }

    #[gpui_kit::test]
    fn a_request_from_outside_builds_nothing_by_itself(cx: &mut TestAppContext) {
        let stage = Stage::open(cx);
        stage.show(cx, &workflow("w1", 2));
        // Neither has been let in, so there is nothing to answer it with.
        let built = built_while(cx, |cx| {
            let id = DeviceId([1; 32]);
            stage.tell(
                cx,
                Event::RemoteControl(Box::new(RemoteEvent::UiRequest {
                    generation: id,
                    phone: id,
                    session: id,
                    request_id: 1,
                    revision: None,
                    request: UiRequest::Inspect {},
                    deadline: soon(),
                })),
            );
            stage.tell(cx, asked_by_a_tool(UiRequest::Inspect {}));
        });
        assert_eq!(built, BTreeMap::new());
    }

    #[gpui_kit::test]
    fn an_answer_shows_the_window_as_it_is_then(cx: &mut TestAppContext) {
        let stage = Stage::open(cx);
        let let_in = DevelopmentState {
            enabled: true,
            generation: Some("one".into()),
            ..DevelopmentState::default()
        };
        stage.tell(cx, Event::Development(DevelopmentEvent::State(let_in)));
        settle(cx);
        while stage.commands.try_recv().is_ok() {}
        let built = built_while(cx, |cx| {
            // Changed without telling anybody, as what a screen shows can be.
            stage.with(cx, |shell, _, _| {
                shell.state.select_tab(NavTab::Workflows);
            });
            stage.tell(cx, asked_by_a_tool(UiRequest::Inspect {}));
        });
        // One for the answer, and one for the person, who is owed what it drew.
        assert_eq!(times(&built, Built::Window), 2, "{built:?}");
        let answer = std::iter::from_fn(|| stage.commands.try_recv().ok())
            .find_map(|command| match command {
                Command::Development(DevelopmentCommand::UiReply { result, .. }) => Some(result),
                _ => None,
            })
            .expect("it is answered")
            .expect("the tool was let in");
        assert!(answer.to_string().contains("workflows-title"), "{answer}");
    }
}
