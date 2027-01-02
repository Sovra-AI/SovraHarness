//! The plan for a workflow on its card in the chat: what it says, what each
//! button sends, what became of it afterwards, and the draft that opens beside
//! the chat. The runtime is a loopback: each test reads the commands the
//! window sends and scripts the events that answer them.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    App, AppContext as _, ElementId, Entity, Role, ScrollDelta, TestAppContext, Window, point, px,
    size,
};
use sovra_core::chat_history::ChatThread;
use sovra_core::models::InterfaceScale;
use sovra_core::skills::{SkillEvent, builtin_skills};
use sovra_core::workflow_builder::{
    AssumptionAnswer, BUILD_IT, BuildReply, PRESS_BUILD_IT, Plan, PlanCard, PlanCommand, PlanEvent,
    PlanId, PlanStanding,
};
use sovra_core::workflow_chat::workflow_chat_id;
use sovra_core::workflow_desk::{
    DeskCommand, DeskEvent, DeskRecord, Proposer, ViewParts, WorkflowRow, WorkflowView,
    helper_request_id, view,
};
use sovra_core::workflows::{Definition, StartTime, When, WorkflowId, builtin_actions};
use sovra_core::{AgUiWidget, Command, Event, LocalZone, NavTab, Timestamp};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

const SIZES: [(f32, f32, u16); 3] = [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)];
const MODES: [ThemeMode; 2] = [ThemeMode::Dark, ThemeMode::Light];
const CHAT: &str = "chat-scroll-area";
pub(super) const BUILDING: &str = "You pressed Build it. Sovra's helper is building it.";
/// Text that would like to be more than text.
const HOSTILE: &str =
    "**Bold** [a link](https://example.com) <b>tag</b> `code` right\u{202E}left \u{200B}end";

pub(super) struct Desk {
    pub(super) window: gpui_kit::WindowHandle<Root>,
    pub(super) shell: Entity<Shell>,
    pub(super) commands: async_channel::Receiver<Command>,
    pub(super) events: async_channel::Sender<Event>,
}

fn settle(cx: &mut TestAppContext) {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
}

pub(super) fn frames(window: &mut Window, cx: &mut App) {
    for _ in 0..3 {
        window.render_frame(cx);
    }
}

pub(super) fn desk(
    cx: &mut TestAppContext,
    (width, height, scale): (f32, f32, u16),
    mode: ThemeMode,
) -> Desk {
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
    desk.tell(
        cx,
        Event::Skills(SkillEvent::Loaded {
            skills: builtin_skills(),
            issues: Vec::new(),
        }),
    );
    desk
}

impl Desk {
    pub(super) fn with<R>(
        &self,
        cx: &mut TestAppContext,
        act: impl FnOnce(&mut Window, &mut App) -> R,
    ) -> R {
        let result = cx
            .update_window(self.window.into(), |_, window, cx| {
                frames(window, cx);
                let result = act(window, cx);
                frames(window, cx);
                result
            })
            .unwrap();
        settle(cx);
        result
    }

    pub(super) fn tell(&self, cx: &mut TestAppContext, event: Event) {
        self.events.send_blocking(event).unwrap();
        settle(cx);
        self.with(cx, |_, _| ());
    }

    pub(super) fn sent(&self) -> Vec<Command> {
        std::iter::from_fn(|| self.commands.try_recv().ok()).collect()
    }

    /// The answers to plans sent since this was last asked.
    fn answers(&self) -> Vec<PlanCommand> {
        self.sent()
            .into_iter()
            .filter_map(|command| match command {
                Command::WorkflowPlan(command) => Some(command),
                _ => None,
            })
            .collect()
    }

    pub(super) fn session(&self, cx: &mut TestAppContext) -> String {
        let shell = self.shell.clone();
        cx.update(|cx| shell.read(cx).workspace().session_id.clone())
    }

    pub(super) fn tab(&self, cx: &mut TestAppContext) -> NavTab {
        let shell = self.shell.clone();
        cx.update(|cx| shell.read(cx).workspace().active_tab)
    }

    pub(super) fn stands(&self, cx: &mut TestAppContext, plan: &str, standing: PlanStanding) {
        let assumptions = (standing == PlanStanding::Approved).then(|| vec!["As left".to_owned()]);
        let session_id = self.session(cx);
        self.tell(
            cx,
            Event::WorkflowPlan(PlanEvent {
                session_id,
                plan: PlanId::new(plan),
                standing,
                assumptions,
            }),
        );
    }

    /// The helper shows a plan and ends its reply.
    pub(super) fn shows(
        &self,
        cx: &mut TestAppContext,
        plan: &str,
        lines: &[&str],
        assumptions: &[&str],
    ) {
        let session_id = self.session(cx);
        self.stands(cx, plan, PlanStanding::Waiting);
        self.tell(
            cx,
            Event::AgUiSurface {
                session_id: session_id.clone(),
                widget: AgUiWidget::WorkflowPlan(card(plan, lines, assumptions)),
            },
        );
        self.tell(cx, Event::AgentCompleted { session_id });
        let _ = self.sent();
    }

    pub(super) fn click(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) {
        let id = id.into();
        self.with(cx, |window, cx| {
            reveal(window, id.clone(), cx);
            window.click(id, cx);
        });
    }
}

fn card(plan: &str, lines: &[&str], assumptions: &[&str]) -> PlanCard {
    let text = |text: &[&str]| -> Vec<String> { text.iter().map(|one| (*one).into()).collect() };
    PlanCard::new(
        PlanId::new(plan),
        Plan::checked(&text(lines), &text(assumptions)).unwrap(),
    )
}

pub(super) const LINES: [&str; 3] = [
    "Every weekday at nine, look in your invoices folder",
    "Count the files in it",
    "Tell you how many there are",
];
const ASSUMED: [&str; 2] = ["Invoices are PDF files", "You want this at nine"];

/// The id of a part of the only card, in the first message.
fn part(name: &str, at: usize) -> ElementId {
    ElementId::Name(format!("workflow-plan-{name}-0-{at}").into())
}

pub(super) fn whole(name: &'static str) -> ElementId {
    (name, 0usize).into()
}

pub(super) fn there(window: &Window, id: impl Into<ElementId>) -> bool {
    window.try_find(id).is_some()
}

pub(super) fn label(window: &Window, id: impl Into<ElementId>) -> String {
    window.find(id).label().unwrap_or_default().to_owned()
}

fn message_box(window: &Window) -> String {
    window
        .find_by_label("Message Sovra")
        .value()
        .unwrap_or_default()
        .to_owned()
}

