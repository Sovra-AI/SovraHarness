//! Knowledge shows what already happened, apart from files and saved facts.
//!
//! The sentences come from the same report `/find-patterns` uses.

use crate::knowledge_support;

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, WindowHandle, px, size};
use sovra_core::mining::{
    ActorKind, COULD_NOT_LOOK, ConsentScope, LOOKING, MiningLog, NOTHING_FOUND, ObservationDraft,
    Outcome, SourceRef, TokenUse,
};
use sovra_core::models::InterfaceScale;
use sovra_core::skills::{SkillCommand, SkillEvent};
use sovra_core::{Command, Event, NavTab};
use sovra_runtime::Client;
use sovra_ui::Shell;

fn step(id: &str, run: &str, at_ms: u64, activity: &str, outcome: Outcome) -> ObservationDraft {
    ObservationDraft {
        id: id.into(),
        run_id: run.into(),
        at_ms,
        activity: activity.into(),
        actor: ActorKind::Agent,
        plugin_id: None,
        model_id: Some("model-a".into()),
        tool_id: Some(activity.into()),
        duration_ms: Some(12),
        token_usage: Some(TokenUse {
            input: 3,
            output: 4,
        }),
        outcome,
        consent: ConsentScope::Local,
        source_refs: vec![SourceRef {
            id: format!("source-{run}"),
            revision: 1,
        }],
        reasoning: None,
    }
}

/// One in-scope history that the shipped report turns into every plain sentence.
fn happened() -> sovra_core::mining::DiscoveryReport {
    let mut log = MiningLog::default();
    let mut drafts = Vec::new();
    for (index, run) in ["p1", "p2", "p3"].iter().enumerate() {
        let at = index as u64 * 100;
        drafts.push(step(
            &format!("{run}-research"),
            run,
            at,
            "research",
            Outcome::Success,
        ));
        drafts.push(step(
            &format!("{run}-report"),
            run,
            at + 1,
            "report",
            Outcome::Success,
        ));
    }
    for (index, run) in ["f1", "f2", "f3"].iter().enumerate() {
        let at = 1_000 + index as u64 * 100;
        drafts.push(step(
            &format!("{run}-research"),
            run,
            at,
            "research",
            Outcome::Success,
        ));
        if *run == "f2" {
            drafts.push(step(
                &format!("{run}-validate"),
                run,
                at + 1,
                "validate",
                Outcome::Success,
            ));
        }
        drafts.push(step(
            &format!("{run}-generate"),
            run,
            at + 2,
            "generate",
            Outcome::Success,
        ));
        drafts.push(step(
            &format!("{run}-review"),
            run,
            at + 3,
            "review",
            Outcome::Success,
        ));
    }
    drafts.push(step("plan-1", "plan-1", 2_000, "plan", Outcome::Success));
    drafts.push(step("plan-2", "plan-2", 2_100, "plan", Outcome::Failure));
    drafts.push(step("plan-3", "plan-3", 2_200, "plan", Outcome::Success));
    drafts.push(step("typo-1", "typo-1", 3_000, "typo", Outcome::Failure));
    drafts.push(step("typo-2", "typo-2", 3_100, "typo", Outcome::Failure));
    drafts.push(step("now-1", "now", 8_000, "check", Outcome::Success));
    for draft in drafts {
        log.record(draft).expect("in-scope observation");
    }
    let report = log.present(9_000, "");
    assert!(!report.starts_training);
    assert!(!report.leaves_computer);
    assert_eq!(log.facts_written(), 0);
    report
}

fn open_knowledge(
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
    scale: u16,
) -> (
    WindowHandle<Root>,
    async_channel::Receiver<Command>,
    async_channel::Sender<Event>,
) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        sovra_ui::design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
    });
    let window = cx.open_window(size(px(width), px(height)), |window, cx| {
        let shell = cx.new(|cx| {
            let mut shell = Shell::new(0, window, cx);
            shell.select_tab(NavTab::Knowledge, cx);
            shell
        });
        Root::new(shell, window, cx)
    });
    (window, commands, events)
}

