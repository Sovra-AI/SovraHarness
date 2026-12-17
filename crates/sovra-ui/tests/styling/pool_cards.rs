//! Computer-pool cards in chat, in both themes, at the minimum window, a wide
//! window, and 200% interface size.

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, ElementId, ScrollDelta, SharedString, TestAppContext, Window, point, px, size,
};
use sovra_core::models::InterfaceScale;
use sovra_core::pool::{
    ComputersActivity, JobActivity, JobPhase, JobPlacement, PoolActivity, PoolComputer,
    PoolStepState, SetupActivity, pool_card,
};
use sovra_core::{AgUiWidget, Command, Event};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

const SECRET: &str = "da1.f1a9c0.JOIN-SECRET-9f3e";
const STALE_WORK: &str = "rendering a wedding video";

fn setup_activity() -> PoolActivity {
    PoolActivity::Setup(SetupActivity {
        install: PoolStepState::Done,
        start: PoolStepState::Working,
        join_this_computer: PoolStepState::Waiting,
    })
}

fn computers_activity() -> PoolActivity {
    PoolActivity::Computers(ComputersActivity {
        computers: vec![
            PoolComputer {
                name: "Desk".into(),
                processors: 16,
                memory: "64 GB".into(),
                graphics_cards: vec!["RTX 2080 Ti".into()],
                busy_with: "train.py".into(),
                reachable: true,
            },
            PoolComputer {
                name: "Spare laptop".into(),
                processors: 8,
                memory: "16 GB".into(),
                graphics_cards: vec![],
                busy_with: STALE_WORK.into(),
                reachable: false,
            },
        ],
    })
}

fn job_activity(phase: JobPhase) -> PoolActivity {
    PoolActivity::Job(JobActivity {
        // A helper that pastes the join secret must not get it onto the card.
        program: format!("train.py {SECRET}"),
        placements: vec![
            JobPlacement {
                computer: "Desk".into(),
                graphics_cards: vec!["RTX 2080 Ti".into()],
            },
            JobPlacement {
                computer: "Game box".into(),
                graphics_cards: vec!["RTX 4090".into()],
            },
        ],
        phase,
        progress_percent: 40,
        result_files: vec!["model.pt".into(), "metrics.json".into()],
        moved_to: String::new(),
    })
}

fn reveal(window: &mut Window, target: impl Into<ElementId>, cx: &mut gpui_kit::App) -> bool {
    let target = target.into();
    for attempt in 0..600 {
        window.render_frame(cx);
        let Some(found) = window.try_find(target.clone()) else {
            // The native list draws only rows near the view, and a short pane (the
            // macOS title bar takes room) leaves later cards undrawn. Look further
            // down first, then back up for an earlier card.
            let delta = if attempt < 300 { px(-100.) } else { px(100.) };
            window.scroll(
                "chat-scroll-area",
                ScrollDelta::Pixels(point(px(0.), delta)),
                cx,
            );
            continue;
        };
        let pane = window.find("chat-scroll-area").bounds();
        let bounds = found.bounds();
        let inside = bounds.top() >= pane.top() && bounds.bottom() <= pane.bottom();
        let taller = bounds.size.height > pane.size.height;
        let overlaps = bounds.top() < pane.bottom() && bounds.bottom() > pane.top();
        let across =
            bounds.left() >= pane.left() - px(1.) && bounds.right() <= pane.right() + px(1.);
        if found.visible() && across && (inside || (taller && overlaps)) {
            return true;
        }
        // Centre it: fixed steps can jump past both edges when a card nearly fills
        // a tiny pane (200% text in the minimum window under the macOS title bar).
        let delta = pane.center().y - bounds.center().y;
        window.scroll(
            "chat-scroll-area",
            ScrollDelta::Pixels(point(px(0.), delta)),
            cx,
        );
    }
    false
}

fn settle(cx: &mut TestAppContext) {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
}

fn deliver(events: &async_channel::Sender<Event>, session_id: &str, activity: &PoolActivity) {
    events
        .send_blocking(Event::AgUiSurface {
            session_id: session_id.to_owned(),
            widget: AgUiWidget::Pool(pool_card(activity)),
        })
        .expect("pool card surface");
}

