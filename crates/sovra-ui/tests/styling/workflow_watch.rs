//! The pane beside the chat while Sovra's helper builds a workflow: it opens
//! when **Build it** is pressed, at every size of window and of text, shows the
//! plan and then each step as it is made, and says one next thing at the end.
//! The board that fills in is the one a person works on, also meanwhile.
//!
//! The runtime is a loopback. The plan's events and the desk's are scripted as
//! the real ones come, and every workflow is made with checked edits.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use std::time::Duration;

use gpui_kit::component::ThemeMode;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{App, Bounds, Pixels, ScrollDelta, TestAppContext, Window, point, px, size};
use sovra_core::models::{
    InterfaceScale, ModelConnection, ModelEvent, ModelInfo, ModelPreferences, ProviderKind,
};
use sovra_core::workflow_builder::{BUILD_IT, BuildReply, PlanEvent, PlanId, PlanStanding};
use sovra_core::workflow_desk::{
    ChangeKind, DeskCommand, DeskEvent, PersonAt, Proposer, WorkflowRow,
};
use sovra_core::workflow_runs::WorkflowCommand;
use sovra_core::workflows::{
    BuiltinAction, Edit, Reference, SequenceRef, Slot, Step, StepId, WorkflowId, apply_edits,
    builtin_actions,
};
use sovra_core::{Command, Event, NavTab};
use sovra_ui::design;

use super::workflow_building::{Model, add, notify, wait};
use super::workflow_plan::{BUILDING, Desk, LINES, desk, frames, label, reveal, there, whole};
use super::workflow_sample::{act, blank, branch};

/// From the smallest window to the owner's own screen, in logical pixels.
const WINDOWS: [(f32, f32); 7] = [
    (640., 420.),
    (800., 600.),
    (1024., 768.),
    (1280., 820.),
    (1920., 1080.),
    (2560., 1440.),
    (5370., 1510.),
];

fn everywhere() -> impl Iterator<Item = ((f32, f32, u16), ThemeMode)> {
    WINDOWS
        .into_iter()
        .flat_map(|(width, height)| [100, 200].map(|scale| (width, height, scale)))
        .enumerate()
        .map(|(at, size)| {
            let mode = if at % 3 == 0 {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            };
            (size, mode)
        })
}

/// A plan that was approved, and the workflow the helper makes of it.
pub(super) struct Build {
    pub(super) desk: Desk,
    pub(super) model: Model,
    /// The chat it is built in.
    pub(super) chat: String,
    /// The plan the runtime names with it. A card in the chat has it, unless the workflow
    /// was asked for in the person's own words.
    pub(super) plan: PlanId,
}

fn counts(id: &str) -> Step {
    act(
        id,
        BuiltinAction::FilesList,
        &[("folder", blank("Which folder holds your invoices?"))],
    )
}

/// What the helper adds, one edit at a time: a step with a blank, an **If** with
/// something in both its lists, and a step after it.
pub(super) fn steps() -> Vec<Edit> {
    let inside = |branch, step| Edit::AddStep {
        at: Slot::new(branch, 0),
        step,
    };
    vec![
        add(0, counts("list")),
        add(
            1,
            branch(
                "check",
                Reference::new("list", ["count"]),
                Vec::new(),
                Vec::new(),
            ),
        ),
        inside(SequenceRef::Then { of: id("check") }, notify("many")),
        inside(SequenceRef::Otherwise { of: id("check") }, notify("none")),
        add(2, wait("pause")),
        add(3, notify("end")),
    ]
}

fn id(step: &str) -> StepId {
    StepId::from(step)
}

impl Build {
    /// Up to **Build it** and the approval that answers it.
    fn approved(cx: &mut TestAppContext, size: (f32, f32, u16), mode: ThemeMode) -> Self {
        let desk = desk(cx, size, mode);
        desk.shows(cx, "a", &LINES, &[]);
        let chat = desk.session(cx);
        desk.click(cx, whole("workflow-plan-build"));
        desk.stands(cx, "a", PlanStanding::Approved);
        let mut model = Model::new("w1", "Count my invoices", &[]);
        model.tried = false;
        Self {
            desk,
            model,
            chat,
            plan: PlanId::new("a"),
        }
    }

    fn stands(&self, cx: &mut TestAppContext, reply: BuildReply) {
        self.desk.tell(
            cx,
            Event::WorkflowPlan(PlanEvent {
                session_id: self.chat.clone(),
                plan: self.plan.clone(),
                standing: PlanStanding::Built {
                    workflow: WorkflowId::from("w1"),
                    reply,
                },
                assumptions: None,
            }),
        );
    }

    pub(super) fn says(&self, cx: &mut TestAppContext, event: DeskEvent) {
        self.desk.tell(cx, Event::WorkflowDesk(event));
    }

