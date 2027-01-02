//! The keyboard into a box that already has words in it and does something on Enter, from
//! every place that puts it there by itself.

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Context, ElementId, Entity, ScrollDelta, TestAppContext, Window, WindowHandle,
    point, px,
};
use sovra_core::code::{CodeEvent, CodeSessionSummary, GitStatus, PermissionMode};
use sovra_core::workflow_builder::{Plan, PlanCard, PlanEvent, PlanId, PlanStanding};
use sovra_core::{AgUiWidget, ChatMessage, Command, Event, NavTab, Timestamp};
use sovra_runtime::Client;

use crate::shell::Shell;

const WORDS: &str = "Please tell Sam that";
const PROJECT: &str = "garden";

struct Bench {
    shell: Entity<Shell>,
    window: WindowHandle<Root>,
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
}

type OnShell = fn(&mut Shell, &mut Window, &mut Context<Shell>);

impl Bench {
    fn open(cx: &mut TestAppContext) -> Self {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut held = None;
        let window = cx.add_window(|window, cx| {
            let shell = cx.new(|cx| Shell::new(0, window, cx));
            held = Some(shell.clone());
            Root::new(shell, window, cx)
        });
        let bench = Self {
            shell: held.expect("the shell was built"),
            window,
            commands,
            events,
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

    /// Scrolls to a button on the page Code and clicks it.
    fn click(&self, button: &'static str, cx: &mut TestAppContext) {
        self.update(cx, |window, cx| {
            for _ in 0..40 {
                let one = window.find(button);
                if one.visible() {
                    break;
                }
                let pane = window.find("code-strip-scroll").bounds();
                let up = pane.bottom() - one.bounds().bottom();
                window.scroll(
                    "code-strip-scroll",
                    ScrollDelta::Pixels(point(px(0.), up)),
                    cx,
                );
                window.render_frame(cx);
            }
            window.click(button, cx);
        });
    }

    fn sent(&self) -> Vec<Command> {
        std::iter::from_fn(|| self.commands.try_recv().ok()).collect()
    }

    /// Whether the box of a form has the keyboard, and whether the area around it has.
    fn form_place(&self, form: &Form, cx: &mut TestAppContext) -> (bool, bool) {
        let mut place = (false, false);
        self.update(cx, |window, _| {
            let has = |id| {
                window
                    .try_find(id)
                    .is_some_and(|one| one.focused() == Some(true))
            };
            // With the keyboard in the box, the area around it counts as having it too.
            let field = has(form.field);
            place = (field, !field && has(form.area));
        });
        place
    }

    fn form_words(&self, form: &Form, cx: &mut TestAppContext) -> String {
        let mut words = String::new();
        self.update(cx, |window, _| {
            words = window
                .find(form.field)
                .value()
                .unwrap_or_default()
                .to_owned();
        });
        words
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
    Button(ElementId),
    /// What a button elsewhere calls.
    Calls(OnShell),
}

/// A place that puts the keyboard into the message box, and what must be open for it.
struct Place {
    name: &'static str,
    before: OnShell,
    press: Press,
    /// What is in the box then, or its beginning.
    holds: &'static str,
}

/// A workflow's plan on its card, said to stand at `standing` in this run of Sovra, or read
/// back from before Sovra was closed.
fn show_plan(shell: &mut Shell, standing: Option<PlanStanding>, cx: &mut Context<Shell>) {
    let plan = PlanId::new("plan");
    let lines = ["Look in a folder", "Count the files", "Tell you how many"].map(str::to_owned);
    if let Some(standing) = standing {
        shell.state.workflow_plans.apply(&PlanEvent {
            session_id: shell.state.session_id.clone(),
            plan: plan.clone(),
            standing,
            assumptions: None,
        });
    }
    let card = PlanCard::new(
        plan,
        Plan::checked(&lines, &[]).expect("a plan that is short enough"),
    );
    shell.state.messages.push(ChatMessage::assistant(
        "plan-message",
        "The plan is on the card.",
        "Earlier",
        vec![AgUiWidget::WorkflowPlan(card)],
    ));
    shell.refresh_transcript(cx);
    cx.notify();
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
            Shell::choose_chat_model,
            Press::Button("chat-model-cancel".into()),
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
            Press::Calls(|shell, window, cx| {
                shell.start_project_chat(PROJECT, window, cx);
            }),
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
            Press::Button("close-skill-help".into()),
        ),
        place(
            "the end of the tour",
            nothing,
            Press::Calls(Shell::next_system_tour_step),
        ),
        place(
            "helpers in this chat",
            |shell, _, cx| {
                shell.chat.composer_options_open = true;
                cx.notify();
            },
            Press::Button("composer-team-mode".into()),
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
                Press::Button("composer-mention-project".into()),
            )
        },
        place(
            "Build it on a plan",
            |shell, _, cx| show_plan(shell, Some(PlanStanding::Waiting), cx),
            Press::Button(("workflow-plan-build", 0usize).into()),
        ),
        place(
            "Change the plan",
            |shell, _, cx| show_plan(shell, Some(PlanStanding::Waiting), cx),
            Press::Button(("workflow-plan-change-plan", 0usize).into()),
        ),
        place(
            "Not now on a plan",
            |shell, _, cx| show_plan(shell, Some(PlanStanding::Waiting), cx),
            Press::Button(("workflow-plan-not-now", 0usize).into()),
        ),
        place(
            "Carry on with a plan",
            |shell, _, cx| show_plan(shell, Some(PlanStanding::Approved), cx),
            Press::Button(("workflow-plan-carry-on", 0usize).into()),
        ),
        place(
            "Ask for it again on a plan from before",
            |shell, _, cx| show_plan(shell, None, cx),
            Press::Button(("workflow-plan-again", 0usize).into()),
        ),
        place(
            "the button that leads from a project's tools to its chat",
            |shell, window, cx| {
                shell.start_project_chat(PROJECT, window, cx);
                shell.fill_composer_draft(WORDS, window, cx);
                shell.state.projects.open = Some(PROJECT.into());
                shell.select_tab(NavTab::Projects, cx);
            },
            Press::Button("project-tools".into()),
        ),
    ]
}

