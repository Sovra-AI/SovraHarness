//! What a paired phone reads and presses on My AIs.
//!
//! A phone rebuilds My AIs from the labelled elements of an observation. Every
//! control on the page is pressed here through the phone's own request path, and
//! the computer answers the way the runtime does. A picker names what it shows
//! (`Chat AI thinking: Think hard`), and while it is open each choice is a named
//! `ListBoxOption` a phone can press. The observations are kept in
//! `tests/fixtures/phone/my-ais-*.json` for the phone apps' own tests; rewrite them
//! with `SOVRA_WRITE_PHONE_FIXTURES=1 cargo test -p sovra-ui --test styling my_ais_phone`.

use super::code_phone::{Desk, anywhere, found, keep, names};
use super::knowledge_profile::settle;
use gpui_kit::TestAppContext;
use serde_json::Value;
use sovra_core::Event;
use sovra_core::ai_tiers::{
    DecisionSource, LayaStatus, Sorter, ThinkingLevel, TierDecision, TierRouting,
};
use sovra_core::development::UiRequest;
use sovra_core::models::{ModelCommand, ModelEvent, ModelKey, ModelPreferences};
use sovra_core::providers::ModelTier;

fn key(name: &str) -> ModelKey {
    ModelKey {
        connection_id: "local".into(),
        model_id: name.into(),
    }
}

/// Opens My AIs from the sidebar the way a phone does, with three chat models.
fn my_ais(cx: &mut TestAppContext) -> (Desk, Value) {
    let mut desk = Desk::open(cx, 1280., 900.);
    desk.offer_models(
        cx,
        &["Garden writer", "Deep thinker", "Quick helper"],
        "Garden writer",
    );
    let view = desk.press(cx, "Button", "My AIs");
    (desk, view)
}

/// The routing a press asked the runtime to save. The runtime saves it and says so,
/// which is answered here.
fn saved(desk: &mut Desk, cx: &mut TestAppContext) -> TierRouting {
    let routing = std::mem::take(&mut desk.models)
        .into_iter()
        .rev()
        .find_map(|command| match command {
            ModelCommand::SetTierRouting { routing } => Some(routing),
            _ => None,
        })
        .expect("the press saved a choice");
    desk.events
        .send_blocking(Event::Models(ModelEvent::PreferencesChanged(
            ModelPreferences {
                active: Some(key("Garden writer")),
                tier_routing: routing.clone(),
                ..ModelPreferences::default()
            },
        )))
        .expect("the shell receives events");
    settle(cx);
    routing
}

fn model_commands(desk: &mut Desk) -> Vec<ModelCommand> {
    std::mem::take(&mut desk.models)
}

/// The visible choices of the open picker, in the order shown.
fn choices(view: &Value) -> Vec<String> {
    view["elements"]
        .as_array()
        .expect("elements")
        .iter()
        .filter(|element| element["visible"] == true && element["role"] == "ListBoxOption")
        .filter_map(|element| element["label"].as_str().map(str::to_owned))
        .collect()
}

fn picker(view: &Value, name: &str) -> String {
    view["elements"]
        .as_array()
        .expect("elements")
        .iter()
        .filter(|element| element["visible"] == true && element["role"] == "ComboBox")
        .filter_map(|element| element["label"].as_str())
        .find(|label| label.starts_with(&format!("{name}: ")))
        .unwrap_or_else(|| panic!("no picker named {name:?}: {}", names(view)))
        .to_owned()
}