    /// The helper makes the empty draft.
    pub(super) fn draft(&mut self, cx: &mut TestAppContext) {
        self.model
            .record
            .note_change(Proposer::Helper, &PersonAt::ThisComputer);
        let view = self.model.view();
        self.says(
            cx,
            DeskEvent::Created {
                request_id: sovra_core::workflow_desk::helper_request_id(1),
                by: Proposer::Helper,
                view,
            },
        );
        self.stands(cx, BuildReply::Going);
        let opened = self.model.opened();
        self.says(cx, opened);
    }

    /// The helper changes the workflow.
    pub(super) fn helper(&mut self, cx: &mut TestAppContext, edit: Edit) {
        self.model.definition = apply_edits(&self.model.definition, &[edit], &builtin_actions())
            .unwrap()
            .definition;
        self.model
            .record
            .note_change(Proposer::Helper, &PersonAt::ThisComputer);
        self.model.now();
        let view = self.model.view();
        self.says(
            cx,
            DeskEvent::Changed {
                view,
                change: ChangeKind::Edited,
                by: Proposer::Helper,
                widened: Vec::new(),
            },
        );
    }

    /// The reply is over, well or not.
    pub(super) fn ends(&self, cx: &mut TestAppContext, reply: BuildReply) {
        self.stands(cx, reply);
        self.desk.tell(
            cx,
            Event::AgentCompleted {
                session_id: self.chat.clone(),
            },
        );
    }

    /// The helper writes something in its reply.
    fn writes(&self, cx: &mut TestAppContext, words: &str) {
        self.desk.tell(
            cx,
            Event::AgentChunk {
                session_id: self.chat.clone(),
                text: words.to_owned(),
            },
        );
    }

    pub(super) fn close(self, cx: &mut TestAppContext) {
        self.desk.with(cx, |window, _| window.remove_window());
    }
}

fn prompts(sent: Vec<Command>) -> Vec<String> {
    sent.into_iter()
        .filter_map(|command| match command {
            Command::RunPrompt { prompt, .. } => Some(prompt),
            _ => None,
        })
        .collect()
}

/// Whether the window has room for the pane beside the chat.
pub(super) fn docks((width, _, scale): (f32, f32, u16)) -> bool {
    width / (0.16 * f32::from(scale)) >= 75.
}

fn within(part: Bounds<Pixels>, frame: Bounds<Pixels>) -> bool {
    part.left() >= frame.left() - px(1.)
        && part.right() <= frame.right() + px(1.)
        && part.top() >= frame.top() - px(1.)
        && part.bottom() <= frame.bottom() + px(1.)
}

/// Every control is whole inside the window without scrolling, no two lie over
/// each other, and none of the calm view's missing ones is there.
fn calm(window: &Window, docked: bool, going: bool, where_: &str) {
    let pane = window.find("side-pane").bounds();
    let screen = window.viewport_size();
    let mut controls = vec!["workflow-close"];
    if going {
        controls.push("workflow-build-stop");
    }
    if docked {
        controls.push("workflow-full");
    }
    assert_eq!(there(window, "workflow-full"), docked, "{where_}");
    assert_eq!(there(window, "workflow-build-stop"), going, "{where_}");
    assert_eq!(
        window.find("workflow-close").label(),
        Some(if docked {
            "Close this workflow"
        } else {
            "Back to chat"
        }),
        "{where_}"
    );
    let places: Vec<(&str, Bounds<Pixels>)> = controls
        .iter()
        .map(|id| (*id, window.find(*id).bounds()))
        .collect();
    for (at, (name, place)) in places.iter().enumerate() {
        assert!(
            within(*place, pane),
            "{name} at {where_}: {place:?} {pane:?}"
        );
        assert!(
            place.right() <= screen.width + px(1.) && place.bottom() <= screen.height + px(1.),
            "{name} at {where_}: {place:?}"
        );
        for (other, second) in &places[at + 1..] {
            assert!(!place.intersects(second), "{name} over {other} at {where_}");
        }
    }
    for missing in [
        "workflow-on",
        "workflow-run",
        "workflow-stop",
        "workflow-menu",
        "workflow-asking",
        "workflow-make-live",
        "workflow-first-says",
        "workflow-happened",
    ] {
        assert!(
            !there(window, missing),
            "{missing} while building at {where_}"
        );
    }
}

/// The steps the helper makes, as a person reads them.
const MADE: [&str; 6] = ["list", "check", "many", "none", "pause", "end"];

/// The cards that are drawn, with what is read out of them, and their places.
fn cards(window: &Window) -> Vec<(&'static str, String, Bounds<Pixels>)> {
    MADE.into_iter()
        .filter_map(|step| {
            let card = window.try_find(format!("workflow-card-{step}"))?;
            Some((
                step,
                card.label().unwrap_or_default().to_owned(),
                card.bounds(),
            ))
        })
        .collect()
}

