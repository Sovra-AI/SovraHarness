//! One `Shell`, two windows: the workspace outlives its window.
//!
//! The first window is closed, runtime events keep arriving with no window at all,
//! and the same `Shell` is then shown in a second window. Each test says what a
//! person does in that second window, so a control that only looks right fails.
//!
//! What a headless window cannot show is listed where it matters: the platform's
//! own quitting, native plugin pages, input methods and the pixels of the caret.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::Root;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, Focusable as _, IntoElement,
    ParentElement as _, Render, ScrollDelta, Styled as _, Subscription, TestAppContext, Window,
    div, point, px, size,
};
use sovra_core::code::{
    CallKind, CallState, CodeCall, CodeCommand, CodeEvent, CodeSessionSummary, PermissionMode,
};
use sovra_core::models::{
    CatalogSnapshot, ModelCommand, ModelConnection, ModelEvent, ModelInfo, ModelKey,
    ModelPreferences, ProviderKind,
};
use sovra_core::training::{TrainingEvent, TrainingPhase, TrainingState};
use sovra_core::{AuthCommand, AuthEvent, Command, Event, NavTab};
use sovra_runtime::Client;
use sovra_ui::Shell;

const ROOM: (f32, f32) = (2560., 1440.);

/// The workspace and whichever window shows it now.
struct Host {
    shell: Entity<Shell>,
    window: Option<AnyWindowHandle>,
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
}

fn settle(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.run_until_parked();
}

impl Host {
    fn open(cx: &mut TestAppContext, tab: NavTab) -> Self {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| sovra_ui::init(client, cx));
        let mut held = None;
        let window = cx.open_window(size(px(ROOM.0), px(ROOM.1)), |window, cx| {
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(0, window, cx);
                shell.select_tab(tab, cx);
                shell
            });
            held = Some(shell.clone());
            Root::new(shell, window, cx)
        });
        let host = Self {
            shell: held.expect("the window made its shell"),
            window: Some(window.into()),
            commands,
            events,
        };
        host.activate(cx);
        host
    }

    /// Text boxes only count as having the keyboard in the window in front.
    fn activate(&self, cx: &mut TestAppContext) {
        self.draw(cx, |window, _| window.activate_window());
        self.draw(cx, |_, _| {});
    }

    fn close(&mut self, cx: &mut TestAppContext) {
        let window = self.window.take().expect("a window to close");
        cx.update_window(window, |_, window, _| window.remove_window())
            .expect("the window is open");
        settle(cx);
        assert!(cx.update(|cx| cx.windows().is_empty()), "no window is left");
    }

    fn reopen(&mut self, cx: &mut TestAppContext) {
        self.reopen_at(ROOM, cx);
    }

    fn reopen_at(&mut self, room: (f32, f32), cx: &mut TestAppContext) {
        assert!(self.window.is_none(), "one window at a time");
        let shell = self.shell.clone();
        let window = cx.open_window(size(px(room.0), px(room.1)), |window, cx| {
            shell.update(cx, |shell, cx| shell.reattach(window, cx));
            Root::new(shell, window, cx)
        });
        self.window = Some(window.into());
        self.activate(cx);
    }

    fn second_window(&mut self, cx: &mut TestAppContext) {
        self.close(cx);
        self.reopen(cx);
    }

    /// One thing a person does, then everything it set off.
    fn draw<T>(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut App) -> T) -> T {
        let value = cx
            .update_window(self.window.expect("a window"), |_, window, cx| {
                window.render_frame(cx);
                act(window, cx)
            })
            .expect("the window is open");
        settle(cx);
        value
    }

    fn press(&self, key: &str, cx: &mut TestAppContext) {
        self.draw(cx, |window, cx| window.press(key, cx));
    }

    fn type_in(&self, text: &str, cx: &mut TestAppContext) {
        self.draw(cx, |window, cx| window.input(text, cx));
    }

    fn click(&self, id: impl Into<gpui_kit::ElementId>, cx: &mut TestAppContext) {
        let id = id.into();
        self.draw(cx, |window, cx| window.click(id, cx));
    }

    fn send(&self, event: Event, cx: &mut TestAppContext) {
        self.events
            .send_blocking(event)
            .expect("the shell still reads events");
        settle(cx);
    }

    fn code(&self, event: CodeEvent, cx: &mut TestAppContext) {
        self.send(Event::Code(event), cx);
    }

    fn sent(&self) -> Vec<Command> {
        std::iter::from_fn(|| self.commands.try_recv().ok()).collect()
    }

    /// What the box named `label` holds.
    fn value(&self, label: &str, cx: &mut TestAppContext) -> String {
        self.draw(cx, |window, _| {
            window
                .find_by_label(label)
                .value()
                .unwrap_or_default()
                .to_owned()
        })
    }

    fn focused(&self, id: &str, cx: &mut TestAppContext) -> bool {
        let id = gpui_kit::SharedString::from(id.to_owned());
        self.draw(cx, |window, _| window.find(id).focused() == Some(true))
    }
}

