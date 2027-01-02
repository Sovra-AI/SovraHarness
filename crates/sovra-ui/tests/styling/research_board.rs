//! Research steps stay full width, even with long briefs and large text.

use super::*;
use sovra_core::{
    AgUiWidget, Event, ResearchBoard, ResearchGoal, ResearchGoalKind, ResearchGoalState,
    ResearchSource,
};

#[gpui_kit::test]
fn research_activity_renders_goals_at_minimum_wide_and_double_text(cx: &mut TestAppContext) {
    for (width, height, percent) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            Theme::change(
                if percent == 200 {
                    ThemeMode::Light
                } else {
                    ThemeMode::Dark
                },
                None,
                cx,
            );
            design::set_interface_scale(
                sovra_core::models::InterfaceScale::from_percent(percent),
                cx,
            );
        });
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let shell = cx.new(|cx| Shell::new(0, window, cx));
            Root::new(shell, window, cx)
        });
        let mut board = ResearchBoard::planning("Compare home heating choices");
        board.goals = [
            ResearchGoalState::Waiting,
            ResearchGoalState::Working,
            ResearchGoalState::Done,
            ResearchGoalState::Failed,
        ]
        .into_iter()
        .enumerate()
        .map(|(index, state)| ResearchGoal {
            id: format!("goal-{index}"),
            kind: ResearchGoalKind::Research,
            text: "Compare installation cost and ongoing household expenses for a family that needs to heat their home through the winter.".into(),
            state,
            note: String::new(),
            sources: vec![ResearchSource {
                title: "Comparing installation costs".into(),
                url: "https://example.org/costs".into(),
                read: false,
            }],
            helper: None,
            skipped: false,
            active_site: None,
            searches_run: 0,
            facts_noted: 0,
        })
        .collect();
        events
            .send_blocking(Event::AgUiSurface {
                session_id: sovra_core::WorkspaceState::new(0).session_id,
                widget: AgUiWidget::ResearchBoard(board),
            })
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let board = window.find(("research-board", 0usize)).bounds();
            assert_eq!(
                window.find(("research-board-status", 0usize)).role(),
                Some(gpui_kit::Role::Status)
            );
            let mut previous = board.top();
            for target in 0..4 {
                let row = window.find(gpui_kit::SharedString::from(format!(
                    "research-step-0-{target}"
                )));
                let bounds = row.bounds();
                assert!(bounds.left() >= px(0.) && bounds.right() <= px(width));
                assert!(bounds.size.height > px(0.));
                assert!(bounds.top() >= previous, "each step gets a row");
                assert!(
                    bounds.size.width > board.size.width * 0.6,
                    "{bounds:?} in {board:?}"
                );
                previous = bounds.bottom();
            }
        })
        .unwrap();
        cx.update(|cx| {
            design::set_interface_scale(sovra_core::models::InterfaceScale::default(), cx);
        });
    }
}

#[gpui_kit::test]
fn stopped_research_keeps_its_sources_even_after_every_step_finished(cx: &mut TestAppContext) {
    let (client, _commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(960.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        Root::new(shell, window, cx)
    });
    let mut board = ResearchBoard::planning("Compare ways of sharing context");
    board.goals.push(ResearchGoal {
        id: "one".into(),
        kind: ResearchGoalKind::Research,
        text: "Compare shared notes and task boards".into(),
        state: ResearchGoalState::Done,
        note: "**A shared task list** helps avoid duplicate work.".into(),
        sources: vec![ResearchSource {
            title: "Shared tasks".into(),
            url: "https://example.org/shared".into(),
            read: true,
        }],
        helper: None,
        skipped: false,
        active_site: None,
        searches_run: 0,
        facts_noted: 0,
    });
    for n in 1..6 {
        board.goals[0].record_source(
            &format!("More evidence {n}"),
            &format!("https://example.org/evidence/{n}"),
            false,
        );
    }
    board.begin_writing();
    board.finish("Stopped");
    events
        .send_blocking(Event::AgUiSurface {
            session_id: sovra_core::WorkspaceState::new(0).session_id,
            widget: AgUiWidget::ResearchBoard(board),
        })
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(("research-board-status", 0usize)).label(),
            Some("Stopped")
        );
        assert_eq!(
            window.find(("research-board-status", 0usize)).role(),
            Some(gpui_kit::Role::Note),
            "a stopped board in chat history must not signal ongoing work to a paired phone"
        );
        for _ in 0..60 {
            window.press("tab", cx);
            if window.find("research-step-0-0").focused() == Some(true) {
                break;
            }
        }
        assert_eq!(window.find("research-step-0-0").focused(), Some(true));
        window.press("space", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("research-step-note-0-0").label(),
            Some("A shared task list helps avoid duplicate work.")
        );
        window.click("research-step-0-0", cx);
        window.render_frame(cx);
        assert!(window.try_find("research-step-note-0-0").is_none());
        window.click(("research-sources", 0usize), cx);
        window.render_frame(cx);
        assert!(window.try_find("research-source-0-all-4").is_none());
        window.click("research-next-0-all", cx);
        window.render_frame(cx);
        assert!(window.try_find("research-source-0-all-4").is_some());
        assert!(window.try_find("research-source-0-all-0").is_none());
        window.click("research-back-0-all", cx);
        window.render_frame(cx);
        window.click("research-source-0-all-0", cx);
    })
    .unwrap();
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://example.org/shared")
    );
}