/// The newest card is whole on the board and marked, and no card leaves the board
/// at its sides.
fn newest_is_seen(window: &mut Window, cx: &mut App, where_: &str) {
    // It comes into sight once it has a size.
    frames(window, cx);
    let board = window.find("workflow-board").bounds();
    let pane = window.find("side-pane").bounds();
    assert!(
        within(board, pane),
        "the board at {where_}: {board:?} {pane:?}"
    );
    let cards = cards(window);
    let newest: Vec<_> = cards
        .iter()
        .filter(|(_, name, _)| name.contains(" New."))
        .collect();
    assert_eq!(newest.len(), 1, "{where_}: {cards:?}");
    let (step, _, place) = newest[0];
    // One that is higher than the board is read from its top.
    let from_its_top = place.size.height > board.size.height
        && (place.top() - board.top()).abs() <= px(1.)
        && place.left() >= board.left()
        && place.right() <= board.right();
    assert!(
        within(*place, board) || from_its_top,
        "{step} at {where_}: {place:?} in {board:?}"
    );
    let widest = design::tokens(cx)
        .board
        .card_width
        .to_pixels(window.rem_size());
    for (step, _, place) in &cards {
        assert!(
            place.left() >= board.left() - px(1.) && place.right() <= board.right() + px(1.),
            "{step} leaves the board at {where_}: {place:?} in {board:?}"
        );
        assert!(
            place.size.width <= widest + px(1.),
            "{step} is too wide at {where_}: {place:?}"
        );
    }
}

#[gpui_kit::test]
fn the_pane_opens_when_build_it_is_pressed_and_draws_each_step_as_it_comes(
    cx: &mut TestAppContext,
) {
    for (size, mode) in everywhere() {
        let where_ = format!("{size:?} {mode:?}");
        let docked = docks(size);
        let mut build = Build::approved(cx, size, mode);
        // Before there is anything: the plan, and what is going on.
        build.desk.with(cx, |window, cx| {
            assert!(window.find("workflow-pane").visible(), "{where_}");
            calm(window, docked, true, &where_);
            assert_eq!(
                label(window, "workflow-status"),
                "Sovra's helper is building it.",
                "{where_}"
            );
            for (at, line) in LINES.iter().enumerate() {
                assert_eq!(
                    label(window, ("workflow-build-plan-line", at)),
                    *line,
                    "{where_}"
                );
            }
            assert!(!there(window, "workflow-board"), "{where_}");
            // Beside the chat nobody's typing is cut off, and the chat keeps
            // the room it needs. Over it, the keys reach what is on screen.
            let layout = design::tokens(cx).layout;
            if docked {
                let message = window.find_by_label("Message Sovra");
                assert_eq!(message.focused(), Some(true), "{where_}");
                let chat = window.find("sovra-chat-main").bounds();
                let least = layout.content_min_width.to_pixels(window.rem_size());
                assert!(chat.size.width >= least - px(1.), "{where_}: {chat:?}");
            } else {
                assert!(!there(window, "sovra-chat-main"), "{where_}");
            }
        });
        // The draft is there and has no step: it is still the plan.
        build.draft(cx);
        build.desk.with(cx, |window, _| {
            assert!(
                there(window, ("workflow-build-plan-line", 0usize)),
                "{where_}"
            );
        });
        for (at, edit) in steps().into_iter().enumerate() {
            build.helper(cx, edit);
            let where_ = format!("{where_}, step {}", at + 1);
            build.desk.with(cx, |window, cx| {
                calm(window, docked, true, &where_);
                assert!(!there(window, "workflow-build-plan"), "{where_}");
                let so_far = if at == 0 {
                    "1 step so far.".to_owned()
                } else {
                    format!("{} steps so far.", at + 1)
                };
                assert_eq!(
                    label(window, "workflow-status"),
                    format!("Sovra's helper is building it. {so_far}"),
                    "{where_}"
                );
                newest_is_seen(window, cx, &where_);
            });
        }
        // Over: one line, and the way to what it is about.
        build.ends(cx, BuildReply::Ended);
        build.desk.with(cx, |window, _| {
            assert_eq!(
                label(window, "workflow-status"),
                "1 thing to fill in",
                "{where_}"
            );
            assert_eq!(
                label(window, "workflow-status-go"),
                "Show me what is left to do",
                "{where_}"
            );
            assert!(there(window, "workflow-board"), "{where_}");
            assert_eq!(
                label(window, "workflow-run"),
                "Run this workflow now",
                "{where_}"
            );
            // The person watched it being made: what the helper changed last is
            // no news to them.
            assert!(!there(window, "workflow-happened"), "{where_}");
            for missing in [
                "workflow-build-stop",
                "workflow-build-plan",
                "workflow-first-says",
                "workflow-on",
            ] {
                assert!(!there(window, missing), "{missing} at {where_}");
            }
        });
        // It leads to the card that asks, which is open with its field.
        build.desk.with(cx, |window, cx| {
            window.click("workflow-status-go", cx);
            frames(window, cx);
        });
        build.desk.with(cx, |window, cx| {
            frames(window, cx);
            assert!(there(window, "workflow-step-editor"), "{where_}");
            assert_eq!(
                window.find("workflow-card-list").expanded(),
                Some(true),
                "{where_}"
            );
        });
        build.close(cx);
    }
}