fn agent(number: u32, id: &str, title: &str) -> CodeSessionSummary {
    CodeSessionSummary {
        feature: None,
        last_active: None,
        number: Some(number),
        thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
        engine: Some("claude".into()),
        agent: None,
        id: id.into(),
        title: title.into(),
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
    }
}

/// Code with three agents; the first is open.
fn code_desk(cx: &mut TestAppContext) -> Host {
    let host = Host::open(cx, NavTab::Code);
    let agents = [
        agent(1, "one", "Fix the login page"),
        agent(2, "two", "Write the tests"),
        agent(3, "three", "Tidy the styles"),
    ];
    host.code(
        CodeEvent::Loaded {
            sessions: agents.to_vec(),
            sandboxed: false,
        },
        cx,
    );
    host.code(CodeEvent::Opened(agents[0].clone()), cx);
    host.sent();
    host
}

fn key(name: &str) -> ModelKey {
    ModelKey {
        connection_id: "local".into(),
        model_id: name.into(),
    }
}

/// These chat models are ready to use.
fn offer_models(host: &Host, names: &[&str], cx: &mut TestAppContext) {
    let models = names
        .iter()
        .map(|name| ModelInfo {
            id: (*name).into(),
            name: (*name).into(),
            output_modalities: vec!["text".into()],
            ..ModelInfo::default()
        })
        .collect();
    for event in [
        ModelEvent::Loaded {
            connections: vec![ModelConnection::new("local", ProviderKind::Ollama)],
            preferences: ModelPreferences {
                active: Some(key(names[0])),
                tier_routing: sovra_core::ai_tiers::TierRouting {
                    enabled: true,
                    ..Default::default()
                },
                ..Default::default()
            },
        },
        ModelEvent::CatalogLoaded {
            connection_id: "local".into(),
            snapshot: CatalogSnapshot {
                models,
                fetched_at: 1,
            },
            cached: false,
        },
    ] {
        host.send(Event::Models(event), cx);
    }
}

#[gpui_kit::test]
fn the_chat_box_types_moves_its_cursor_and_sends_in_a_second_window(cx: &mut TestAppContext) {
    let mut host = Host::open(cx, NavTab::Chat);
    host.click("chat-composer-input", cx);
    host.type_in("Water the roses", cx);
    host.second_window(cx);

    assert_eq!(
        host.value("Message Sovra", cx),
        "Water the roses",
        "the unsent message is kept"
    );
    host.click("chat-composer-input", cx);
    host.press("end", cx);
    host.type_in("!", cx);
    host.press("home", cx);
    host.press("right", cx);
    host.type_in("_", cx);
    host.press("left", cx);
    host.press("backspace", cx);
    assert_eq!(host.value("Message Sovra", cx), "_ater the roses!");
    // Undo takes back the rest of the words typed together, then the first letter.
    host.press("shift-end", cx);
    host.type_in("Feed the fish", cx);
    host.press("secondary-z", cx);
    host.press("secondary-z", cx);
    assert_eq!(
        host.value("Message Sovra", cx),
        "_ater the roses!",
        "undo still reaches what was typed"
    );
    host.sent();
    host.press("enter", cx);
    assert!(
        host.sent().iter().any(
            |command| matches!(command, Command::RunPrompt { prompt, .. } if prompt == "_ater the roses!")
        ),
        "Enter sends"
    );
}