#[gpui_kit::test]
fn a_phone_reads_my_ais_and_changes_how_long_the_chat_ai_thinks(cx: &mut TestAppContext) {
    let (mut desk, view) = my_ais(cx);
    keep("my-ais", &view);
    // What the page says, in words a phone can show.
    for (role, label) in [
        ("Heading", "How long your chat AI thinks"),
        ("Heading", "Simple questions"),
        ("Heading", "Complex questions"),
        ("Button", "Chat"),
        ("Button", "Change AI"),
        ("Switch", "Choose an AI by how hard the question is"),
        ("ComboBox", "Chat AI thinking: AI decides"),
        ("ComboBox", "AI for simple questions: Use my chat AI"),
        ("ComboBox", "Thinking for complex questions: Think hard"),
    ] {
        assert!(
            found(&view, role, label).is_some(),
            "no {role} {label:?}: {}",
            names(&view)
        );
    }
    assert!(
        found(&view, "Switch", "Choose an AI by how hard the question is")
            .is_some_and(|switch| switch["checked"] == false),
        "the switch says it is off"
    );

    let open = desk.press(cx, "ComboBox", "Chat AI thinking: AI decides");
    keep("my-ais-picker-open", &open);
    assert_eq!(
        choices(&open),
        ThinkingLevel::ALL.map(ThinkingLevel::label),
        "an open picker lists every choice by name"
    );
    let chosen = desk.press(cx, "ListBoxOption", "Think hard");
    assert_eq!(saved(&mut desk, cx).chat_thinking, ThinkingLevel::High);
    assert!(choices(&chosen).is_empty(), "choosing closes the list");
    let view = desk.look(cx);
    assert_eq!(
        picker(&view, "Chat AI thinking"),
        "Chat AI thinking: Think hard"
    );
}

#[gpui_kit::test]
fn a_phone_turns_on_sorting_by_difficulty_and_sets_each_tier(cx: &mut TestAppContext) {
    let (mut desk, _) = my_ais(cx);
    desk.press(cx, "Switch", "Choose an AI by how hard the question is");
    assert!(saved(&mut desk, cx).enabled);
    let view = desk.look(cx);
    keep("my-ais-sorting", &view);
    for (role, label) in [
        ("Heading", "How questions are sorted"),
        ("Heading", "Try a question"),
        ("TextInput", "Type a question to see how it is sorted"),
        ("Button", "Sort it"),
        ("Button", "Download Laya"),
    ] {
        assert!(
            anywhere(&view, role, label).is_some(),
            "no {role} {label:?}: {}",
            names(&view)
        );
    }
    assert!(
        found(&view, "Switch", "Choose an AI by how hard the question is")
            .is_some_and(|switch| switch["checked"] == true)
    );

    // A different AI for complex questions.
    let open = desk.press(cx, "ComboBox", "AI for complex questions: Use my chat AI");
    assert_eq!(
        choices(&open),
        [
            "Use my chat AI",
            "Deep thinker",
            "Garden writer",
            "Quick helper"
        ]
    );
    desk.press(cx, "ListBoxOption", "Deep thinker");
    let routing = saved(&mut desk, cx);
    assert_eq!(
        routing.choice(ModelTier::Deep).model,
        Some(key("Deep thinker"))
    );
    let view = desk.look(cx);
    assert_eq!(
        picker(&view, "AI for complex questions"),
        "AI for complex questions: Deep thinker"
    );

    // And a little thinking for simple ones.
    desk.press(
        cx,
        "ComboBox",
        &picker(&view, "Thinking for simple questions"),
    );
    desk.press(cx, "ListBoxOption", "Think a little");
    assert_eq!(
        saved(&mut desk, cx).choice(ModelTier::Fast).thinking,
        ThinkingLevel::Low
    );
    let view = desk.look(cx);
    assert_eq!(
        picker(&view, "Thinking for simple questions"),
        "Thinking for simple questions: Think a little"
    );

    // Laya sorts instead of the quick rules.
    let laya = "Laya, on this computer. A small sorting AI built into Sovra. Reads 100+ languages. Nothing leaves your computer.";
    let view = desk.press(cx, "Button", laya);
    assert_eq!(saved(&mut desk, cx).sorter, Sorter::Laya);
    let view = if found(&view, "Button", laya).is_some_and(|b| b["checked"] == true) {
        view
    } else {
        desk.look(cx)
    };
    assert!(
        found(&view, "Button", laya).is_some_and(|button| button["checked"] == true),
        "the chosen way of sorting says so: {}",
        names(&view)
    );

    // Download Laya, and stop the download.
    desk.press(cx, "Button", "Download Laya");
    assert!(
        model_commands(&mut desk)
            .iter()
            .any(|command| matches!(command, ModelCommand::InstallLaya))
    );
    desk.events
        .send_blocking(Event::Models(ModelEvent::LayaStatus(
            LayaStatus::Downloading {
                received: 1,
                total: 4,
            },
        )))
        .expect("the shell receives events");
    settle(cx);
    desk.press(cx, "Button", "Stop download");
    assert!(
        model_commands(&mut desk)
            .iter()
            .any(|command| matches!(command, ModelCommand::CancelLayaInstall))
    );

    // Try a question: type it, then Sort it.
    let question = "Think hard: prove that there are infinitely many primes";
    // The box is under the window's edge: the phone scrolls the page to it first.
    let before = desk.look(cx);
    assert!(
        found(&before, "ScrollView", "My AIs").is_some(),
        "the page names the part that scrolls: {}",
        names(&before)
    );
    desk.press(cx, "TextInput", "Type a question to see how it is sorted");
    desk.fill(cx, "Type a question to see how it is sorted", question);
    desk.press(cx, "Button", "Sort it");
    assert!(
        model_commands(&mut desk).iter().any(|command| matches!(
            command,
            ModelCommand::TestTierDecision { prompt } if prompt == question
        )),
        "Sort it asks where the typed question would go"
    );
    desk.events
        .send_blocking(Event::Models(ModelEvent::TierTested {
            prompt: question.into(),
            decision: TierDecision {
                tier: ModelTier::Deep,
                source: DecisionSource::Asked,
                reason: "you wrote \u{201c}think hard\u{201d}".into(),
            },
        }))
        .expect("the shell receives events");
    settle(cx);
    let view = desk.look(cx);
    keep("my-ais-tested", &view);
    let answer = format!(
        "\u{201c}{question}\u{201d} is a complex question: you wrote \u{201c}think hard\u{201d} (You asked). It goes to Deep thinker · Think hard."
    );
    assert!(
        view["elements"]
            .as_array()
            .expect("elements")
            .iter()
            .any(|element| element["role"].is_null() && element["label"] == answer.as_str()),
        "the answer is read out: {}",
        names(&view)
    );
}