/// What the person sees in the chat a pane beside it or over it belongs to.
fn card_says(build: &Build, cx: &mut TestAppContext) -> String {
    build.desk.with(cx, |window, cx| {
        reveal(window, whole("workflow-plan-standing"), cx);
        label(window, whole("workflow-plan-standing"))
    })
}

fn opened(sent: &[Command]) -> usize {
    sent.iter()
        .filter(|command| {
            matches!(command, Command::WorkflowDesk(DeskCommand::Open { id }) if *id == WorkflowId::from("w1"))
        })
        .count()
}

#[gpui_kit::test]
fn a_pane_the_person_puts_away_stays_away_until_the_card_shows_it_again(cx: &mut TestAppContext) {
    for size in [(1600., 1000., 100), (640., 420., 100), (640., 420., 200)] {
        let where_ = format!("{size:?}");
        let mut build = Build::approved(cx, size, ThemeMode::Dark);
        build
            .desk
            .with(cx, |window, cx| window.click("workflow-close", cx));
        build.desk.with(cx, |window, _| {
            assert!(!there(window, "workflow-pane"), "{where_}");
            assert_eq!(
                window.find_by_label("Message Sovra").focused(),
                Some(true),
                "{where_}"
            );
        });
        let _ = build.desk.sent();
        // Neither the draft nor a step brings it back.
        build.draft(cx);
        let mut steps = steps().into_iter();
        build.helper(cx, steps.next().unwrap());
        assert_eq!(opened(&build.desk.sent()), 0, "{where_}");
        assert_eq!(card_says(&build, cx), BUILDING, "{where_}");
        build.desk.with(cx, |window, cx| {
            assert!(!there(window, "workflow-pane"), "{where_}");
            assert!(!there(window, whole("workflow-plan-open")), "{where_}");
            reveal(window, whole("workflow-plan-watch"), cx);
            assert_eq!(
                label(window, whole("workflow-plan-watch")),
                "Show it being built",
                "{where_}"
            );
            window.click(whole("workflow-plan-watch"), cx);
        });
        assert_eq!(opened(&build.desk.sent()), 1, "{where_}");
        let view = build.model.opened();
        build.says(cx, view);
        build.desk.with(cx, |window, _| {
            assert_eq!(
                label(window, "workflow-status"),
                "Sovra's helper is building it. 1 step so far.",
                "{where_}"
            );
        });
        // Put away again, it is away when the helper is done, and the card says
        // what was made.
        build
            .desk
            .with(cx, |window, cx| window.click("workflow-close", cx));
        build.helper(cx, steps.next().unwrap());
        build.ends(cx, BuildReply::Ended);
        build.desk.with(cx, |window, _| {
            assert!(!there(window, "workflow-pane"), "{where_}");
        });
        build.close(cx);
    }
}

#[gpui_kit::test]
fn escape_leads_back_to_the_chat_only_where_the_pane_covers_it(cx: &mut TestAppContext) {
    for (size, leads_back) in [((640., 420., 100), true), ((1600., 1000., 100), false)] {
        let mut build = Build::approved(cx, size, ThemeMode::Light);
        build.draft(cx);
        for edit in steps() {
            build.helper(cx, edit);
        }
        build.desk.with(cx, |window, cx| window.press("escape", cx));
        build.desk.with(cx, |window, _| {
            assert_eq!(!there(window, "workflow-pane"), leads_back, "{size:?}");
        });
        build.close(cx);
    }
}

