//! The Training page: one-click start, choices, expert settings, live metrics,
//! the model library and helping, readable in every layout and both themes.
use super::knowledge_profile::settle;
use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AppContext as _, ElementId, ScrollDelta, TestAppContext, WindowHandle, point, px, size,
};
use sovra_core::{
    Command, Event, NavTab,
    chat_group::{FromGroup, SeenBy},
    group::{ContentHash, DeviceId, GroupId},
    models::InterfaceScale,
    training::{
        BaseModel, BucketSettings, CopyState, Delivery, HardwareInfo, HelpingPhase,
        KnowledgeOrigin, KnowledgeOverview, LibraryModel, LrSchedule, MarkedSource, MetricPoint,
        ModelCard, ModelFacts, ModelHeader, ModelOrigin, ModelOutletState, Outlet, PoolSet,
        RepeatCheck, RunGroup, RunSummary, SAMPLE_TEXT, TrainingBase, TrainingCommand,
        TrainingEngineKind, TrainingEvent, TrainingGroup, TrainingHelp, TrainingMetrics,
        TrainingPeer, TrainingPhase, TrainingPlan, TrainingPreset, TrainingProgress,
        TrainingSettings, TrainingSource, TrainingState, Trial, WordsOf,
    },
};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

type Commands = async_channel::Receiver<Command>;
type Events = async_channel::Sender<Event>;

const GIB: u64 = 1024 * 1024 * 1024;
const GROUP: GroupId = GroupId([1; 32]);
const HELPER: DeviceId = DeviceId([2; 32]);
const AWAY: DeviceId = DeviceId([3; 32]);
const WORK: GroupId = GroupId([4; 32]);
const COLLEAGUE: DeviceId = DeviceId([5; 32]);

fn reveal(window: &mut gpui_kit::Window, id: impl Into<ElementId>, cx: &mut gpui_kit::App) {
    let id = id.into();
    for _ in 0..40 {
        window.render_frame(cx);
        let element = window.find(id.clone());
        let bounds = element.bounds();
        let pane = window.find("training-page").bounds();
        assert!(
            bounds.left() >= pane.left() - px(1.) && bounds.right() <= pane.right() + px(1.),
            "{id:?} overflows: {bounds:?} vs {pane:?}"
        );
        // Something taller than the pane only has to start inside it.
        let fits = bounds.bottom() <= pane.bottom() || bounds.size.height > pane.size.height;
        if element.visible() && bounds.top() >= pane.top() && fits {
            return;
        }
        // Bring it to the middle of the pane, or to the top when it is tall.
        let room = (pane.size.height - bounds.size.height).max(px(0.)) / 2.;
        let distance = pane.top() + room - bounds.top();
        window.scroll(
            "training-page",
            ScrollDelta::Pixels(point(px(0.), distance)),
            cx,
        );
    }
    panic!("{id:?} could not be reached");
}

fn click(window: &mut gpui_kit::Window, id: impl Into<ElementId>, cx: &mut gpui_kit::App) {
    let id = id.into();
    reveal(window, id.clone(), cx);
    window.click(id, cx);
    window.render_frame(cx);
}

/// Replaces what a field holds, the way a person selects it all and types.
/// The page hears about it once the surrounding window update has finished.
fn retype(window: &mut gpui_kit::Window, id: &'static str, text: &str, cx: &mut gpui_kit::App) {
    click(window, id, cx);
    window.press("end", cx);
    window.press("shift-home", cx);
    window.input(text, cx);
    window.render_frame(cx);
}

fn label(window: &gpui_kit::Window, id: impl Into<ElementId>) -> String {
    let id = id.into();
    window
        .find(id.clone())
        .label()
        .unwrap_or_else(|| panic!("{id:?} has an accessible name"))
        .to_owned()
}

fn take(commands: &Commands) -> TrainingCommand {
    std::iter::from_fn(|| commands.try_recv().ok())
        .find_map(|command| match command {
            Command::Training(command) => Some(command),
            _ => None,
        })
        .expect("a training command")
}

fn started(commands: &Commands) -> TrainingPlan {
    match take(commands) {
        TrainingCommand::Start(plan) => *plan,
        other => panic!("expected a start, got {other:?}"),
    }
}

fn nothing(commands: &Commands, why: &str) {
    let sent: Vec<Command> = std::iter::from_fn(|| commands.try_recv().ok())
        .filter(|command| matches!(command, Command::Training(_)))
        .collect();
    assert!(sent.is_empty(), "{why}: {sent:?}");
}

fn publish(events: &Events, state: &TrainingState, cx: &mut TestAppContext) {
    events
        .send_blocking(Event::Training(TrainingEvent::new(state.clone())))
        .expect("the training page is open");
    settle(cx);
}

fn open(
    cx: &mut TestAppContext,
    (width, height, scale): (f32, f32, u16),
    mode: ThemeMode,
) -> (WindowHandle<Root>, Commands, Events) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
        Theme::change(mode, None, cx);
    });
    let window = cx.open_window(size(px(width), px(height)), |window, cx| {
        let shell = cx.new(|cx| {
            let mut shell = Shell::new(0, window, cx);
            shell.select_tab(NavTab::Training, cx);
            shell
        });
        Root::new(shell, window, cx)
    });
    assert_eq!(take(&commands), TrainingCommand::Load);
    (window, commands, events)
}

fn hardware() -> HardwareInfo {
    HardwareInfo {
        os: "Test OS 12 with a long edition name".into(),
        arch: "x86_64".into(),
        cpu: "Example Processor 7 3700X Eight-Core With A Long Name".into(),
        physical_cores: 2,
        logical_cores: 4,
        memory_total_bytes: 8 * GIB,
        memory_available_bytes: 3 * GIB,
        gpu_memory_bytes: 0,
        engine: TrainingEngineKind::Cpu,
        engine_name: "Built-in processor engine".into(),
        gpus: Vec::new(),
    }
}

fn group() -> TrainingGroup {
    TrainingGroup {
        id: GROUP,
        name: "Our family training group".into(),
        this_device: DeviceId([1; 32]),
        peers: vec![
            TrainingPeer {
                device: HELPER,
                name: "A family member · a computer with a very long friendly name".repeat(2),
                online: true,
                helping: true,
                rounds: 3,
            },
            TrainingPeer {
                device: AWAY,
                name: "Grandad · Old laptop".into(),
                online: false,
                helping: false,
                rounds: 0,
            },
        ],
    }
}

fn work() -> TrainingGroup {
    TrainingGroup {
        id: WORK,
        name: "Work".into(),
        this_device: DeviceId([1; 32]),
        peers: vec![TrainingPeer {
            device: COLLEAGUE,
            name: "Priya · Office PC".into(),
            online: true,
            helping: false,
            rounds: 0,
        }],
    }
}

fn with_family() -> RunGroup {
    RunGroup::With {
        id: GROUP,
        name: group().name,
    }
}

fn model(tag: u8, base: BaseModel, name: &str, origin: ModelOrigin) -> LibraryModel {
    let header = ModelHeader {
        rounds: 300,
        tokens: 76_800,
        loss_milli: Some(1_710),
        check_loss_milli: Some(2_250),
        ..ModelHeader::fresh(base)
    };
    let architecture = header.architecture;
    let facts = ModelFacts {
        id: ContentHash([tag; 32]),
        header,
        parameters: architecture.parameters() as u64,
        bytes: architecture.file_len() as u64,
    };
    let here = origin == ModelOrigin::TrainedHere;
    LibraryModel {
        card: ModelCard::from_facts(
            &facts,
            name.into(),
            "A family member · a computer with a very long friendly name".into(),
            origin,
            (!here).then_some(GROUP),
            u64::from(tag),
        ),
        saved_at: format!("/test/training/models/{}/{tag}.model", "a".repeat(120)),
        delivery: Vec::new(),
        words_of: WordsOf::default(),
    }
}