/// Which control has the keyboard, as a person reading the screen would say it.
fn keyboard(window: &Window) -> Vec<String> {
    window
        .elements()
        .iter()
        .filter(|element| element.focused() == Some(true))
        .map(|element| {
            format!(
                "{:?} {:?} {:?}",
                element.path().last(),
                element.label(),
                element.bounds().origin
            )
        })
        .collect()
}

#[gpui_kit::test]
fn tab_walks_the_same_controls_in_the_same_order_in_a_second_window(cx: &mut TestAppContext) {
    for tab in [NavTab::Chat, NavTab::Models, NavTab::Training] {
        let walk = |host: &Host, cx: &mut TestAppContext| -> Vec<Vec<String>> {
            (0..30)
                .map(|_| {
                    host.press("tab", cx);
                    host.draw(cx, |window, _| keyboard(window))
                })
                .collect()
        };
        let mut host = Host::open(cx, tab);
        offer_models(&host, &["Garden writer"], cx);
        let first = walk(&host, cx);
        host.second_window(cx);
        let second = walk(&host, cx);
        let named = first.iter().filter(|step| !step.is_empty()).count();
        assert!(
            named > 10,
            "{tab:?}: the walk names its controls: {first:#?}"
        );
        assert_eq!(first, second, "{tab:?}");
        host.close(cx);
    }
}

#[gpui_kit::test]
fn a_code_message_box_types_keeps_its_draft_and_sends_in_a_second_window(cx: &mut TestAppContext) {
    let mut host = code_desk(cx);
    host.click("code-draft", cx);
    host.type_in("Centre the form", cx);
    host.second_window(cx);
    let held = |host: &Host, cx: &mut TestAppContext| {
        host.draw(cx, |window, _| {
            window
                .within("code-draft")
                .find("input-state")
                .value()
                .unwrap_or_default()
                .to_owned()
        })
    };
    assert_eq!(held(&host, cx), "Centre the form", "the draft is kept");
    host.click("code-draft", cx);
    host.press("home", cx);
    host.type_in("Please ", cx);
    host.press("end", cx);
    host.press("shift-enter", cx);
    host.type_in("today", cx);
    host.press("up", cx);
    host.press("end", cx);
    host.type_in(",", cx);
    assert_eq!(held(&host, cx), "Please Centre the form,\ntoday");
    let sent = host.sent();
    assert!(
        sent.iter().any(|command| matches!(
            command,
            Command::Code(CodeCommand::SaveDraft { draft, .. })
                if draft == "Please Centre the form,\ntoday"
        )),
        "typing still saves the draft: {sent:?}"
    );
    host.press("enter", cx);
    let sent = host.sent();
    assert!(
        sent.iter().any(|command| matches!(
            command,
            Command::Code(CodeCommand::Send { prompt, .. })
                if prompt == "Please Centre the form,\ntoday"
        )),
        "Enter sends: {sent:?}"
    );
}

#[gpui_kit::test]
fn the_file_editor_edits_undoes_and_saves_in_a_second_window(cx: &mut TestAppContext) {
    let mut host = code_desk(cx);
    host.code(
        CodeEvent::FileOpened {
            session_id: "one".into(),
            path: "src/main.rs".into(),
            text: "fn main() {}\n".into(),
        },
        cx,
    );
    host.draw(cx, |window, _| {
        assert!(window.find("code-editor").visible());
    });
    host.click("code-editor", cx);
    host.press(
        if cfg!(target_os = "macos") {
            "cmd-up"
        } else {
            "ctrl-home"
        },
        cx,
    );
    host.type_in("// one\n", cx);
    host.second_window(cx);
    host.sent();

    host.click("code-editor", cx);
    host.press(
        if cfg!(target_os = "macos") {
            "cmd-up"
        } else {
            "ctrl-home"
        },
        cx,
    );
    host.press("down", cx);
    host.type_in("// two\n", cx);
    host.type_in("oops", cx);
    host.press("secondary-z", cx);
    host.click("code-file-save", cx);
    let saved = host
        .sent()
        .into_iter()
        .find_map(|command| match command {
            Command::Code(CodeCommand::SaveFile { text, expected, .. }) => Some((expected, text)),
            _ => None,
        })
        .expect("Save sends the file");
    assert_eq!(saved.0, "fn main() {}\n");
    assert!(saved.1.starts_with("// one\n// two\n"), "{saved:?}");
    assert!(saved.1.ends_with("fn main() {}\n"), "{saved:?}");
    assert!(!saved.1.contains("oops"), "undo works: {saved:?}");
}