#[gpui_kit::test]
fn another_chat_and_another_page_are_left_alone_and_it_is_there_on_coming_back(
    cx: &mut TestAppContext,
) {
    for size in [(1600., 1000., 100), (640., 420., 200)] {
        let where_ = format!("{size:?}");
        let mut build = Build::approved(cx, size, ThemeMode::Light);
        let shell = build.desk.shell.clone();
        build.desk.with(cx, |window, cx| {
            shell.update(cx, |shell, cx| shell.start_new_chat(window, cx));
        });
        let there_now = build.desk.session(cx);
        assert_ne!(there_now, build.chat, "{where_}");
        let _ = build.desk.sent();
        build.draft(cx);
        for edit in steps() {
            build.helper(cx, edit);
        }
        assert_eq!(build.desk.session(cx), there_now, "{where_}");
        build.desk.with(cx, |window, _| {
            assert!(!there(window, "workflow-pane"), "{where_}");
        });
        assert_eq!(
            opened(&build.desk.sent()),
            0,
            "{where_}: nobody looks at it"
        );
        cx.update(|cx| shell.update(cx, |shell, cx| shell.select_tab(NavTab::Workflows, cx)));
        build.desk.with(cx, |window, _| {
            assert!(!there(window, "workflow-pane"), "{where_}");
        });
        let chat = build.chat.clone();
        cx.update(|cx| {
            shell.update(cx, |shell, cx| {
                shell.select_tab(NavTab::Chat, cx);
                shell.select_thread(&chat, cx);
            });
        });
        build.desk.with(cx, |_, _| ());
        assert_eq!(opened(&build.desk.sent()), 1, "{where_}");
        let view = build.model.opened();
        build.says(cx, view);
        build.desk.with(cx, |window, cx| {
            frames(window, cx);
            calm(window, docks(size), true, &where_);
            assert_eq!(
                label(window, "workflow-status"),
                "Sovra's helper is building it. 6 steps so far.",
                "{where_}"
            );
            // The end is what is shown, as if the person had been here.
            let board = window.find("workflow-board").bounds();
            let cards = cards(window);
            let (last, _, place) = cards.last().unwrap();
            assert_eq!(*last, "end", "{where_}: {cards:?}");
            assert!(within(*place, board), "{where_}: {place:?} in {board:?}");
        });
        build.close(cx);
    }
}

#[gpui_kit::test]
fn stop_is_the_chats_own_stop_and_the_way_on_is_the_cards(cx: &mut TestAppContext) {
    const STOPPED: &str = "Building stopped. What was made is kept.";
    for size in [(1600., 1000., 100), (640., 420., 100), (640., 420., 200)] {
        let where_ = format!("{size:?}");
        // Before there is a workflow.
        let mut build = Build::approved(cx, size, ThemeMode::Dark);
        let _ = build.desk.sent();
        build
            .desk
            .with(cx, |window, cx| window.click("workflow-build-stop", cx));
        let chat = build.chat.clone();
        assert!(
            build.desk.sent().iter().any(|command| matches!(
                command,
                Command::InterruptSession { session_id } if *session_id == chat
            )),
            "{where_}"
        );
        build.desk.with(cx, |window, _| {
            calm(window, docks(size), false, &where_);
            assert_eq!(
                label(window, "workflow-status"),
                "You pressed Build it, but the workflow has not been made yet.",
                "{where_}"
            );
            assert!(there(window, "workflow-build-plan"), "{where_}");
        });
        build
            .desk
            .with(cx, |window, cx| window.click("workflow-carry-on", cx));
        assert_eq!(prompts(build.desk.sent()), [BUILD_IT], "{where_}");
        build.desk.with(cx, |window, _| {
            calm(window, docks(size), true, &where_);
            assert!(!there(window, "workflow-carry-on"), "{where_}");
        });
        // With some steps made.
        build.draft(cx);
        for edit in steps().into_iter().take(2) {
            build.helper(cx, edit);
        }
        build
            .desk
            .with(cx, |window, cx| window.click("workflow-build-stop", cx));
        let _ = build.desk.sent();
        build.ends(cx, BuildReply::BrokeOff);
        build.desk.with(cx, |window, _| {
            assert_eq!(label(window, "workflow-first-says"), STOPPED, "{where_}");
            assert!(there(window, "workflow-board"), "{where_}");
        });
        build
            .desk
            .with(cx, |window, cx| window.click("workflow-carry-on", cx));
        assert_eq!(prompts(build.desk.sent()), [BUILD_IT], "{where_}");
        build.stands(cx, BuildReply::Going);
        build.desk.with(cx, |window, _| {
            calm(window, docks(size), true, &where_);
            assert_eq!(
                label(window, "workflow-status"),
                "Sovra's helper is building it. 2 steps so far.",
                "{where_}"
            );
        });
        build.close(cx);
    }
}

/// Seen live: the helper gave up after refused changes and said it was done. The
/// pane offered to try the one step there was.
#[gpui_kit::test]
fn a_build_that_ended_far_from_its_plan_offers_to_go_on(cx: &mut TestAppContext) {
    for size in [(1600., 1000., 100), (640., 420., 100)] {
        let where_ = format!("{size:?}");
        let mut build = Build::approved(cx, size, ThemeMode::Dark);
        build.draft(cx);
        let mut steps = steps().into_iter();
        build.helper(cx, steps.next().unwrap());
        build.ends(cx, BuildReply::Ended);
        build.desk.with(cx, |window, _| {
            assert_eq!(
                label(window, "workflow-first-says"),
                "It may not be finished. The plan has 3 lines and this has 1 step so far.",
                "{where_}"
            );
            // What there is can be read all the same, and what it lacks is said.
            assert!(there(window, "workflow-board"), "{where_}");
            assert_eq!(
                label(window, "workflow-status"),
                "1 thing to fill in",
                "{where_}"
            );
        });
        let _ = build.desk.sent();
        build
            .desk
            .with(cx, |window, cx| window.click("workflow-carry-on", cx));
        assert_eq!(prompts(build.desk.sent()), [BUILD_IT], "{where_}");
        // With as much as the plan says, nothing speaks of it any more.
        build.stands(cx, BuildReply::Going);
        build.helper(cx, steps.next().unwrap());
        build.ends(cx, BuildReply::Ended);
        build.desk.with(cx, |window, _| {
            assert!(!there(window, "workflow-carry-on"), "{where_}");
            assert!(!there(window, "workflow-first-says"), "{where_}");
        });
        build.close(cx);
    }
}