/// Scrolls the conversation until the part is inside it.
pub(super) fn reveal(window: &mut Window, id: impl Into<ElementId>, cx: &mut App) {
    let id = id.into();
    for _ in 0..80 {
        window.render_frame(cx);
        let chat = window.find(CHAT).bounds();
        if !there(window, id.clone()) {
            // The chat draws only the messages near what is in sight, and
            // follows a reply that is being written to its end.
            let up = point(px(0.), chat.size.height * 0.5);
            window.scroll(CHAT, ScrollDelta::Pixels(up), cx);
            continue;
        }
        let one = window.find(id.clone()).bounds();
        let tall = one.size.height > chat.size.height;
        if one.top() >= chat.top() - px(1.) && (tall || one.bottom() <= chat.bottom() + px(1.)) {
            return;
        }
        let delta = if one.top() < chat.top() {
            chat.top() - one.top()
        } else {
            (chat.bottom() - one.bottom()).max(chat.top() - one.top())
        };
        window.scroll(CHAT, ScrollDelta::Pixels(point(px(0.), delta)), cx);
    }
    panic!("{id:?} must be reachable by scrolling the conversation");
}

/// Whether the part is wholly in the conversation, and nothing lies over it.
fn in_sight(window: &Window, id: impl Into<ElementId>) -> Result<(), String> {
    let (one, chat) = (window.find(id).bounds(), window.find(CHAT).bounds());
    let over = ["chat-jump-latest", "chat-nav-pill"]
        .into_iter()
        .filter_map(|id| window.try_find(id).map(|control| control.bounds()))
        .find(|bounds| bounds.intersects(&one));
    if one.top() < chat.top() - px(1.) || one.bottom() > chat.bottom() + px(1.) || over.is_some() {
        return Err(format!("{one:?} in {chat:?} under {over:?}"));
    }
    Ok(())
}

const ANSWERS: [&str; 3] = [
    "workflow-plan-build",
    "workflow-plan-change-plan",
    "workflow-plan-not-now",
];

fn no_answers(window: &Window, context: &str) {
    for id in ANSWERS {
        assert!(!there(window, whole(id)), "{id} is offered: {context}");
    }
    assert!(!there(window, part("change", 0)), "{context}");
}

#[gpui_kit::test]
fn the_card_fits_shows_hostile_text_plainly_and_is_answered_by_keyboard(cx: &mut TestAppContext) {
    let long = "Look in the folder and read everything there ".repeat(4);
    let word = "x".repeat(190);
    for size in SIZES {
        for mode in MODES {
            let where_ = format!("{size:?} {mode:?}");
            let desk = desk(cx, size, mode);
            desk.shows(
                cx,
                "a",
                &[HOSTILE, long.trim(), &word, "Four", "Five", "Six", "Seven"],
                &[HOSTILE, long.trim(), &word],
            );
            desk.with(cx, |window, cx| {
                let group = window.find(whole("workflow-plan"));
                assert_eq!(group.role(), Some(Role::Group), "{where_}");
                assert_eq!(group.label(), Some("The plan for a workflow"), "{where_}");
                assert_eq!(
                    label(window, whole("workflow-plan-title")),
                    "Here is the plan",
                    "{where_}"
                );
                assert_eq!(
                    label(window, whole("workflow-plan-assumed-title")),
                    "What I assumed",
                    "{where_}"
                );
                // As it was written, with a mark for each character that hides
                // and without the marks that would make words bold in a chat.
                let shown = "Bold [a link](https://example.com) <b>tag</b> code \
                             right[hidden character]left [hidden character]end";
                assert_eq!(
                    label(window, part("line", 0)),
                    format!("1. {shown}"),
                    "{where_}"
                );
                assert_eq!(label(window, part("assumption", 0)), shown, "{where_}");
                assert!(
                    label(window, whole("workflow-plan-hidden")).contains("hidden characters"),
                    "{where_}"
                );

                // Nothing on it runs past the side of the chat or of the card.
                let chat = window.find(CHAT).bounds();
                let frame = window.find(whole("workflow-plan")).bounds();
                assert!(
                    frame.left() >= chat.left() - px(1.) && frame.right() <= chat.right() + px(1.),
                    "the card leaves the chat at {where_}: {frame:?} in {chat:?}"
                );
                let cap = design::tokens(cx)
                    .layout
                    .card_max_width
                    .to_pixels(window.rem_size());
                assert!(frame.size.width <= cap + px(1.), "full-bleed at {where_}");
                let inside = whole("workflow-plan");
                for one in window.elements() {
                    if one.path().contains(&inside) && one.bounds().size.width > px(0.) {
                        let bounds = one.bounds();
                        assert!(
                            bounds.left() >= frame.left() - px(1.)
                                && bounds.right() <= frame.right() + px(1.),
                            "{:?} runs past the card at {where_}: {bounds:?} in {frame:?}",
                            one.path()
                        );
                    }
                }
                // Every answer is reached by scrolling, below the plan.
                for id in ANSWERS {
                    reveal(window, whole(id), cx);
                }
            });
            // And by the Tab key. Out and back again leaves the keyboard on the
            // card, and from there it goes through every control in order. What
            // holds the keyboard can always be seen.
            desk.click(cx, part("take-out", 0));
            desk.click(cx, part("put-back", 0));
            let mut order = Vec::new();
            for at in 0..3 {
                order.extend([part("change", at), part("take-out", at)]);
            }
            order.extend(ANSWERS.map(whole));
            // The conversation moves when the window is done with a press, so
            // each is an update of its own.
            for id in &order {
                desk.with(cx, |window, cx| window.press("tab", cx));
                desk.with(cx, |window, _| {
                    let one = window.find(id.clone());
                    assert_eq!(one.focused(), Some(true), "Tab to {id:?} at {where_}");
                    let seen = in_sight(window, id.clone());
                    assert_eq!(seen, Ok(()), "{id:?} holds the keyboard at {where_}");
                });
            }
            // The last one is Not now. Shift+Tab twice is Build it.
            for key in ["shift-tab", "shift-tab", "enter"] {
                desk.with(cx, |window, cx| window.press(key, cx));
            }
            let answers = desk.answers();
            assert!(
                matches!(
                    answers.as_slice(),
                    [PlanCommand::Build { plan, assumptions, .. }]
                        if plan.as_str() == "a"
                            && *assumptions == vec![AssumptionAnswer::AsItWas; 3]
                ),
                "{where_}: {answers:?}"
            );
            desk.with(cx, |window, _| window.remove_window());
        }
    }
}

