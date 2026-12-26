//! Workflows has a place: a page that says what a workflow is, one way into chat
//! to describe a task, and the `/workflows` shortcut with its other names. Words
//! after the shortcut go to Sovra's helper.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    App, AppContext as _, Bounds, Entity, Pixels, Role, TestAppContext, Window, px, size,
};
use sovra_core::models::InterfaceScale;
use sovra_core::skills::{Skill, SkillEvent, builtin_skills};
use sovra_core::{Command, Event, NavTab};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

use crate::nav;

const SIZES: [(f32, f32, u16); 3] = [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)];
const EXAMPLE: &str =
    "Every weekday at nine, count the files in my Invoices folder and tell me how many there are.";

struct Desk {
    window: gpui_kit::WindowHandle<Root>,
    shell: Entity<Shell>,
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
}

fn settle(cx: &mut TestAppContext) {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
}

/// A workspace with the built-in skills, at a size, text size and theme.
fn desk(cx: &mut TestAppContext, (width, height, scale): (f32, f32, u16), mode: ThemeMode) -> Desk {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
        Theme::change(mode, None, cx);
    });
    let mut shell = None;
    let window = cx.open_window(size(px(width), px(height)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let desk = Desk {
        window,
        shell: shell.unwrap(),
        commands,
        events,
    };
    load_skills(&desk, builtin_skills(), cx);
    desk
}

fn load_skills(desk: &Desk, skills: Vec<Skill>, cx: &mut TestAppContext) {
    desk.events
        .send_blocking(Event::Skills(SkillEvent::Loaded {
            skills,
            issues: Vec::new(),
        }))
        .unwrap();
    settle(cx);
}

fn in_view(part: Bounds<Pixels>, page: Bounds<Pixels>) -> bool {
    part.top() >= page.top() - px(1.) && part.bottom() <= page.bottom() + px(1.)
}

fn within(part: Bounds<Pixels>, frame: Bounds<Pixels>, what: &str, where_: &str) {
    assert!(
        part.left() >= frame.left() - px(1.) && part.right() <= frame.right() + px(1.),
        "{what} runs outside its column at {where_}: {part:?} in {frame:?}"
    );
    assert!(
        part.size.width > px(0.) && part.size.height > px(0.),
        "{what} has no size at {where_}"
    );
}

/// Scrolls the Workflows page until the part is inside it.
fn reveal(window: &mut Window, id: &'static str, cx: &mut App) {
    for _ in 0..60 {
        window.render_frame(cx);
        let bounds = window.find(id).bounds();
        let page = window.find("sovra-workflows-view").bounds();
        if in_view(bounds, page) {
            return;
        }
        // A part taller than the page is in view once its top is.
        if bounds.size.height > page.size.height && bounds.top() >= page.top() - px(1.) {
            return;
        }
        let delta = if bounds.top() < page.top() {
            page.top() - bounds.top()
        } else {
            (page.bottom() - bounds.bottom()).max(page.top() - bounds.top())
        };
        window.scroll(
            "sovra-workflows-view",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), delta)),
            cx,
        );
    }
    panic!("{id} must be reachable by scrolling Workflows");
}

/// Runs what is in the message box, as Enter does.
fn send(shell: &Entity<Shell>, text: &str, window: &mut Window, cx: &mut App) {
    shell.update(cx, |shell, cx| {
        shell.fill_composer_draft(text, window, cx);
        shell.submit_composer(window, cx);
    });
    window.render_frame(cx);
}

fn message_box(window: &Window) -> String {
    window
        .find_by_label("Message Sovra")
        .value()
        .unwrap_or_default()
        .to_owned()
}

fn asked_no_ai(commands: &async_channel::Receiver<Command>) {
    let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(
        !sent.iter().any(|command| matches!(
            command,
            Command::RunPrompt { .. } | Command::RunWithFiles { .. }
        )),
        "nothing here asks an AI: {sent:?}"
    );
}