fn library() -> Vec<LibraryModel> {
    let mut shared = model(
        9,
        BaseModel::Small,
        "A model with a name as long as a name may be, sixty letters.",
        ModelOrigin::TrainedHere,
    );
    shared.card.group = Some(GROUP);
    shared.delivery = vec![
        Delivery {
            device: HELPER,
            name: "A family member · Desktop".into(),
            delivered: true,
        },
        Delivery {
            device: AWAY,
            name: "Grandad · Old laptop".into(),
            delivered: false,
        },
    ];
    vec![
        shared,
        model(
            8,
            BaseModel::Starter,
            "Garden letters",
            ModelOrigin::TrainedHere,
        ),
        model(
            7,
            BaseModel::Medium,
            "Family stories",
            ModelOrigin::Received { from: HELPER },
        ),
    ]
}

fn bucket() -> BucketSettings {
    BucketSettings {
        endpoint: "https://s3.eu-west-2.amazonaws.com".into(),
        region: "eu-west-2".into(),
        bucket: "family-models".into(),
        folder: "sovra/finished-models-from-the-kitchen-laptop".into(),
        access_key_id: "AKIAEXAMPLEKEY".into(),
    }
}

/// A saved bucket, with the first model in it and in Ollama, and the second
/// one's backup refused.
fn copies() -> ModelOutletState {
    let mut outlets = ModelOutletState {
        bucket: Some(bucket()),
        bucket_key_saved: true,
        backup_automatically: true,
        ollama_automatically: true,
        ..ModelOutletState::default()
    };
    outlets.record(
        ContentHash([9; 32]),
        Outlet::Bucket,
        CopyState::Done {
            place: format!(
                "family-models/sovra/{}.model",
                "a-long-model-name-".repeat(4)
            ),
            at_unix_ms: 1,
        },
    );
    outlets.record(
        ContentHash([9; 32]),
        Outlet::Ollama,
        CopyState::Done {
            place: "sovra-a-model-with-a-name-as-long-as-a-name-may-be-0909".into(),
            at_unix_ms: 1,
        },
    );
    outlets.record(
        ContentHash([8; 32]),
        Outlet::Bucket,
        CopyState::Failed(
            "The storage service refused the upload. Check that the keys may write to this bucket and folder. (It answered 403 AccessDenied.)".into(),
        ),
    );
    // The first model learned its text by heart; the second did not.
    outlets.record_check(
        ContentHash([9; 32]),
        RepeatCheck::from_matches(&[64, 64, 40, 0], 24),
    );
    outlets.record_check(
        ContentHash([8; 32]),
        RepeatCheck::from_matches(&[3, 5, 0, 1], 24),
    );
    outlets
}

fn metrics() -> TrainingMetrics {
    let mut metrics = TrainingMetrics::default();
    for round in 1..=30u32 {
        metrics.push(MetricPoint {
            round,
            loss_milli: 5_500 - round * 100,
            check_loss_milli: (round == 1 || round % 5 == 0).then_some(5_600 - round * 90),
            lr_micro: 5_000,
            tokens_per_second: 27_500,
        });
    }
    metrics.observe(4_000, 2_000_000);
    metrics.set_sample(
        "The garden was qu et and the brds sang in the".as_bytes(),
        30,
    );
    metrics
}

fn ready() -> TrainingState {
    TrainingState {
        phase: TrainingPhase::Ready,
        hardware: Some(hardware()),
        ..TrainingState::default()
    }
}

fn running(plan: &TrainingPlan) -> TrainingState {
    let architecture = BaseModel::Small.architecture();
    TrainingState {
        phase: TrainingPhase::Running,
        progress: TrainingProgress {
            rounds: 30,
            total_rounds: plan.settings.rounds,
            tokens: 7_680,
            loss_milli: Some(2_500),
        },
        saved_at: Some("/test/training/run.train".into()),
        plan: Some(plan.summary(architecture, SAMPLE_TEXT.len())),
        metrics: metrics(),
        ..ready()
    }
}

const SIZES: [(f32, f32, u16); 3] = [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)];
const DESK: (f32, f32, u16) = (1280., 820., 100);

const SETTING_IDS: [&str; 19] = [
    "training-setting-rounds",
    "training-setting-packet",
    "training-setting-windows",
    "training-setting-steps",
    "training-setting-round-step",
    "training-setting-warmup",
    "training-setting-learning-rate",
    "training-setting-weight-decay",
    "training-setting-step-limit",
    "training-setting-check-share",
    "training-setting-check-every",
    "training-setting-stalled",
    "training-setting-variety",
    "training-setting-sample-length",
    "training-setting-seed",
    "training-setting-threads",
    "training-setting-lag",
    "training-setting-lag-discount",
    "training-setting-lease",
];

#[gpui_kit::test]
fn every_part_of_the_training_page_fits_each_layout(cx: &mut TestAppContext) {
    for layout in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (window, commands, events) = open(cx, layout, mode);
            // Before the runtime answers, the page already stands.
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "training-hardware-advice", cx);
                reveal(window, "training-start", cx);
            })
            .expect("window open");

            let mut state = ready();
            publish(&events, &state, cx);
            cx.update_window(window.into(), |_, window, cx| {
                for id in [
                    "training-hardware-computer",
                    "training-hardware-processor",
                    "training-hardware-cores",
                    "training-hardware-memory",
                    "training-hardware-engine",
                    "training-hardware-advice",
                    "training-refresh",
                    "training-source-sample",
                    "training-source-text",
                    "training-source-file",
                    "training-sample-preview",
                    "training-base-starter",
                    "training-base-small",
                    "training-base-medium",
                    "training-base-large",
                    "training-preset-quick",
                    "training-preset-balanced",
                    "training-preset-thorough",
                    "training-name",
                    "training-models-empty",
                    "training-outlets",
                    "training-outlet-ollama",
                    "training-outlet-backup",
                    "training-bucket-endpoint",
                    "training-bucket-secret",
                    "training-bucket-save",
                    "training-helper-status",
                ] {
                    reveal(window, id, cx);
                }
                click(window, "training-source-text", cx);
                reveal(window, "training-text", cx);
                reveal(window, "training-plan-problem", cx);
                click(window, "training-source-sample", cx);
                click(window, "training-advanced-toggle", cx);
                for id in SETTING_IDS {
                    reveal(window, id, cx);
                }
                for id in [
                    "training-reset",
                    "training-schedule-steady",
                    "training-schedule-ease",
                    "training-schedule-warmup",
                    "training-optimizer-sgd",
                    "training-optimizer-adam",
                ] {
                    reveal(window, id, cx);
                }
                // The simple path: one press, sent once.
                click(window, "training-start", cx);
                window.click("training-start", cx);
            })
            .expect("window open");
            let plan = started(&commands);
            assert_eq!(plan, TrainingPlan::recommended(&hardware(), None));
            nothing(&commands, "a pending start must not submit twice");

            state = TrainingState {
                groups: vec![group()],
                sharing: Some(GROUP),
                run_group: with_family(),
                helped_rounds: 3,
                models: library(),
                outlets: copies(),
                trial: Some(Trial {
                    model: ContentHash([9; 32]),
                    prompt: "The garden".into(),
                    output: Some(" grows quietly behind the house and the birds".repeat(4)),
                    running: false,
                }),
                ..running(&plan)
            };
            publish(&events, &state, cx);
            cx.update_window(window.into(), |_, window, cx| {
                let live = window.find("training-live").bounds();
                let choices = window.find("training-hardware").bounds();
                assert!(
                    live.top() < choices.top(),
                    "a run in progress is shown above the choices"
                );
                for id in [
                    "training-status",
                    "training-chart",
                    "training-tile-round",
                    "training-tile-speed",
                    "training-tile-time",
                    "training-tile-loss",
                    "training-tile-check",
                    "training-tile-helpers",
                    "training-sample",
                    "training-sharing-status",
                    "training-pause",
                    "training-resume",
                    "training-stop",
                    "training-stop-sharing",
                    "training-group-switch",
                    "training-group-members",
                ] {
                    reveal(window, id, cx);
                }
                for index in 0..3usize {
                    reveal(window, ("training-base-continue", index), cx);
                    reveal(window, ("training-model", index), cx);
                    reveal(window, ("training-model-try", index), cx);
                    reveal(window, ("training-model-copy", index), cx);
                }
                reveal(window, ("training-model-delivery", 0usize), cx);
                reveal(window, ("training-model-share", 1usize), cx);
                reveal(window, ("training-model-backup", 0usize), cx);
                reveal(window, ("training-model-ollama", 0usize), cx);
                reveal(window, ("training-model-backup-state", 0usize), cx);
                reveal(window, ("training-model-ollama-state", 0usize), cx);
                reveal(window, ("training-model-privacy", 0usize), cx);
                reveal(window, ("training-model-privacy", 1usize), cx);
                reveal(window, "training-bucket-saved", cx);
                reveal(window, "training-bucket-change", cx);
                click(window, ("training-model-try", 0usize), cx);
                reveal(window, "training-try-prompt", cx);
                reveal(window, "training-try-run", cx);
                reveal(window, "training-try-output", cx);
                reveal(window, ("training-help-peer", 0usize), cx);
                click(window, "training-pause", cx);
            })
            .expect("window open");
            assert_eq!(take(&commands), TrainingCommand::Pause);

            state = TrainingState {
                phase: TrainingPhase::Complete,
                sharing: None,
                helping: Some(TrainingHelp {
                    group: GROUP,
                    peer: group().peers[0].clone(),
                    phase: HelpingPhase::Working,
                    accepted_rounds: 12,
                    progress: Some(TrainingProgress {
                        rounds: 40,
                        total_rounds: 800,
                        tokens: 20_480,
                        loss_milli: Some(3_100),
                    }),
                    run: Some(RunSummary {
                        name: "A model with a name as long as a name may be, sixty letters.".into(),
                        base: BaseModel::Medium,
                        architecture: BaseModel::Medium.architecture(),
                        rounds: 40,
                        total_rounds: 800,
                    }),
                    notice: Some("The other computer is offline. Waiting for it to return.".into()),
                }),
                notice: Some(
                    "Family stories from A family member · Desktop is now in Your models.".into(),
                ),
                error: Some(
                    "Training could not finish this step. The last saved step is kept.".into(),
                ),
                ..state
            };
            publish(&events, &state, cx);
            cx.update_window(window.into(), |_, window, cx| {
                let live = window.find("training-live").bounds();
                let choices = window.find("training-hardware").bounds();
                assert!(
                    live.top() > choices.top(),
                    "a finished run makes way for the next one's choices"
                );
                for id in [
                    "training-notice",
                    "training-error",
                    "training-helper-status",
                ] {
                    reveal(window, id, cx);
                }
                click(window, "training-stop-help", cx);
            })
            .expect("window open");
            assert_eq!(take(&commands), TrainingCommand::StopHelping);
        }
    }
}