/// A short workflow may be all there is to do. **Carry on** is then not the only
/// way out of the sentence that it may not be finished.
#[gpui_kit::test]
fn a_short_workflow_that_lacks_nothing_can_be_run(cx: &mut TestAppContext) {
    let mut build = Build::approved(cx, (1600., 1000., 100), ThemeMode::Light);
    build.draft(cx);
    build.helper(cx, add(0, notify("end")));
    build.ends(cx, BuildReply::Ended);
    let _ = build.desk.sent();
    build.desk.with(cx, |window, cx| {
        assert!(there(window, "workflow-carry-on"));
        window.click("workflow-run", cx);
    });
    assert!(
        build
            .desk
            .sent()
            .iter()
            .any(|command| matches!(command, Command::Workflow(WorkflowCommand::RunNow { .. }))),
        "the run is asked for"
    );
    build.close(cx);
}

/// A person asked for it in their own words, so the chat has no card with a plan: the pane
/// opens all the same, fills in by a card at a time, and settles by itself.
#[gpui_kit::test]
fn a_workflow_asked_for_without_a_plan_is_watched_and_settles_by_itself(cx: &mut TestAppContext) {
    for (size, reply) in [
        ((1600., 1000., 100), BuildReply::Ended),
        ((640., 420., 100), BuildReply::Ended),
        ((1600., 1000., 100), BuildReply::BrokeOff),
        ((640., 420., 200), BuildReply::BrokeOff),
    ] {
        let where_ = format!("{size:?} {reply:?}");
        let desk = desk(cx, size, ThemeMode::Dark);
        let chat = desk.session(cx);
        let mut model = Model::new("w1", "Count my invoices", &[]);
        model.tried = false;
        let mut build = Build {
            desk,
            model,
            chat,
            plan: PlanId::new("no-card-has-this"),
        };
        assert!(
            !build
                .desk
                .with(cx, |window, _| there(window, "workflow-pane")),
            "{where_}"
        );
        build.draft(cx);
        build.desk.with(cx, |window, _| {
            assert!(window.find("workflow-pane").visible(), "{where_}");
            assert!(there(window, "workflow-build-plan"), "{where_}");
            assert!(
                !there(window, ("workflow-build-plan-line", 0usize)),
                "{where_}: there is no plan to show"
            );
            assert_eq!(
                label(window, "workflow-status"),
                "Sovra's helper is building it.",
                "{where_}"
            );
        });
        for (at, edit) in steps().into_iter().enumerate() {
            build.helper(cx, edit);
            let where_ = format!("{where_}, step {}", at + 1);
            build.desk.with(cx, |window, cx| {
                calm(window, docks(size), true, &where_);
                newest_is_seen(window, cx, &where_);
            });
        }
        build.ends(cx, reply);
        build.desk.with(cx, |window, _| {
            assert!(!there(window, "workflow-build-stop"), "{where_}");
            assert_eq!(
                label(window, "workflow-status"),
                "1 thing to fill in",
                "{where_}"
            );
            assert_eq!(
                label(window, "workflow-run"),
                "Run this workflow now",
                "{where_}"
            );
            // There is no plan it could be sent on with. The chat is the way on.
            assert!(!there(window, "workflow-carry-on"), "{where_}");
            match reply {
                BuildReply::BrokeOff => assert_eq!(
                    label(window, "workflow-first-says"),
                    "Building stopped. What was made is kept. To go on, tell Sovra's helper in \
                     the chat what is missing. One thing is left for you to choose.",
                    "{where_}"
                ),
                BuildReply::Ended | BuildReply::Going => {
                    assert!(!there(window, "workflow-first-says"), "{where_}");
                }
            }
        });
        build.close(cx);
    }
}