#[gpui_kit::test]
fn a_number_box_types_and_steps_in_a_second_window(cx: &mut TestAppContext) {
    let held = |host: &Host, cx: &mut TestAppContext| {
        host.draw(cx, |window, _| {
            window
                .within("training-setting-rounds")
                .find("input-state")
                .value()
                .unwrap_or_default()
                .to_owned()
        })
    };
    let mut host = Host::open(cx, NavTab::Training);
    // The page takes settings once the runtime has said what training is doing.
    host.send(
        Event::Training(TrainingEvent::new(TrainingState {
            phase: TrainingPhase::Ready,
            ..TrainingState::default()
        })),
        cx,
    );
    let press = |host: &Host, id: &'static str, cx: &mut TestAppContext| {
        for _ in 0..40 {
            let reached = host.draw(cx, |window, cx| {
                let pane = window.find("training-page").bounds();
                let below = window.find(id).bounds().bottom() - pane.bottom();
                if below > px(0.) {
                    let delta = ScrollDelta::Pixels(point(px(0.), -below - px(40.)));
                    window.scroll("training-page", delta, cx);
                }
                below <= px(0.)
            });
            if reached {
                return host.click(id, cx);
            }
        }
        panic!("{id} could not be reached");
    };
    press(&host, "training-advanced-toggle", cx);
    // The same in the window it was made in, as the measure.
    for first in [true, false] {
        if !first {
            host.second_window(cx);
        }
        press(&host, "training-setting-rounds", cx);
        host.press("secondary-a", cx);
        host.type_in("300", cx);
        assert_eq!(held(&host, cx), "300", "first window: {first}");
        host.press("up", cx);
        assert_eq!(held(&host, cx), "310", "first window: {first}");
        host.press("down", cx);
        host.press("down", cx);
        assert_eq!(held(&host, cx), "290", "first window: {first}");
    }
}

/// The picker whose name starts with `name`, for example `Chat AI thinking: Think hard`.
fn picker(window: &Window, name: &str) -> gpui_kit::test::ElementSnapshot {
    let start = format!("{name}: ");
    window
        .elements()
        .into_iter()
        .find(|element| {
            element.role() == Some(gpui_kit::Role::ComboBox)
                && element
                    .label()
                    .is_some_and(|label| label.starts_with(&start))
        })
        .unwrap_or_else(|| panic!("no picker named {name:?}"))
}

fn shown(host: &Host, name: &str, cx: &mut TestAppContext) -> String {
    host.draw(cx, |window, _| {
        picker(window, name).label().unwrap_or_default().to_owned()
    })
}

/// Presses the picker where a mouse would.
fn press_picker(host: &Host, name: &str, cx: &mut TestAppContext) {
    let id = host.draw(cx, |window, _| {
        picker(window, name).path().last().cloned().expect("an id")
    });
    host.click(id, cx);
}

fn choices(host: &Host, cx: &mut TestAppContext) -> Vec<String> {
    host.draw(cx, |window, _| {
        window
            .find_all_by_role(gpui_kit::Role::ListBoxOption)
            .iter()
            .filter(|row| format!("{:?}", row.path().last()).contains("choice-"))
            .filter_map(|row| row.label().map(str::to_owned))
            .collect()
    })
}