#[gpui_kit::test]
fn the_workflows_page_explains_itself_and_fits_at_every_test_size(cx: &mut TestAppContext) {
    for size in SIZES {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let (width, height, scale) = size;
            let where_ = format!("{width}×{height} @{scale}% {mode:?}");
            let desk = desk(cx, size, mode);
            let shell = desk.shell.clone();
            cx.update_window(desk.window.into(), |_, window, cx| {
                window.render_frame(cx);
                // The sidebar has it, straight after Schedules.
                nav::click_in_sidebar(window, "nav-workflows", cx);
                window.render_frame(cx);
                assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Workflows);
                let link = window.find("nav-workflows");
                assert_eq!(link.label(), Some("Workflows"), "{where_}");
                assert_eq!(link.checked(), Some(true), "{where_}");
                let schedules = window.find("nav-schedules").bounds();
                assert!(
                    link.bounds().top() >= schedules.bottom() - px(1.),
                    "Workflows is not under Schedules at {where_}"
                );

                let page = window.find("sovra-workflows-view");
                assert_eq!(page.role(), Some(Role::ScrollView), "{where_}");
                assert_eq!(page.label(), Some("Workflows"), "{where_}");
                let page = page.bounds();
                assert!(
                    page.left() >= px(0.)
                        && page.right() <= px(width) + px(1.)
                        && page.top() >= px(0.)
                        && page.bottom() <= px(height) + px(1.),
                    "Workflows leaves the window at {where_}: {page:?}"
                );
                let column = window.find("workflows-column").bounds();
                within(column, page, "the column", &where_);

                // What it is, in plain words, with one everyday example.
                let title = window.find("workflows-title");
                assert_eq!(title.role(), Some(Role::Heading), "{where_}");
                assert_eq!(title.label(), Some("Workflows"), "{where_}");
                assert!(
                    in_view(title.bounds(), page),
                    "the heading starts below the fold at {where_}"
                );
                let what = window.find("workflows-what");
                assert_eq!(what.role(), Some(Role::Note), "{where_}");
                assert!(
                    what.label()
                        .is_some_and(|words| words.contains("the same way every time")),
                    "{where_}: {:?}",
                    what.label()
                );
                let example = window.find("workflows-example");
                assert_eq!(example.role(), Some(Role::Note), "{where_}");
                assert!(
                    example.label().is_some_and(|words| words.contains(EXAMPLE)),
                    "{where_}: {:?}",
                    example.label()
                );
                // It says plainly what this version can do, and names no
                // workflow it does not have.
                let status = window.find("workflows-status");
                assert_eq!(status.role(), Some(Role::Note), "{where_}");
                assert!(
                    status
                        .label()
                        .is_some_and(|words| words.contains("starts by itself once it is on")),
                    "{where_}: {:?}",
                    status.label()
                );
                assert!(
                    window.try_find("workflows-open-skills").is_none(),
                    "{where_}"
                );
                let action = window.find("workflows-describe");
                assert_eq!(action.label(), Some("Describe a task in chat"), "{where_}");
                assert_ne!(action.disabled(), Some(true), "{where_}");

                // Every part keeps to the column, in the order a person reads it,
                // and can be scrolled to in the smallest pane.
                let mut above = None;
                for part in [
                    "workflows-title",
                    "workflows-what",
                    "workflows-example",
                    "workflows-describe",
                    "workflows-status",
                ] {
                    reveal(window, part, cx);
                    let column = window.find("workflows-column").bounds();
                    let bounds = window.find(part).bounds();
                    within(bounds, column, part, &where_);
                    let top = bounds.top() - column.top();
                    assert!(
                        above.is_none_or(|above| top >= above),
                        "{part} is out of order at {where_}"
                    );
                    above = Some(top);
                }
                let (action, status) = (
                    window.find("workflows-describe").bounds(),
                    window.find("workflows-status").bounds(),
                );
                assert!(
                    !action.intersects(&status),
                    "the action covers the note under it at {where_}: {action:?} {status:?}"
                );

                if width >= 2560. {
                    // Reading width, centred: no full-bleed text on a large monitor.
                    let cap = design::tokens(cx)
                        .layout
                        .reading_width
                        .to_pixels(window.rem_size());
                    assert!(
                        column.size.width <= cap + px(2.),
                        "the column is full-bleed at {where_}: {column:?} > {cap:?}"
                    );
                    let page = window.find("sovra-workflows-view").bounds();
                    let left = column.left() - page.left();
                    let right = page.right() - column.right();
                    assert!(
                        (left - right).abs() <= px(2.),
                        "the column is not centred at {where_}: {left:?} / {right:?}"
                    );
                    // With room to spare the whole page is seen at once.
                    for part in ["workflows-describe", "workflows-status"] {
                        assert!(
                            in_view(window.find(part).bounds(), page),
                            "{part} is below the fold at {where_}"
                        );
                    }
                }
                window.remove_window();
            })
            .unwrap();
            asked_no_ai(&desk.commands);
        }
    }
}