/// The buttons a card has after its plan was answered, with a conversation around it that is
/// longer than the window: **Jump to latest** lies over its lower edge.
#[gpui_kit::test]
fn what_a_card_offers_afterwards_is_in_sight_when_the_tab_key_comes_to_it(cx: &mut TestAppContext) {
    // In a large window the whole conversation is on screen.
    for size in [SIZES[0], SIZES[2]] {
        let desk = desk(cx, size, ThemeMode::Light);
        desk.shows(cx, "a", &LINES, &ASSUMED);
        desk.stands(cx, "a", PlanStanding::Approved);
        let session_id = desk.session(cx);
        desk.helper_builds(cx, &session_id, "a", "w1");
        desk.with(cx, |window, cx| window.click("workflow-close", cx));
        desk.tell(cx, listed(false, Some(1)));
        desk.stands(cx, "a", made(BuildReply::BrokeOff));
        desk.tell(
            cx,
            Event::AgentChunk {
                session_id: session_id.clone(),
                text: "I looked at the folder and wrote down what is in it.\n\n".repeat(12),
            },
        );
        desk.tell(cx, Event::AgentCompleted { session_id });
        // The person reads the plan, and then goes to its buttons from the message box.
        desk.with(cx, |window, cx| {
            reveal(window, whole("workflow-plan-title"), cx);
        });
        desk.with(cx, |window, cx| {
            assert!(there(window, "chat-jump-latest"), "{size:?}: at the end");
            window.click("sovra-composer-container", cx);
        });
        let mut found = Vec::new();
        for key in ["shift-tab", "tab"] {
            // Three message navigation controls also have a place in the Tab order.
            for _ in 0..15 {
                desk.with(cx, |window, cx| window.press(key, cx));
                desk.with(cx, |window, _| {
                    for id in ["workflow-plan-carry-on", "workflow-plan-open"] {
                        let has = window
                            .try_find(whole(id))
                            .is_some_and(|one| one.focused() == Some(true));
                        if has {
                            let seen = in_sight(window, whole(id));
                            assert_eq!(seen, Ok(()), "{id} by {key} at {size:?}");
                            found.push(id);
                        }
                    }
                });
            }
        }
        for id in ["workflow-plan-carry-on", "workflow-plan-open"] {
            assert!(found.contains(&id), "Tab does not reach {id} at {size:?}");
        }
        desk.with(cx, |window, _| window.remove_window());
    }
}

#[gpui_kit::test]
fn assumptions_are_changed_and_taken_out_in_place_and_sent_as_they_were_left(
    cx: &mut TestAppContext,
) {
    let desk = desk(cx, (1280., 820., 100), ThemeMode::Dark);
    desk.shows(cx, "a", &LINES, &ASSUMED);

    // Change opens a box with the words in it and the keyboard there. Enter
    // keeps what was written.
    desk.click(cx, part("change", 0));
    desk.with(cx, |window, cx| {
        let input = window.find(part("box", 0));
        assert_eq!(input.focused(), Some(true));
        assert_eq!(input.value(), Some(ASSUMED[0]));
        window.press("ctrl-a", cx);
        window.input("Invoices are any files", cx);
        window.press("enter", cx);
    });
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, part("assumption", 0)),
            "Invoices are any files"
        );
        assert_eq!(label(window, part("assumption-mark", 0)), "Changed by you");
        assert!(!there(window, part("box", 0)));
    });

    // Escape leaves it as it was, and what is too long is said and not lost.
    desk.click(cx, part("change", 0));
    desk.with(cx, |window, cx| {
        window.input(" and more", cx);
        window.press("escape", cx);
    });
    desk.click(cx, part("change", 1));
    desk.with(cx, |window, cx| {
        window.press("ctrl-a", cx);
        window.input(&"y".repeat(501), cx);
        window.press("enter", cx);
    });
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, part("assumption", 0)),
            "Invoices are any files"
        );
        let problem = window.find(whole("workflow-plan-problem"));
        assert_eq!(problem.role(), Some(Role::Alert));
        assert_eq!(
            problem.label(),
            Some("That is too long. Keep it under 500 letters.")
        );
        assert_eq!(window.find(part("box", 1)).value().map(str::len), Some(501));
    });
    // Build it does not go ahead over it either.
    desk.click(cx, whole("workflow-plan-build"));
    assert_eq!(desk.answers(), []);
    desk.click(cx, part("leave", 1));

    // Take out, put back, and take out again. The words stay to be read.
    desk.click(cx, part("take-out", 1));
    desk.with(cx, |window, _| {
        assert_eq!(label(window, part("assumption-mark", 1)), "Taken out");
        assert_eq!(label(window, part("assumption", 1)), ASSUMED[1]);
        assert_eq!(
            label(window, part("put-back", 1)),
            "Put back assumption 2",
            "named by its number, not in the model's words"
        );
    });
    desk.click(cx, part("put-back", 1));
    desk.with(cx, |window, _| {
        assert!(!there(window, part("assumption-mark", 1)));
    });
    desk.click(cx, part("take-out", 1));

    // One in the box when Build it is pressed counts as written.
    desk.click(cx, part("change", 0));
    desk.with(cx, |window, cx| window.input(" in one folder", cx));
    desk.click(cx, whole("workflow-plan-build"));
    let session_id = desk.session(cx);
    assert_eq!(
        desk.answers(),
        [PlanCommand::Build {
            session_id,
            plan: PlanId::new("a"),
            assumptions: vec![
                AssumptionAnswer::Changed {
                    to: "Invoices are any files in one folder".into()
                },
                AssumptionAnswer::TakenOut
            ],
        }]
    );
    // Pressed once: the buttons are gone until the answer comes, and the
    // keyboard is in the message box.
    desk.with(cx, |window, _| {
        for id in ANSWERS {
            assert!(!there(window, whole(id)), "{id}");
        }
        assert_eq!(window.find_by_label("Message Sovra").focused(), Some(true));
    });
}

#[gpui_kit::test]
fn a_press_sends_the_helper_on_and_the_card_says_what_became_of_it(cx: &mut TestAppContext) {
    let desk = desk(cx, (1280., 820., 100), ThemeMode::Light);
    desk.shows(cx, "a", &LINES, &ASSUMED);
    desk.with(cx, |window, _| {
        assert!(
            label(window, whole("workflow-plan-standing"))
                .starts_with("Nothing is built until you press Build it.")
        );
    });
    desk.click(cx, whole("workflow-plan-build"));
    let _ = desk.sent();
    let builds = |sent: &[Command]| {
        sent.iter()
            .filter(|command| {
                matches!(command, Command::RunPrompt { prompt, .. } if prompt == BUILD_IT)
            })
            .count()
    };

    // The answer sends the helper on, in the person's name, without a word
    // typed, and the chat is saved with the card as it now is.
    desk.stands(cx, "a", PlanStanding::Approved);
    let sent = desk.sent();
    assert_eq!(builds(&sent), 1, "{sent:?}");
    assert!(
        sent.iter().any(|command| matches!(
            command,
            Command::SaveChatThread { thread } if thread.messages.iter().any(|message|
                message.widgets.iter().any(|widget| matches!(
                    widget,
                    AgUiWidget::WorkflowPlan(card) if card.standing == PlanStanding::Approved
                )))
        )),
        "{sent:?}"
    );
    desk.with(cx, |window, _| {
        no_answers(window, "approved");
        assert_eq!(label(window, whole("workflow-plan-standing")), BUILDING);
        assert_eq!(label(window, part("assumption", 0)), "As left");
    });

    // The reply ended with nothing made. That is said, with a way on.
    let session_id = desk.session(cx);
    desk.tell(cx, Event::AgentCompleted { session_id });
    let _ = desk.sent();
    desk.with(cx, |window, _| {
        assert!(label(window, whole("workflow-plan-standing")).contains("has not been made yet"));
    });
    desk.click(cx, whole("workflow-plan-carry-on"));
    assert_eq!(builds(&desk.sent()), 1);

    // Not now closes a plan and starts nothing.
    let desk = self::desk(cx, (1280., 820., 100), ThemeMode::Light);
    desk.shows(cx, "b", &LINES, &[]);
    desk.click(cx, whole("workflow-plan-not-now"));
    let session_id = desk.session(cx);
    assert_eq!(
        desk.answers(),
        [PlanCommand::NotNow {
            session_id,
            plan: PlanId::new("b"),
        }]
    );
    desk.stands(cx, "b", PlanStanding::Declined);
    assert!(
        !desk
            .sent()
            .iter()
            .any(|command| matches!(command, Command::RunPrompt { .. }))
    );
    desk.with(cx, |window, _| {
        no_answers(window, "declined");
        assert_eq!(
            label(window, whole("workflow-plan-standing")),
            "You pressed Not now. Ask for it whenever you want it."
        );
    });
}

