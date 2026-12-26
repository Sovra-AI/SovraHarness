//! The keyboard into a box that already has words in it, from every place that puts it
//! there by itself.

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Context, Entity, TestAppContext, Window, WindowHandle, px, size};
use sovra_core::{Command, NavTab, Timestamp};
use sovra_runtime::Client;

use crate::shell::Shell;

const WORDS: &str = "Please tell Sam that";
const PROJECT: &str = "garden";

struct Bench {
    shell: Entity<Shell>,
    window: WindowHandle<Root>,
    commands: async_channel::Receiver<Command>,
}

type OnShell = fn(&mut Shell, &mut Window, &mut Context<Shell>);

impl Bench {
    fn open(cx: &mut TestAppContext) -> Self {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut held = None;
        let window = cx.open_window(size(px(1280.), px(900.)), |window, cx| {
            let shell = cx.new(|cx| Shell::new(0, window, cx));
            held = Some(shell.clone());
            Root::new(shell, window, cx)
        });
        let bench = Self {
            shell: held.expect("the shell was built"),
            window,
            commands,
        };
        bench.act(cx, |shell, window, cx| {
            let projects = &mut shell.state.projects;
            projects.loaded = true;
            projects
                .book
                .create(PROJECT, "Garden", Timestamp(1))
                .expect("a project with a name");
            shell.fill_composer_draft(WORDS, window, cx);
            shell.focus_shell(window, cx);
            cx.notify();
        });
        bench
    }

    /// An update of its own, as each press is: what it sets off comes when the window is
    /// done with it.
    fn update(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut gpui_kit::App)) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.render_frame(cx);
            act(window, cx);
            window.render_frame(cx);
        })
        .expect("the window is open");
        cx.run_until_parked();
    }

    fn act(
        &self,
        cx: &mut TestAppContext,
        act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>),
    ) {
        let shell = self.shell.clone();
        self.update(cx, |window, cx| {
            shell.update(cx, |shell, cx| act(shell, window, cx));
        });
    }

    fn enter(&self, cx: &mut TestAppContext) {
        self.update(cx, |window, cx| window.press("enter", cx));
    }

    fn sent(&self) -> Vec<Command> {
        std::iter::from_fn(|| self.commands.try_recv().ok()).collect()
    }

    /// Whether the box itself has the keyboard, and whether the area around it has.
    fn place(&self, cx: &mut TestAppContext) -> (bool, bool) {
        let shell = self.shell.clone();
        let mut place = (false, false);
        self.update(cx, |window, cx| {
            let shell = shell.read(cx);
            let held = shell.composer_input.read(cx);
            place = (
                gpui_kit::Focusable::focus_handle(held, cx).is_focused(window),
                shell.composer_area.is_focused(window),
            );
        });
        place
    }

    fn words(&self, cx: &mut TestAppContext) -> String {
        cx.update(|cx| {
            self.shell
                .read(cx)
                .composer_input
                .read(cx)
                .value()
                .to_string()
        })
    }
}