#[gpui_kit::test]
fn describe_a_task_is_reached_by_keyboard_and_starts_the_shortcut_in_chat(cx: &mut TestAppContext) {
    for size in SIZES {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let where_ = format!("{size:?} {mode:?}");
            let desk = desk(cx, size, mode);
            let shell = desk.shell.clone();
            cx.update_window(desk.window.into(), |_, window, cx| {
                window.render_frame(cx);
                nav::click_in_sidebar(window, "nav-workflows", cx);
                window.render_frame(cx);
                for _ in 0..60 {
                    window.press("tab", cx);
                    if window.find("workflows-describe").focused() == Some(true) {
                        break;
                    }
                }
                assert_eq!(
                    window.find("workflows-describe").focused(),
                    Some(true),
                    "Tab never reaches Describe a task in chat at {where_}"
                );
                window.press("enter", cx);
                window.render_frame(cx);
                assert_eq!(
                    shell.read(cx).workspace().active_tab,
                    NavTab::Chat,
                    "{where_}"
                );
                assert_eq!(message_box(window), "/workflows ", "{where_}");
                // The keyboard is in the message box: the next words go after
                // the shortcut, and Enter sends them to Sovra's helper.
                window.input("file my invoices", cx);
                window.render_frame(cx);
                assert_eq!(
                    message_box(window),
                    "/workflows file my invoices",
                    "{where_}"
                );
                shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
                window.render_frame(cx);
            })
            .unwrap();
            asks_the_helper(&desk, "file my invoices", &where_, cx);
        }
    }
}

fn shows_workflows(shell: &Entity<Shell>, window: &mut Window, cx: &mut App, how: &str) {
    window.render_frame(cx);
    assert_eq!(
        shell.read(cx).workspace().active_tab,
        NavTab::Workflows,
        "{how} opens Workflows"
    );
    assert_eq!(
        window.find("workflows-title").label(),
        Some("Workflows"),
        "{how}"
    );
}

#[gpui_kit::test]
fn the_shortcut_and_its_other_names_open_workflows_or_ask_the_helper(cx: &mut TestAppContext) {
    // The smallest window at the largest text: the hardest place to land.
    let desk = desk(cx, (640., 420., 200), ThemeMode::Dark);
    let shell = desk.shell.clone();
    cx.update_window(desk.window.into(), |_, window, cx| {
        // The shortcut alone explains itself in Chat first, like every shortcut.
        // Its action, or Enter again, opens the page with nothing asked.
        for shortcut in ["/workflows", "/workflow", "/automate"] {
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx));
            send(&shell, shortcut, window, cx);
            assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat);
            assert!(window.find("chat-skill-help").visible(), "{shortcut}");
            assert_eq!(
                window.find("help-open-action").label(),
                Some("Open Workflows"),
                "{shortcut}"
            );
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
            shows_workflows(&shell, window, cx, shortcut);
        }
        window.remove_window();
    })
    .unwrap();
    asked_no_ai(&desk.commands);

    // With words after it, each name sends the same message to the helper,
    // from the chat the person is in, and leaves the message box empty.
    for (shortcut, words) in [
        ("/workflows", "file my invoices"),
        ("/workflow", "tell me when the washing is done"),
        (
            "/automate",
            "  send me a summary of new emails every morning  ",
        ),
    ] {
        let desk = self::desk(cx, (640., 420., 200), ThemeMode::Light);
        let shell = desk.shell.clone();
        cx.update_window(desk.window.into(), |_, window, cx| {
            send(&shell, &format!("{shortcut} {words}"), window, cx);
        })
        .unwrap();
        asks_the_helper(&desk, words.trim(), shortcut, cx);
    }
}