/// Each answer gives the chat the keyboard back, and Enter in the message box
/// would send what the person is still writing there.
#[gpui_kit::test]
fn an_answer_pressed_twice_with_enter_sends_no_half_written_message(cx: &mut TestAppContext) {
    const WORDS: &str = "Please tell Sam that";
    for answer in ANSWERS.into_iter().chain(["workflow-plan-carry-on"]) {
        let desk = desk(cx, (1280., 820., 100), ThemeMode::Light);
        desk.shows(cx, "a", &LINES, &[]);
        let carries_on = answer == "workflow-plan-carry-on";
        if carries_on {
            desk.stands(cx, "a", PlanStanding::Approved);
            let session_id = desk.session(cx);
            desk.tell(cx, Event::AgentCompleted { session_id });
        }
        let shell = desk.shell.clone();
        desk.with(cx, |window, cx| {
            shell.update(cx, |shell, cx| {
                shell.fill_composer_draft(WORDS, window, cx);
            });
        });
        let _ = desk.sent();
        desk.with(cx, |window, cx| {
            let mut stops = 0;
            while window.find(whole(answer)).focused() != Some(true) {
                window.press("tab", cx);
                window.render_frame(cx);
                stops += 1;
                assert!(stops < 120, "Tab does not reach {answer}");
            }
        });
        // What a key sets off comes when the window is done with it, so each press
        // is an update of its own.
        for _ in 0..3 {
            desk.with(cx, |window, cx| window.press("enter", cx));
        }
        let said: Vec<String> = desk
            .sent()
            .into_iter()
            .filter_map(|command| match command {
                Command::RunPrompt { prompt, .. } => Some(prompt),
                _ => None,
            })
            .collect();
        let own: &[&str] = if carries_on { &[BUILD_IT] } else { &[] };
        assert_eq!(said, own, "{answer}");
        desk.with(cx, |window, cx| {
            let held = message_box(window);
            if answer == "workflow-plan-change-plan" {
                assert_eq!(held, format!("Change the plan: {WORDS}"));
            } else {
                assert_eq!(held, WORDS, "{answer}");
            }
            // The next Tab is on the box, to go on writing or to send.
            window.press("tab", cx);
            window.render_frame(cx);
            let message_box = window.find_by_label("Message Sovra");
            assert_eq!(message_box.focused(), Some(true), "{answer}");
        });
    }
}

#[gpui_kit::test]
fn change_the_plan_starts_a_message_and_loses_nothing_that_was_written(cx: &mut TestAppContext) {
    let desk = desk(cx, (1280., 820., 100), ThemeMode::Dark);
    desk.shows(cx, "a", &LINES, &ASSUMED);
    desk.click(cx, part("take-out", 1));
    desk.click(cx, part("change", 0));
    desk.with(cx, |window, cx| {
        window.press("ctrl-a", cx);
        window.input("Invoices are any files", cx);
    });
    let shell = desk.shell.clone();
    desk.with(cx, |window, cx| {
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft("on Fridays too", window, cx);
        });
    });
    for _ in 0..2 {
        desk.click(cx, whole("workflow-plan-change-plan"));
        desk.with(cx, |window, _| {
            assert_eq!(
                message_box(window),
                "Change the plan: Invoices are any files. Leave out assumption 2. on Fridays too"
            );
            assert_eq!(window.find_by_label("Message Sovra").focused(), Some(true));
        });
    }
    // Pressed again, the message says how the card stands now, once.
    desk.click(cx, part("put-back", 1));
    desk.click(cx, part("change", 1));
    desk.with(cx, |window, cx| {
        window.press("ctrl-a", cx);
        window.input("At eight", cx);
    });
    desk.click(cx, whole("workflow-plan-change-plan"));
    desk.with(cx, |window, _| {
        assert_eq!(
            message_box(window),
            "Change the plan: Invoices are any files. At eight. on Fridays too"
        );
    });
    // It answers nothing: the plan can still be built, or changed again.
    assert_eq!(desk.answers(), []);
    desk.with(cx, |window, _| {
        assert!(there(window, whole("workflow-plan-build")));
    });

    // A change that names a program to write stays with the helper, and is not
    // carried off to Code.
    desk.with(cx, |window, cx| {
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft(
                "Change the plan: build a website in HTML with the numbers",
                window,
                cx,
            );
            shell.submit_composer(window, cx);
        });
    });
    assert_eq!(desk.tab(cx), NavTab::Chat);
    assert!(desk.sent().iter().any(|command| matches!(
        command,
        Command::RunPrompt { prompt, .. } if prompt.starts_with("Change the plan: build a website")
    )));
}

/// The helper asked what the workflow is to make. The answer names a program to
/// write, and it still goes to the helper that asked.
#[gpui_kit::test]
fn an_answer_on_the_way_to_a_plan_is_not_carried_off_to_code(cx: &mut TestAppContext) {
    let desk = desk(cx, (1280., 820., 100), ThemeMode::Dark);
    let shell = desk.shell.clone();
    let says = |cx: &mut TestAppContext, words: &'static str| {
        desk.with(cx, |window, cx| {
            shell.update(cx, |shell, cx| {
                shell.fill_composer_draft(words, window, cx);
                shell.submit_composer(window, cx);
            });
        });
    };
    says(cx, "/workflows make a page of my numbers every Monday");
    let session = desk.session(cx);
    for event in [
        Event::AgentChunk {
            session_id: session.clone(),
            text: "What is it to make?".into(),
        },
        Event::AgentCompleted {
            session_id: session,
        },
    ] {
        desk.tell(cx, event);
    }
    says(cx, "build a website in HTML with the numbers");
    assert_eq!(desk.tab(cx), NavTab::Chat);
    assert!(desk.sent().iter().any(|command| matches!(
        command,
        Command::RunPrompt { prompt, context: Some(context), .. }
            if prompt.starts_with("build a website") && context.open_ask().is_some()
    )));
}