/// Seen live: the page said "Ready to try" of a workflow in the middle of being
/// built.
#[gpui_kit::test]
fn the_list_says_that_a_workflow_is_being_built(cx: &mut TestAppContext) {
    let mut build = Build::approved(cx, (1280., 820., 100), ThemeMode::Light);
    build.draft(cx);
    build.helper(cx, add(0, wait("pause")));
    build.helper(cx, add(1, notify("end")));
    let shell = build.desk.shell.clone();
    cx.update(|cx| shell.update(cx, |shell, cx| shell.select_tab(NavTab::Workflows, cx)));
    let listed = |build: &Build, cx: &mut TestAppContext| {
        build.desk.tell(
            cx,
            Event::WorkflowDesk(DeskEvent::Listed {
                workflows: vec![WorkflowRow::of(&build.model.view())],
            }),
        );
        build
            .desk
            .with(cx, |window, _| label(window, ("workflows-row", 0usize)))
    };
    let row = listed(&build, cx);
    assert!(row.contains("Sovra is building it"), "{row}");
    assert!(!row.contains("Ready"), "{row}");
    build.ends(cx, BuildReply::Ended);
    let row = listed(&build, cx);
    assert!(!row.contains("building"), "{row}");
}

#[gpui_kit::test]
fn a_helper_that_makes_nothing_is_said_and_can_be_sent_on(cx: &mut TestAppContext) {
    let build = Build::approved(cx, (640., 420., 100), ThemeMode::Light);
    build.writes(cx, "I am sorry, I cannot do that.");
    build.desk.tell(
        cx,
        Event::AgentCompleted {
            session_id: build.chat.clone(),
        },
    );
    build.desk.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-status"),
            "You pressed Build it, but the workflow has not been made yet."
        );
        assert!(window.find("workflow-carry-on").visible());
        assert_eq!(
            label(window, "workflow-chat-says"),
            "Sovra's helper: I am sorry, I cannot do that."
        );
    });
    build.close(cx);
}

#[gpui_kit::test]
fn a_pane_over_the_chat_says_what_the_helper_says_and_asks(cx: &mut TestAppContext) {
    for size in [
        (640., 420., 100),
        (800., 600., 100),
        (800., 600., 200),
        (640., 420., 200),
    ] {
        let where_ = format!("{size:?}");
        // With hardly room for one step, that is what is shown while more come.
        let tight = size.2 == 200;
        let mut build = Build::approved(cx, size, ThemeMode::Dark);
        build.draft(cx);
        for edit in steps() {
            build.helper(cx, edit);
        }
        build.writes(
            cx,
            "I have added the steps.\n\nWhich folder holds your invoices?",
        );
        build.desk.with(cx, |window, cx| {
            newest_is_seen(window, cx, &where_);
            assert_eq!(there(window, "workflow-chat-says"), !tight, "{where_}");
            if tight {
                return;
            }
            assert_eq!(
                label(window, "workflow-chat-says"),
                "Sovra's helper: Which folder holds your invoices?",
                "{where_}: it is still writing"
            );
            let foot = window.find("workflow-chat-says").bounds();
            assert!(within(foot, window.find("side-pane").bounds()), "{where_}");
        });
        build.ends(cx, BuildReply::Ended);
        build.desk.with(cx, |window, _| {
            assert_eq!(
                label(window, "workflow-chat-says"),
                "Sovra's helper: Which folder holds your invoices? Press Back to chat to answer",
                "{where_}"
            );
            let foot = window.find("workflow-chat-says").bounds();
            assert!(within(foot, window.find("side-pane").bounds()), "{where_}");
        });
        build.close(cx);
    }
    // Once it is done and asks nothing, the line under the name says what is
    // next, and the board has the room of the other one.
    for size in [(640., 420., 100), (800., 600., 100), (640., 420., 200)] {
        let where_ = format!("{size:?}");
        let mut build = Build::approved(cx, size, ThemeMode::Light);
        build.draft(cx);
        for edit in steps() {
            build.helper(cx, edit);
        }
        build.writes(cx, "I have added the steps. It is ready for you.");
        build.ends(cx, BuildReply::Ended);
        build.desk.with(cx, |window, _| {
            assert!(there(window, "workflow-status-go"), "{where_}");
            assert!(!there(window, "workflow-chat-says"), "{where_}");
        });
        build.close(cx);
    }
    // Beside the chat nothing says it twice.
    let build = Build::approved(cx, (1600., 1000., 100), ThemeMode::Dark);
    build.writes(cx, "Working on it.");
    build.desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-chat-says"));
    });
    build.close(cx);
}