/// Every way to describe a task ends here: one message to Sovra's helper with
/// the person's words, shown in chat as theirs, and an empty message box.
fn asks_the_helper(desk: &Desk, words: &str, how: &str, cx: &mut TestAppContext) {
    let expected = format!("/workflows {words}");
    let sent: Vec<String> = std::iter::from_fn(|| desk.commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::RunPrompt { prompt, .. } | Command::RunWithFiles { prompt, .. } => {
                Some(prompt)
            }
            _ => None,
        })
        .collect();
    assert_eq!(sent, std::slice::from_ref(&expected), "{how}");
    let shell = desk.shell.clone();
    cx.update_window(desk.window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat, "{how}");
        let messages = &shell.read(cx).workspace().messages;
        assert_eq!(messages.len(), 1, "{how}");
        assert_eq!(messages[0].text, expected, "{how}");
        assert_eq!(message_box(window), "", "{how}");
        window.remove_window();
    })
    .unwrap();
}

/// A model is chosen to answer in chat. Its service has its key, or lacks it.
fn an_ai_is_chosen(desk: &Desk, has_key: bool, cx: &mut TestAppContext) {
    use sovra_core::models::{
        ModelConnection, ModelEvent, ModelKey, ModelPreferences, ProviderKind,
    };
    let mut connection = ModelConnection::new("test", ProviderKind::OpenRouter);
    connection.has_credential = has_key;
    for event in [
        ModelEvent::Loaded {
            connections: vec![connection],
            preferences: ModelPreferences {
                onboarding_completed: true,
                active: Some(ModelKey {
                    connection_id: "test".into(),
                    model_id: "saved-chat-ai".into(),
                }),
                ..ModelPreferences::default()
            },
        },
        ModelEvent::ActiveModelStatus { problem: None },
    ] {
        desk.events.send_blocking(Event::Models(event)).unwrap();
    }
    settle(cx);
}

/// What the helper was asked to answer since this was last asked.
fn asked_of_the_helper(desk: &Desk) -> Vec<String> {
    std::iter::from_fn(|| desk.commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::RunPrompt { prompt, .. } | Command::RunWithFiles { prompt, .. } => {
                Some(prompt)
            }
            _ => None,
        })
        .collect()
}

/// How many cards ask the person to choose an AI.
fn cards_that_ask_for_an_ai(shell: &Entity<Shell>, cx: &App) -> usize {
    let messages = &shell.read(cx).workspace().messages;
    messages.iter().map(|message| message.widgets.len()).sum()
}

