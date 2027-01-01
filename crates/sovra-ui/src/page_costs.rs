//! What the pages of the window cost with a lot in them, measured in tests.
//!
//! `docs/performance.md`, "Other pages", has the numbers and says how to take them.

use std::cell::RefCell;
use std::collections::BTreeMap;

thread_local! {
    // A test and everything it draws are on one thread.
    static BUILT: RefCell<BTreeMap<&'static str, usize>> = const { RefCell::new(BTreeMap::new()) };
}

/// Counts one more row, card or page that was built.
pub(crate) fn built(what: &'static str) {
    BUILT.with_borrow_mut(|built| *built.entry(what).or_default() += 1);
}

/// How many of `what` were built since this was asked last.
fn taken(what: &str) -> usize {
    BUILT.with_borrow_mut(|built| built.remove(what).unwrap_or_default())
}

// Named `tests` so the styling check lets it open fixed-size test windows.
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use gpui_kit::component::{Root, Theme, ThemeMode};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        App, AppContext as _, Bounds, ElementId, Entity, Keystroke, Pixels, Point, ScrollDelta,
        TestAppContext, Window, WindowHandle, point, px, size,
    };
    use sovra_core::artifacts::{
        Artifact, ArtifactDraft, ArtifactEvent, ArtifactKind, ArtifactSource,
    };
    use sovra_core::connections::ConnectionEvent;
    use sovra_core::file_index::{IndexEvent, IndexProgress, IndexStatus, IndexedRoot};
    use sovra_core::group::{
        DetailStatus, DeviceId, GroupEvent, GroupId, GroupState, MembershipBody, OpHash, PersonId,
        SharedDetail, Signature, SignatureVerifier, Space, UnsignedOp, fold,
    };
    use sovra_core::knowledge_map::{Layer, MapPage};
    use sovra_core::models::{
        CatalogSnapshot, ModelConnection, ModelEvent, ModelInfo, ModelPreferences, ProviderKind,
    };
    use sovra_core::people::{PeopleBook, Reach};
    use sovra_core::projects::{
        BoardCard, BoardColumn, MeetingDraft, ProjectBook, ProjectEvent, ProjectSource, SourceKind,
    };
    use sovra_core::skills::{MAX_SKILLS, Skill, SkillCatalog, SkillEvent, SkillKind};
    use sovra_core::{
        ChatMessage, ChatThread, Command, EpisodeId, Event, Fact, FactId, LocalZone, MemoryEvent,
        MemoryPage, MemoryReviewEvent, MemoryReviewResult, NavTab, RunOutcome, ScheduleCadence,
        ScheduleEvent, ScheduleItem, ScheduleRun, ScheduleStatus, Timestamp,
    };
    use sovra_runtime::Client;

    use crate::knowledge_view::KnowledgeSection;
    use crate::shell::{Shell, wall_time};

    const PROJECTS: usize = 300;
    const CARDS: usize = 200;
    const CHATS: usize = 600;
    const ARTIFACTS: usize = 2_000;
    const NOTES: usize = 2_000;
    const MODELS: usize = 2_000;
    const PEOPLE: usize = 1_000;
    const POINTS: usize = 5_000;
    const HOUR: i64 = 3_600_000;

    const PROSE: &str = "The quarterly plan covers the budget, the garden website and the \
        invoices that wait for an answer. ";

    fn ago(steps: usize) -> Timestamp {
        Timestamp(wall_time().0 - i64::try_from(steps).expect("a small number") * HOUR / 4)
    }

    fn projects() -> Vec<sovra_core::projects::Project> {
        let mut book = ProjectBook::default();
        for at in 0..PROJECTS {
            let id = format!("p{at}");
            let mut project = book
                .create(&id, &format!("Project number {at}"), ago(at))
                .expect("there is room for it");
            project.chats = (0..CHATS / PROJECTS)
                .map(|chat| format!("chat{}", at * (CHATS / PROJECTS) + chat))
                .collect();
            project.sources = (0..10)
                .map(|file| ProjectSource {
                    path: format!("/home/sam/project{at}/File {file}.pdf").into(),
                    kind: SourceKind::File,
                    on: true,
                    shared: false,
                })
                .collect();
            project.board.cards = (0..CARDS)
                .map(|card| BoardCard {
                    id: u64::try_from(card).expect("a small number") + 1,
                    title: format!("Task {card} of project {at}"),
                    details: PROSE.to_owned(),
                    column: BoardColumn::ALL[card % 3],
                    reminder: None,
                    archived: false,
                })
                .collect();
            book.put(project);
            for meeting in 0..3 {
                book.save_meeting(
                    &id,
                    MeetingDraft {
                        id: format!("m{at}-{meeting}"),
                        revision: 0,
                        title: format!("Meeting {meeting} of project {at}"),
                        notes: PROSE.repeat(5),
                        add_actions: false,
                        board_id: None,
                    },
                    ago(at),
                )
                .expect("the meeting can be saved");
            }
        }
        book.all().to_vec()
    }

    fn chats() -> Vec<ChatThread> {
        (0..CHATS)
            .map(|at| {
                let mut chat = ChatThread::new(format!("chat{at}"), ago(at));
                chat.title = format!("Chat about thing {at}");
                chat.messages = vec![ChatMessage::user(
                    format!("chat{at}-0"),
                    PROSE.repeat(2),
                    "10:00",
                )];
                chat
            })
            .collect()
    }

    fn artifacts() -> Vec<Artifact> {
        (0..ARTIFACTS)
            .map(|at| {
                Artifact::from_draft(
                    format!("a{at}"),
                    ArtifactDraft {
                        title: format!("Saved document {at}"),
                        kind: ArtifactKind::Document,
                        language: String::new(),
                        content: PROSE.repeat(40),
                        source: ArtifactSource {
                            session_id: format!("chat{}", at % CHATS),
                            message_id: format!("m{at}"),
                            author: "Sovra".into(),
                            shared_from: String::new(),
                        },
                    },
                    ago(at),
                )
            })
            .collect()
    }

    /// As many as one page of the list may have, of a memory of 5,000.
    fn facts() -> Vec<Fact> {
        (0..sovra_core::MAX_MEMORY_PAGE)
            .map(|at| Fact {
                id: FactId(format!("fact:{at}")),
                content: format!("{PROSE} Detail {at}."),
                entities: vec![format!("Subject {}", at % 12), format!("Place {}", at % 7)],
                source: Some(EpisodeId(format!("episode:{at}"))),
                replaces: None,
                extraction: None,
                created_at: ago(at),
                valid_at: None,
                invalid_at: None,
                expired_at: None,
                stopped_at: None,
            })
            .collect()
    }

    /// Those that come with Sovra, and own ones up to as many as there may be.
    fn skills() -> Vec<Skill> {
        let mut skills = SkillCatalog::default().skills().to_vec();
        let room = MAX_SKILLS - skills.len();
        skills.extend((0..room).map(|at| Skill {
            name: format!("own-skill-{at}"),
            title: format!("My own skill {at}"),
            description: format!("Does thing {at} with the invoices and the budget."),
            category: "Your skills".into(),
            aliases: vec![],
            kind: SkillKind::Procedure,
            instructions: PROSE.repeat(20),
            tools: vec![],
            argument_hint: "<request>".into(),
            requires_input: false,
            enabled: true,
            auto_apply: true,
            builtin: false,
            license: None,
            compatibility: None,
            metadata: std::collections::BTreeMap::new(),
        }));
        skills
    }

    /// As many schedules and runs as Sovra keeps.
    fn schedules() -> ScheduleEvent {
        let schedules: Vec<_> = (0..sovra_core::MAX_SCHEDULES)
            .map(|at| ScheduleItem {
                id: format!("s{at}"),
                name: format!("Morning news {at}"),
                cadence: ScheduleCadence::EveryHours { hours: 4 },
                prompt: PROSE.to_owned(),
                send: None,
                research: None,
                status: ScheduleStatus::Active,
                created_at: ago(500),
                next_run_at: Timestamp(wall_time().0 + HOUR),
                tz_offset_minutes: 0,
                due_local: None,
            })
            .collect();
        let runs = (0..200)
            .map(|at| ScheduleRun {
                id: format!("r{at}"),
                schedule_id: format!("s{}", at % sovra_core::MAX_SCHEDULES),
                session_id: format!("chat{at}"),
                started_at: ago(at),
                finished_at: Some(ago(at)),
                outcome: Some(RunOutcome::Succeeded),
                error: None,
                attempt: 1,
                retry_at: None,
                pending: None,
                planned_at: Some(ago(at)),
            })
            .collect();
        ScheduleEvent::Snapshot {
            schedules,
            runs,
            zone: LocalZone::utc(),
        }
    }

    const ME: DeviceId = DeviceId([1; 32]);
    const DAD: DeviceId = DeviceId([2; 32]);

    fn group() -> GroupState {
        struct AcceptAll;
        impl SignatureVerifier for AcceptAll {
            fn verify(&self, _: &DeviceId, _: &[u8], _: &Signature) -> bool {
                true
            }
        }
        let nonce = [9; 16];
        let group = GroupId::derive(&ME, &nonce);
        let founded = UnsignedOp {
            group,
            author: ME,
            seq: 1,
            prev: None,
            deps: Vec::new(),
            at: Timestamp(1),
            body: MembershipBody::Genesis {
                name: "Family".into(),
                nonce,
                founder: PersonId([10; 32]),
                founder_name: "Mum".into(),
                device_name: "Mum's laptop".into(),
            },
        };
        fold(group, &[founded.sign(Signature([0; 64]))], &AcceptAll)
    }

    fn notes() -> Vec<SharedDetail> {
        (0..NOTES)
            .map(|at| {
                let mut id = [0; 32];
                id[..8].copy_from_slice(&at.to_le_bytes());
                SharedDetail {
                    id: OpHash(id),
                    text: format!("{PROSE} Note {at}."),
                    about: Vec::new(),
                    author: DAD,
                    person: Some(PersonId([20; 32])),
                    shared_by: "Dad".into(),
                    computer: "Dad's desktop".into(),
                    shared_at: ago(at),
                    valid_at: None,
                    replaces: Vec::new(),
                    status: DetailStatus::Current,
                    agreed_by: std::collections::BTreeSet::new(),
                    from_former_member: false,
                    space: Space::Group,
                }
            })
            .collect()
    }

    fn catalogue() -> [ModelEvent; 2] {
        let authors = ["openai", "anthropic", "google", "meta", "mistral", "qwen"];
        let models = (0..MODELS)
            .map(|at| ModelInfo {
                id: format!("{}/model-{at:04}", authors[at % authors.len()]),
                name: format!("Model {at:04} Turbo Preview"),
                author: authors[at % authors.len()].into(),
                description: PROSE.repeat(3),
                context_length: Some(8_192 * (1 + (at as u64 % 16))),
                input_modalities: vec!["text".into()],
                output_modalities: vec!["text".into()],
                supported_parameters: vec!["tools".into()],
                details_loaded: true,
                ..ModelInfo::default()
            })
            .collect();
        [
            ModelEvent::Loaded {
                connections: vec![ModelConnection::new("router", ProviderKind::OpenRouter)],
                preferences: ModelPreferences::default(),
            },
            ModelEvent::CatalogLoaded {
                connection_id: "router".into(),
                snapshot: CatalogSnapshot {
                    models,
                    fetched_at: 1,
                },
                cached: false,
            },
        ]
    }

    fn people() -> PeopleBook {
        let mut book = PeopleBook::default();
        for at in 0..PEOPLE {
            book.observe_handle(
                Reach::WhatsApp,
                &format!("+4477009{at:05}"),
                &format!("Person Number{at}"),
            );
        }
        book
    }

    fn map() -> MapPage {
        let mut page = MapPage::default();
        page.hubs();
        for at in 0..POINTS {
            let layer = Layer::ALL[at % Layer::ALL.len()];
            let id = page.node(layer, format!("record:{at}"), format!("Record {at}"), "");
            page.member(layer, &id);
            if at > 0 {
                page.link(&id, &format!("record:{}", at - 1), "cites", false);
            }
        }
        page
    }

    fn folder(handled: u64) -> Event {
        Event::FileIndex(IndexEvent::Progress(IndexedRoot {
            id: "root".into(),
            path: "/home/sam/Documents".into(),
            status: IndexStatus::Scanning,
            progress: IndexProgress {
                discovered: 5_000,
                handled,
                ..IndexProgress::default()
            },
            issues: Vec::new(),
            completed_at: None,
            auto_refresh: true,
            scan_options: sovra_core::file_index::ScanOptions::default(),
            train_ok: false,
        }))
    }

    struct Stage {
        window: WindowHandle<Root>,
        shell: Entity<Shell>,
        commands: async_channel::Receiver<Command>,
        events: async_channel::Sender<Event>,
    }

    impl Stage {
        fn open(cx: &mut TestAppContext) -> Self {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                crate::init(client, cx);
                Theme::change(ThemeMode::Dark, None, cx);
            });
            let mut shell = None;
            let window = cx.open_window(size(px(1600.), px(1000.)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            // The one a person works in. A text box in another one is not told that the
            // keyboard has left, and its cursor goes on blinking.
            cx.update_window(window.into(), |_, window, _| window.activate_window())
                .expect("the window is open");
            let stage = Self {
                window,
                shell: shell.expect("the window holds the workspace"),
                commands,
                events,
            };
            settle(cx);
            stage
        }

        fn full(cx: &mut TestAppContext) -> Self {
            let stage = Self::open(cx);
            let mut events = vec![
                Event::ChatHistoryLoaded { threads: chats() },
                Event::Projects(ProjectEvent::Loaded(projects())),
                Event::Artifacts(ArtifactEvent::Loaded(artifacts())),
                Event::Skills(SkillEvent::Loaded {
                    skills: skills(),
                    issues: Vec::new(),
                }),
                Event::Schedule(schedules()),
                Event::Connections(ConnectionEvent::PeopleChanged(people())),
                Event::Group(Box::new(GroupEvent::Loaded {
                    this_computer: ME,
                    group: Some(group()),
                })),
                Event::Group(Box::new(GroupEvent::Knowledge(notes()))),
            ];
            events.extend(catalogue().map(Event::Models));
            for event in events {
                stage.tell(cx, event);
            }
            settle(cx);
            stage
        }

        fn tell(&self, cx: &mut TestAppContext, event: Event) {
            self.events
                .send_blocking(event)
                .expect("the window listens");
            moment(cx);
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

        fn press(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) {
            cx.update_window(self.window.into(), |_, window, cx| {
                window.render_frame(cx);
                window.click(id, cx);
            })
            .expect("the window is open");
            settle(cx);
        }

        fn key(&self, cx: &mut TestAppContext, key: &'static str) {
            cx.dispatch_keystroke(
                self.window.into(),
                Keystroke::parse(key).expect("a key by its name"),
            );
            cx.run_until_parked();
        }

        fn asked(&self) -> Vec<Command> {
            std::iter::from_fn(|| self.commands.try_recv().ok()).collect()
        }

        /// Answers what the list of saved details asked for last.
        fn answer_memory(&self, cx: &mut TestAppContext) {
            let asked = self.asked().into_iter().rev().find_map(|command| {
                if let Command::Memory(command) = command {
                    Some(command.request_id)
                } else {
                    None
                }
            });
            if let Some(request_id) = asked {
                self.tell(
                    cx,
                    Event::Memory(MemoryEvent::Review(MemoryReviewEvent {
                        request_id,
                        result: Ok(MemoryReviewResult::Page(MemoryPage {
                            facts: facts(),
                            next: None,
                            overview: None,
                            chats: Vec::new(),
                        })),
                    })),
                );
            }
        }

        fn knowledge(&self, cx: &mut TestAppContext, section: KnowledgeSection) {
            self.with(cx, |shell, _, cx| {
                shell.select_tab(NavTab::Knowledge, cx);
                shell.knowledge_open.clear();
                shell.select_knowledge_section(section, cx);
            });
        }
    }

    fn settle(cx: &mut TestAppContext) {
        for _ in 0..30 {
            moment(cx);
        }
    }

    fn quiet_second(cx: &mut TestAppContext) {
        for _ in 0..63 {
            moment(cx);
        }
    }

    fn moment(cx: &mut TestAppContext) {
        cx.executor().advance_clock(Duration::from_millis(16));
        cx.run_until_parked();
    }

    /// The processor time of this thread, in which a test does everything. Another
    /// program that keeps the machine busy changes it little. Elsewhere the clock.
    fn spent(began: Instant) -> Duration {
        std::fs::read_to_string("/proc/thread-self/schedstat")
            .ok()
            .and_then(|stat| stat.split_whitespace().next()?.parse().ok())
            .map_or_else(|| began.elapsed(), Duration::from_nanos)
    }

    /// Milliseconds for one of `rounds` times `act`.
    fn each(cx: &mut TestAppContext, rounds: u32, mut act: impl FnMut(&mut TestAppContext)) -> f64 {
        let clock = Instant::now();
        let before = spent(clock);
        for _ in 0..rounds {
            act(cx);
        }
        spent(clock).saturating_sub(before).as_secs_f64() * 1_000. / f64::from(rounds)
    }

    /// Measures one page and prints a row of the table.
    fn measure(
        cx: &mut TestAppContext,
        stage: &Stage,
        name: &str,
        typed_in: Option<&'static str>,
        mut open: impl FnMut(&Stage, &mut TestAppContext),
    ) {
        let away = |cx: &mut TestAppContext| {
            stage.with(cx, |shell, window, cx| {
                shell.state.projects.open = None;
                shell.select_tab(NavTab::Team, cx);
                // A cursor that blinks is no work of the page.
                window.blur(cx);
            });
            settle(cx);
        };
        let mut opening = 0.;
        for _ in 0..4 {
            away(cx);
            opening += each(cx, 1, |cx| {
                open(stage, cx);
                for _ in 0..3 {
                    moment(cx);
                }
            });
            settle(cx);
        }
        super::taken("window");
        quiet_second(cx);
        let still = super::taken("window");
        let redraw = each(cx, 12, |cx| {
            stage.with(cx, |_, _, cx| cx.notify());
            cx.run_until_parked();
        });
        let key = typed_in.map(|id| {
            stage.press(cx, id);
            let typed = each(cx, 8, |cx| stage.key(cx, "e"));
            for _ in 0..8 {
                stage.key(cx, "backspace");
            }
            settle(cx);
            typed
        });
        let word = each(cx, 8, |cx| {
            stage.tell(
                cx,
                Event::AgentChunk {
                    session_id: "chat5".into(),
                    text: "word ".into(),
                },
            );
        });
        let mut handled = 0;
        let progress = each(cx, 8, |cx| {
            handled += 1;
            stage.tell(cx, folder(handled));
        });
        settle(cx);
        let key = key.map_or_else(|| "-".to_owned(), |key| format!("{key:.1}"));
        println!(
            "| {name} | {:.1} | {redraw:.1} | {key} | {word:.1} | {progress:.1} | {still} |",
            opening / 4.
        );
    }

    /// Redraws the window as it is and says how many rows called `what` that built.
    fn redrawn(cx: &mut TestAppContext, stage: &Stage, what: &str) -> usize {
        super::taken(what);
        stage.with(cx, |_, _, cx| cx.notify());
        cx.run_until_parked();
        super::taken(what)
    }

    /// How tall what is called `id` is drawn.
    fn height(cx: &mut TestAppContext, stage: &Stage, id: impl Into<ElementId>) -> Pixels {
        let id = id.into();
        cx.update_window(stage.window.into(), |_, window, _| {
            window.find(id).bounds().size.height
        })
        .expect("the window is open")
    }

    /// The `rows` of a page are built only near what is on screen, however far down that
    /// is, and take the same room as when a phone has every one of them drawn.
    fn is_built_near(
        cx: &mut TestAppContext,
        stage: &Stage,
        rows: (&str, usize),
        page: &'static str,
        list: impl Into<ElementId>,
    ) {
        let ((what, all), list) = (rows, list.into());
        settle(cx);
        let near = redrawn(cx, stage, what);
        assert!(
            near > 0 && near * 2 < all,
            "{near} of {all} were built: {what}"
        );

        super::taken("blank");
        // A wheel, to the end of the page.
        let step = px(700.);
        let mut gone = Pixels::ZERO;
        while gone < height(cx, stage, list.clone()) + px(1_000.) {
            gone += step;
            cx.update_window(stage.window.into(), |_, window, cx| {
                window.scroll(page, ScrollDelta::Pixels(point(px(0.), -step)), cx);
            })
            .expect("the window is open");
            cx.run_until_parked();
            let near = redrawn(cx, stage, what);
            assert!(
                near > 0 && near * 2 < all,
                "{near} of {all} were built further down: {what}"
            );
        }
        assert_eq!(super::taken("blank"), 0, "rows in sight that were left out");
        takes_the_same_room(cx, stage, rows, list.clone());
        // In a page of another width every row above is measured again.
        cx.simulate_window_resize(stage.window.into(), size(px(1_250.), px(1_000.)));
        settle(cx);
        takes_the_same_room(cx, stage, rows, list);
    }

    /// What `look` finds in the one frame that is drawn for a paired phone or a testing
    /// tool. The next frame is an ordinary one again.
    fn read_by_a_phone<T>(
        cx: &mut TestAppContext,
        stage: &Stage,
        look: impl FnOnce(&mut Window) -> T,
    ) -> T {
        cx.update_window(stage.window.into(), |_, window, cx| {
            crate::development_view::execute(
                sovra_core::development::UiRequest::Inspect {},
                "phone",
                Bounds::new(Point::default(), window.viewport_size()),
                window,
                cx,
            )
            .map(|_| look(window))
        })
        .expect("the window is open")
        .expect("the page can be read")
    }

    /// The `list` is as tall as when a phone has all of its `rows` drawn.
    fn takes_the_same_room(
        cx: &mut TestAppContext,
        stage: &Stage,
        (what, all): (&str, usize),
        list: ElementId,
    ) {
        let tall = height(cx, stage, list.clone());

        super::taken(what);
        let whole = read_by_a_phone(cx, stage, |window| window.find(list).bounds().size.height);
        let read = super::taken(what);
        assert!(read >= all, "a phone was told {read} of {all}: {what}");
        assert!(
            (whole - tall).abs() < px(1.),
            "{tall:?} with what is near, {whole:?} with everything: {what}"
        );
    }

    #[gpui_kit::test]
    fn the_list_of_projects_builds_the_rows_that_are_near(cx: &mut TestAppContext) {
        let stage = Stage::open(cx);
        stage.tell(cx, Event::Projects(ProjectEvent::Loaded(projects())));
        stage.with(cx, |shell, _, cx| shell.select_tab(NavTab::Projects, cx));
        is_built_near(
            cx,
            &stage,
            ("project", PROJECTS),
            "projects-page",
            "projects-list",
        );
    }

    #[gpui_kit::test]
    fn a_board_builds_the_cards_that_are_near(cx: &mut TestAppContext) {
        let stage = Stage::open(cx);
        stage.tell(cx, Event::ChatHistoryLoaded { threads: chats() });
        stage.tell(cx, Event::Projects(ProjectEvent::Loaded(projects())));
        stage.with(cx, |shell, _, cx| shell.open_project_board("p3", cx));
        is_built_near(
            cx,
            &stage,
            ("card", CARDS),
            "projects-page",
            ("board-lane", 0usize),
        );
    }

    #[gpui_kit::test]
    fn the_skills_page_builds_the_cards_that_are_near(cx: &mut TestAppContext) {
        let stage = Stage::open(cx);
        let skills = skills();
        stage.tell(
            cx,
            Event::Skills(SkillEvent::Loaded {
                skills,
                issues: Vec::new(),
            }),
        );
        stage.with(cx, |shell, _, cx| shell.select_tab(NavTab::Skills, cx));
        is_built_near(
            cx,
            &stage,
            ("skill", MAX_SKILLS),
            "sovra-skills-view",
            "skills-column",
        );
    }

    #[gpui_kit::test]
    fn the_schedules_page_builds_the_rows_that_are_near(cx: &mut TestAppContext) {
        let stage = Stage::open(cx);
        stage.tell(cx, Event::Schedule(schedules()));
        stage.with(cx, |shell, _, cx| shell.select_tab(NavTab::Schedules, cx));
        is_built_near(
            cx,
            &stage,
            ("schedule", sovra_core::MAX_SCHEDULES),
            "sovra-schedules-view",
            "schedules-list",
        );
    }

    /// A long list with no window of Sovra around it.
    struct Listing {
        rows: crate::near_rows::NearRows,
        scroll: gpui_kit::ScrollHandle,
        read_aloud: bool,
    }

    impl gpui_kit::Render for Listing {
        fn render(
            &mut self,
            _: &mut Window,
            cx: &mut gpui_kit::Context<Self>,
        ) -> impl gpui_kit::IntoElement {
            use gpui_kit::{
                InteractiveElement as _, IntoElement as _, ParentElement as _,
                StatefulInteractiveElement as _, Styled as _, div,
            };
            let keys: Vec<u64> = (0..200).collect();
            let page = crate::near_rows::Page {
                scroll: &self.scroll,
                read_aloud: self.read_aloud,
                stays: None,
            };
            let rows = self.rows.list(&keys, page, cx, |_| {
                super::built("listed");
                div().h(px(40.)).into_any_element()
            });
            div()
                .id("listing")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(rows)
        }
    }

    /// It is told only what is drawn, and a person who cannot see the page cannot tell that
    /// something is missing. A test window has no screen reader, so the list is told of one.
    #[gpui_kit::test]
    fn a_screen_reader_is_told_every_row(cx: &mut TestAppContext) {
        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let window = cx.open_window(size(px(600.), px(400.)), |_, _| Listing {
            rows: crate::near_rows::NearRows::default(),
            scroll: gpui_kit::ScrollHandle::new(),
            read_aloud: false,
        });
        let mut built_when = |read_aloud: bool| {
            settle(cx);
            super::taken("listed");
            window
                .update(cx, |listing, _, cx| {
                    listing.read_aloud = read_aloud;
                    cx.notify();
                })
                .expect("the window is open");
            cx.run_until_parked();
            super::taken("listed")
        };
        let near = built_when(false);
        assert!((10..100).contains(&near), "{near} rows near the top");
        assert_eq!(built_when(true), 200);
        assert_eq!(built_when(false), near);
    }

    /// The Tab key goes from row to row, also to those that were not built yet.
    #[gpui_kit::test]
    fn the_tab_key_goes_through_a_long_list_without_a_gap(cx: &mut TestAppContext) {
        let stage = Stage::open(cx);
        stage.tell(cx, Event::Projects(ProjectEvent::Loaded(projects())));
        let opened_after = |tabs: usize, cx: &mut TestAppContext| {
            stage.with(cx, |shell, _, cx| {
                shell.state.projects.open = None;
                shell.select_tab(NavTab::Projects, cx);
            });
            settle(cx);
            stage.press(cx, "project-name-input");
            for key in std::iter::repeat_n("tab", tabs).chain(["enter"]) {
                cx.update_window(stage.window.into(), |_, window, cx| window.press(key, cx))
                    .expect("the window is open");
                moment(cx);
            }
            settle(cx);
            let open = stage.with(cx, |shell, _, _| shell.state.projects.open.clone());
            open.and_then(|id| id.strip_prefix('p')?.parse::<usize>().ok())
                .expect("Enter opens the project that has the keyboard")
        };
        let near = opened_after(5, cx);
        assert_eq!(opened_after(85, cx), near + 80);
    }

    /// In a small window with large text, what is above the cards is taller than a page.
    #[gpui_kit::test]
    fn the_tab_key_goes_from_the_top_of_skills_to_its_first_card(cx: &mut TestAppContext) {
        let stage = Stage::open(cx);
        cx.update(|cx| {
            crate::design::set_interface_scale(
                sovra_core::models::InterfaceScale::from_percent(200),
                cx,
            );
        });
        cx.simulate_window_resize(stage.window.into(), size(px(640.), px(420.)));
        stage.with(cx, |shell, _, cx| shell.select_tab(NavTab::Skills, cx));
        let first = read_by_a_phone(cx, &stage, |window| {
            (0..MAX_SKILLS)
                .filter_map(|index| Some((index, window.try_find(("skill-use", index))?)))
                .min_by(|(_, a), (_, b)| {
                    f32::from(a.bounds().top()).total_cmp(&f32::from(b.bounds().top()))
                })
                .map(|(index, _)| index)
        })
        .expect("the page has cards");
        stage.with(cx, |_, _, cx| cx.notify());
        settle(cx);

        let reached = (0..200).find_map(|_| {
            cx.update_window(stage.window.into(), |_, window, cx| window.press("tab", cx))
                .expect("the window is open");
            moment(cx);
            cx.update_window(stage.window.into(), |_, window, _| {
                (0..MAX_SKILLS).find(|&index| {
                    ["skill-use", "skill-help", "skill-try-example"]
                        .iter()
                        .filter_map(|button| window.try_find((*button, index)))
                        .any(|button| button.focused() == Some(true))
                })
            })
            .expect("the window is open")
        });
        assert_eq!(reached, Some(first));
    }

    /// While a new, empty chat is open, the words of another chat build nothing on a page
    /// that shows neither.
    #[gpui_kit::test]
    fn words_of_a_chat_build_nothing_on_the_list_of_projects(cx: &mut TestAppContext) {
        let stage = Stage::open(cx);
        stage.tell(cx, Event::ChatHistoryLoaded { threads: chats() });
        stage.tell(cx, Event::Projects(ProjectEvent::Loaded(projects())));
        stage.with(cx, |shell, _, cx| shell.select_tab(NavTab::Projects, cx));
        settle(cx);
        assert!(redrawn(cx, &stage, "project") > 0);
        for _ in 0..5 {
            stage.tell(
                cx,
                Event::AgentChunk {
                    session_id: "chat5".into(),
                    text: "word ".into(),
                },
            );
        }
        assert_eq!(super::taken("project"), 0);
    }

    #[gpui_kit::test]
    #[ignore = "measures the pages with a lot in them; prints a table"]
    fn the_pages_with_a_lot_in_them(cx: &mut TestAppContext) {
        let stage = Stage::full(cx);
        println!("| Page | Open | Redraw | Key | Word | Progress | Frames in a quiet second |");
        println!("| --- | --- | --- | --- | --- | --- | --- |");
        measure(
            cx,
            &stage,
            "Projects: the list",
            Some("project-name-input"),
            |stage, cx| {
                stage.with(cx, |shell, _, cx| shell.select_tab(NavTab::Projects, cx));
            },
        );
        measure(
            cx,
            &stage,
            "Projects: one project",
            Some("chat-composer-input"),
            |stage, cx| {
                stage.with(cx, |shell, _, cx| shell.open_project("p3", cx));
            },
        );
        measure(
            cx,
            &stage,
            "Projects: a board",
            Some("chat-composer-input"),
            |stage, cx| {
                stage.with(cx, |shell, _, cx| shell.open_project_board("p3", cx));
            },
        );
        measure(
            cx,
            &stage,
            "Artifacts",
            Some("artifact-search"),
            |stage, cx| {
                stage.with(cx, |shell, _, cx| shell.select_tab(NavTab::Artifacts, cx));
            },
        );
        measure(
            cx,
            &stage,
            "Knowledge",
            Some("explore-query"),
            |stage, cx| {
                stage.with(cx, |shell, _, cx| {
                    shell.select_tab(NavTab::Knowledge, cx);
                    shell.knowledge_open.clear();
                    shell.knowledge_more_open = false;
                });
            },
        );
        measure(cx, &stage, "Knowledge: About you", None, |stage, cx| {
            stage.asked();
            stage.knowledge(cx, KnowledgeSection::Memories);
            stage.answer_memory(cx);
        });
        measure(cx, &stage, "Knowledge: People", None, |stage, cx| {
            stage.knowledge(cx, KnowledgeSection::People);
        });
        measure(cx, &stage, "Knowledge map", None, |stage, cx| {
            stage.asked();
            stage.with(cx, |shell, _, cx| {
                shell.select_tab(NavTab::Knowledge, cx);
                shell.open_knowledge_map(cx);
            });
            let request_id = stage
                .asked()
                .into_iter()
                .find_map(|command| match command {
                    Command::KnowledgeMap(request) => Some(request.id),
                    _ => None,
                })
                .expect("the map is asked for");
            stage.tell(
                cx,
                Event::KnowledgeMapped {
                    request_id,
                    result: Ok(Arc::new(map())),
                },
            );
        });
        measure(cx, &stage, "Skills", Some("skill-search"), |stage, cx| {
            stage.with(cx, |shell, _, cx| shell.select_tab(NavTab::Skills, cx));
        });
        measure(cx, &stage, "Schedules", None, |stage, cx| {
            stage.with(cx, |shell, _, cx| shell.select_tab(NavTab::Schedules, cx));
        });
        measure(
            cx,
            &stage,
            "Groups",
            Some("groups-find-note"),
            |stage, cx| {
                stage.with(cx, |shell, _, cx| shell.select_tab(NavTab::Groups, cx));
                settle(cx);
                // What is shared in the group.
                stage.press(cx, ("groups-tab", 0usize));
            },
        );
        measure(cx, &stage, "Models", None, |stage, cx| {
            stage.with(cx, |shell, _, cx| shell.select_tab(NavTab::Models, cx));
        });
        measure(
            cx,
            &stage,
            "Models: every model",
            Some("models-search"),
            |stage, cx| {
                stage.with(cx, |shell, _, cx| shell.select_tab(NavTab::Models, cx));
                settle(cx);
                stage.press(cx, "models-browse-all");
            },
        );
        measure(cx, &stage, "Team, for comparison", None, |stage, cx| {
            stage.with(cx, |shell, _, cx| shell.select_tab(NavTab::Team, cx));
        });
    }
}