#[gpui_kit::test]
fn after_twenty_seconds_without_a_step_it_says_that_this_can_take_a_while(cx: &mut TestAppContext) {
    for (on_this_computer, words) in [
        (true, "An AI on your own computer can take a few minutes."),
        (false, "This can take a minute."),
    ] {
        // The line has room for it from this height on.
        let mut build = Build::approved(cx, (1024., 768., 100), ThemeMode::Light);
        let kind = if on_this_computer {
            ProviderKind::Ollama
        } else {
            ProviderKind::OpenRouter
        };
        let model = ModelInfo {
            id: "one".into(),
            name: "one".into(),
            output_modalities: vec!["text".into()],
            ..ModelInfo::default()
        };
        build.desk.tell(
            cx,
            Event::Models(ModelEvent::Loaded {
                connections: vec![ModelConnection::new("mine", kind)],
                preferences: ModelPreferences {
                    active: Some(model.key("mine")),
                    ..ModelPreferences::default()
                },
            }),
        );
        let quiet = |build: &Build, cx: &mut TestAppContext, seconds: u64| {
            cx.executor().advance_clock(Duration::from_secs(seconds));
            cx.run_until_parked();
            build.desk.with(cx, |window, _| {
                label(window, "workflow-status").ends_with(words)
            })
        };
        assert!(!quiet(&build, cx, 18), "{words}");
        assert!(quiet(&build, cx, 3), "{words}");
        build.desk.with(cx, |window, _| {
            calm(window, docks((1024., 768., 100)), true, words);
        });
        // A step is news, and the time is counted anew.
        build.draft(cx);
        build.helper(cx, steps().remove(0));
        assert!(!quiet(&build, cx, 18), "{words}");
        assert!(quiet(&build, cx, 3), "{words}");
        build.close(cx);
    }
}

#[gpui_kit::test]
fn the_board_leaves_a_person_alone_who_looks_elsewhere(cx: &mut TestAppContext) {
    for size in [(1600., 420., 100), (640., 420., 100)] {
        let where_ = format!("{size:?}");
        let mut build = Build::approved(cx, size, ThemeMode::Dark);
        build.draft(cx);
        let mut steps = steps().into_iter();
        for edit in steps.by_ref().take(5) {
            build.helper(cx, edit);
        }
        build.desk.with(cx, |window, cx| {
            newest_is_seen(window, cx, &where_);
            assert!(!there(window, "workflow-newest"), "{where_}");
            // Up to the start of it.
            for _ in 0..12 {
                window.scroll(
                    "workflow-board",
                    ScrollDelta::Pixels(point(px(0.), px(200.))),
                    cx,
                );
                frames(window, cx);
            }
            assert!(there(window, "workflow-card-list"), "{where_}");
        });
        let first = |build: &Build, cx: &mut TestAppContext| {
            build
                .desk
                .with(cx, |window, _| window.find("workflow-card-list").bounds())
        };
        let before = first(&build, cx);
        build.helper(cx, steps.next().unwrap());
        assert_eq!(first(&build, cx), before, "{where_}: it moved");
        build
            .desk
            .with(cx, |window, cx| window.click("workflow-newest", cx));
        build.desk.with(cx, |window, cx| {
            newest_is_seen(window, cx, &where_);
            assert!(!there(window, "workflow-newest"), "{where_}");
        });
        build.close(cx);
    }
}

/// A card that is open while the helper works is being worked on: nothing takes it
/// out of sight, and what is changed in it is saved.
#[gpui_kit::test]
fn a_person_can_fill_in_a_card_while_the_helper_goes_on(cx: &mut TestAppContext) {
    for size in [(1600., 1000., 100), (640., 420., 100)] {
        let where_ = format!("{size:?}");
        let mut build = Build::approved(cx, size, ThemeMode::Light);
        build.draft(cx);
        let mut steps = steps().into_iter();
        build.helper(cx, steps.next().unwrap());
        build
            .desk
            .with(cx, |window, cx| window.click("workflow-card-list", cx));
        for edit in steps {
            build.helper(cx, edit);
        }
        build.desk.with(cx, |window, cx| {
            frames(window, cx);
            assert!(there(window, "workflow-step-editor"), "{where_}");
            let card = window.find("workflow-card-list");
            assert_eq!(card.expanded(), Some(true), "{where_}");
            assert!(
                card.bounds()
                    .intersects(&window.find("workflow-board").bounds()),
                "{where_}: it went out of sight"
            );
        });
        build.close(cx);
    }
}

#[gpui_kit::test]
fn another_window_or_text_size_in_the_middle_of_it_loses_nothing(cx: &mut TestAppContext) {
    let mut build = Build::approved(cx, (2560., 1440., 100), ThemeMode::Light);
    build.draft(cx);
    for edit in steps().into_iter().take(4) {
        build.helper(cx, edit);
    }
    for (width, height, scale) in [
        (640., 420., 100),
        (1280., 820., 100),
        (640., 420., 200),
        (5370., 1510., 100),
        (1024., 768., 200),
        (2560., 1440., 100),
    ] {
        let where_ = format!("{width}x{height} at {scale}");
        cx.update(|cx| {
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
        });
        cx.simulate_window_resize(build.desk.window.into(), size(px(width), px(height)));
        cx.run_until_parked();
        build.desk.with(cx, |window, cx| {
            calm(window, docks((width, height, scale)), true, &where_);
            newest_is_seen(window, cx, &where_);
        });
    }
    build.close(cx);
}
