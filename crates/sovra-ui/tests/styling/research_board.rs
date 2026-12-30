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
                url: "https://example.org/costs".into(), read: false,
            }],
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