#[gpui_kit::test]
fn review_card_pauses_on_customize_and_sends_start_now_with_options(cx: &mut TestAppContext) {
    use sovra_core::{
        Command, ResearchCommand, ResearchCountdown, ResearchHelperBadge, ResearchHelperOrigin,
        ResearchLaunchConfig,
    };
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(1000.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        Root::new(shell, window, cx)
    });
    let session_id = sovra_core::WorkspaceState::new(0).session_id;
    let mut board = ResearchBoard::planning("Compare solar vs grid batteries");
    board.run_id = "run-review-1".into();
    board.available_helpers = vec![
        ResearchHelperBadge {
            id: "angle:fact_checker".into(),
            name: "Fact-checker".into(),
            icon: "🔎".into(),
            role: "Primary sources & numbers".into(),
            origin: ResearchHelperOrigin::ResearchAngle,
        },
        ResearchHelperBadge {
            id: "priya".into(),
            name: "Priya".into(),
            icon: "🔬".into(),
            role: "Researcher".into(),
            origin: ResearchHelperOrigin::TeamHelper,
        },
    ];
    let mut goal = ResearchGoal {
        id: "goal-0".into(),
        kind: ResearchGoalKind::Research,
        text: "Compare payback times across northern Europe".into(),
        state: ResearchGoalState::Waiting,
        note: String::new(),
        sources: Vec::new(),
        helper: Some(board.available_helpers[0].clone()),
        skipped: false,
        active_site: None,
        searches_run: 0,
        facts_noted: 0,
    };
    goal.record_source("Energy", "https://energy.example/solar", true);
    board.enter_review(
        vec![goal],
        ResearchCountdown {
            remaining_secs: 9,
            total_secs: 10,
            paused: false,
        },
    );
    events
        .send_blocking(Event::AgUiSurface {
            session_id,
            widget: AgUiWidget::ResearchBoard(board),
        })
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("research-dock").is_some());
        window.click(("research-customize", 0usize), cx);
        window.render_frame(cx);
        assert!(
            window
                .try_find(("research-customize-drawer", 0usize))
                .is_some()
        );
        assert!(window.try_find(("research-helper-pick", 0usize)).is_none());
        window.click(("research-options", 0usize), cx);
        window.render_frame(cx);
        window.click(("research-helper-pick", 0usize), cx);
        window.render_frame(cx);
        window.click("research-helper-0-priya", cx);
        window.render_frame(cx);
        assert!(
            window
                .find("research-step-0-0")
                .label()
                .unwrap()
                .contains("Priya")
        );
        window.click(("research-save-defaults", 0usize), cx);
        window.render_frame(cx);
        window.click("research-timer-0-60s", cx);
        window.render_frame(cx);
        window.click(("research-start-now", 0usize), cx);
    })
    .unwrap();
    let mut sent = Vec::new();
    while let Ok(cmd) = commands.try_recv() {
        sent.push(cmd);
    }
    assert!(sent.iter().any(|cmd| matches!(
        cmd,
        Command::Research(ResearchCommand::PauseCountdown { run_id, .. }) if run_id == "run-review-1"
    )));
    assert!(sent.iter().any(|cmd| matches!(
        cmd,
        Command::Research(ResearchCommand::StartNow {
            run_id,
            config: ResearchLaunchConfig {
                save_as_default: true,
                countdown_secs: Some(60),
                selected_helpers,
                ..
            },
            ..
        }) if run_id == "run-review-1" && selected_helpers.iter().any(|h| h == "priya")
    )));
}