#[gpui_kit::test]
fn knowledge_place_shows_what_happened_apart_from_files_and_facts(cx: &mut TestAppContext) {
    let report = happened();
    for phrase in [
        "often shows up with",
        "often follow",
        "often happen together",
        "stands out",
        "keeps happening",
        "has changed",
        "looks out of date",
        "The usual flow",
        "sits in the middle",
    ] {
        assert!(
            report.message.contains(phrase),
            "missing {phrase}\n{}",
            report.message
        );
    }
    let offer = report
        .offer
        .clone()
        .expect("a helper is offered, not added");
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (window, commands, events) = open_knowledge(cx, width, height, scale);
        cx.update_window(window.into(), |_, window, cx| {
            knowledge_support::reveal(window, "knowledge-more-toggle", cx);
            window.click("knowledge-more-toggle", cx);
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                Theme::change(mode, Some(window), cx);
                knowledge_support::reveal(window, "knowledge-patterns-empty", cx);
                assert_eq!(
                    window.find("knowledge-patterns-empty").label(),
                    Some(NOTHING_FOUND)
                );
                assert!(window.try_find("knowledge-patterns-found").is_none());
                assert!(window.try_find("knowledge-patterns-looking").is_none());
                assert!(window.try_find("knowledge-patterns-unavailable").is_none());
                assert!(window.try_find("knowledge-files").is_some());
                assert!(window.try_find("explore-query").is_some());
            }
            knowledge_support::reveal(window, "knowledge-look-patterns", cx);
            window.click("knowledge-look-patterns", cx);
            knowledge_support::reveal(window, "knowledge-patterns-looking", cx);
            assert_eq!(
                window.find("knowledge-patterns-looking").label(),
                Some(LOOKING)
            );
            assert!(window.try_find("knowledge-patterns-empty").is_none());
            assert!(window.try_find("knowledge-patterns-found").is_none());
        })
        .unwrap();
        assert!(
            std::iter::from_fn(|| commands.try_recv().ok()).any(|command| {
                matches!(
                    command,
                    Command::Skills(SkillCommand::Discover { query }) if query.is_empty()
                )
            })
        );
        events
            .send_blocking(Event::Skills(SkillEvent::Found {
                message: report.message.clone(),
                offer: Some(offer.clone()),
            }))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                Theme::change(mode, Some(window), cx);
                knowledge_support::reveal(window, "knowledge-patterns-found", cx);
                let found = window.find("knowledge-patterns-found");
                let shown = found.label().map(ToString::to_string).unwrap_or_default();
                assert_eq!(shown, report.message);
                assert!(!shown.contains("Found in your files"));
                assert!(!shown.contains("saved fact"));
                let note_element = window.find("knowledge-patterns-note");
                let note = note_element
                    .label()
                    .map(ToString::to_string)
                    .unwrap_or_default();
                assert!(note.contains("not saved facts"));
                assert!(note.contains("not new skills"));
                assert!(window.try_find("knowledge-patterns-empty").is_none());
                assert!(window.try_find("knowledge-patterns-looking").is_none());
                assert!(window.try_find("knowledge-patterns-unavailable").is_none());
                let bounds = window.find("knowledge-patterns-found").bounds();
                assert!(bounds.right() <= px(width) + px(1.));
            }
            knowledge_support::reveal(window, "knowledge-add-helper", cx);
            window.click("knowledge-add-helper", cx);
        })
        .unwrap();
        assert!(
            std::iter::from_fn(|| commands.try_recv().ok()).any(|command| {
                matches!(
                    command,
                    Command::Skills(SkillCommand::ConfirmHelper { name }) if name == offer
                )
            })
        );

        let (missed, commands, _events) = open_knowledge(cx, width, height, scale);
        drop(commands);
        cx.update_window(missed.into(), |_, window, cx| {
            Theme::change(ThemeMode::Light, Some(window), cx);
            knowledge_support::reveal(window, "knowledge-more-toggle", cx);
            window.click("knowledge-more-toggle", cx);
            knowledge_support::reveal(window, "knowledge-look-patterns", cx);
            window.click("knowledge-look-patterns", cx);
            knowledge_support::reveal(window, "knowledge-patterns-unavailable", cx);
            assert_eq!(
                window.find("knowledge-patterns-unavailable").label(),
                Some(COULD_NOT_LOOK)
            );
            assert!(window.try_find("knowledge-patterns-looking").is_none());
            assert!(window.try_find("knowledge-patterns-found").is_none());
            assert!(window.try_find("knowledge-patterns-empty").is_none());
            Theme::change(ThemeMode::Dark, Some(window), cx);
            knowledge_support::reveal(window, "knowledge-patterns-unavailable", cx);
            assert_eq!(
                window.find("knowledge-patterns-unavailable").label(),
                Some(COULD_NOT_LOOK)
            );
        })
        .unwrap();
    }
}