/// How the person gets into the chat.
enum Press {
    /// A button on the page.
    Button(&'static str),
    /// What a button elsewhere calls.
    Calls(OnShell),
    /// Words written in a box on another page, sent with Enter or with its button.
    Box {
        field: &'static str,
        button: &'static str,
    },
}

/// A place that puts the keyboard into the message box, and what must be open for it.
struct Place {
    name: &'static str,
    before: OnShell,
    press: Press,
    /// What is in the box then, or its beginning.
    holds: &'static str,
}

fn places() -> Vec<Place> {
    let nothing: OnShell = |_, _, _| {};
    let place = |name, before, press| Place {
        name,
        before,
        press,
        holds: WORDS,
    };
    vec![
        place(
            "Cancel in the list of models",
            |shell, window, cx| shell.choose_chat_model(window, cx),
            Press::Button("chat-model-cancel"),
        ),
        place(
            "Back to my message on Models",
            |shell, _, cx| shell.select_tab(NavTab::Models, cx),
            Press::Calls(|shell, _, cx| {
                shell
                    .models()
                    .update(cx, |_, cx| cx.emit(crate::models_view::GoToChat));
            }),
        ),
        place(
            "the chat of a project with a message that was not sent",
            |shell, window, cx| {
                shell.start_project_chat(PROJECT, window, cx);
                shell.fill_composer_draft(WORDS, window, cx);
                shell.start_new_chat(window, cx);
                shell.select_tab(NavTab::Projects, cx);
            },
            Press::Calls(|shell, window, cx| shell.start_project_chat(PROJECT, window, cx)),
        ),
        place(
            "Ask a helper",
            |shell, _, cx| shell.select_tab(NavTab::Team, cx),
            Press::Calls(|shell, window, cx| {
                shell.ask_team(
                    &crate::team_view::AskTeam {
                        member: Some("priya".into()),
                        room: None,
                    },
                    window,
                    cx,
                );
            }),
        ),
        place(
            "a button that starts a command",
            nothing,
            Press::Calls(|shell, window, cx| {
                shell.start_composer_command("/table ", window, cx);
            }),
        ),
        place(
            "Try in chat on Skills",
            |shell, _, cx| shell.select_tab(NavTab::Skills, cx),
            Press::Calls(|shell, window, cx| shell.stage_skill("table", "", window, cx)),
        ),
        place(
            "Close on the help of a skill",
            |shell, _, cx| shell.show_skill_help("table".into(), cx),
            Press::Button("close-skill-help"),
        ),
        place(
            "the end of the tour",
            nothing,
            Press::Calls(|shell, window, cx| shell.next_system_tour_step(window, cx)),
        ),
        place(
            "helpers in this chat",
            |shell, _, cx| {
                shell.chat.composer_options_open = true;
                cx.notify();
            },
            Press::Button("composer-team-mode"),
        ),
        Place {
            holds: "@",
            ..place(
                "Mention a project",
                |shell, window, cx| {
                    shell.clear_composer(window, cx);
                    shell.chat.composer_options_open = true;
                    cx.notify();
                },
                Press::Button("composer-mention-project"),
            )
        },
        place(
            "a message from the page of a project whose chat has one that was not sent",
            |shell, window, cx| {
                shell.start_project_chat(PROJECT, window, cx);
                shell.fill_composer_draft(WORDS, window, cx);
                shell.state.projects.open = Some(PROJECT.into());
                shell.select_tab(NavTab::Projects, cx);
            },
            Press::Box {
                field: "project-chat-input",
                button: "project-chat-send",
            },
        ),
    ]
}

/// Writes in a box on another page.
fn write(bench: &Bench, field: &'static str, cx: &mut TestAppContext) {
    bench.update(cx, |window, cx| window.click(field, cx));
    bench.update(cx, |window, cx| window.input("What is due?", cx));
}

/// Goes to a button with Tab and presses it with Enter.
fn press_by_key(bench: &Bench, button: &'static str, name: &str, cx: &mut TestAppContext) {
    let mut there = false;
    for _ in 0..80 {
        bench.update(cx, |window, cx| {
            there = window.find(button).focused() == Some(true);
            if !there {
                window.press("tab", cx);
            }
        });
        if there {
            break;
        }
    }
    assert!(there, "Tab never reaches {name}");
    bench.enter(cx);
}

/// Somebody who presses Enter twice, or a little long, sends no message they are still
/// writing, wherever they come from.
#[gpui_kit::test]
fn a_second_enter_sends_nothing_from_any_place_that_goes_to_the_message_box(
    cx: &mut TestAppContext,
) {
    for place in places() {
        let name = place.name;
        let bench = Bench::open(cx);
        bench.act(cx, place.before);
        match place.press {
            Press::Button(button) => press_by_key(&bench, button, name, cx),
            Press::Calls(calls) => {
                bench.act(cx, |shell, window, cx| shell.focus_shell(window, cx));
                bench.enter(cx);
                bench.act(cx, calls);
            }
            Press::Box { field, .. } => {
                write(&bench, field, cx);
                bench.enter(cx);
            }
        }
        bench.sent();
        let words = bench.words(cx);
        let said = cx.update(|cx| bench.shell.read(cx).state.messages.len());
        for _ in 0..2 {
            bench.enter(cx);
        }
        let sent = bench.sent();
        assert!(sent.is_empty(), "{name}: {sent:?}");
        assert_eq!(bench.words(cx), words, "{name}");
        assert!(words.contains(place.holds), "{name}: {words}");
        let after = cx.update(|cx| bench.shell.read(cx).state.messages.len());
        assert_eq!(after, said, "{name}");
        assert_eq!(bench.place(cx), (false, true), "{name}");
        // And Tab goes on to the box itself.
        bench.update(cx, |window, cx| window.press("tab", cx));
        assert_eq!(bench.place(cx), (true, false), "{name}");
        bench.update(cx, |window, _| window.remove_window());
    }
}

/// A list open over the box is worked from the box. Around it Enter takes no line, and
/// runs nothing that is written out in full.
#[gpui_kit::test]
fn a_menu_over_the_box_takes_nothing_from_the_area_around_it(cx: &mut TestAppContext) {
    for typed in ["/tab", "/table", "/new-chat", "@gar"] {
        let bench = Bench::open(cx);
        bench.act(cx, |shell, window, cx| {
            shell.fill_composer_draft(typed, window, cx);
        });
        bench.enter(cx);
        bench.act(cx, |shell, window, cx| {
            shell.return_to_message_box(window, cx);
        });
        assert_eq!(bench.place(cx), (false, true), "{typed}");
        bench.sent();
        for _ in 0..2 {
            bench.enter(cx);
        }
        let sent = bench.sent();
        assert!(sent.is_empty(), "{typed}: {sent:?}");
        assert_eq!(bench.words(cx), typed);
        // Tab goes into the box and takes no line either.
        bench.update(cx, |window, cx| window.press("tab", cx));
        assert_eq!(bench.words(cx), typed);
        assert_eq!(bench.place(cx), (true, false), "{typed}");
        bench.update(cx, |window, _| window.remove_window());
    }
}

/// The mouse cannot be held a little long on Enter, so a click goes straight in.
#[gpui_kit::test]
fn a_click_goes_straight_into_the_message_box_from_every_place(cx: &mut TestAppContext) {
    for place in places() {
        let name = place.name;
        let bench = Bench::open(cx);
        bench.act(cx, place.before);
        match place.press {
            Press::Button(button) => bench.update(cx, |window, cx| window.click(button, cx)),
            Press::Calls(calls) => bench.act(cx, |shell, window, cx| {
                shell.keyboard.mouse_pressed();
                calls(shell, window, cx);
            }),
            Press::Box { field, button } => {
                write(&bench, field, cx);
                bench.update(cx, |window, cx| window.click(button, cx));
            }
        }
        assert_eq!(bench.place(cx), (true, false), "{name}");
        bench.update(cx, |window, _| window.remove_window());
    }
}

/// Only Enter and Space may come twice. Somebody who types on is heard at once.
#[gpui_kit::test]
fn what_is_typed_around_the_box_goes_into_it(cx: &mut TestAppContext) {
    let bench = Bench::open(cx);
    bench.enter(cx);
    bench.act(cx, |shell, window, cx| {
        shell.return_to_message_box(window, cx);
    });
    for key in [
        "space",
        "enter",
        "backspace",
        "escape",
        "secondary-b",
        "left",
    ] {
        bench.update(cx, |window, cx| window.press(key, cx));
        assert_eq!(bench.words(cx), WORDS, "{key}");
    }
    assert_eq!(bench.place(cx), (false, true));
    bench.update(cx, |window, cx| window.input(", é and المزيد", cx));
    assert_eq!(bench.words(cx), format!("{WORDS}, é and المزيد"));
    assert_eq!(bench.place(cx), (true, false));
}

/// Escape and a shortcut press no button, and pressed twice they send nothing.
#[gpui_kit::test]
fn escape_goes_straight_back_into_the_message_box(cx: &mut TestAppContext) {
    let bench = Bench::open(cx);
    bench.act(cx, |shell, window, cx| shell.choose_chat_model(window, cx));
    bench.update(cx, |window, cx| window.press("escape", cx));
    assert_eq!(bench.place(cx), (true, false));
    assert_eq!(bench.words(cx), WORDS);
}

/// What is typed in the box is answered in the box: it keeps the keyboard.
#[gpui_kit::test]
fn a_line_of_the_menu_leaves_the_keyboard_in_the_box(cx: &mut TestAppContext) {
    let bench = Bench::open(cx);
    bench.act(cx, |shell, window, cx| {
        shell.fill_composer_draft("/tab", window, cx);
        shell.focus_message_box(window, cx);
    });
    bench.enter(cx);
    assert_eq!(bench.words(cx), "/table ");
    assert_eq!(bench.place(cx), (true, false));
}

/// **New chat** in a project, pressed in the empty chat it leads to.
#[gpui_kit::test]
fn a_message_stays_when_its_own_chat_is_opened_again(cx: &mut TestAppContext) {
    let bench = Bench::open(cx);
    bench.act(cx, |shell, window, cx| {
        shell.start_project_chat(PROJECT, window, cx);
        shell.fill_composer_draft(WORDS, window, cx);
    });
    let chat = cx.update(|cx| bench.shell.read(cx).state.session_id.clone());
    bench.act(cx, |shell, window, cx| {
        shell.select_tab(NavTab::Projects, cx);
        shell.start_project_chat(PROJECT, window, cx);
    });
    let now = cx.update(|cx| bench.shell.read(cx).state.session_id.clone());
    assert_eq!(now, chat, "an empty chat is used again");
    assert_eq!(bench.words(cx), WORDS);
}