#[gpui_kit::test]
fn pool_cards_stay_readable_and_the_button_sends_its_label(cx: &mut TestAppContext) {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            let mut shell = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let shell = shell.unwrap();
            let session = shell.read_with(cx, |shell, _| shell.workspace().session_id.clone());
            let label = format!("{mode:?} {width}x{height} at {scale}%");
            let setup = pool_card(&setup_activity());
            let computers = pool_card(&computers_activity());
            let running = pool_card(&job_activity(JobPhase::Running));
            deliver(&events, &session, &setup_activity());
            deliver(&events, &session, &computers_activity());
            deliver(&events, &session, &job_activity(JobPhase::Running));
            settle(cx);

            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                for (index, card) in [&setup, &computers, &running].iter().enumerate() {
                    for (nth, fact) in card.facts().iter().enumerate() {
                        let id = SharedString::from(format!("pool-fact-{index}-{nth}"));
                        assert!(
                            reveal(window, id.clone(), cx),
                            "{label}: {fact} is not visible in the chat"
                        );
                        let shown = window.find(id).label().map(str::to_owned);
                        assert_eq!(shown.as_deref(), Some(fact.as_str()), "{label}");
                        assert!(
                            !fact.contains(SECRET),
                            "{label}: join secret is on the card"
                        );
                    }
                }
                let computer_facts = computers.facts();
                let lost = computer_facts
                    .iter()
                    .find(|fact| fact.contains("Spare laptop"))
                    .unwrap();
                assert!(lost.contains("Lost"));
                assert!(!lost.to_ascii_lowercase().contains("busy"));
                assert!(!lost.contains(STALE_WORK));
                assert!(
                    running
                        .facts()
                        .iter()
                        .any(|fact| fact.contains("Progress 40%"))
                );
                assert!(running.facts().iter().any(|fact| fact.contains("RTX 4090")));
                // The bar sits under the last line. A short pane leaves it
                // undrawn until the chat is scrolled, same as the other lines.
                assert!(
                    reveal(window, "pool-progress-2", cx),
                    "{label}: progress is unreachable"
                );
            })
            .unwrap();

            let finished = pool_card(&job_activity(JobPhase::Finished));
            deliver(&events, &session, &job_activity(JobPhase::Finished));
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                for (nth, fact) in finished.facts().iter().enumerate() {
                    let id = SharedString::from(format!("pool-fact-2-{nth}"));
                    assert!(
                        reveal(window, id.clone(), cx),
                        "{label}: {fact} is not visible after the job finishes"
                    );
                    let shown = window.find(id).label().map(str::to_owned);
                    assert_eq!(shown.as_deref(), Some(fact.as_str()));
                }
                let shown = finished.facts().join("\n");
                assert!(shown.contains("Finished"));
                assert!(shown.contains("Brought back model.pt and metrics.json"));
                assert!(shown.contains("Placed on Desk · RTX 2080 Ti"));
                assert!(!shown.contains("Progress"));
                assert!(
                    reveal(window, ("pool-action", 0usize), cx),
                    "{label}: setup button is not in the chat"
                );
                assert_eq!(
                    window.find(("pool-action", 0usize)).label(),
                    Some("Add another computer")
                );
                window.click(("pool-action", 0usize), cx);
            })
            .unwrap();

            let prompt = std::iter::from_fn(|| commands.try_recv().ok()).find_map(|command| {
                if let Command::RunPrompt {
                    session_id, prompt, ..
                } = command
                {
                    Some((session_id, prompt))
                } else {
                    None
                }
            });
            let (sent_session, sent_prompt) = prompt.expect(&label);
            assert_eq!(
                sent_session, session,
                "{label}: follow-up stays in this chat"
            );
            assert_eq!(sent_prompt, "Add another computer");
            shell.read_with(cx, |shell, _| {
                assert_eq!(shell.workspace().session_id, session);
                let turn = shell
                    .workspace()
                    .messages
                    .iter()
                    .rev()
                    .find(|message| message.role == sovra_core::MessageRole::User)
                    .expect("follow-up");
                assert_eq!(turn.text, "Add another computer");
            });
            cx.update(|cx| {
                design::set_interface_scale(InterfaceScale::default(), cx);
            });
        }
    }
}