#[gpui_kit::test]
fn preset_starting_point_and_group_switch_change_the_plan(cx: &mut TestAppContext) {
    let (window, commands, events) = open(cx, DESK, ThemeMode::Light);
    let state = TrainingState {
        groups: vec![group()],
        models: library(),
        ..ready()
    };
    publish(&events, &state, cx);
    // In a group the switch starts on, so one press trains with the group.
    cx.update_window(window.into(), |_, window, cx| {
        assert_eq!(
            label(window, "training-group-switch"),
            "Train with my group: on"
        );
        assert_eq!(
            label(window, "training-preset-balanced"),
            "Balanced: chosen"
        );
        assert_eq!(label(window, "training-base-small"), "Small: chosen");
        assert!(label(window, "training-group-members").contains("1 helping now"));
        click(window, "training-start", cx);
    })
    .expect("window open");
    assert_eq!(
        started(&commands),
        TrainingPlan::recommended(&hardware(), Some(GROUP))
    );

    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        click(window, "training-preset-quick", cx);
        click(window, "training-base-starter", cx);
        click(window, "training-group-switch", cx);
        assert_eq!(
            label(window, "training-group-switch"),
            "Train with my group: off"
        );
        click(window, "training-start", cx);
    })
    .expect("window open");
    let plan = started(&commands);
    assert_eq!(
        plan,
        TrainingPlan {
            name: "My Starter model".into(),
            base: TrainingBase::Fresh(BaseModel::Starter),
            source: TrainingSource::Sample,
            preset: Some(TrainingPreset::Quick),
            settings: TrainingSettings::recommended(
                TrainingPreset::Quick,
                BaseModel::Starter.architecture(),
                SAMPLE_TEXT.len(),
                &hardware(),
            ),
            group: None,
        }
    );

    // Continuing a library model keeps its shape; Large never trains with the group.
    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        click(window, "training-group-switch", cx);
        click(window, "training-preset-thorough", cx);
        click(window, ("training-base-continue", 2usize), cx);
        click(window, "training-start", cx);
    })
    .expect("window open");
    let plan = started(&commands);
    assert_eq!(plan.base, TrainingBase::Continue(ContentHash([7; 32])));
    assert_eq!(plan.name, "Family stories, continued");
    assert_eq!(plan.group, Some(GROUP));
    assert_eq!(
        plan.settings,
        TrainingSettings::recommended(
            TrainingPreset::Thorough,
            BaseModel::Medium.architecture(),
            SAMPLE_TEXT.len(),
            &hardware(),
        )
    );

    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        click(window, "training-base-large", cx);
        assert_eq!(window.find("training-group-switch").disabled(), Some(true));
        retype(window, "training-name", "Big one", cx);
    })
    .expect("window open");
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        click(window, "training-start", cx);
    })
    .expect("window open");
    let plan = started(&commands);
    assert_eq!(plan.base, TrainingBase::Fresh(BaseModel::Large));
    assert_eq!(plan.name, "Big one");
    assert_eq!(plan.group, None);
}

#[gpui_kit::test]
fn with_two_groups_training_goes_to_the_one_that_was_chosen_by_name(cx: &mut TestAppContext) {
    for layout in SIZES {
        let (window, commands, events) = open(cx, layout, ThemeMode::Light);
        let state = TrainingState {
            groups: vec![group(), work()],
            models: library(),
            ..ready()
        };
        publish(&events, &state, cx);
        // Nobody is chosen for the person: one press trains on this computer alone.
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "training-group-switch", cx);
            assert_eq!(
                label(window, "training-group-switch"),
                "Train with one of my groups: off"
            );
            assert!(window.try_find("training-group-which").is_none());
            assert!(window.try_find("training-group-members").is_none());
            assert_eq!(label(window, "training-start"), "Start training");
            click(window, "training-start", cx);
        })
        .expect("window open");
        assert_eq!(started(&commands).group, None);

        // Switched on, it waits for a name.
        publish(&events, &state, cx);
        cx.update_window(window.into(), |_, window, cx| {
            click(window, "training-group-switch", cx);
            assert_eq!(
                label(window, "training-group-switch"),
                "Train with one of my groups: on"
            );
            reveal(window, "training-plan-problem", cx);
            assert_eq!(
                label(window, "training-plan-problem"),
                "Choose which group to train with, or switch it off."
            );
            assert_eq!(window.find("training-start").disabled(), Some(true));
            click(window, "training-start", cx);
            for index in 0..2usize {
                reveal(window, ("training-group-choice", index), cx);
            }
            assert_eq!(
                label(window, ("training-group-choice", 1usize)),
                "Train with Work"
            );
            click(window, ("training-group-choice", 1usize), cx);
            assert_eq!(
                label(window, ("training-group-choice", 1usize)),
                "Train with Work: chosen"
            );
            assert_eq!(
                label(window, "training-group-switch"),
                "Train with Work: on"
            );
            assert!(window.try_find("training-plan-problem").is_none());
            reveal(window, "training-group-members", cx);
            assert!(label(window, "training-group-members").contains("in Work"));
        })
        .expect("window open");
        nothing(&commands, "nothing starts before a group is chosen");

        // The Groups page changes meanwhile: it is still Work, and the button says so.
        let mut later = state.clone();
        later.groups.reverse();
        publish(&events, &later, cx);
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "training-start", cx);
            assert_eq!(label(window, "training-start"), "Start training with Work");
            click(window, "training-start", cx);
        })
        .expect("window open");
        assert_eq!(started(&commands).group, Some(WORK));

        // This computer leaves Work. The group that remains was not chosen.
        later.groups = vec![group()];
        publish(&events, &later, cx);
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, "training-group-switch", cx);
            assert_eq!(
                label(window, "training-group-switch"),
                "Train with my group: off"
            );
            click(window, "training-start", cx);
        })
        .expect("window open");
        assert_eq!(started(&commands).group, None);
    }
}