/// The card says that the message is kept and sent as soon as an AI is there.
/// That is as true of a task for a workflow as of every other message.
#[gpui_kit::test]
fn with_no_ai_ready_a_task_waits_and_is_sent_by_itself(cx: &mut TestAppContext) {
    use sovra_core::models::{ModelEvent, ModelPreferences};
    for (typed, sent) in [
        (
            "/workflows count my invoices",
            "/workflows count my invoices",
        ),
        (
            "/automate count my invoices",
            "/workflows count my invoices",
        ),
    ] {
        let desk = desk(cx, (1280., 820., 100), ThemeMode::Dark);
        desk.events
            .send_blocking(Event::Models(ModelEvent::Loaded {
                connections: Vec::new(),
                preferences: ModelPreferences {
                    onboarding_completed: true,
                    ..ModelPreferences::default()
                },
            }))
            .unwrap();
        settle(cx);
        let shell = desk.shell.clone();
        cx.update_window(desk.window.into(), |_, window, cx| {
            send(&shell, typed, window, cx);
            // It stands in the chat as the person's own, over the way to choose
            // an AI, and nothing says that it was not sent or has to be again.
            assert_eq!(message_box(window), "");
            assert!(window.try_find("skill-command-notice").is_none());
            let state = shell.read(cx).workspace();
            assert_eq!(state.active_tab, NavTab::Chat);
            assert_eq!(state.messages[0].text, sent);
            assert_eq!(cards_that_ask_for_an_ai(&shell, cx), 1);
            assert!(window.find_by_label("2. Paste my key").visible());

            // One more waits behind it, and there is still one card.
            send(&shell, "/workflows and my receipts", window, cx);
            assert_eq!(message_box(window), "");
            assert_eq!(cards_that_ask_for_an_ai(&shell, cx), 1);
        })
        .unwrap();
        assert_eq!(asked_of_the_helper(&desk), [""; 0], "there is no AI to ask");

        // The person chooses an AI and does nothing more.
        an_ai_is_chosen(&desk, true, cx);
        assert_eq!(asked_of_the_helper(&desk), [sent]);
        cx.update_window(desk.window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(cards_that_ask_for_an_ai(&shell, cx), 0);
            assert!(window.try_find("skill-command-notice").is_none());
        })
        .unwrap();
        // The second goes out when the first is answered, and not before.
        let session = cx.update(|cx| shell.read(cx).workspace().session_id.clone());
        desk.events
            .send_blocking(Event::AgUi {
                session_id: session,
                event: sovra_core::AgUiEvent::RunFinished {
                    run_id: "run-1".into(),
                },
            })
            .unwrap();
        settle(cx);
        assert_eq!(asked_of_the_helper(&desk), ["/workflows and my receipts"]);
        cx.update_window(desk.window.into(), |_, window, _| window.remove_window())
            .unwrap();
    }
}

/// With an AI chosen that only lacks its key, a message of any kind stays in
/// the message box and the page for the key opens. A task for a workflow too.
#[gpui_kit::test]
fn with_only_the_key_missing_a_task_stays_in_the_message_box(cx: &mut TestAppContext) {
    for typed in ["/workflows count my invoices", "How is the weather?"] {
        let desk = desk(cx, (1280., 820., 100), ThemeMode::Light);
        an_ai_is_chosen(&desk, false, cx);
        let shell = desk.shell.clone();
        cx.update_window(desk.window.into(), |_, window, cx| {
            send(&shell, typed, window, cx);
            assert_eq!(shell.read(cx).workspace().messages.len(), 0, "{typed}");
            assert_eq!(cards_that_ask_for_an_ai(&shell, cx), 0, "{typed}");
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx));
            window.render_frame(cx);
            assert_eq!(message_box(window), typed);
        })
        .unwrap();
        assert_eq!(asked_of_the_helper(&desk), [""; 0], "{typed}");
        cx.update_window(desk.window.into(), |_, window, _| window.remove_window())
            .unwrap();
    }
}