/// Presses a row of the open menu.
fn choose(host: &Host, label: &str, cx: &mut TestAppContext) {
    let id = host.draw(cx, |window, _| {
        window
            .find_all_by_role(gpui_kit::Role::ListBoxOption)
            .iter()
            .filter_map(|row| row.path().last().cloned().zip(row.label()))
            .find(|(id, name)| format!("{id:?}").contains("choice-") && *name == label)
            .map_or_else(|| panic!("no choice {label:?}"), |(id, _)| id)
    });
    host.click(id, cx);
}

#[gpui_kit::test]
fn a_menu_opens_and_takes_a_choice_by_mouse_and_keyboard_in_a_second_window(
    cx: &mut TestAppContext,
) {
    let mut host = Host::open(cx, NavTab::Models);
    offer_models(&host, &["Garden writer", "Deep thinker"], cx);
    press_picker(&host, "Chat AI thinking", cx);
    host.press("escape", cx);
    host.second_window(cx);

    press_picker(&host, "Chat AI thinking", cx);
    assert!(choices(&host, cx).contains(&"Think hard".to_owned()));
    choose(&host, "Think hard", cx);
    assert!(choices(&host, cx).is_empty(), "choosing closes it");
    let sent = host.sent();
    assert!(
        sent.iter().any(|command| matches!(
            command,
            Command::Models(ModelCommand::SetTierRouting { routing })
                if routing.chat_thinking == sovra_core::ai_tiers::ThinkingLevel::High
        )),
        "{sent:?}"
    );
    assert_eq!(
        shown(&host, "Chat AI thinking", cx),
        "Chat AI thinking: Think hard"
    );

    // By keyboard: the search box in the menu has the cursor.
    press_picker(&host, "AI for complex questions", cx);
    host.type_in("Deep", cx);
    host.press("down", cx);
    host.press("enter", cx);
    assert!(choices(&host, cx).is_empty(), "Enter closes it");
    assert_eq!(
        shown(&host, "AI for complex questions", cx),
        "AI for complex questions: Deep thinker"
    );
    // Escape and a press elsewhere both leave it as it was.
    press_picker(&host, "AI for complex questions", cx);
    host.press("escape", cx);
    assert!(choices(&host, cx).is_empty(), "Escape closes it");
    press_picker(&host, "AI for complex questions", cx);
    host.click("chat-thinking-title", cx);
    assert!(choices(&host, cx).is_empty(), "a press elsewhere closes it");
}

/// A known gap, kept here so it is noticed when it closes. A menu shuts itself when
/// something else takes the keyboard, through listeners `SelectState` keeps with its
/// first window and has no public way to make again. In a later window it stays open
/// until a press elsewhere, which still shuts it.
#[gpui_kit::test]
fn a_menu_from_an_earlier_window_waits_for_a_press_when_the_keyboard_leaves(
    cx: &mut TestAppContext,
) {
    let mut host = Host::open(cx, NavTab::Models);
    offer_models(&host, &["Garden writer"], cx);
    let shuts_itself = |host: &Host, cx: &mut TestAppContext| {
        press_picker(host, "Chat AI thinking", cx);
        assert!(!choices(host, cx).is_empty(), "it opened");
        // What a shortcut or another part of Sovra does: move the keyboard.
        let elsewhere = host.shell.read_with(cx, |shell, cx| {
            shell.people_search().read(cx).focus_handle(cx)
        });
        host.draw(cx, |window, cx| elsewhere.focus(window, cx));
        host.draw(cx, |_, _| {});
        choices(host, cx).is_empty()
    };
    assert!(shuts_itself(&host, cx), "in its first window");
    host.second_window(cx);
    assert!(
        !shuts_itself(&host, cx),
        "the gap is gone: expect it to shut"
    );
    host.click("chat-thinking-title", cx);
    assert!(choices(&host, cx).is_empty(), "a press elsewhere shuts it");
}