/// A name as long as a group can have stays on the page, and its words switch too.
#[gpui_kit::test]
fn the_longest_name_of_a_group_fits_on_the_page(cx: &mut TestAppContext) {
    for layout in SIZES {
        let (window, _commands, events) = open(cx, layout, ThemeMode::Dark);
        let mut long = work();
        long.name = "The neighbours ".repeat(6)[..80].to_owned();
        let state = TrainingState {
            groups: vec![group(), long.clone()],
            models: library(),
            ..ready()
        };
        publish(&events, &state, cx);
        cx.update_window(window.into(), |_, window, cx| {
            click(window, "training-group-switch-words", cx);
            click(window, ("training-group-choice", 1usize), cx);
            reveal(window, "training-group-switch-words", cx);
            reveal(window, "training-start", cx);
            assert_eq!(
                label(window, "training-start"),
                format!("Start training with {}", long.name)
            );
            click(window, ("training-model-share", 1usize), cx);
            reveal(window, ("training-share-with", 1usize), cx);
            click(window, "training-group-switch-words", cx);
            assert_eq!(label(window, "training-start"), "Start training");
        })
        .expect("window open");
    }
}

/// Two groups, and one of them could not be opened today.
#[gpui_kit::test]
fn a_group_is_named_when_another_one_could_not_be_opened(cx: &mut TestAppContext) {
    let (window, commands, events) = open(cx, DESK, ThemeMode::Dark);
    let state = TrainingState {
        groups: vec![work()],
        group_missing: true,
        ..ready()
    };
    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        reveal(window, "training-group-switch", cx);
        assert_eq!(
            label(window, "training-group-switch"),
            "Train with one of my groups: off"
        );
        click(window, "training-group-switch", cx);
        assert_eq!(window.find("training-start").disabled(), Some(true));
        click(window, ("training-group-choice", 0usize), cx);
        assert_eq!(label(window, "training-start"), "Start training with Work");
        click(window, "training-start", cx);
    })
    .expect("window open");
    assert_eq!(started(&commands).group, Some(WORK));
}

#[gpui_kit::test]
fn advanced_edits_reach_the_plan_and_a_wrong_value_blocks_start(cx: &mut TestAppContext) {
    let (window, commands, events) = open(cx, DESK, ThemeMode::Dark);
    let state = ready();
    publish(&events, &state, cx);
    let recommended = TrainingPlan::recommended(&hardware(), None);
    cx.update_window(window.into(), |_, window, cx| {
        assert!(window.try_find("training-setting-rounds").is_none());
        click(window, "training-advanced-toggle", cx);
        assert!(window.try_find("training-preset-custom").is_none());
        retype(window, "training-setting-rounds", "1234", cx);
        retype(window, "training-setting-round-step", "0.002", cx);
        retype(window, "training-setting-seed", "7", cx);
    })
    .expect("window open");
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        click(window, "training-schedule-steady", cx);
        click(window, "training-optimizer-sgd", cx);
        // Editing makes the preset Custom.
        reveal(window, "training-preset-custom", cx);
        assert_eq!(label(window, "training-preset-balanced"), "Choose Balanced");
        click(window, "training-start", cx);
    })
    .expect("window open");
    let plan = started(&commands);
    assert_eq!(plan.preset, None);
    assert_eq!(
        plan.settings,
        TrainingSettings {
            rounds: 1234,
            outer_learning_rate_micro: 2_000,
            seed: 7,
            schedule: LrSchedule::Constant,
            optimizer: sovra_core::training::LocalOptimizer::Sgd,
            ..recommended.settings
        }
    );

    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        retype(window, "training-setting-rounds", "5", cx);
    })
    .expect("window open");
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        let problem = label(window, "training-plan-problem");
        assert_eq!(problem, "Rounds must be between 20 and 100,000.");
        assert_eq!(label(window, "training-advanced-problem"), problem);
        assert_eq!(window.find("training-start").disabled(), Some(true));
        click(window, "training-start", cx);
    })
    .expect("window open");
    nothing(&commands, "a wrong setting must block Start");

    cx.update_window(window.into(), |_, window, cx| {
        // Letters are not accepted by a number field; an empty one says so.
        retype(window, "training-setting-rounds", "lots", cx);
        click(window, "training-setting-rounds", cx);
        window.press("end", cx);
        window.press("shift-home", cx);
        window.press("backspace", cx);
    })
    .expect("window open");
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        assert_eq!(
            label(window, "training-plan-problem"),
            "Rounds needs a number."
        );
        click(window, "training-reset", cx);
        assert!(window.try_find("training-plan-problem").is_none());
        assert!(window.try_find("training-preset-custom").is_none());
        assert_eq!(
            label(window, "training-preset-balanced"),
            "Balanced: chosen"
        );
        click(window, "training-start", cx);
    })
    .expect("window open");
    assert_eq!(started(&commands), recommended);
}

fn marked() -> KnowledgeOverview {
    KnowledgeOverview {
        sources: vec![
            MarkedSource {
                origin: KnowledgeOrigin::Folder,
                name: "Family recipes from the blue notebook and the kitchen drawer".into(),
                bytes: 180_000,
            },
            MarkedSource {
                origin: KnowledgeOrigin::SavedWork,
                name: "Letter to Ann".into(),
                bytes: 2_000,
            },
            MarkedSource {
                origin: KnowledgeOrigin::AboutYou,
                name: "About you".into(),
                bytes: 600,
            },
        ],
        more_sources: 4,
        bytes: 182_600,
        trimmed: true,
    }
}

#[gpui_kit::test]
fn what_you_marked_is_shown_checked_and_becomes_the_plans_source(cx: &mut TestAppContext) {
    for layout in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (window, commands, events) = open(cx, layout, mode);
            let mut state = ready();
            publish(&events, &state, cx);
            cx.update_window(window.into(), |_, window, cx| {
                click(window, "training-source-knowledge", cx);
                assert_eq!(
                    label(window, "training-knowledge-summary"),
                    "Checking what you marked…"
                );
            })
            .expect("window open");
            // Choosing it reads the marks, so changes made in Knowledge show.
            assert_eq!(take(&commands), TrainingCommand::CheckKnowledge);

            state.knowledge = Some(KnowledgeOverview::default());
            publish(&events, &state, cx);
            cx.update_window(window.into(), |_, window, cx| {
                assert!(
                    label(window, "training-knowledge-summary")
                        .starts_with("Nothing is marked yet")
                );
                assert!(label(window, "training-plan-problem").contains("OK to train on"));
                click(window, "training-knowledge-pool", cx);
                click(window, "training-start", cx);
            })
            .expect("window open");
            nothing(&commands, "nothing marked: no pool folder and no start");

            state.knowledge = Some(marked());
            state.pool_set = Some(PoolSet {
                folder: "/home/someone/.local/share/sovraharness/training/knowledge-set".into(),
                parts: 2,
                bytes: 1_500_000,
                written_at_ms: 1,
            });
            publish(&events, &state, cx);
            cx.update_window(window.into(), |_, window, cx| {
                assert_eq!(
                    label(window, "training-knowledge-summary"),
                    "7 places marked · 0.2 MB of text"
                );
                for index in 0..3usize {
                    reveal(window, ("training-knowledge-source", index), cx);
                }
                assert!(
                    label(window, ("training-knowledge-source", 1usize))
                        .contains("Saved work · Letter to Ann")
                );
                reveal(window, "training-knowledge-refresh", cx);
                assert!(label(window, "training-knowledge-pool-ready").contains("2 parts"));
                click(window, "training-knowledge-pool", cx);
            })
            .expect("window open");
            assert_eq!(take(&commands), TrainingCommand::PrepareForPool);

            publish(&events, &state, cx);
            cx.update_window(window.into(), |_, window, cx| {
                click(window, "training-start", cx);
            })
            .expect("window open");
            assert_eq!(started(&commands).source, TrainingSource::Knowledge);
        }
    }
}