#[gpui_kit::test]
fn a_chat_with_files_is_left_for_a_new_one_and_a_draft_is_kept(cx: &mut TestAppContext) {
    let desk = desk(cx, (1280., 820., 100), ThemeMode::Light);
    let shell = desk.shell.clone();
    let mut thread = sovra_core::chat_history::ChatThread::new(
        "chat-files".to_owned(),
        sovra_core::Timestamp(1),
    );
    let mut asked = sovra_core::ChatMessage::user("u1", "What does this say?", "Earlier");
    asked.attachments = vec![sovra_core::files::Attachment {
        id: "file-1".into(),
        name: "invoice.pdf".into(),
        mime_type: "application/pdf".into(),
        size_bytes: 10,
        purpose: sovra_core::files::ModelPurpose::Documents,
        sections: 1,
        note: None,
        thumbnail: Vec::new(),
    }];
    thread.messages.push(asked);
    desk.events
        .send_blocking(Event::ChatHistoryLoaded {
            threads: vec![thread],
        })
        .unwrap();
    settle(cx);
    cx.update_window(desk.window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_thread("chat-files", cx));
        send(&shell, "/workflows file my invoices", window, cx);
        assert_ne!(shell.read(cx).workspace().session_id, "chat-files");
        assert!(
            window
                .find("skill-command-notice")
                .label()
                .is_some_and(|said| said.starts_with("Started a new chat for this"))
        );
    })
    .unwrap();
    asks_the_helper(&desk, "file my invoices", "a chat with files", cx);

    // Describe a task in chat keeps what was already being written.
    let desk = self::desk(cx, (1280., 820., 100), ThemeMode::Light);
    let shell = desk.shell.clone();
    cx.update_window(desk.window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft("file my invoices", window, cx);
            shell.select_tab(NavTab::Workflows, cx);
        });
        window.render_frame(cx);
        reveal(window, "workflows-describe", cx);
        window.click("workflows-describe", cx);
        window.render_frame(cx);
        assert_eq!(message_box(window), "/workflows file my invoices");
        shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
    })
    .unwrap();
    asks_the_helper(&desk, "file my invoices", "a draft", cx);
}