#[gpui_kit::test]
fn chat_and_change_ai_go_where_they_do_on_the_computer(cx: &mut TestAppContext) {
    let (mut desk, _) = my_ais(cx);
    let view = desk.press(cx, "Button", "Change AI");
    assert!(
        found(&view, "Button", "Change the selected AI")
            .is_some_and(|button| button["checked"] == true),
        "Change AI opens the list of other AIs on Models: {}",
        names(&view)
    );
    assert!(
        view["elements"]
            .as_array()
            .expect("elements")
            .iter()
            .any(|element| element["role"] == "Button"
                && element["label"]
                    .as_str()
                    .is_some_and(|label| label.starts_with("Use Deep thinker."))),
        "the other AIs can be chosen: {}",
        names(&view)
    );
    let view = desk.press(cx, "Button", "My AIs");
    assert!(
        view["elements"]
            .as_array()
            .expect("elements")
            .iter()
            .all(|element| element["role"] != "MultilineTextInput"),
        "My AIs shows no chat box"
    );
    // The page's own Chat button, not the sidebar's: the one furthest right.
    let page_chat = view["elements"]
        .as_array()
        .expect("elements")
        .iter()
        .filter(|element| {
            element["visible"] == true && element["role"] == "Button" && element["label"] == "Chat"
        })
        .max_by(|a, b| {
            a["bounds"]["x"]
                .as_f64()
                .partial_cmp(&b["bounds"]["x"].as_f64())
                .expect("numbers")
        })
        .expect("My AIs has a Chat button")["target"]
        .as_str()
        .expect("a target")
        .to_owned();
    desk.phone(
        cx,
        view["revision"].as_str(),
        UiRequest::Click { target: page_chat },
    )
    .expect("Chat is pressed");
    settle(cx);
    let view = desk.look(cx);
    assert!(
        view["elements"]
            .as_array()
            .expect("elements")
            .iter()
            .any(|element| element["visible"] == true
                && element["role"] == "MultilineTextInput"
                && element["disabled"] != true),
        "Chat opens the chat with its box ready: {}",
        names(&view)
    );
}