#[gpui_kit::test]
fn a_smaller_second_window_gets_its_own_layout(cx: &mut TestAppContext) {
    let mut host = code_desk(cx);
    host.draw(cx, |window, _| {
        assert!(window.try_find("code-files").is_some());
    });
    for (room, files_beside) in [((640., 420.), false), (ROOM, true)] {
        host.close(cx);
        host.reopen_at(room, cx);
        // Panes measure themselves in one frame and settle in the next.
        host.draw(cx, |_, _| {});
        host.draw(cx, |window, _| {
            assert_eq!(
                window.try_find("code-files").is_some(),
                files_beside,
                "{room:?}"
            );
            assert!(window.find("code-draft").visible(), "{room:?}");
        });
    }
}

#[gpui_kit::test]
fn a_menu_left_open_when_the_window_closed_still_works(cx: &mut TestAppContext) {
    let mut host = Host::open(cx, NavTab::Models);
    offer_models(&host, &["Garden writer"], cx);
    press_picker(&host, "Chat AI thinking", cx);
    host.second_window(cx);
    if choices(&host, cx).is_empty() {
        press_picker(&host, "Chat AI thinking", cx);
    }
    choose(&host, "Think hard", cx);
    assert!(choices(&host, cx).is_empty(), "choosing closes it");
    assert_eq!(
        shown(&host, "Chat AI thinking", cx),
        "Chat AI thinking: Think hard"
    );
}

#[gpui_kit::test]
fn the_agents_page_gives_its_pane_the_keyboard_in_a_second_window(cx: &mut TestAppContext) {
    let mut host = code_desk(cx);
    host.click("code-draft", cx);
    host.press("secondary-3", cx);
    assert!(host.focused("code-agent-card-three", cx));
    host.second_window(cx);
    assert!(
        host.focused("code-agent-card-three", cx),
        "the pane that had the keyboard has it again, with nothing clicked"
    );
    host.press("secondary-1", cx);
    assert!(host.focused("code-agent-card-one", cx));
    host.press("secondary-2", cx);
    assert!(host.focused("code-agent-card-two", cx));
}

#[gpui_kit::test]
fn the_keyboard_returns_to_the_pane_when_its_button_goes_in_a_second_window(
    cx: &mut TestAppContext,
) {
    let mut host = code_desk(cx);
    host.click("code-draft", cx);
    host.press("secondary-3", cx);
    host.second_window(cx);
    let step = |state| CodeEvent::Call {
        session_id: "three".into(),
        call: CodeCall {
            request: None,
            call_id: "c1".into(),
            kind: CallKind::Command,
            summary: "Run the tests: cargo test".into(),
            state,
            note: None,
            output: String::new(),
            change: None,
            more_changes: Vec::new(),
        },
    };
    host.code(
        CodeEvent::TurnStarted {
            session_id: "three".into(),
            prompt: "Go".into(),
        },
        cx,
    );
    host.code(step(CallState::Asking), cx);
    for _ in 0..12 {
        if host.focused("code-agent-allow-card-three", cx) {
            break;
        }
        host.press("tab", cx);
    }
    assert!(host.focused("code-agent-allow-card-three", cx));
    host.press("enter", cx);
    host.code(step(CallState::Running), cx);
    host.draw(cx, |_, _| {});
    assert!(
        host.focused("code-agent-card-three", cx),
        "the pane takes the keyboard its button had"
    );
    host.press("secondary-2", cx);
    assert!(host.focused("code-agent-card-two", cx));
}

#[gpui_kit::test]
fn model_pickers_show_what_changed_while_there_was_no_window(cx: &mut TestAppContext) {
    // Shown before the close, and never shown before it.
    for before in [NavTab::Models, NavTab::Code] {
        let mut host = Host::open(cx, before);
        offer_models(&host, &["Garden writer"], cx);
        host.close(cx);
        offer_models(&host, &["Garden writer", "Arrived while closed"], cx);
        host.reopen(cx);
        let offered = |host: &Host, cx: &mut TestAppContext| {
            let shell = host.shell.clone();
            host.draw(cx, |_, cx| {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Models, cx));
            });
            press_picker(host, "AI for complex questions", cx);
            let offered = choices(host, cx);
            host.press("escape", cx);
            offered
        };
        // A change after reopening, while another page shows.
        if before == NavTab::Code {
            offer_models(
                &host,
                &["Garden writer", "Arrived while closed", "Later"],
                cx,
            );
            assert!(
                offered(&host, cx).contains(&"Later".to_owned()),
                "a page not drawn yet still hears changes"
            );
        }
        let offered = offered(&host, cx);
        assert!(
            offered.contains(&"Arrived while closed".to_owned()),
            "{before:?}: {offered:?}"
        );
        host.close(cx);
    }
}