#[gpui_kit::test]
fn pasted_text_and_a_chosen_file_become_the_plans_source(cx: &mut TestAppContext) {
    let (window, commands, events) = open(cx, DESK, ThemeMode::Light);
    let state = ready();
    publish(&events, &state, cx);
    let pasted = "Once upon a time there was a small model that learned to write.";
    cx.update_window(window.into(), |_, window, cx| {
        click(window, "training-source-text", cx);
        assert!(
            window
                .elements()
                .iter()
                .any(|element| element.label() == Some("Text for training"))
        );
        assert!(label(window, "training-plan-problem").starts_with("Paste a few sentences"));
        click(window, "training-start", cx);
    })
    .expect("window open");
    nothing(&commands, "no text, no start");
    cx.update_window(window.into(), |_, window, cx| {
        click(window, "training-text", cx);
        window.input(pasted, cx);
        window.render_frame(cx);
    })
    .expect("window open");
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        assert_eq!(
            window
                .try_find("training-plan-problem")
                .and_then(|problem| problem.label().map(str::to_owned)),
            None
        );
        click(window, "training-start", cx);
    })
    .expect("window open");
    assert_eq!(
        started(&commands).source,
        TrainingSource::Text(pasted.into())
    );

    // The file is picked with the system dialog; only its path is passed on.
    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        click(window, "training-source-file", cx);
    })
    .expect("window open");
    cx.simulate_path_prompt_response(|options| {
        assert!(options.files && !options.directories && !options.multiple);
        Some(vec!["/notes/diary.txt".into()])
    });
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            label(window, "training-file-name"),
            "Chosen file: diary.txt"
        );
        click(window, "training-choose-file", cx);
    })
    .expect("window open");
    cx.simulate_path_prompt_response(|_| Some(vec!["/notes/holiday.png".into()]));
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(label(window, "training-file-notice").contains(".txt or .md"));
        assert_eq!(
            label(window, "training-file-name"),
            "Chosen file: diary.txt"
        );
        click(window, "training-start", cx);
    })
    .expect("window open");
    assert_eq!(
        started(&commands).source,
        TrainingSource::File("/notes/diary.txt".into())
    );
}

#[gpui_kit::test]
fn live_metrics_and_run_controls_follow_the_runtime(cx: &mut TestAppContext) {
    let (window, commands, events) = open(cx, DESK, ThemeMode::Dark);
    let plan = TrainingPlan::recommended(&hardware(), Some(GROUP));
    let mut state = TrainingState {
        groups: vec![group()],
        sharing: Some(GROUP),
        run_group: with_family(),
        helped_rounds: 3,
        ..running(&plan)
    };
    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        assert_eq!(
            label(window, "training-status"),
            "Learning with your group · round 30 of 452."
        );
        assert_eq!(label(window, "training-tile-round"), "Round: 30 of 452");
        assert_eq!(
            label(window, "training-tile-speed"),
            "Speed: 27,500 letters a second"
        );
        assert_eq!(
            label(window, "training-tile-time"),
            "Time left: about a minute"
        );
        assert_eq!(label(window, "training-tile-loss"), "Loss: 2.500");
        assert_eq!(label(window, "training-tile-check"), "Check loss: 2.900");
        assert_eq!(
            label(window, "training-tile-helpers"),
            "Helpers: 1 helping now, 3 rounds given"
        );
        assert_eq!(
            label(window, "training-chart"),
            "Loss chart. At round 30 the learning loss is 2.500 and the check loss is 2.900."
        );
        assert!(window.find("training-chart").visible());
        assert_eq!(
            label(window, "training-sample"),
            "The garden was qu et and the brds sang in the"
        );
        assert!(label(window, "training-sharing-status").contains("3 rounds"));
        // Choices are locked while it runs, and a finished run cannot resume.
        assert_eq!(window.find("training-start").disabled(), Some(true));
        click(window, "training-resume", cx);
        click(window, "training-stop-sharing", cx);
    })
    .expect("window open");
    assert_eq!(take(&commands), TrainingCommand::StopSharing);
    nothing(&commands, "a running run has nothing to resume");

    state.sharing = None;
    state.run_group = RunGroup::Alone;
    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        assert!(window.try_find("training-stop-sharing").is_none());
        click(window, "training-pause", cx);
    })
    .expect("window open");
    assert_eq!(take(&commands), TrainingCommand::Pause);

    state.phase = TrainingPhase::Paused;
    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        assert!(label(window, "training-status").starts_with("Paused"));
        click(window, "training-pause", cx);
        click(window, "training-resume", cx);
    })
    .expect("window open");
    assert_eq!(take(&commands), TrainingCommand::Resume);
    nothing(&commands, "a paused run cannot be paused again");

    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        click(window, "training-stop", cx);
    })
    .expect("window open");
    assert_eq!(take(&commands), TrainingCommand::Stop);

    state.phase = TrainingPhase::Complete;
    state.progress.rounds = state.progress.total_rounds;
    state.metrics.eta_ms = None;
    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        assert!(label(window, "training-status").starts_with("Finished"));
        assert_eq!(label(window, "training-tile-time"), "Time left: Done");
        click(window, "training-resume", cx);
        click(window, "training-pause", cx);
        click(window, "training-stop", cx);
        // The next run can start straight away.
        assert_ne!(window.find("training-start").disabled(), Some(true));
    })
    .expect("window open");
    nothing(&commands, "a finished run takes no more run commands");

    // A run with no held-back text draws one line and says the check is off.
    let mut unchecked = plan;
    unchecked.settings.check_share_percent = 0;
    let mut state = running(&unchecked);
    state.metrics = TrainingMetrics::default();
    for round in 1..=3u32 {
        state.metrics.push(MetricPoint {
            round,
            loss_milli: 5_000 - round * 100,
            check_loss_milli: None,
            lr_micro: 5_000,
            tokens_per_second: 0,
        });
    }
    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(label(window, "training-tile-check"), "Check loss: Off");
        assert_eq!(label(window, "training-tile-speed"), "Speed: Measuring…");
        assert_eq!(
            label(window, "training-chart"),
            "Loss chart. At round 3 the learning loss is 4.700."
        );
        assert!(label(window, "training-sample").starts_with("The first sample"));
    })
    .expect("window open");
}

/// The page always says with whom a run is, and why it is with nobody.
#[gpui_kit::test]
fn a_run_says_which_group_it_is_with_and_why_it_goes_on_alone(cx: &mut TestAppContext) {
    for layout in SIZES {
        let (window, commands, events) = open(cx, layout, ThemeMode::Light);
        let plan = TrainingPlan::recommended(&hardware(), Some(WORK));
        let with_work = RunGroup::With {
            id: WORK,
            name: "Work".into(),
        };
        let run = |phase, sharing, run_group: &RunGroup| TrainingState {
            phase,
            groups: vec![group(), work()],
            sharing,
            run_group: run_group.clone(),
            ..running(&plan)
        };
        let words = |state: &TrainingState, cx: &mut TestAppContext| {
            publish(&events, state, cx);
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "training-sharing-status", cx);
                label(window, "training-sharing-status")
            })
            .expect("window open")
        };

        let helped = run(TrainingPhase::Running, Some(WORK), &with_work);
        assert_eq!(
            words(&helped, cx),
            "Work can help with this training. 0 rounds have come from other computers."
        );
        cx.update_window(window.into(), |_, window, cx| {
            assert!(label(window, "training-status").starts_with("Learning with Work"));
            reveal(window, "training-stop-sharing", cx);
            assert_eq!(
                label(window, "training-stop-sharing"),
                "Carry on without Work"
            );
        })
        .expect("window open");

        // Before Resume the person knows who gets pieces of the text, and can say no.
        let paused = run(TrainingPhase::Paused, None, &with_work);
        assert!(
            words(&paused, cx).starts_with("This training is with Work. When you press Resume")
        );
        cx.update_window(window.into(), |_, window, cx| {
            click(window, "training-stop-sharing", cx);
        })
        .expect("window open");
        assert_eq!(take(&commands), TrainingCommand::StopSharing);

        let not_open = run(TrainingPhase::Running, None, &with_work);
        assert!(words(&not_open, cx).contains("could not open Work yet, so nothing is sent"));
        let left = RunGroup::Left {
            name: "Work".into(),
        };
        for phase in [TrainingPhase::Running, TrainingPhase::Paused] {
            let left = words(&run(phase, None, &left), cx);
            assert!(left.contains("not in Work any more, so nothing is sent there"));
            let unknown = words(&run(phase, None, &RunGroup::Unknown), cx);
            assert!(unknown.contains("did not note which one. So nothing is sent"));
            cx.update_window(window.into(), |_, window, _| {
                assert!(window.try_find("training-stop-sharing").is_none());
            })
            .expect("window open");
        }
        publish(
            &events,
            &run(TrainingPhase::Running, None, &RunGroup::Alone),
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("training-sharing-status").is_none());
        })
        .expect("window open");
    }
}