#[gpui_kit::test]
fn a_card_that_can_no_longer_be_answered_says_why_and_has_no_buttons_for_it(
    cx: &mut TestAppContext,
) {
    for size in SIZES {
        for mode in MODES {
            let where_ = format!("{size:?} {mode:?}");
            let desk = desk(cx, size, mode);
            // Replaced by a newer plan. Its card is the second message's.
            desk.shows(cx, "a", &LINES, &ASSUMED);
            desk.stands(cx, "a", PlanStanding::Replaced);
            desk.with(cx, |window, cx| {
                no_answers(window, &where_);
                reveal(window, whole("workflow-plan-standing"), cx);
                assert_eq!(
                    label(window, whole("workflow-plan-standing")),
                    "A newer plan has taken this one's place.",
                    "{where_}"
                );
                assert_eq!(
                    label(window, part("assumption", 0)),
                    ASSUMED[0],
                    "{where_}: it can still be read"
                );
                assert!(!there(window, whole("workflow-plan-again")), "{where_}");
            });
            desk.with(cx, |window, _| window.remove_window());
        }
    }

    // Read back from a chat that was saved before Sovra was closed.
    let desk = desk(cx, (640., 420., 200), ThemeMode::Light);
    let mut thread = ChatThread::new("chat-old".to_owned(), Timestamp(1));
    thread.messages.push(sovra_core::ChatMessage::assistant(
        "m1",
        "The plan is on the card.",
        "Earlier",
        vec![AgUiWidget::WorkflowPlan(card("a", &LINES, &ASSUMED))],
    ));
    desk.tell(
        cx,
        Event::ChatHistoryLoaded {
            threads: vec![thread],
        },
    );
    let shell = desk.shell.clone();
    cx.update(|cx| shell.update(cx, |shell, cx| shell.select_thread("chat-old", cx)));
    let _ = desk.sent();
    desk.with(cx, |window, cx| {
        no_answers(window, "restored");
        reveal(window, whole("workflow-plan-standing"), cx);
        assert_eq!(
            label(window, whole("workflow-plan-standing")),
            "This plan is from before Sovra was closed. Ask for it again."
        );
    });
    // The one thing it offers does something.
    desk.click(cx, whole("workflow-plan-again"));
    desk.with(cx, |window, _| {
        assert_eq!(message_box(window), "Show me the plan for this again.");
    });
    assert_eq!(desk.answers(), []);
}

#[gpui_kit::test]
fn what_was_being_changed_on_a_card_is_still_there_after_another_chat(cx: &mut TestAppContext) {
    let desk = desk(cx, (1280., 820., 100), ThemeMode::Dark);
    desk.shows(cx, "a", &LINES, &ASSUMED);
    desk.click(cx, part("take-out", 1));
    desk.click(cx, part("change", 0));
    desk.with(cx, |window, cx| window.input(" only", cx));
    let here = desk.session(cx);
    let shell = desk.shell.clone();
    desk.with(cx, |window, cx| {
        shell.update(cx, |shell, cx| shell.start_new_chat(window, cx));
    });
    assert_ne!(desk.session(cx), here);
    desk.with(cx, |window, _| {
        assert!(!there(window, whole("workflow-plan")));
    });
    cx.update(|cx| shell.update(cx, |shell, cx| shell.select_thread(&here, cx)));
    desk.with(cx, |window, _| {
        assert_eq!(
            window.find(part("box", 0)).value(),
            Some("Invoices are PDF files only")
        );
        assert_eq!(label(window, part("assumption-mark", 1)), "Taken out");
    });
}

fn draft(id: &str) -> Box<WorkflowView> {
    let definition = Definition::draft(WorkflowId::from(id), "Count my invoices");
    Box::new(view(
        &ViewParts {
            definition: &definition,
            record: &DeskRecord::default(),
            versions: &[],
            proposals: &[],
            can_undo: false,
            can_redo: false,
            created_at: Timestamp(1),
            updated_at: Timestamp(1),
            now: Timestamp(1),
        },
        &builtin_actions(),
        &LocalZone::utc(),
    ))
}

impl Desk {
    /// The helper makes a draft from the approved plan, as the desk and then
    /// the runtime tell it.
    pub(super) fn helper_builds(
        &self,
        cx: &mut TestAppContext,
        session: &str,
        plan: &str,
        workflow: &str,
    ) {
        self.tell(
            cx,
            Event::WorkflowDesk(DeskEvent::Created {
                request_id: helper_request_id(1),
                by: Proposer::Helper,
                view: draft(workflow),
            }),
        );
        self.tell(
            cx,
            Event::WorkflowPlan(PlanEvent {
                session_id: session.to_owned(),
                plan: PlanId::new(plan),
                standing: PlanStanding::Built {
                    workflow: WorkflowId::from(workflow),
                    reply: BuildReply::Going,
                },
                assumptions: None,
            }),
        );
    }

    fn opened(&self) -> Vec<WorkflowId> {
        self.sent()
            .into_iter()
            .filter_map(|command| match command {
                Command::WorkflowDesk(DeskCommand::Open { id }) => Some(id),
                _ => None,
            })
            .collect()
    }
}

#[gpui_kit::test]
fn the_draft_opens_beside_the_chat_it_was_asked_for_in_and_moves_nobody(cx: &mut TestAppContext) {
    let one = WorkflowId::from("w1");
    // In the chat, in a window with room: it opens beside it, and the
    // keyboard stays in the message box.
    let desk = desk(cx, (1600., 1000., 100), ThemeMode::Dark);
    desk.shows(cx, "a", &LINES, &[]);
    desk.click(cx, whole("workflow-plan-build"));
    desk.stands(cx, "a", PlanStanding::Approved);
    let here = desk.session(cx);
    let _ = desk.sent();
    desk.helper_builds(cx, &here, "a", "w1");
    assert_eq!(desk.opened(), std::slice::from_ref(&one));
    desk.tell(
        cx,
        Event::WorkflowDesk(DeskEvent::Opened { view: draft("w1") }),
    );
    assert_eq!(desk.session(cx), here, "the same chat");
    desk.with(cx, |window, _| {
        assert!(window.find("workflow-pane").visible());
        assert!(window.find(whole("workflow-plan")).visible());
        assert_eq!(window.find_by_label("Message Sovra").focused(), Some(true));
        assert_eq!(label(window, whole("workflow-plan-standing")), BUILDING);
    });
    // While it is being built the card leads to the pane, in this chat.
    desk.click(cx, whole("workflow-plan-watch"));
    assert_eq!(desk.session(cx), here, "the same chat");
    // When it is done the card opens the workflow like any other: in its own chat.
    desk.stands(cx, "a", made(BuildReply::Ended));
    desk.click(cx, whole("workflow-plan-open"));
    assert_eq!(desk.session(cx), workflow_chat_id(&one));

    // Gone to another page: the page stays, and it is there on coming back.
    let away = self::desk(cx, (1600., 1000., 100), ThemeMode::Light);
    away.shows(cx, "a", &LINES, &[]);
    away.stands(cx, "a", PlanStanding::Approved);
    let here = away.session(cx);
    let shell = away.shell.clone();
    cx.update(|cx| shell.update(cx, |shell, cx| shell.select_tab(NavTab::Settings, cx)));
    away.helper_builds(cx, &here, "a", "w1");
    assert_eq!(away.tab(cx), NavTab::Settings);
    cx.update(|cx| shell.update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx)));
    away.with(cx, |window, _| {
        assert!(window.find("workflow-pane").visible());
    });

    // In another chat with another workflow open: that one stays.
    let busy = self::desk(cx, (1600., 1000., 100), ThemeMode::Dark);
    busy.shows(cx, "a", &LINES, &[]);
    busy.stands(cx, "a", PlanStanding::Approved);
    let here = busy.session(cx);
    busy.tell(
        cx,
        Event::WorkflowDesk(DeskEvent::Listed {
            workflows: vec![WorkflowRow::of(&draft("mine"))],
        }),
    );
    let shell = busy.shell.clone();
    cx.update(|cx| shell.update(cx, |shell, cx| shell.select_tab(NavTab::Workflows, cx)));
    busy.with(cx, |window, cx| {
        window.click(("workflows-row", 0usize), cx);
    });
    busy.tell(
        cx,
        Event::WorkflowDesk(DeskEvent::Opened {
            view: draft("mine"),
        }),
    );
    let mine = busy.session(cx);
    assert_ne!(mine, here);
    let _ = busy.sent();
    busy.helper_builds(cx, &here, "a", "w1");
    assert_eq!(
        busy.opened(),
        [],
        "what they are looking at is not replaced"
    );
    assert_eq!(busy.session(cx), mine);

    // In a small window it opens too, over the chat, with the way back to it.
    let small = self::desk(cx, (640., 420., 100), ThemeMode::Dark);
    small.shows(cx, "a", &LINES, &[]);
    small.stands(cx, "a", PlanStanding::Approved);
    let here = small.session(cx);
    small.helper_builds(cx, &here, "a", "w1");
    assert_eq!(small.opened(), [one]);
    small.with(cx, |window, cx| {
        assert!(window.find("workflow-pane").visible());
        window.click("workflow-close", cx);
    });
    small.with(cx, |window, _| {
        assert!(!there(window, "workflow-pane"));
        assert!(there(window, whole("workflow-plan")));
    });
}