/// A form on another page that keeps its words when it is put away, and does something with
/// them on Enter.
struct Form {
    /// What opens the part of the page with the button.
    parts: &'static [&'static str],
    button: &'static str,
    field: &'static str,
    /// The area around the box.
    area: &'static str,
    /// The button that puts the form away.
    away: &'static str,
}

/// Those of Code that save a checkpoint, or change the branch.
fn forms() -> [Form; 4] {
    const MORE: &[&str] = &["code-more"];
    const ADVANCED: &[&str] = &["code-more", "code-more-advanced"];
    let form = |parts, button, field, area| Form {
        parts,
        button,
        field,
        area,
        away: "code-git-cancel",
    };
    [
        form(
            MORE,
            "code-git-commit",
            "code-git-message",
            "code-git-message-area",
        ),
        form(
            MORE,
            "code-git-try",
            "code-git-try-name",
            "code-git-try-area",
        ),
        form(
            ADVANCED,
            "code-git-branch-action",
            "code-git-branch-name",
            "code-git-branch-area",
        ),
        form(
            ADVANCED,
            "code-git-worktree",
            "code-git-worktree-name",
            "code-git-worktree-area",
        ),
    ]
}

/// A session in a project with a file that is not saved yet, on the page Code.
fn open_code(bench: &Bench, cx: &mut TestAppContext) {
    let session = CodeSessionSummary {
        feature: None,
        last_active: None,
        number: None,
        thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
        engine: None,
        agent: None,
        id: "g".into(),
        title: "Fix the calendar".into(),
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
    };
    let status = GitStatus::parse(&format!(
        "# branch.oid {}\0# branch.head main\0? notes.txt\0",
        "a".repeat(40)
    ));
    bench.act(cx, |shell, _, cx| shell.select_tab(NavTab::Code, cx));
    for event in [
        CodeEvent::Loaded {
            sessions: vec![session.clone()],
            sandboxed: false,
        },
        CodeEvent::Opened(session),
        CodeEvent::Git {
            session_id: "g".into(),
            status: Some(status),
        },
    ] {
        bench
            .events
            .send_blocking(Event::Code(event))
            .expect("the shell listens");
        cx.run_until_parked();
    }
}

/// Opens the form, writes in it and puts it away. Its words stay.
fn write_and_put_away(bench: &Bench, form: &Form, cx: &mut TestAppContext) {
    for part in form.parts {
        bench.click(part, cx);
    }
    bench.click(form.button, cx);
    assert_eq!(bench.form_place(form, cx), (true, false), "{}", form.button);
    bench.update(cx, |window, cx| window.input(WORDS, cx));
    bench.click(form.away, cx);
    bench.sent();
}

