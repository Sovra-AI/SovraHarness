//! Changing how an agent works while it works, under More: its own choices stay
//! open and say when a new one takes hold; who does the coding says why it waits
//! and offers **Stop and switch**; how much it asks is named in More and on its
//! card. At the smallest window, a wide one and at 200% text.

use super::*;
use sovra_core::code::engine::{EngineChoice, EngineOption};
use sovra_core::code::held::{HeldChoices, HeldSetting};

const AT: [(f32, f32, u16); 3] = [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)];
const WAITS: &str = "Grok is working. You can switch when it finishes this step.";

fn options() -> Vec<EngineOption> {
    let choice = |value: &str, name: &str| EngineChoice {
        value: value.into(),
        name: name.into(),
        description: String::new(),
    };
    vec![
        EngineOption {
            id: "model".into(),
            name: "Model".into(),
            current: "grok-4.7".into(),
            choices: vec![
                choice("grok-4.7", "Grok 4.7"),
                choice("fast", "Grok 4 Fast"),
            ],
        },
        EngineOption {
            id: "reasoning_effort".into(),
            name: "Reasoning Effort".into(),
            current: "high".into(),
            choices: vec![choice("high", "High"), choice("low", "Low")],
        },
    ]
}

#[gpui_kit::test]
fn choices_stay_open_while_it_works_and_the_switch_says_why_it_waits(cx: &mut TestAppContext) {
    for (width, height, scale) in AT {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
        });
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(0, window, cx);
                shell.select_tab(NavTab::Code, cx);
                shell
            });
            Root::new(shell, window, cx)
        });
        assert_eq!(take(&commands), CodeCommand::Load);
        let mut s = session("busy");
        s.engine = Some("grok".into());
        deliver(
            &events,
            CodeEvent::Loaded {
                sessions: vec![s.clone()],
                sandboxed: false,
            },
            cx,
        );
        assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
        deliver(&events, CodeEvent::Opened(s.clone()), cx);
        deliver(
            &events,
            CodeEvent::EnginesFound {
                engines: vec!["grok".into()],
            },
            cx,
        );
        deliver(
            &events,
            CodeEvent::EngineOptions {
                session_id: s.id.clone(),
                options: options(),
            },
            cx,
        );
        deliver(
            &events,
            CodeEvent::TurnStarted {
                session_id: s.id.clone(),
                prompt: "Fix the login".into(),
            },
            cx,
        );
        // A model picked while it works waits for its current step, and says so.
        let mut held = HeldChoices::default();
        held.choose(
            HeldSetting::Engine("model".into()),
            "fast".into(),
            "fast".into(),
            None,
        );
        deliver(
            &events,
            CodeEvent::ChoicesHeld {
                session_id: s.id.clone(),
                held,
            },
            cx,
        );
        let _ = std::iter::from_fn(|| commands.try_recv().ok()).count();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            open_more(window, cx);
            reveal(window, "code-strip-scroll", "code-helper-choice-1", cx);
            for id in ["code-helper-choice-1", "code-helper-choice-2"] {
                assert_ne!(
                    window.find(id).disabled(),
                    Some(true),
                    "{id} can be changed while it works at {width}x{height} {scale}%"
                );
            }
            reveal(window, "code-strip-scroll", "code-helper-choice-1-held", cx);
            assert_eq!(
                window.find("code-helper-choice-1-held").label(),
                Some("Grok 4 Fast from its next step")
            );
            assert!(window.try_find("code-helper-choice-2-held").is_none());
            // Who does the coding waits, and says why to a screen reader too.
            reveal(window, "code-strip-scroll", "code-helper", cx);
            assert_eq!(window.find("code-helper").disabled(), Some(true));
            assert_eq!(
                window.find("code-helper").label(),
                Some(format!("Who does the coding: Grok. {WAITS}").as_str())
            );
            // Its words and button can be taller than More's share of a short
            // window at large text; each part is reached on its own.
            assert_eq!(window.find("code-helper-busy").label(), Some(WAITS));
            reveal(window, "code-strip-scroll", "code-more-mode", cx);
            assert_eq!(
                window.find("code-more-mode").label(),
                Some("How much it asks: Ask first")
            );
            reveal(window, "code-strip-scroll", "code-helper-stop-switch", cx);
            assert!(window.find("code-helper-stop-switch").visible());
            window.click("code-helper-stop-switch", cx);
            window.render_frame(cx);
        })
        .unwrap();
        // Stop and switch stops the step the way Stop does.
        assert_eq!(
            take(&commands),
            CodeCommand::Stop {
                session_id: s.id.clone()
            }
        );
        deliver(
            &events,
            CodeEvent::TurnEnded {
                session_id: s.id.clone(),
                error: Some("Stopped.".into()),
                undoable: false,
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            reveal(window, "code-strip-scroll", "code-helper", cx);
            assert_ne!(window.find("code-helper").disabled(), Some(true));
            assert_eq!(
                window.find("code-helper").label(),
                Some("Who does the coding: Grok")
            );
            assert!(window.try_find("code-helper-busy").is_none());
        })
        .unwrap();
        // A mode picked meanwhile is named the same in More.
        deliver(
            &events,
            CodeEvent::ModeChanged {
                session_id: s.id.clone(),
                mode: PermissionMode::AcceptEdits,
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            reveal(window, "code-strip-scroll", "code-more-mode", cx);
            assert_eq!(
                window.find("code-more-mode").label(),
                Some("How much it asks: Edits allowed")
            );
        })
        .unwrap();
    }
}