/// The workflow called "Count my invoices" as the list has it.
/// One that starts by itself: only that kind is on or off.
fn listed(on: bool, steps: Option<usize>) -> Event {
    Event::WorkflowDesk(DeskEvent::Listed {
        workflows: vec![WorkflowRow {
            on,
            steps,
            when: Some(When::AtATime {
                cadence: StartTime::Daily { hour: 9, minute: 0 },
            }),
            ..WorkflowRow::of(&draft("w1"))
        }],
    })
}

pub(super) fn made(reply: BuildReply) -> PlanStanding {
    PlanStanding::Built {
        workflow: WorkflowId::from("w1"),
        reply,
    }
}

/// While the helper is at it the card says only that. Then it says what is
/// there, as the workflow has it, and that nobody compared it with the plan.
#[gpui_kit::test]
fn the_card_says_what_was_built_once_the_helper_is_done(cx: &mut TestAppContext) {
    for (size, mode) in SIZES
        .into_iter()
        .flat_map(|size| MODES.map(|mode| (size, mode)))
    {
        let where_ = format!("{size:?} {mode:?}");
        let desk = desk(cx, size, mode);
        desk.shows(cx, "a", &LINES, &ASSUMED);
        desk.stands(cx, "a", PlanStanding::Approved);
        let here = desk.session(cx);
        desk.helper_builds(cx, &here, "a", "w1");
        // The card is what is read here, and the pane may lie over it.
        desk.with(cx, |window, cx| window.click("workflow-close", cx));
        let says = |cx: &mut TestAppContext, on: bool, steps: Option<usize>| {
            desk.tell(cx, listed(on, steps));
            desk.with(cx, |window, cx| {
                reveal(window, whole("workflow-plan-standing"), cx);
                let card = window.find(whole("workflow-plan")).bounds();
                let words = window.find(whole("workflow-plan-standing")).bounds();
                assert!(
                    words.left() >= card.left() && words.right() <= card.right(),
                    "{where_}: {words:?} in {card:?}"
                );
                label(window, whole("workflow-plan-standing"))
            })
        };
        // Its steps come one by one: no news for the card yet.
        assert_eq!(says(cx, false, Some(0)), BUILDING, "{where_}");
        assert_eq!(says(cx, false, Some(2)), BUILDING, "{where_}");
        desk.with(cx, |window, _| {
            assert!(!there(window, whole("workflow-plan-carry-on")), "{where_}");
            assert!(!there(window, whole("workflow-plan-open")), "{where_}");
            assert!(there(window, whole("workflow-plan-watch")), "{where_}");
        });

        desk.stands(cx, "a", made(BuildReply::Ended));
        assert_eq!(
            says(cx, false, Some(2)),
            "Sovra's helper made \"Count my invoices\". It has 2 steps, and it is off. Sovra does \
             not check whether it matches the plan, so read its steps before you switch it on.",
            "{where_}"
        );
        desk.with(cx, |window, _| {
            assert!(!there(window, whole("workflow-plan-carry-on")), "{where_}");
            assert!(there(window, whole("workflow-plan-open")), "{where_}");
            assert!(!there(window, whole("workflow-plan-watch")), "{where_}");
        });
        assert_eq!(
            says(cx, true, Some(1)),
            "Sovra's helper made \"Count my invoices\". It has 1 step, and it is on. Sovra does \
             not check whether it matches the plan.",
            "{where_}"
        );
        // Clearly less than the plan has lines: no tick, and a way to go on.
        assert_eq!(
            says(cx, false, Some(1)),
            "Sovra's helper ended its work on \"Count my invoices\", and it may not be finished. \
             The plan has 3 lines and this has 1 step so far. It is off. Press Carry on to have \
             the rest added, or read its steps before you switch it on.",
            "{where_}"
        );
        desk.with(cx, |window, _| {
            assert!(there(window, whole("workflow-plan-carry-on")), "{where_}");
            assert!(there(window, whole("workflow-plan-open")), "{where_}");
        });
        // It ended and left nothing in it: the helper can go on with it.
        assert!(says(cx, false, Some(0)).contains("It has no steps yet, and it is off."));
        desk.with(cx, |window, _| {
            assert!(there(window, whole("workflow-plan-carry-on")), "{where_}");
        });
        // Deleted since: there is nothing to open and nothing to go on with.
        desk.tell(
            cx,
            Event::WorkflowDesk(DeskEvent::Listed {
                workflows: Vec::new(),
            }),
        );
        desk.with(cx, |window, _| {
            assert_eq!(
                label(window, whole("workflow-plan-standing")),
                "You pressed Build it, and Sovra's helper made a workflow. It is no longer here.",
                "{where_}"
            );
            for button in ["workflow-plan-carry-on", "workflow-plan-open"] {
                assert!(!there(window, whole(button)), "{where_}: {button}");
            }
        });
        desk.with(cx, |window, _| window.remove_window());
    }
}