#[gpui_kit::test]
fn live_telemetry_and_board_toggle_render_at_minimum_wide_and_double_text(cx: &mut TestAppContext) {
    use sovra_core::{ResearchHelperBadge, ResearchHelperOrigin};
    for (width, height, percent) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            Theme::change(
                if percent == 200 {
                    ThemeMode::Light
                } else {
                    ThemeMode::Dark
                },
                None,
                cx,
            );
            design::set_interface_scale(
                sovra_core::models::InterfaceScale::from_percent(percent),
                cx,
            );
        });
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let shell = cx.new(|cx| Shell::new(0, window, cx));
            Root::new(shell, window, cx)
        });
        let mut board = ResearchBoard::planning("Compare electric heat pumps");
        board.run_id = "run-live-1".into();
        board.goals = vec![ResearchGoal {
            id: "goal-0".into(),
            kind: ResearchGoalKind::Research,
            text: "Check cold-weather efficiency".into(),
            state: ResearchGoalState::Working,
            note: "Viewing energy.gov…".into(),
            sources: vec![ResearchSource {
                title: "DOE Heat Pumps".into(),
                url: "https://www.energy.gov/heat-pumps".into(),
                read: true,
            }],
            helper: Some(ResearchHelperBadge {
                id: "angle:fact_checker".into(),
                name: "Fact-checker".into(),
                icon: "🔎".into(),
                role: "Primary sources".into(),
                origin: ResearchHelperOrigin::ResearchAngle,
            }),
            skipped: false,
            active_site: Some("energy.gov".into()),
            searches_run: 3,
            facts_noted: 7,
        }];
        board.phase = sovra_core::ResearchPhase::Researching;
        board.recompute_telemetry();
        events
            .send_blocking(Event::AgUiSurface {
                session_id: sovra_core::WorkspaceState::new(0).session_id,
                widget: AgUiWidget::ResearchBoard(board),
            })
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(("research-sites-ribbon", 0usize)).is_some());
            assert!(window.try_find(("research-telemetry", 0usize)).is_some());
            let dock = window.find("research-dock").bounds();
            assert!(dock.left() >= px(0.) && dock.right() <= px(width));
            if height >= 720. && percent == 100 {
                window.click(("research-view-board", 0usize), cx);
                window.render_frame(cx);
                assert!(window.try_find(("research-kanban", 0usize)).is_some());
                let kanban = window.find(("research-kanban", 0usize)).bounds();
                assert!(kanban.left() >= px(0.) && kanban.right() <= px(width));
            } else {
                // In a 420px-tall window with the live dock shown, chat follows
                // the status footer; confirm the toggle is still rendered.
                assert!(window.try_find(("research-view-board", 0usize)).is_some());
            }
        })
        .unwrap();
        cx.update(|cx| {
            design::set_interface_scale(sovra_core::models::InterfaceScale::default(), cx);
        });
    }
}

#[gpui_kit::test]
fn edited_research_requires_review_before_either_start_button_can_run(cx: &mut TestAppContext) {
    use sovra_core::{AgUiEvent, Command, LiveActivity, ResearchCommand, ResearchCountdown};
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1600.), px(1300.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        Root::new(shell, window, cx)
    });
    let mut board = ResearchBoard::planning("Home heating");
    board.run_id = "review".into();
    board.enter_review(
        sovra_core::parse_research_plan("- Check efficiency\n- Compare costs")
            .into_iter()
            .map(sovra_core::ParsedResearchGoal::into_goal)
            .collect(),
        ResearchCountdown {
            remaining_secs: 60,
            total_secs: 60,
            paused: false,
        },
    );
    let show = |board: &ResearchBoard, cx: &mut TestAppContext| {
        events
            .send_blocking(Event::AgUi {
                session_id: sovra_core::WorkspaceState::new(0).session_id,
                event: AgUiEvent::ActivitySnapshot {
                    message_id: "review-board".into(),
                    activity: LiveActivity::Research(board.clone()),
                },
            })
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
    };
    show(&board, cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("research-step-0-0", cx);
        window.render_frame(cx);
        window.click(("research-customize", 0usize), cx);
        window.render_frame(cx);
        window.input("Add maintenance costs", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(("research-start-now", 0usize)).is_none());
        assert!(window.try_find(("research-update-plan", 0usize)).is_some());
        assert_eq!(
            window.find("research-dock-start").label(),
            Some("Update plan for review")
        );
        window.click("research-dock-start", cx);
    })
    .unwrap();
    let mut updates = 0;
    while let Ok(command) = commands.try_recv() {
        if let Command::Research(action) = command {
            match action {
                ResearchCommand::RegeneratePlan { config, .. } => {
                    assert_eq!(config.focus_note, "Add maintenance costs");
                    assert_eq!(config.enabled_goal_ids, ["goal-1"]);
                    updates += 1;
                }
                ResearchCommand::PauseCountdown { .. } => {}
                other => panic!("unexpected action: {other:?}"),
            }
        }
    }
    assert_eq!(updates, 1);
    board.plan_revision = 1;
    board.focus_note = "Add maintenance costs".into();
    board.goals[0].text = "Check annual maintenance costs".into();
    board.goals[0].id = "goal-1-0".into();
    board.goals[1].id = "goal-1-1".into();
    board.countdown.as_mut().unwrap().paused = true;
    show(&board, cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .try_find(("research-customize-drawer", 0usize))
                .is_none()
        );
        assert!(
            window
                .find("research-step-0-0")
                .label()
                .unwrap()
                .contains("maintenance")
        );
        window.click(("research-start-now", 0usize), cx);
    })
    .unwrap();
    let command = std::iter::from_fn(|| commands.try_recv().ok())
        .find_map(|cmd| match cmd {
            Command::Research(ResearchCommand::StartNow { config, .. }) => Some(config),
            _ => None,
        })
        .unwrap();
    assert_eq!(command.enabled_goal_ids, ["goal-1-0", "goal-1-1"]);
    assert_eq!(command.focus_note, "Add maintenance costs");
}