#[gpui_kit::test]
fn with_two_groups_a_model_goes_to_the_one_that_was_chosen_by_name(cx: &mut TestAppContext) {
    for layout in SIZES {
        let (window, commands, events) = open(cx, layout, ThemeMode::Dark);
        let mut models = library();
        // One that learned from saved work with the words of Work.
        let mut minutes = model(6, BaseModel::Small, "Minutes", ModelOrigin::TrainedHere);
        minutes.words_of.add(FromGroup {
            group: WORK,
            seen_by: SeenBy::Everyone,
        });
        models.push(minutes);
        let state = TrainingState {
            groups: vec![group(), work()],
            models,
            ..ready()
        };
        publish(&events, &state, cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let family = group().name;
            assert_eq!(
                label(window, ("training-model-delivery", 0usize)),
                format!("On 1 of 2 computers in {family}")
            );
            assert_eq!(
                label(window, ("training-model-delivery", 2usize)),
                format!("Given to you by {family}")
            );
            assert!(window.try_find(("training-model-share", 0usize)).is_none());
            click(window, ("training-model-share", 1usize), cx);
            reveal(window, "training-share-which", cx);
            reveal(window, ("training-share-with", 0usize), cx);
            assert_eq!(
                label(window, ("training-share-with", 1usize)),
                "Share Garden letters with Work"
            );
        })
        .expect("window open");
        nothing(&commands, "nothing is shared before a group is chosen");
        cx.update_window(window.into(), |_, window, cx| {
            click(window, ("training-share-with", 1usize), cx);
        })
        .expect("window open");
        assert_eq!(
            take(&commands),
            TrainingCommand::Share {
                model: ContentHash([8; 32]),
                group: WORK,
            }
        );

        // Words of Work are not offered to the family.
        publish(&events, &state, cx);
        cx.update_window(window.into(), |_, window, cx| {
            click(window, ("training-model-share", 3usize), cx);
            reveal(window, ("training-share-with", 0usize), cx);
            assert_eq!(
                label(window, ("training-share-with", 0usize)),
                "Share Minutes with Work"
            );
            assert!(window.try_find(("training-share-with", 1usize)).is_none());
        })
        .expect("window open");

        // With only the family left, it stays here and the row says why.
        let alone = TrainingState {
            groups: vec![group()],
            ..state
        };
        publish(&events, &alone, cx);
        cx.update_window(window.into(), |_, window, cx| {
            reveal(window, ("training-model-stays", 3usize), cx);
            assert!(window.try_find(("training-model-share", 3usize)).is_none());
            assert!(window.try_find("training-share-which").is_none());
        })
        .expect("window open");
    }
}

#[gpui_kit::test]
fn your_models_can_be_tried_shared_and_found(cx: &mut TestAppContext) {
    let (window, commands, events) = open(cx, DESK, ThemeMode::Light);
    let mut state = TrainingState {
        groups: vec![group()],
        models: library(),
        ..ready()
    };
    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        assert_eq!(
            label(window, ("training-model-delivery", 0usize)),
            "On 1 of 2 computers in your group"
        );
        assert_eq!(
            label(window, ("training-model-delivery", 2usize)),
            "Given to you by your group"
        );
        // Only a model trained here and not yet shared offers Share.
        assert!(window.try_find(("training-model-share", 0usize)).is_none());
        assert!(window.try_find(("training-model-share", 2usize)).is_none());
        click(window, ("training-model-share", 1usize), cx);
    })
    .expect("window open");
    assert_eq!(
        take(&commands),
        TrainingCommand::Share {
            model: ContentHash([8; 32]),
            group: GROUP,
        }
    );

    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        click(window, ("training-model-copy", 2usize), cx);
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some(state.models[2].saved_at.as_str())
        );
        assert!(window.try_find("training-try-prompt").is_none());
        click(window, ("training-model-try", 2usize), cx);
        click(window, "training-try-prompt", cx);
        window.input("The garden", cx);
        click(window, "training-try-run", cx);
        window.click("training-try-run", cx);
    })
    .expect("window open");
    assert_eq!(
        take(&commands),
        TrainingCommand::Try {
            model: ContentHash([7; 32]),
            prompt: "The garden".into(),
        }
    );
    nothing(&commands, "one trial at a time");

    state.trial = Some(Trial {
        model: ContentHash([7; 32]),
        prompt: "The garden".into(),
        output: None,
        running: true,
    });
    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(label(window, "training-try-output"), "Writing…");
        click(window, "training-try-run", cx);
    })
    .expect("window open");
    nothing(&commands, "a trial in progress is not started again");

    state.trial = Some(Trial {
        model: ContentHash([7; 32]),
        prompt: "The garden".into(),
        output: Some(" grows quietly behind the house.".into()),
        running: false,
    });
    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            label(window, "training-try-output"),
            "The garden grows quietly behind the house."
        );
        // Another model's panel does not show this model's answer.
        click(window, ("training-model-try", 1usize), cx);
        assert!(window.try_find("training-try-output").is_none());
    })
    .expect("window open");
}

#[gpui_kit::test]
fn finished_models_go_to_your_bucket_and_to_ollama_when_you_choose(cx: &mut TestAppContext) {
    let (window, commands, events) = open(cx, DESK, ThemeMode::Light);
    let mut state = TrainingState {
        models: library(),
        ..ready()
    };
    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        // Nothing is on at first, and nothing can be backed up without a bucket.
        assert_eq!(
            label(window, "training-outlet-backup"),
            "Back up finished models: off. Turn on"
        );
        assert!(window.try_find(("training-model-backup", 0usize)).is_none());
        // Ollama is offered for a transformer, not for the Starter table.
        assert!(window.try_find(("training-model-ollama", 0usize)).is_some());
        assert!(window.try_find(("training-model-ollama", 1usize)).is_none());
        click(window, "training-outlet-ollama", cx);
    })
    .expect("window open");
    assert_eq!(take(&commands), TrainingCommand::SetAutomaticOllama(true));

    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        let typed = [
            (
                "training-bucket-endpoint",
                " https://s3.eu-west-2.amazonaws.com/ ",
            ),
            ("training-bucket-region", "eu-west-2"),
            ("training-bucket-name", "family-models"),
            ("training-bucket-folder", "/sovra/"),
            ("training-bucket-key-id", "AKIAEXAMPLEKEY"),
            ("training-bucket-secret", "a-secret-key"),
        ];
        for (id, text) in typed {
            click(window, id, cx);
            window.input(text, cx);
        }
        click(window, "training-bucket-save", cx);
    })
    .expect("window open");
    assert_eq!(
        take(&commands),
        TrainingCommand::SaveBucket {
            settings: BucketSettings {
                folder: "sovra".into(),
                ..bucket()
            },
            secret: Some("a-secret-key".into()),
        }
    );

    state.outlets = copies();
    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(label(window, "training-bucket-saved").contains("family-models/sovra"));
        assert_eq!(
            label(window, ("training-model-ollama-state", 0usize)),
            "In Ollama as sovra-a-model-with-a-name-as-long-as-a-name-may-be-0909. Run it with: ollama run sovra-a-model-with-a-name-as-long-as-a-name-may-be-0909"
        );
        assert!(
            label(window, ("training-model-backup-state", 1usize))
                .starts_with("Backup did not work: The storage service refused")
        );
        // Each model says plainly whether it gives its text back.
        assert!(
            label(window, ("training-model-privacy", 0usize))
                .starts_with("Privacy check: it repeats your text.")
        );
        assert!(
            label(window, ("training-model-privacy", 1usize))
                .starts_with("Privacy check: given 4 beginnings from your text, it never wrote more than 5 letters")
        );
        // A model received from the group was never checked here: no line.
        assert!(window.try_find(("training-model-privacy", 2usize)).is_none());
        click(window, ("training-model-backup", 1usize), cx);
    })
    .expect("window open");
    assert_eq!(
        take(&commands),
        TrainingCommand::BackUp(ContentHash([8; 32]))
    );

    // A copy on its way cannot be started twice.
    state
        .outlets
        .record(ContentHash([7; 32]), Outlet::Ollama, CopyState::Working);
    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        assert_eq!(
            label(window, ("training-model-ollama-state", 2usize)),
            "Adding to Ollama…"
        );
        click(window, ("training-model-ollama", 2usize), cx);
        click(window, "training-bucket-forget", cx);
    })
    .expect("window open");
    assert_eq!(take(&commands), TrainingCommand::ForgetBucket);
}