/// The button of Workflows that leads to the message box finds it with somebody's words
/// in it. What they are about to send is not thrown away.
#[gpui_kit::test]
fn the_button_keeps_a_message_that_was_not_sent(cx: &mut TestAppContext) {
    const MINE: &str = "Dear Sam, about Friday";
    let desk = desk(cx, (1280., 900., 100), ThemeMode::Dark);
    let shell = desk.shell.clone();
    cx.update_window(desk.window.into(), |_, window, cx| {
        window.render_frame(cx);
        shell.update(cx, |shell, cx| {
            shell.select_tab(NavTab::Chat, cx);
            shell.fill_composer_draft(MINE, window, cx);
            shell.select_tab(NavTab::Workflows, cx);
        });

        // The bare shortcut goes in front of it.
        reveal(window, "workflows-describe", cx);
        window.click("workflows-describe", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat);
        assert_eq!(message_box(window), format!("/workflows {MINE}"));
        window.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_skills_card_its_example_and_try_in_chat_reach_workflows(cx: &mut TestAppContext) {
    let desk = desk(cx, (2560., 1440., 100), ThemeMode::Light);
    let shell = desk.shell.clone();
    let skill = builtin_skills()
        .into_iter()
        .find(|skill| skill.name == "workflows")
        .unwrap();
    cx.update_window(desk.window.into(), |_, window, cx| {
        // Found the way a person would: by typing its name in the search box.
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
        window.render_frame(cx);
        window.click("skill-search", cx);
        window.input("Automate a task", cx);
        window.render_frame(cx);

        // The card says what it is in plain words, with the everyday example.
        let index = super::skills_example::card_index(window, &skill);
        let words = window
            .find(("skill-card-text", index))
            .label()
            .unwrap_or_default()
            .to_owned();
        assert!(words.contains("Automate a task"), "{words}");
        assert!(words.contains(EXAMPLE), "{words}");

        // Try in chat puts the shortcut in the message box; sending it explains
        // the skill, and its action opens the page.
        window.click(("skill-use", index), cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat);
        assert_eq!(message_box(window), "/workflows ");
        shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
        window.render_frame(cx);
        assert!(window.find("chat-skill-help").visible());
        window.click("help-open-action", cx);
        shows_workflows(&shell, window, cx, "Skills, Try in chat");

        // Try the example fills the example in; sending it asks the helper.
        // The search is still there when Skills is opened again.
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft("", window, cx);
            shell.select_tab(NavTab::Skills, cx);
        });
        window.render_frame(cx);
        let index = super::skills_example::card_index(window, &skill);
        window.click(("skill-try-example", index), cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat);
        assert_eq!(message_box(window), format!("/workflows {EXAMPLE}"));
        shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
        window.render_frame(cx);
    })
    .unwrap();
    asks_the_helper(&desk, EXAMPLE, "Skills, Try the example", cx);
}

#[gpui_kit::test]
fn a_switched_off_skill_is_said_on_the_page_and_in_chat(cx: &mut TestAppContext) {
    let desk = desk(cx, (640., 420., 100), ThemeMode::Dark);
    let shell = desk.shell.clone();
    let mut skills = builtin_skills();
    skills
        .iter_mut()
        .find(|skill| skill.name == "workflows")
        .unwrap()
        .enabled = false;
    load_skills(&desk, skills, cx);
    cx.update_window(desk.window.into(), |_, window, cx| {
        // In chat the shortcut says why nothing happened, and the words stay.
        send(&shell, "/workflows file my invoices", window, cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat);
        let notice = window.find("skill-command-notice");
        assert!(
            notice
                .label()
                .is_some_and(|words| words.contains("disabled")),
            "{:?}",
            notice.label()
        );
        assert_eq!(message_box(window), "/workflows file my invoices");

        // The page offers the way to turn it back on, not a button that does nothing.
        nav::click_in_sidebar(window, "nav-workflows", cx);
        window.render_frame(cx);
        assert!(window.try_find("workflows-describe").is_none());
        reveal(window, "workflows-skill-off", cx);
        assert!(
            window
                .find("workflows-skill-off")
                .label()
                .is_some_and(|words| words.contains("switched off")),
        );
        reveal(window, "workflows-open-skills", cx);
        window.click("workflows-open-skills", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Skills);
        window.remove_window();
    })
    .unwrap();
    asked_no_ai(&desk.commands);
}

/// The sidebar's entries in the order the full list shows them.
const SIDEBAR: [(&str, NavTab); 15] = [
    ("nav-chat", NavTab::Chat),
    ("nav-projects", NavTab::Projects),
    ("nav-code", NavTab::Code),
    ("nav-skills", NavTab::Skills),
    ("nav-plugins", NavTab::Plugins),
    ("nav-team", NavTab::Team),
    ("nav-artifacts", NavTab::Artifacts),
    ("nav-schedules", NavTab::Schedules),
    ("nav-workflows", NavTab::Workflows),
    ("nav-groups", NavTab::Groups),
    ("nav-models", NavTab::Models),
    ("nav-training", NavTab::Training),
    ("nav-knowledge", NavTab::Knowledge),
    ("nav-connections", NavTab::Connections),
    ("nav-settings", NavTab::Settings),
];

/// The list the entry scrolls in: the icon rail, or the full list of pages.
fn sidebar_list(window: &Window, id: &'static str) -> Bounds<Pixels> {
    let path = window.find(id).path().to_vec();
    let list = ["chat-history-rail-collapsed", "sidebar-nav-scroll"]
        .into_iter()
        .find(|list| path.contains(&gpui_kit::ElementId::Name((*list).into())))
        .unwrap_or_else(|| panic!("{id} is in no sidebar list: {path:?}"));
    window.find(list).bounds()
}

/// Whether the entry can be seen and pressed: its middle is inside its list.
fn in_its_list(window: &Window, id: &'static str) -> bool {
    let (entry, list) = (window.find(id), sidebar_list(window, id));
    let middle = entry.bounds().center().y;
    entry.visible() && middle > list.top() && middle < list.bottom()
}

#[gpui_kit::test]
fn every_sidebar_entry_is_reached_by_scrolling_and_by_keyboard(cx: &mut TestAppContext) {
    // One more row than before: at these sizes the list is longer than its room,
    // so the last entries are only there by scrolling. 1366x500 is the wide,
    // short window whose full sidebar scrolls as one list.
    for (size, rail) in [
        ((640., 420., 100), true),
        ((1280., 820., 100), false),
        ((640., 420., 200), true),
        ((1280., 820., 200), true),
        ((1366., 500., 100), false),
    ] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let (width, height, scale) = size;
            let where_ = format!("{width}×{height} @{scale}% {mode:?}");
            let desk = desk(cx, size, mode);
            let shell = desk.shell.clone();
            cx.update_window(desk.window.into(), |_, window, cx| {
                window.render_frame(cx);
                // Below Expanded the sidebar is the icon rail, and it has Workflows.
                assert_eq!(
                    window.try_find("chat-history-rail-collapsed").is_some(),
                    rail,
                    "{where_}"
                );
                let workflows = window.find("nav-workflows");
                assert_eq!(workflows.label(), Some("Workflows"), "{where_}");
                assert!(
                    window
                        .find(("nav-icon", NavTab::Workflows as usize))
                        .bounds()
                        .size
                        .width
                        > px(0.),
                    "Workflows has no icon at {where_}"
                );

                // By scrolling: each entry comes into its list and opens its page.
                for (id, tab) in SIDEBAR {
                    nav::reveal_in_sidebar(window, id, cx);
                    window.render_frame(cx);
                    assert!(
                        in_its_list(window, id),
                        "{id} cannot be scrolled into view at {where_}: {:?} in {:?}",
                        window.find(id).bounds(),
                        sidebar_list(window, id)
                    );
                    let entry = window.find(id).bounds();
                    assert!(
                        entry.left() >= px(0.)
                            && entry.right() <= px(width) + px(1.)
                            && entry.size.height > px(0.),
                        "{id} leaves the window at {where_}: {entry:?}"
                    );
                    window.click(id, cx);
                    window.render_frame(cx);
                    assert_eq!(
                        shell.read(cx).workspace().active_tab,
                        tab,
                        "pressing {id} at {where_}"
                    );
                    assert_eq!(window.find(id).checked(), Some(true), "{id} at {where_}");
                }

                // By keyboard: from the top, Tab walks the entries in order, the
                // one holding the keyboard is brought into view, and Enter opens it.
                nav::click_in_sidebar(window, "nav-chat", cx);
                window.render_frame(cx);
                let mut walked = Vec::new();
                for _ in 0..80 {
                    window.press("tab", cx);
                    window.render_frame(cx);
                    let Some((id, tab)) = SIDEBAR
                        .into_iter()
                        .find(|(id, _)| window.find(*id).focused() == Some(true))
                    else {
                        if walked.len() == SIDEBAR.len() {
                            break;
                        }
                        continue;
                    };
                    if walked.last() == Some(&id) {
                        continue;
                    }
                    assert!(
                        in_its_list(window, id),
                        "{id} holds the keyboard out of sight at {where_}: {:?} in {:?}",
                        window.find(id).bounds(),
                        sidebar_list(window, id)
                    );
                    walked.push(id);
                    if matches!(tab, NavTab::Workflows | NavTab::Settings) {
                        window.press("enter", cx);
                        window.render_frame(cx);
                        assert_eq!(
                            shell.read(cx).workspace().active_tab,
                            tab,
                            "Enter on {id} at {where_}"
                        );
                        // Opening a page hands the keyboard to the window; walk on
                        // from the entry that was pressed.
                        for _ in 0..80 {
                            if window.find(id).focused() == Some(true) {
                                break;
                            }
                            window.press("tab", cx);
                            window.render_frame(cx);
                        }
                    }
                }
                let mut expected: Vec<&str> = SIDEBAR.iter().map(|(id, _)| *id).collect();
                if rail {
                    // The rail lists the pages in `NavTab::ALL` order.
                    expected = NavTab::ALL
                        .iter()
                        .map(|tab| SIDEBAR.iter().find(|(_, each)| each == tab).unwrap().0)
                        .collect();
                }
                assert_eq!(walked, expected, "Tab order at {where_}");
                window.remove_window();
            })
            .unwrap();
        }
    }
}