/// Cut off by an error, by Stop or by closing Sovra: the card says so, and
/// asks the helper on where the helper still can.
#[gpui_kit::test]
fn a_build_that_broke_off_says_so_and_can_be_gone_on_with(cx: &mut TestAppContext) {
    const SHORT: &str = "Sovra's helper stopped before \"Count my invoices\" was finished. It has \
                         1 step so far, and it is off. Sovra does not check whether it matches the \
                         plan, so read its steps before you switch it on.";
    let desk = desk(cx, (640., 420., 200), ThemeMode::Dark);
    desk.shows(cx, "a", &LINES, &ASSUMED);
    desk.stands(cx, "a", PlanStanding::Approved);
    let here = desk.session(cx);
    desk.helper_builds(cx, &here, "a", "w1");
    desk.with(cx, |window, cx| window.click("workflow-close", cx));
    desk.tell(cx, listed(false, Some(1)));
    desk.stands(cx, "a", made(BuildReply::BrokeOff));
    desk.tell(
        cx,
        Event::AgentCompleted {
            session_id: here.clone(),
        },
    );
    let _ = desk.sent();
    desk.with(cx, |window, cx| {
        reveal(window, whole("workflow-plan-standing"), cx);
        assert_eq!(label(window, whole("workflow-plan-standing")), SHORT);
        assert!(there(window, whole("workflow-plan-open")));
    });
    desk.click(cx, whole("workflow-plan-carry-on"));
    let sent = desk.sent();
    assert!(
        sent.iter().any(
            |command| matches!(command, Command::RunPrompt { prompt, .. } if prompt == BUILD_IT)
        ),
        "{sent:?}"
    );
    desk.stands(cx, "a", made(BuildReply::Going));
    desk.with(cx, |window, cx| {
        reveal(window, whole("workflow-plan-standing"), cx);
        assert_eq!(label(window, whole("workflow-plan-standing")), BUILDING);
        assert!(!there(window, whole("workflow-plan-carry-on")));
    });

    // Saved while it was being built, and read back after a restart. The list
    // is asked for once, for what the card says of the workflow.
    let desk = self::desk(cx, (1280., 820., 100), ThemeMode::Light);
    desk.tell(
        cx,
        Event::Ready {
            version: "1.0.0".to_owned(),
        },
    );
    let mut card = card("a", &LINES, &ASSUMED);
    card.standing = made(BuildReply::Going);
    let mut thread = ChatThread::new("chat-old".to_owned(), Timestamp(1));
    thread.messages.push(sovra_core::ChatMessage::assistant(
        "m1",
        "The plan is on the card.",
        "Earlier",
        vec![AgUiWidget::WorkflowPlan(card)],
    ));
    desk.tell(
        cx,
        Event::ChatHistoryLoaded {
            threads: vec![thread],
        },
    );
    let lists = |sent: Vec<Command>| {
        sent.into_iter()
            .filter(|command| matches!(command, Command::WorkflowDesk(DeskCommand::List)))
            .count()
    };
    let shell = desk.shell.clone();
    assert_eq!(lists(desk.sent()), 0, "no card, no question");
    cx.update(|cx| shell.update(cx, |shell, cx| shell.select_thread("chat-old", cx)));
    desk.with(cx, |_, _| ());
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, whole("workflow-plan-standing")),
            "You pressed Build it, and Sovra's helper stopped before the workflow was finished. \
             Sovra does not check whether it matches the plan, so read its steps before you use \
             it."
        );
    });
    assert_eq!(lists(desk.sent()), 1, "asked once");
    desk.tell(cx, listed(false, Some(1)));
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, whole("workflow-plan-standing")),
            SHORT.replace(
                "it is off. ",
                "it is off. To go on, open it and tell Sovra's helper in the chat beside it what \
                 is missing. "
            )
        );
        // The plan itself is gone from Sovra's memory, so the helper cannot be sent on.
        assert!(!there(window, whole("workflow-plan-carry-on")));
        assert!(there(window, whole("workflow-plan-open")));
    });
}

impl Desk {
    /// The person writes `words` in the message box and sends them.
    fn says(&self, cx: &mut TestAppContext, words: &str) {
        let shell = self.shell.clone();
        self.with(cx, |window, cx| {
            shell.update(cx, |shell, cx| {
                shell.fill_composer_draft(words, window, cx);
                shell.submit_composer(window, cx);
            });
        });
        self.with(cx, |_, _| ());
    }

    fn replies(&self, cx: &mut TestAppContext, text: &str) {
        let session_id = self.session(cx);
        self.tell(
            cx,
            Event::AgentChunk {
                session_id: session_id.clone(),
                text: text.to_owned(),
            },
        );
        self.tell(cx, Event::AgentCompleted { session_id });
    }

    /// The workflow the message that was just sent is about.
    fn told(&self) -> Option<WorkflowId> {
        let sent = self.sent();
        let found = sent.iter().find_map(|command| match command {
            Command::RunPrompt {
                context: Some(context),
                ..
            } => Some(context.open_workflow().cloned()),
            _ => None,
        });
        found.unwrap_or_else(|| panic!("nothing was asked: {sent:?}"))
    }

    /// What the mark over the message box says, when it is on.
    fn marked(&self, cx: &mut TestAppContext) -> Option<String> {
        self.with(cx, |window, _| {
            window
                .try_find("chat-about-workflow")
                .map(|mark| mark.label().unwrap().to_owned())
        })
    }
}

/// "Yes, build it" is not the press. Sovra says where to press, and the button is
/// in sight, also when the chat went on since the plan was shown.
#[gpui_kit::test]
fn a_typed_yes_starts_nothing_and_brings_the_plan_into_sight(cx: &mut TestAppContext) {
    for (screen, context) in [(SIZES[0], "small"), ((1280., 820., 100), "a laptop")] {
        for went_on in [false, true] {
            let desk = desk(cx, screen, ThemeMode::Dark);
            desk.shows(cx, "a", &LINES, &ASSUMED);
            if went_on {
                desk.says(cx, "What is a notification?");
                desk.replies(cx, &"A note in a corner of the screen.\n\n".repeat(40));
            }
            let _ = desk.sent();
            desk.says(cx, "Yes, build it");
            let sent = desk.sent();
            assert!(
                !sent.iter().any(|command| matches!(
                    command,
                    Command::RunPrompt { .. } | Command::WorkflowPlan(_)
                )),
                "{context}: {sent:?}"
            );
            let shell = desk.shell.clone();
            desk.with(cx, |window, cx| {
                let state = shell.read(cx).workspace();
                assert_eq!(state.messages.last().unwrap().text, PRESS_BUILD_IT);
                assert_eq!(
                    in_sight(window, whole("workflow-plan-build")),
                    Ok(()),
                    "{context}, went on: {went_on}"
                );
                // A second Enter is no press of it.
                let button = window.find(whole("workflow-plan-build"));
                assert_ne!(button.focused(), Some(true));
            });
        }
    }
}