#[gpui_kit::test]
fn helping_your_group_shows_who_and_stops_on_request(cx: &mut TestAppContext) {
    let (window, commands, events) = open(cx, DESK, ThemeMode::Dark);
    let mut state = TrainingState {
        groups: vec![group()],
        ..ready()
    };
    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        assert!(label(window, "training-helper-status").contains("not helping"));
        assert!(window.try_find("training-stop-help").is_none());
        // Helping one named computer by hand lives in Advanced.
        click(window, "training-advanced-toggle", cx);
        click(window, ("training-help-peer", 1usize), cx);
    })
    .expect("window open");
    assert_eq!(
        take(&commands),
        TrainingCommand::Help {
            group: GROUP,
            device: AWAY,
        }
    );

    // Help that was asked for by hand holds this computer until it is stopped.
    let peer = group().peers[1].clone();
    state.helping = Some(TrainingHelp {
        group: GROUP,
        peer: peer.clone(),
        phase: HelpingPhase::Waiting,
        accepted_rounds: 3,
        progress: None,
        run: None,
        notice: Some("The other computer is offline. Waiting for it to return.".into()),
    });
    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        assert_eq!(
            label(window, "training-helper-status"),
            "Waiting to help Grandad · Old laptop · 3 rounds given"
        );
        assert_eq!(window.find("training-start").disabled(), Some(true));
        click(window, "training-start", cx);
        click(window, "training-stop-help", cx);
    })
    .expect("window open");
    assert_eq!(take(&commands), TrainingCommand::StopHelping);
    nothing(
        &commands,
        "this computer's own run waits while it helps by hand",
    );

    // Help that started by itself gives way the moment the person starts a run.
    state.helping = Some(TrainingHelp {
        group: GROUP,
        peer,
        phase: HelpingPhase::Working,
        accepted_rounds: 12,
        progress: Some(TrainingProgress {
            rounds: 40,
            total_rounds: 800,
            tokens: 20_480,
            loss_milli: Some(3_100),
        }),
        run: Some(RunSummary {
            name: "Family stories".into(),
            base: BaseModel::Medium,
            architecture: BaseModel::Medium.architecture(),
            rounds: 40,
            total_rounds: 800,
        }),
        notice: None,
    });
    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        assert_eq!(
            label(window, "training-helper-status"),
            "Helping Grandad · Old laptop · 12 rounds given"
        );
        click(window, "training-start", cx);
    })
    .expect("window open");
    assert_eq!(
        started(&commands),
        TrainingPlan::recommended(&hardware(), Some(GROUP))
    );
}

#[gpui_kit::test]
fn with_two_groups_helping_says_in_which_one(cx: &mut TestAppContext) {
    let (window, commands, events) = open(cx, DESK, ThemeMode::Light);
    let mut state = TrainingState {
        groups: vec![group(), work()],
        ..ready()
    };
    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        click(window, "training-advanced-toggle", cx);
        reveal(window, ("training-help-peer", 2usize), cx);
        assert_eq!(
            label(window, ("training-help-peer", 2usize)),
            "Help Priya · Office PC, in Work now"
        );
        click(window, ("training-help-peer", 2usize), cx);
    })
    .expect("window open");
    assert_eq!(
        take(&commands),
        TrainingCommand::Help {
            group: WORK,
            device: COLLEAGUE,
        }
    );
    state.helping = Some(TrainingHelp {
        group: WORK,
        peer: work().peers[0].clone(),
        phase: HelpingPhase::Working,
        accepted_rounds: 2,
        progress: None,
        run: None,
        notice: None,
    });
    publish(&events, &state, cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            label(window, "training-helper-status"),
            "Helping Priya · Office PC in Work · 2 rounds given"
        );
    })
    .expect("window open");
}

mod real_models {
    use super::*;
    use sovra_core::training::{
        ChartPoint, SourceKind, SourceSummary,
        tune::{
            AddonPlan, ChatTurn, DownloadStatus, ModelDownload, ModelKey, Speaker, Talk,
            TaughtModel, TuneCommand, TunePhase, TuneRunState, TuneState, TunedCard,
        },
    };

    const TAUGHT: ContentHash = ContentHash([5; 32]);
    const LONG_NAME: &str = "A model with a name as long as a name may be, sixty letters.";

    fn tune_command(commands: &Commands) -> TuneCommand {
        match take(commands) {
            TrainingCommand::Tune(command) => command,
            other => panic!("expected a real model command, got {other:?}"),
        }
    }

    fn downloads(statuses: [DownloadStatus; 3]) -> Vec<ModelDownload> {
        ModelKey::ALL
            .into_iter()
            .zip(statuses)
            .map(|(key, status)| ModelDownload { key, status })
            .collect()
    }

    fn with_tune(tune: TuneState) -> TrainingState {
        TrainingState { tune, ..ready() }
    }

    fn run(phase: TunePhase) -> TuneRunState {
        let mut run = TuneRunState {
            name: LONG_NAME.into(),
            model: Some(ModelKey::SmolSmall),
            preset: Some(TrainingPreset::Balanced),
            source: Some(SourceSummary {
                kind: SourceKind::Sample,
                bytes: SAMPLE_TEXT.len() as u64,
                file_name: None,
            }),
            phase,
            step: 12,
            total_steps: 25,
            loss_milli: Some(2_400),
            check_before_milli: Some(2_951),
            check_now_milli: Some(2_620),
            tokens_per_second: 64,
            elapsed_ms: 110_000,
            eta_ms: Some(120_000),
            ..TuneRunState::default()
        };
        for step in 1..=12 {
            run.record(ChartPoint {
                round: step,
                loss_milli: 3_000 - step * 40,
                check_loss_milli: Some(2_951 - step * 20),
            });
        }
        run
    }

    fn taught(id: ContentHash, name: &str, base: ModelKey) -> TaughtModel {
        TaughtModel {
            id,
            card: TunedCard {
                name: name.into(),
                base,
                base_revision: base.info().revision.into(),
                plan: AddonPlan::RECOMMENDED,
                steps: 25,
                total_steps: 25,
                check_before_milli: Some(2_951),
                check_after_milli: Some(2_480),
                source: SourceSummary {
                    kind: SourceKind::File,
                    bytes: 40_000,
                    file_name: Some("grandmas-recipes-with-a-long-file-name.txt".into()),
                },
                made_unix_ms: 7,
            },
            bytes: 9_953_300,
        }
    }