#[gpui_kit::test]
fn thousands_of_events_are_read_with_no_window(cx: &mut TestAppContext) {
    const STEPS: usize = 4000;
    let mut host = code_desk(cx);
    host.code(
        CodeEvent::TurnStarted {
            session_id: "two".into(),
            prompt: "Go".into(),
        },
        cx,
    );
    host.close(cx);
    for step in 0..STEPS {
        host.events
            .send_blocking(Event::Code(CodeEvent::Call {
                session_id: "two".into(),
                call: CodeCall {
                    request: None,
                    call_id: format!("c{step}"),
                    kind: CallKind::Command,
                    summary: format!("Step {step}"),
                    state: CallState::Done,
                    note: None,
                    output: String::new(),
                    change: None,
                    more_changes: Vec::new(),
                },
            }))
            .expect("the shell still reads events");
    }
    assert!(host.events.len() >= STEPS, "they are waiting");
    settle(cx);
    assert_eq!(host.events.len(), 0, "every one was read with no window");
    // An agent starts to need the person while nobody can see it.
    host.code(
        CodeEvent::Call {
            session_id: "two".into(),
            call: CodeCall {
                request: None,
                call_id: "ask".into(),
                kind: CallKind::Command,
                summary: "Run the tests".into(),
                state: CallState::Asking,
                note: None,
                output: String::new(),
                change: None,
                more_changes: Vec::new(),
            },
        },
        cx,
    );
    host.reopen(cx);
    host.sent();
    host.press("secondary-2", cx);
    host.draw(cx, |window, _| {
        assert_eq!(
            window.find("code-agents-summary").label(),
            Some("1 needs you")
        );
    });
    host.click("code-agent-allow-card-two", cx);
    let sent = host.sent();
    assert!(
        sent.iter().any(|command| matches!(
            command,
            Command::Code(CodeCommand::Answer { call_id, .. }) if call_id == "ask"
        )),
        "{sent:?}"
    );
}

#[gpui_kit::test]
fn the_shell_can_change_windows_many_times(cx: &mut TestAppContext) {
    let mut host = Host::open(cx, NavTab::Chat);
    for turn in 0..5 {
        host.second_window(cx);
        host.click("chat-composer-input", cx);
        host.press("end", cx);
        host.type_in(&turn.to_string(), cx);
    }
    assert_eq!(host.value("Message Sovra", cx), "01234");
}

#[gpui_kit::test]
fn what_the_runtime_asks_of_the_window_reaches_the_second_one(cx: &mut TestAppContext) {
    let mut host = Host::open(cx, NavTab::Chat);
    let signed_out = AuthEvent::Loaded {
        session: None,
        has_accounts: true,
        google_ready: false,
    };
    host.send(Event::Auth(signed_out), cx);
    host.second_window(cx);
    host.click("login-email-input", cx);
    host.type_in("ada@example.com", cx);
    host.click("login-password-input", cx);
    host.type_in("correct horse", cx);
    // Signing out empties the password box, which only its window can do.
    host.send(Event::Auth(AuthEvent::SignedOut), cx);
    host.sent();
    host.click("login-submit-btn", cx);
    let sent = host.sent();
    assert!(
        sent.iter().any(|command| matches!(
            command,
            Command::Auth(AuthCommand::SignIn { email, password })
                if email == "ada@example.com" && password.is_empty()
        )),
        "the second window's password box was emptied"
    );
}

/// Bare text boxes, to see what Sovra's own pages cannot show: the focus events a
/// box sends and whether its cursor blinks.
struct Probe {
    text: Entity<InputState>,
    other: Entity<InputState>,
}