/// Goes to a button with Tab and presses it with Enter.
fn press_by_key(bench: &Bench, button: &ElementId, name: &str, cx: &mut TestAppContext) {
    let mut there = false;
    for _ in 0..160 {
        bench.update(cx, |window, cx| {
            there = window.find(button.clone()).focused() == Some(true);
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
            Press::Button(button) => press_by_key(&bench, &button, name, cx),
            Press::Calls(calls) => {
                bench.act(cx, |shell, window, cx| shell.focus_shell(window, cx));
                bench.enter(cx);
                bench.act(cx, calls);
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

/// A second Enter saves no checkpoint and changes no branch with words from before.
#[gpui_kit::test]
fn a_second_enter_sends_no_form_that_still_has_words_in_it(cx: &mut TestAppContext) {
    let mut wrong = Vec::new();
    for form in forms() {
        let name = form.button;
        let bench = Bench::open(cx);
        open_code(&bench, cx);
        write_and_put_away(&bench, &form, cx);
        press_by_key(&bench, &name.into(), name, cx);
        for _ in 0..2 {
            bench.enter(cx);
        }
        let sent = bench.sent();
        if sent.is_empty() {
            assert_eq!(bench.form_words(&form, cx), WORDS, "{name}");
            assert_eq!(bench.form_place(&form, cx), (false, true), "{name}");
            // Tab goes on to the box, and there Enter does what it says.
            bench.update(cx, |window, cx| window.press("tab", cx));
            assert_eq!(bench.form_place(&form, cx), (true, false), "{name}");
            bench.enter(cx);
            assert_eq!(bench.sent().len(), 1, "{name}");
        } else {
            wrong.push(format!("{name}: {sent:?}"));
        }
        bench.update(cx, |window, _| window.remove_window());
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Pressed again, the button puts the form away and keeps the keyboard. An empty box and a
/// click go straight in, and what is typed around the box goes into it.
#[gpui_kit::test]
fn a_form_is_opened_and_put_away_by_its_own_button(cx: &mut TestAppContext) {
    for form in forms() {
        let name = form.button;
        let bench = Bench::open(cx);
        open_code(&bench, cx);
        for part in form.parts {
            bench.click(part, cx);
        }
        press_by_key(&bench, &name.into(), name, cx);
        assert_eq!(bench.form_place(&form, cx), (true, false), "{name}: empty");
        bench.update(cx, |window, cx| window.input(WORDS, cx));
        // Back to the button, which puts the form away.
        press_by_key(&bench, &name.into(), name, cx);
        let mut has = false;
        bench.update(cx, |window, _| {
            assert!(window.try_find(form.field).is_none(), "{name}");
            has = window.find(name).focused() == Some(true);
        });
        assert!(has, "{name} keeps the keyboard");
        bench.enter(cx);
        assert_eq!(bench.form_place(&form, cx), (false, true), "{name}");
        bench.update(cx, |window, cx| window.input("!", cx));
        assert_eq!(bench.form_words(&form, cx), format!("{WORDS}!"), "{name}");
        assert_eq!(bench.form_place(&form, cx), (true, false), "{name}");
        bench.click(form.away, cx);
        bench.click(name, cx);
        assert_eq!(
            bench.form_place(&form, cx),
            (true, false),
            "{name}: clicked"
        );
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

/// The arrows cannot be a second Enter, so they go on into the list that a button opened. The
/// first press moves in it already.
#[gpui_kit::test]
fn the_arrows_go_on_into_a_list_that_a_button_opened(cx: &mut TestAppContext) {
    for (arrow, row) in [("down", 1), ("up", 2)] {
        let bench = Bench::open(cx);
        bench.act(cx, |shell, window, cx| {
            let book = &mut shell.state.projects.book;
            for (id, name) in [("kitchen", "Kitchen"), ("hallway", "Hallway")] {
                book.create(id, name, Timestamp(1)).expect("a project");
            }
            shell.clear_composer(window, cx);
            shell.chat.composer_options_open = true;
            cx.notify();
        });
        let button = "composer-mention-project".into();
        press_by_key(&bench, &button, "Mention a project", cx);
        assert_eq!(bench.place(cx), (false, true), "{arrow}");
        bench.update(cx, |window, cx| window.press(arrow, cx));
        assert_eq!(bench.place(cx), (true, false), "{arrow}");
        assert_eq!(bench.words(cx), "@", "{arrow}");
        bench.act(cx, |shell, _, _| {
            assert_eq!(shell.skill_menu.selected, row, "{arrow}");
        });
        bench.sent();
        bench.enter(cx);
        let words = bench.words(cx);
        assert!(words.len() > 1, "{arrow}: Enter takes the project: {words}");
        assert!(bench.sent().is_empty(), "{arrow}: and sends nothing");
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
    bench.act(cx, Shell::choose_chat_model);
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