    #[gpui_kit::test]
    fn a_real_model_downloads_teaches_and_talks_in_every_layout(cx: &mut TestAppContext) {
        for layout in SIZES {
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                let (window, commands, events) = open(cx, layout, mode);
                let mut state = with_tune(TuneState {
                    available: true,
                    downloads: downloads([DownloadStatus::Missing; 3]),
                    free_disk_bytes: Some(41_000_000_000),
                    ..TuneState::default()
                });
                publish(&events, &state, cx);
                cx.update_window(window.into(), |_, window, cx| {
                    for id in [
                        "tune-card",
                        "tune-model-small",
                        "tune-model-balanced",
                        "tune-model-capable",
                        "tune-teach-balanced",
                        "tune-teach-capable",
                        "tune-taught-empty",
                    ] {
                        reveal(window, id, cx);
                    }
                    assert!(label(window, "tune-teach-small").contains("Download and teach"));
                    // One press downloads and teaches; a second press waits.
                    click(window, "tune-teach-small", cx);
                    window.click("tune-teach-small", cx);
                })
                .expect("window open");
                let TuneCommand::Teach(plan) = tune_command(&commands) else {
                    panic!("the button teaches");
                };
                assert_eq!(plan.model, ModelKey::SmolSmall);
                assert_eq!(plan.source, TrainingSource::Sample);
                assert_eq!(plan.name, "My SmolLM2 135M Instruct");
                nothing(&commands, "a pending teach must not be sent twice");

                state.tune.downloads = downloads([
                    DownloadStatus::Downloading {
                        received: 120_000_000,
                        bytes_per_second: 9_000_000,
                    },
                    DownloadStatus::Paused {
                        received: 300_000_000,
                    },
                    DownloadStatus::Ready,
                ]);
                state.tune.run = Some(TuneRunState {
                    step: 0,
                    chart: Vec::new(),
                    eta_ms: None,
                    ..run(TunePhase::Downloading)
                });
                publish(&events, &state, cx);
                cx.update_window(window.into(), |_, window, cx| {
                    let teaching = window.find("tune-run").bounds();
                    let choices = window.find("training-hardware").bounds();
                    assert!(
                        teaching.top() < choices.top(),
                        "teaching in progress comes first"
                    );
                    for id in [
                        "tune-status",
                        "tune-progress",
                        "tune-download-small",
                        "tune-download-balanced",
                        "tune-download-capable",
                        "tune-remove-capable",
                    ] {
                        reveal(window, id, cx);
                    }
                    assert!(label(window, "tune-download-small").contains("120 MB of 271 MB"));
                    click(window, ("tune-download-pause", 0usize), cx);
                })
                .expect("window open");
                assert_eq!(tune_command(&commands), TuneCommand::PauseDownload);

                state.tune.downloads = downloads([
                    DownloadStatus::Ready,
                    DownloadStatus::Missing,
                    DownloadStatus::Ready,
                ]);
                state.tune.run = Some(run(TunePhase::Running));
                publish(&events, &state, cx);
                cx.update_window(window.into(), |_, window, cx| {
                    for id in [
                        "tune-chart",
                        "tune-tile-step",
                        "tune-tile-speed",
                        "tune-tile-time",
                        "tune-tile-before",
                        "tune-tile-now",
                        "tune-resume",
                        "tune-stop",
                    ] {
                        reveal(window, id, cx);
                    }
                    assert!(label(window, "tune-tile-before").contains("2.951"));
                    click(window, "tune-pause", cx);
                })
                .expect("window open");
                assert_eq!(tune_command(&commands), TuneCommand::Pause);

                let mut talk = Talk::new(TAUGHT);
                talk.compare = true;
                talk.push(ChatTurn {
                    speaker: Speaker::Person,
                    text: "How long do I bake the apple pie?".into(),
                });
                talk.push(ChatTurn {
                    speaker: Speaker::Model,
                    text: "Bake it for forty minutes until the top is golden. ".repeat(6),
                });
                talk.original = Some("Apple pie is a dessert. ".repeat(8));
                state.tune.run = Some(TuneRunState {
                    step: 25,
                    result: Some(TAUGHT),
                    eta_ms: None,
                    ..run(TunePhase::Complete)
                });
                state.tune.taught = vec![
                    taught(TAUGHT, LONG_NAME, ModelKey::SmolSmall),
                    taught(ContentHash([6; 32]), "Garden notes", ModelKey::SmolMedium),
                ];
                state.tune.talk = Some(talk);
                state.tune.notice = Some("Your taught model is ready. Talk to it below.".into());
                state.tune.error = Some(
                    "There is not enough free disk space for this model. Free up 1.2 GB more, then try again.".into(),
                );
                publish(&events, &state, cx);
                cx.update_window(window.into(), |_, window, cx| {
                    let finished = window.find("tune-run").bounds();
                    let choices = window.find("tune-card").bounds();
                    assert!(finished.top() > choices.top(), "a finished run makes way");
                    for id in [
                        "tune-notice",
                        "tune-error",
                        "tune-taught",
                        "tune-talk-transcript",
                        "tune-talk-original",
                        "tune-compare",
                        "tune-talk-new",
                    ] {
                        reveal(window, id, cx);
                    }
                    reveal(window, ("tune-taught", 1usize), cx);
                    // The turns scroll inside the transcript; their words are there.
                    assert!(label(window, ("tune-talk-turn", 0usize)).starts_with("You: How long"));
                    assert!(label(window, ("tune-talk-turn", 1usize)).contains("forty minutes"));
                    // The talk is drawn as the chat is: the person's words in a
                    // bubble at the far side, the model's as a reply, both inside
                    // the transcript at every size.
                    let talk = window.find("tune-talk-transcript").bounds();
                    let said = window.find(("tune-talk-said", 0usize)).bounds();
                    assert!(
                        said.left() >= talk.left() - px(1.)
                            && said.right() <= talk.right() + px(1.),
                        "the person's bubble runs out of the talk: {said:?} in {talk:?}"
                    );
                    assert!(
                        said.left() - talk.left() >= talk.right() - said.right() - px(1.),
                        "the person's bubble is not at the far side: {said:?} in {talk:?}"
                    );
                    let reply = window.find(("tune-talk-turn", 1usize)).bounds();
                    assert!(
                        reply.left() >= talk.left() - px(1.)
                            && reply.right() <= talk.right() + px(1.),
                        "the reply runs out of the talk: {reply:?} in {talk:?}"
                    );
                    // The box to talk in is the chat's pill, with the round arrow
                    // in it; Stop takes the arrow's place only while a reply is written.
                    reveal(window, "tune-talk-box", cx);
                    let pill = window.find("tune-talk-box").bounds();
                    for id in ["tune-talk-input", "tune-talk-send"] {
                        let part = window.find(id).bounds();
                        assert!(
                            part.left() >= pill.left() - px(1.)
                                && part.right() <= pill.right() + px(1.),
                            "{id} is outside the box to talk in: {part:?} in {pill:?}"
                        );
                    }
                    assert_eq!(label(window, "tune-talk-send"), "Send");
                    assert!(window.try_find("tune-talk-stop").is_none());
                    retype(window, "tune-talk-input", "And the oven heat?", cx);
                    click(window, "tune-talk-send", cx);
                })
                .expect("window open");
                assert_eq!(
                    tune_command(&commands),
                    TuneCommand::Talk {
                        model: TAUGHT,
                        message: "And the oven heat?".into(),
                        compare: true,
                    }
                );

                // A long talk stays on its end without scrolling: with the comparison on,
                // that is the original model's answer under the newest turn.
                if let Some(talk) = state.tune.talk.as_mut() {
                    for n in 0..12 {
                        talk.push(ChatTurn {
                            speaker: Speaker::Model,
                            text: format!("Turn {n}. ") + &"More words to fill the box. ".repeat(6),
                        });
                    }
                }
                publish(&events, &state, cx);
                cx.update_window(window.into(), |_, window, cx| {
                    window.render_frame(cx);
                    window.render_frame(cx);
                    let talk = window.find("tune-talk-transcript").bounds();
                    let last = window.find("tune-talk-original").bounds();
                    assert!(
                        last.bottom() <= talk.bottom() + px(1.) && last.bottom() > talk.top(),
                        "the end of the talk is out of the box: {last:?} in {talk:?}"
                    );
                })
                .expect("window open");

                // Removing a download asks twice.
                publish(&events, &state, cx);
                cx.update_window(window.into(), |_, window, cx| {
                    click(window, "tune-remove-capable", cx);
                    assert!(label(window, "tune-remove-capable").contains("Yes, remove"));
                    click(window, "tune-remove-capable", cx);
                })
                .expect("window open");
                assert_eq!(
                    tune_command(&commands),
                    TuneCommand::RemoveDownload(ModelKey::QwenHalf)
                );

                // A taught model whose AI model was removed offers the download.
                state.tune.downloads = downloads([DownloadStatus::Missing; 3]);
                publish(&events, &state, cx);
                cx.update_window(window.into(), |_, window, cx| {
                    click(window, "tune-talk-download", cx);
                })
                .expect("window open");
                assert_eq!(
                    tune_command(&commands),
                    TuneCommand::Download(ModelKey::SmolSmall)
                );
            }
        }
    }
}