impl Probe {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            text: cx.new(|cx| InputState::new(window, cx)),
            other: cx.new(|cx| InputState::new(window, cx)),
        }
    }
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(Input::new(&self.text))
            .child(Input::new(&self.other))
    }
}

/// What a text box did while the keyboard came by Tab, stayed a while, and left.
#[derive(Debug, PartialEq, Eq)]
struct Visit {
    events: Vec<&'static str>,
    blinks: bool,
    blinks_after_leaving: bool,
}

fn visit(window: AnyWindowHandle, text: &Entity<InputState>, cx: &mut TestAppContext) -> Visit {
    let heard = Rc::new(RefCell::new(Vec::new()));
    let changes = Rc::new(Cell::new(0_usize));
    let _watching: [Subscription; 2] = cx.update(|cx| {
        let (heard, changes) = (heard.clone(), changes.clone());
        [
            cx.subscribe(text, move |_, event: &InputEvent, _| match event {
                InputEvent::Focus => heard.borrow_mut().push("focus"),
                InputEvent::Blur => heard.borrow_mut().push("blur"),
                _ => {}
            }),
            cx.observe(text, move |_, _| changes.set(changes.get() + 1)),
        ]
    });
    // A blinking cursor changes its box every half second and nothing else does.
    let blinking = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        changes.set(0);
        for _ in 0..4 {
            cx.executor().advance_clock(Duration::from_millis(500));
            cx.run_until_parked();
        }
        changes.get() >= 3
    };
    let press_tab = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| window.press("tab", cx))
            .expect("the window is open");
        settle(cx);
    };
    let handle = text.read_with(cx, gpui_kit::Focusable::focus_handle);
    let first = cx
        .update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.focused(cx).is_none()
        })
        .expect("the window is open");
    assert!(first, "nothing has the keyboard yet");
    settle(cx);
    cx.update_window(window, |_, window, cx| handle.focus(window, cx))
        .expect("the window is open");
    settle(cx);
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .expect("the window is open");
    let blinks = blinking(cx);
    press_tab(cx);
    let left = cx
        .update_window(window, |_, window, _| !handle.is_focused(window))
        .expect("the window is open");
    assert!(left, "Tab moves on");
    Visit {
        events: heard.borrow().clone(),
        blinks,
        blinks_after_leaving: blinking(cx),
    }
}

#[gpui_kit::test]
fn a_text_box_shows_its_cursor_and_tells_of_its_focus_in_a_second_window(cx: &mut TestAppContext) {
    let mut host = Host::open(cx, NavTab::Chat);
    let old = host.draw(cx, |window, cx| cx.new(|cx| Probe::new(window, cx)));
    host.close(cx);

    let show = |probe: Option<Entity<Probe>>, cx: &mut TestAppContext| {
        let shell = host.shell.clone();
        let mut held = None;
        let window: AnyWindowHandle = cx
            .open_window(size(px(800.), px(600.)), |window, cx| {
                shell.update(cx, |shell, cx| shell.reattach(window, cx));
                window.blur(cx);
                let probe = probe.unwrap_or_else(|| cx.new(|cx| Probe::new(window, cx)));
                held = Some(probe.clone());
                Root::new(probe, window, cx)
            })
            .into();
        let text = held
            .expect("the window shows a probe")
            .read_with(cx, |probe, _| probe.text.clone());
        let visit = visit(window, &text, cx);
        cx.update_window(window, |_, window, _| window.remove_window())
            .expect("the window is open");
        visit
    };
    let at_home = show(None, cx);
    let moved = show(Some(old), cx);
    assert_eq!(
        at_home,
        Visit {
            events: vec!["focus", "blur"],
            blinks: true,
            blinks_after_leaving: false,
        },
        "what a box does in the window it was made in"
    );
    assert_eq!(
        moved,
        Visit {
            // GPUI keeps the cursor's stop to itself; see `window_bound`.
            blinks_after_leaving: true,
            ..at_home
        }
    );
}