/// What a message is about stands at the message box, and the person changes it there.
/// Nothing is guessed from their words.
#[gpui_kit::test]
fn a_message_says_which_workflow_is_open_beside_it(cx: &mut TestAppContext) {
    let desk = desk(cx, (1600., 1000., 100), ThemeMode::Dark);
    let one = WorkflowId::from("w1");
    desk.shows(cx, "a", &LINES, &[]);
    desk.stands(cx, "a", PlanStanding::Approved);
    let here = desk.session(cx);
    desk.helper_builds(cx, &here, "a", "w1");
    desk.tell(
        cx,
        Event::WorkflowDesk(DeskEvent::Opened { view: draft("w1") }),
    );
    desk.stands(cx, "a", made(BuildReply::Ended));
    // The reply that built it is over.
    desk.replies(cx, "It counts your files.");
    let _ = desk.sent();
    let says = desk.marked(cx).expect("the mark is on by itself");
    assert!(
        says.starts_with("Your message is about the workflow \""),
        "{says}"
    );
    desk.says(cx, "Also list my letters");
    assert_eq!(desk.told(), Some(one.clone()));
    desk.replies(cx, "Done.");
    // Taken off, the chat is an ordinary one, until the person puts it on again.
    desk.with(cx, |window, cx| window.click("chat-about-workflow-off", cx));
    assert_eq!(desk.marked(cx), None);
    let _ = desk.sent();
    desk.says(cx, "What is the weather like in this workflow?");
    assert_eq!(desk.told(), None);
    desk.replies(cx, "Sunny.");
    desk.with(cx, |window, cx| window.click("chat-about-workflow-on", cx));
    assert_eq!(desk.marked(cx), Some(says));
    let _ = desk.sent();
    desk.says(cx, "Take the last step out");
    assert_eq!(desk.told(), Some(one));
    desk.replies(cx, "Done.");
    // While a new plan waits in the chat, what is written is for the plan.
    desk.shows(cx, "b", &LINES, &[]);
    assert_eq!(desk.marked(cx), None);
    desk.stands(cx, "b", PlanStanding::Declined);
    assert!(desk.marked(cx).is_some());
    // Put away, it is not the one that is meant.
    desk.click(cx, "workflow-close");
    let _ = desk.sent();
    desk.says(cx, "And what is the weather like?");
    assert_eq!(desk.told(), None);
}

/// Regression: where the pane covers the chat, **Back to chat** is the only way to write.
/// It put the workflow away as **Close** does, so "add another block after hello" no longer
/// said which workflow it was about, and every change was refused.
#[gpui_kit::test]
fn a_message_stays_about_the_workflow_that_covered_the_chat(cx: &mut TestAppContext) {
    let one = WorkflowId::from("w1");
    let back_to_chat = |desk: &Desk, cx: &mut TestAppContext| {
        desk.with(cx, |window, cx| window.click("workflow-close", cx));
    };
    for screen in [(640., 420., 100), (1065., 1456., 100), (1065., 1456., 200)] {
        for went_back in [
            "before it was there",
            "while it was built",
            "when it was done",
        ] {
            let context = format!("{screen:?}, went back {went_back}");
            let desk = desk(cx, screen, ThemeMode::Dark);
            desk.shows(cx, "a", &LINES, &[]);
            desk.stands(cx, "a", PlanStanding::Approved);
            let here = desk.session(cx);
            if went_back == "before it was there" {
                back_to_chat(&desk, cx);
                assert_eq!(desk.marked(cx), None, "{context}: the plan is meant");
            }
            desk.helper_builds(cx, &here, "a", "w1");
            if went_back == "while it was built" {
                back_to_chat(&desk, cx);
            }
            desk.tell(
                cx,
                Event::WorkflowDesk(DeskEvent::Opened { view: draft("w1") }),
            );
            desk.stands(cx, "a", made(BuildReply::Ended));
            desk.replies(cx, "It counts your files.");
            if went_back == "when it was done" {
                back_to_chat(&desk, cx);
            }
            let mark = desk.marked(cx);
            assert!(mark.is_some(), "{context}: which workflow is not said");
            let _ = desk.sent();
            desk.says(cx, "Also list my letters");
            assert_eq!(desk.told(), Some(one.clone()), "{context}");
            desk.replies(cx, "Done.");

            // Taken off it stays off, and it can be put on again.
            desk.with(cx, |window, cx| window.click("chat-about-workflow-off", cx));
            let _ = desk.sent();
            desk.says(cx, "What is the weather like?");
            assert_eq!(desk.told(), None, "{context}");
            desk.replies(cx, "Sunny.");
            desk.with(cx, |window, cx| window.click("chat-about-workflow-on", cx));
            assert_eq!(desk.marked(cx), mark, "{context}");

            // The way back to the picture stands there too.
            desk.with(cx, |window, cx| {
                window.click("chat-about-workflow-open", cx);
            });
            desk.tell(
                cx,
                Event::WorkflowDesk(DeskEvent::Opened { view: draft("w1") }),
            );
            desk.with(cx, |window, _| {
                assert!(there(window, "workflow-close"), "{context}: not opened");
            });
            back_to_chat(&desk, cx);
            assert_eq!(desk.marked(cx), mark, "{context}");

            // A workflow that is gone is not what anything is about.
            desk.tell(
                cx,
                Event::WorkflowDesk(DeskEvent::Deleted { id: one.clone() }),
            );
            assert_eq!(desk.marked(cx), None, "{context}: deleted");
        }
    }
}

/// The mark is one line at the message box, also with a long name, large text and a
/// narrow chat, and its cross can be reached.
#[gpui_kit::test]
fn the_mark_of_a_workflow_fits_over_the_message_box(cx: &mut TestAppContext) {
    let wide = [(2560., 1440., 100), (1280., 820., 100), (1600., 1000., 200)];
    for screen in wide.into_iter().chain(SIZES) {
        for mode in MODES {
            let desk = desk(cx, screen, mode);
            desk.shows(cx, "a", &LINES, &[]);
            desk.stands(cx, "a", PlanStanding::Approved);
            let here = desk.session(cx);
            desk.helper_builds(cx, &here, "a", "w1");
            let mut view = draft("w1");
            view.definition.title = "Count the invoices of every customer ".repeat(3);
            desk.tell(cx, Event::WorkflowDesk(DeskEvent::Opened { view }));
            desk.stands(cx, "a", made(BuildReply::Ended));
            desk.replies(cx, "It counts your files.");
            // Where the workflow covers the chat, the mark is there after Back to chat, with
            // the way back to the workflow in it.
            let covered = desk.with(cx, |window, cx| {
                let covered = !there(window, "chat-composer-input");
                if covered {
                    window.click("workflow-close", cx);
                }
                covered
            });
            desk.with(cx, |window, _| {
                let area = window.find("sovra-composer-container").bounds();
                let mark = window.find("chat-about-workflow").bounds();
                let cross = window.find("chat-about-workflow-off");
                let words = cross.label().unwrap_or_default();
                assert!(
                    words.starts_with("Write about something other than"),
                    "{words}"
                );
                let cross = cross.bounds();
                assert_eq!(there(window, "chat-about-workflow-open"), covered);
                let open = covered.then(|| window.find("chat-about-workflow-open").bounds());
                if let Some(open) = open {
                    assert!(
                        open.size.width > px(0.) && open.right() <= cross.left() + px(1.),
                        "{screen:?}: {open:?} beside {cross:?}"
                    );
                }
                for one in [Some(mark), Some(cross), open].into_iter().flatten() {
                    assert!(
                        one.left() >= area.left() - px(1.) && one.right() <= area.right() + px(1.),
                        "{screen:?}: {one:?} in {area:?}"
                    );
                }
                assert!(cross.size.width > px(0.) && cross.right() <= mark.right() + px(1.));
                assert!(
                    mark.size.height <= cross.size.height * 2.,
                    "one line: {mark:?}"
                );
            });
        }
    }
}
