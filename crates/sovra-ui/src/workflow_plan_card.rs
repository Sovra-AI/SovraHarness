//! The plan for a new workflow, on a card in the chat: what it will do, what
//! was assumed, and **Build it**, **Change the plan** and **Not now**.
//!
//! What a card says and offers is [`PlanFace`], worked out from what this run
//! of Sovra knows of its plan, so a card that can no longer be answered has no
//! buttons for it. This file keeps only what the person is in the middle of:
//! the assumptions they changed or took out, and one being typed. They are
//! kept by the plan's own name, so they are still there after another chat.
//!
//! The lines and the assumptions were written by a model. They are drawn as
//! plain text through [`parts::words`], which marks what does not show, each in
//! a line of its own, and never inside a sentence or a button of Sovra's.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, button::ButtonVariants as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, Context, ElementId, Entity, FocusHandle,
    Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Role,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
    canvas, div,
};
use sovra_core::workflow_builder::{
    ASK_AGAIN, AssumptionAnswer, BUILD_IT, CHANGE_THE_PLAN, PlanCard, PlanCommand, PlanFace,
    PlanId, PlanStanding, within_bounds,
};
use sovra_core::{Command, WorkspaceState};

use crate::RuntimeClient;
use crate::chat_view::ChatPresentation;
use crate::design::{self, FitsPane as _, SovraStyled as _, Surface, TextRole};
use crate::shell::Shell;
use crate::workflow_panel::parts::{self, Tone};
use crate::workflow_panel::words;

const NOT_READY: &str = "Sovra is not ready yet. Try again shortly.";
/// Said once on a card that has something hidden in it.
const HIDDEN: &str = "This plan has hidden characters, marked where they are. Make sure you know \
     why before you press Build it.";

/// What the person has made of one plan so far.
pub(crate) struct PlanEdits {
    /// One answer for each assumption, in the plan's order.
    answers: Vec<AssumptionAnswer>,
    /// The assumption being rewritten.
    typing: Option<Typing>,
    /// Why what was typed cannot be kept, or why a press did nothing.
    problem: Option<String>,
    /// **Build it** or **Not now** was pressed and its answer is on its way.
    pressed: bool,
    /// What **Change the plan** last put in the message box from this card.
    started: String,
    /// Holds the keyboard for the card when the control that had it goes.
    focus: FocusHandle,
    /// One for each control the card can have: [`PER_ASSUMPTION`] for each
    /// assumption, then the answers.
    controls: Vec<Control>,
    /// The control that had the keyboard in the last frame.
    keyboard: Option<usize>,
}

/// The most controls an assumption shows at once: its box, Save and Cancel.
const PER_ASSUMPTION: usize = 3;
/// Build it, Change the plan and Not now.
const ANSWERS: usize = 3;

struct Control {
    /// Says whether the keyboard is in this control.
    focus: FocusHandle,
    /// Where it was last drawn.
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

struct Typing {
    at: usize,
    input: Entity<InputState>,
    _events: Subscription,
}

/// Where a card is: which widget, for its ids, and which message, for its
/// height in the conversation.
#[derive(Clone, Copy)]
pub(crate) struct Place {
    pub(crate) widget: usize,
    pub(crate) message: usize,
}

impl PlanEdits {
    pub(crate) fn new(card: &PlanCard, cx: &mut Context<Shell>) -> Self {
        Self {
            answers: vec![AssumptionAnswer::AsItWas; card.assumptions.len()],
            typing: None,
            problem: None,
            pressed: false,
            started: String::new(),
            focus: cx.focus_handle(),
            controls: std::iter::repeat_with(|| Control {
                focus: cx.focus_handle(),
                bounds: Rc::default(),
            })
            .take(card.assumptions.len() * PER_ASSUMPTION + ANSWERS)
            .collect(),
            keyboard: None,
        }
    }

    /// Where the control is that the keyboard has just come to, or `None` when
    /// it did not move to another. Read before each frame.
    pub(crate) fn keyboard_moved(&mut self, window: &Window, cx: &App) -> Option<Bounds<Pixels>> {
        let now = self
            .controls
            .iter()
            .position(|control| control.focus.contains_focused(window, cx));
        if now == self.keyboard {
            return None;
        }
        self.keyboard = now;
        Some(self.controls.get(now?)?.bounds.get())
    }

    fn answer(&self, at: usize) -> &AssumptionAnswer {
        self.answers.get(at).unwrap_or(&AssumptionAnswer::AsItWas)
    }

    /// A message that asks for another plan, started for the person to finish:
    /// what they already did on this card, so it is not lost with it, and then
    /// what they were writing. Pressed again, what the card put there before
    /// is replaced by how it stands now. What they took out is named by its
    /// number, because its words are a model's and this message is theirs.
    fn message_for_a_change(&mut self, typed: &str) -> String {
        let typed = typed.trim_start();
        let before = format!("{CHANGE_THE_PLAN}{}", self.started);
        let rest = typed
            .strip_prefix(before.trim_end())
            .or_else(|| typed.strip_prefix(CHANGE_THE_PLAN.trim_end()))
            .unwrap_or(typed)
            .trim_start();
        let done: Vec<String> = self
            .answers
            .iter()
            .enumerate()
            .filter_map(|(at, answer)| match answer {
                AssumptionAnswer::AsItWas => None,
                AssumptionAnswer::Changed { to } => Some(format!("{to}. ")),
                AssumptionAnswer::TakenOut => Some(format!("Leave out assumption {}. ", at + 1)),
            })
            // The person may have moved it into their own words.
            .filter(|said| !rest.contains(said.trim_end()))
            .collect();
        self.started = done.concat();
        format!("{CHANGE_THE_PLAN}{}{rest}", self.started)
    }
}

impl Shell {
    fn plan_edits(&mut self, card: &PlanCard, cx: &mut Context<Self>) -> &mut PlanEdits {
        self.chat
            .plan_edits
            .entry(card.plan.clone())
            .or_insert_with(|| PlanEdits::new(card, cx))
    }

    /// Something on the card changed: it is drawn again, at its new height.
    fn plan_card_changed(&self, place: Place, cx: &mut Context<Self>) {
        self.chat.remeasure_cards(place.message);
        self.refresh_transcript(cx);
    }

    /// Puts one assumption in a box to be rewritten, with the keyboard in it.
    fn rewrite_assumption(
        &mut self,
        card: &Rc<PlanCard>,
        at: usize,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // One at a time: what was being typed in another is kept first.
        if !self.keep_assumption(card, place, window, cx) {
            return;
        }
        let text = match self.plan_edits(card, cx).answer(at) {
            AssumptionAnswer::Changed { to } => to.clone(),
            AssumptionAnswer::AsItWas | AssumptionAnswer::TakenOut => {
                card.assumptions.get(at).cloned().unwrap_or_default()
            }
        };
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |input, cx| {
            let end = text.len();
            input.set_value(text, window, cx);
            input.set_selected_range(end..end, cx);
        });
        let events = {
            let card = Rc::clone(card);
            cx.subscribe_in(
                &input,
                window,
                move |shell, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        shell.keep_assumption(&card, place, window, cx);
                    }
                },
            )
        };
        input.read(cx).focus_handle(cx).focus(window, cx);
        self.plan_edits(card, cx).typing = Some(Typing {
            at,
            input,
            _events: events,
        });
        self.plan_card_changed(place, cx);
    }

    /// Keeps what is typed in the box, when there is one. `false` when it
    /// cannot be kept: the box stays, with the reason under it.
    fn keep_assumption(
        &mut self,
        card: &Rc<PlanCard>,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let edits = self.plan_edits(card, cx);
        edits.problem = None;
        let Some((at, input)) = edits
            .typing
            .as_ref()
            .map(|typing| (typing.at, typing.input.clone()))
        else {
            return true;
        };
        let typed = input.read(cx).value().to_string();
        let was = card.assumptions.get(at).map_or("", String::as_str);
        let kept = AssumptionAnswer::typed(was, &typed);
        let edits = self.plan_edits(card, cx);
        let done = match kept {
            Ok(answer) => {
                if let Some(slot) = edits.answers.get_mut(at) {
                    *slot = answer;
                }
                edits.typing = None;
                edits.focus.focus(window, cx);
                true
            }
            Err(why) => {
                edits.problem = Some(why);
                false
            }
        };
        self.plan_card_changed(place, cx);
        done
    }

    /// Cancel and Escape: the assumption stays as it was before typing.
    fn leave_assumption(
        &mut self,
        card: &Rc<PlanCard>,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let edits = self.plan_edits(card, cx);
        edits.typing = None;
        edits.problem = None;
        edits.focus.focus(window, cx);
        self.plan_card_changed(place, cx);
    }

    /// Take out, and Put it back.
    fn answer_assumption(
        &mut self,
        card: &Rc<PlanCard>,
        (at, answer): (usize, AssumptionAnswer),
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let edits = self.plan_edits(card, cx);
        if let Some(slot) = edits.answers.get_mut(at) {
            *slot = answer;
        }
        edits.focus.focus(window, cx);
        self.plan_card_changed(place, cx);
    }

    /// Sends the person's answer to the plan. The card waits for the runtime
    /// to say where the plan then stands, and is pressed once until it does.
    fn answer_plan(
        &mut self,
        card: &Rc<PlanCard>,
        command: PlanCommand,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sent = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::WorkflowPlan(command))
            .is_ok();
        let edits = self.plan_edits(card, cx);
        edits.pressed = sent;
        edits.problem = (!sent).then(|| NOT_READY.to_owned());
        if sent {
            // The buttons go with the answer; the message box is what is next.
            self.return_to_message_box(window, cx);
        }
        self.plan_card_changed(place, cx);
    }

    /// **Build it**. What is still in a box counts as written.
    fn build_plan(
        &mut self,
        card: &Rc<PlanCard>,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.keep_assumption(card, place, window, cx) {
            return;
        }
        let command = PlanCommand::Build {
            session_id: self.state.session_id.clone(),
            plan: card.plan.clone(),
            assumptions: self.plan_edits(card, cx).answers.clone(),
        };
        self.chat.follow_latest();
        self.answer_plan(card, command, place, window, cx);
    }

    /// **Change the plan**: a start in the message box for the person to
    /// finish. What they were writing there stays, after it. The plan waits
    /// until the helper shows a new one.
    fn change_plan(
        &mut self,
        card: &Rc<PlanCard>,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.keep_assumption(card, place, window, cx) {
            return;
        }
        let typed = self.composer_input.read(cx).value().to_string();
        let message = self.plan_edits(card, cx).message_for_a_change(&typed);
        self.put_in_message_box(&typed, &message, window, cx);
    }

    /// **Ask for it again**: the question goes in front of what the person was
    /// writing, once.
    fn ask_for_plan_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.composer_input.read(cx).value().to_string();
        let message = if typed.contains(ASK_AGAIN) {
            typed.clone()
        } else {
            format!("{ASK_AGAIN} {}", typed.trim_start())
                .trim_end()
                .to_owned()
        };
        self.put_in_message_box(&typed, &message, window, cx);
    }

    /// Puts `message` in the message box, where `typed` is, and gives the chat the
    /// keyboard.
    fn put_in_message_box(
        &mut self,
        typed: &str,
        message: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if message != typed {
            // It holds what was typed: nothing is lost, and nothing else asks.
            self.rewrite_words(message, window, cx);
        }
        self.return_to_message_box(window, cx);
    }

    /// The runtime said where a plan stands. One that is still waiting can be
    /// pressed again; for any other, what the person was in the middle of is
    /// over.
    pub(crate) fn plan_heard(&mut self, plan: &PlanId, standing: &PlanStanding) {
        if *standing == PlanStanding::Waiting {
            if let Some(edits) = self.chat.plan_edits.get_mut(plan) {
                edits.pressed = false;
            }
        } else {
            self.chat.plan_edits.remove(plan);
        }
    }
}

fn id(name: &str, place: Place, at: usize) -> ElementId {
    ElementId::Name(format!("workflow-plan-{name}-{}-{at}", place.widget).into())
}

/// A control of the card, which notes where it is drawn. A plan can be taller
/// than a small window, and Tab can land below its edge: the conversation then
/// scrolls to it (`ChatPresentation::follow_plan_keyboard`).
fn control(edits: Option<&PlanEdits>, slot: usize, content: impl IntoElement) -> AnyElement {
    let Some(control) = edits.and_then(|edits| edits.controls.get(slot)) else {
        return content.into_any_element();
    };
    let drawn = Rc::clone(&control.bounds);
    div()
        .track_focus(&control.focus)
        // Says where the keyboard is without being a stop of its own.
        .tab_stop(false)
        .relative()
        .min_w_0()
        .max_w_full()
        .child(content)
        .child(
            canvas(move |bounds, _, _| drawn.set(bounds), |_, (), _, _| {})
                .absolute()
                .inset_0(),
        )
        .into_any_element()
}

/// The card as the chat draws it.
pub(crate) fn render(
    card: &PlanCard,
    place: Place,
    state: &WorkspaceState,
    chat: &ChatPresentation,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let working = state.is_generating || !state.queued_prompts.is_empty();
    let face = state.workflow_plans.face(card, working);
    let card = Rc::new(card.clone());
    let edits = chat.plan_edits.get(&card.plan);
    let waiting = face == PlanFace::Waiting;
    let mut body = v_flex()
        .id(("workflow-plan", place.widget))
        .test_support()
        .role(Role::Group)
        .aria_label("The plan for a workflow")
        .w_full()
        .min_w_0()
        .max_w(t.layout.card_max_width)
        .gap(t.space.medium)
        .p(t.space.medium)
        .sovra_surface(Surface::Matte, cx)
        .child(parts::heading(
            ("workflow-plan-title", place.widget),
            "Here is the plan",
            cx,
        ))
        .child(
            v_flex()
                .id(("workflow-plan-lines", place.widget))
                .test_support()
                .role(Role::List)
                .aria_label("What it will do")
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .children(card.lines.iter().enumerate().map(|(at, line)| {
                    parts::words(
                        id("line", place, at),
                        format!("{}. {}", at + 1, within_bounds(line)),
                        Role::ListItem,
                        TextRole::Body,
                        Tone::Plain,
                        cx,
                    )
                })),
        );
    if let Some(edits) = edits {
        // The keyboard stays with the card when a button in it goes away.
        body = body.track_focus(&edits.focus).tab_stop(false);
    }
    if !card.assumptions.is_empty() {
        let rows: Vec<AnyElement> = (0..card.assumptions.len())
            .map(|at| {
                if waiting {
                    assumption(&card, at, place, edits, cx)
                } else {
                    assumed(&card, at, place, cx)
                }
            })
            .collect();
        body = body.child(
            v_flex()
                .id(("workflow-plan-assumed", place.widget))
                .test_support()
                .role(Role::Group)
                .aria_label("What I assumed")
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .child(parts::heading(
                    ("workflow-plan-assumed-title", place.widget),
                    "What I assumed",
                    cx,
                ))
                .children(rows),
        );
    }
    if card
        .lines
        .iter()
        .chain(&card.assumptions)
        .any(|text| words::has_hidden(text))
    {
        body = body.child(parts::words(
            ("workflow-plan-hidden", place.widget),
            HIDDEN,
            Role::Note,
            TextRole::Body,
            Tone::Plain,
            cx,
        ));
    }
    if let Some(problem) = edits.and_then(|edits| edits.problem.clone()) {
        body = body.child(parts::said(
            ("workflow-plan-problem", place.widget),
            problem,
            Role::Alert,
            Tone::Plain,
            cx,
        ));
    }
    if let Some(actions) = actions(&card, &face, place, state, edits, cx) {
        body = body.child(actions);
    }
    body.child(standing(&face, place, state, cx))
        .into_any_element()
}

/// Under the plan, in Sovra's own words: what pressing does, or what became of
/// it. An icon goes with each, and the words say it by themselves.
fn standing(
    face: &PlanFace,
    place: Place,
    state: &WorkspaceState,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let icon = match face {
        PlanFace::Waiting => IconName::Info,
        PlanFace::Building { .. } => IconName::LoaderCircle,
        PlanFace::Built { .. } => IconName::Check,
        PlanFace::NotMadeYet
        | PlanFace::StoppedShort { .. }
        | PlanFace::FromBefore
        | PlanFace::StoppedBefore
        | PlanFace::Forgotten => IconName::TriangleAlert,
        PlanFace::Declined | PlanFace::Replaced => IconName::Circle,
    };
    let said = if gone(face, state) {
        "You pressed Build it, and Sovra's helper made a workflow. It is no longer here.".to_owned()
    } else {
        face.said_of(
            face.workflow()
                .and_then(|made| state.workflow_desk.row(made)),
        )
    };
    h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .child(design::status_icon(icon, |icon| {
            icon.size(t.layout.icon_small)
                .flex_shrink_0()
                .text_color(t.text_secondary)
        }))
        .child(div().flex_1().min_w_0().child(parts::words(
            ("workflow-plan-standing", place.widget),
            said,
            if *face == PlanFace::Waiting {
                Role::Note
            } else {
                Role::Status
            },
            TextRole::Body,
            Tone::Quiet,
            cx,
        )))
        .into_any_element()
}

/// Whether the workflow this plan made is known to have been deleted since.
fn gone(face: &PlanFace, state: &WorkspaceState) -> bool {
    let desk = &state.workflow_desk;
    face.workflow()
        .is_some_and(|made| desk.loaded && desk.row(made).is_none())
}

/// What the card offers: the three answers, or the next step after one.
fn actions(
    card: &Rc<PlanCard>,
    face: &PlanFace,
    place: Place,
    state: &WorkspaceState,
    edits: Option<&PlanEdits>,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let t = design::tokens(cx);
    let row = h_flex().w_full().min_w_0().flex_wrap().gap(t.space.small);
    if *face == PlanFace::Waiting {
        if edits.is_some_and(|edits| edits.pressed) {
            return None;
        }
        let (build, change, not_now) = (Rc::clone(card), Rc::clone(card), Rc::clone(card));
        let first = card.assumptions.len() * PER_ASSUMPTION;
        let row = row
            .child(control(
                edits,
                first,
                design::primary_button(("workflow-plan-build", place.widget), "Build it", cx)
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.build_plan(&build, place, window, cx);
                    })),
            ))
            .child(control(
                edits,
                first + 1,
                design::button(
                    ("workflow-plan-change-plan", place.widget),
                    "Change the plan",
                    cx,
                )
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.change_plan(&change, place, window, cx);
                })),
            ))
            .child(control(
                edits,
                first + 2,
                design::button(("workflow-plan-not-now", place.widget), "Not now", cx)
                    .ghost()
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        let command = PlanCommand::NotNow {
                            session_id: shell.state.session_id.clone(),
                            plan: not_now.plan.clone(),
                        };
                        shell.answer_plan(&not_now, command, place, window, cx);
                    })),
            ));
        return Some(row.into_any_element());
    }
    let made = face.workflow().filter(|_| !gone(face, state));
    let steps = made
        .and_then(|made| state.workflow_desk.row(made))
        .and_then(|row| row.steps);
    // What was made can be gone on with only while it is there.
    let carry_on = face.can_carry_on(steps) && (made.is_some() || face.workflow().is_none());
    let again = face.can_ask_again();
    if !carry_on && made.is_none() && !again {
        return None;
    }
    let row = row
        // The approval stands, so all the helper needs is to be sent on.
        .when(carry_on, |row| {
            row.child(
                design::primary_button(("workflow-plan-carry-on", place.widget), "Carry on", cx)
                    .accessibility_label("Carry on building this workflow")
                    .on_click(cx.listener(|shell, _, window, cx| {
                        // The plan is Sovra's own helper's to build.
                        shell
                            .state
                            .set_room(sovra_core::teams::TeamRoom::ordinary());
                        shell.send_prompt_text(BUILD_IT, window, cx);
                        shell.return_to_message_box(window, cx);
                    })),
            )
        })
        .when_some(made.cloned(), |row, workflow| {
            row.child(
                design::button(
                    ("workflow-plan-open", place.widget),
                    "Open the workflow",
                    cx,
                )
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.open_workflow(workflow.clone(), cx);
                })),
            )
        })
        .when(again, |row| {
            row.child(
                design::button(
                    ("workflow-plan-again", place.widget),
                    "Ask for it again",
                    cx,
                )
                .on_click(cx.listener(|shell, _, window, cx| {
                    shell.ask_for_plan_again(window, cx);
                })),
            )
        });
    Some(row.into_any_element())
}

/// One assumption on a plan that has its answer: only its words.
fn assumed(card: &PlanCard, at: usize, place: Place, cx: &mut Context<Shell>) -> AnyElement {
    let text = card.assumptions.get(at).map_or("", String::as_str);
    parts::words(
        id("assumption", place, at),
        within_bounds(text),
        Role::Note,
        TextRole::Body,
        Tone::Plain,
        cx,
    )
    .into_any_element()
}

/// One assumption that can still be changed: its words with **Change** and
/// **Take out**, the box it is being rewritten in, or **Put it back** when it
/// was taken out. The buttons are named by its number, not by its words.
fn assumption(
    card: &Rc<PlanCard>,
    at: usize,
    place: Place,
    edits: Option<&PlanEdits>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let number = at + 1;
    let was = card.assumptions.get(at).map_or("", String::as_str);
    if let Some(typing) = edits
        .and_then(|edits| edits.typing.as_ref())
        .filter(|typing| typing.at == at)
    {
        return rewriting(card, at, place, edits, &typing.input, cx);
    }
    let answer = edits.map_or(&AssumptionAnswer::AsItWas, |edits| edits.answer(at));
    let (text, mark) = match answer {
        AssumptionAnswer::AsItWas => (was, None),
        AssumptionAnswer::Changed { to } => (to.as_str(), Some("Changed by you")),
        AssumptionAnswer::TakenOut => (was, Some("Taken out")),
    };
    let taken_out = *answer == AssumptionAnswer::TakenOut;
    let mut words = v_flex()
        .prefer_width(t.layout.card_min_width)
        .gap(t.space.hair)
        .items_start();
    if let Some(mark) = mark {
        words = words.child(parts::tag(
            id("assumption-mark", place, at),
            mark,
            !taken_out,
            cx,
        ));
    }
    let mut line = parts::words(
        id("assumption", place, at),
        within_bounds(text),
        Role::Note,
        TextRole::Body,
        if taken_out { Tone::Quiet } else { Tone::Plain },
        cx,
    );
    if taken_out {
        line = line.line_through();
    }
    let mut buttons = h_flex().min_w_0().flex_wrap().gap(t.space.compact);
    let first = at * PER_ASSUMPTION;
    if taken_out {
        let back = Rc::clone(card);
        buttons = buttons.child(control(
            edits,
            first,
            design::button(id("put-back", place, at), "Put it back", cx)
                .ghost()
                .accessibility_label(format!("Put back assumption {number}"))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    let answer = (at, AssumptionAnswer::AsItWas);
                    shell.answer_assumption(&back, answer, place, window, cx);
                })),
        ));
    } else {
        let (rewrite, out) = (Rc::clone(card), Rc::clone(card));
        buttons = buttons
            .child(control(
                edits,
                first,
                design::button(id("change", place, at), "Change", cx)
                    .ghost()
                    .accessibility_label(format!("Change assumption {number}"))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.rewrite_assumption(&rewrite, at, place, window, cx);
                    })),
            ))
            .child(control(
                edits,
                first + 1,
                design::button(id("take-out", place, at), "Take out", cx)
                    .ghost()
                    .accessibility_label(format!("Take out assumption {number}"))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        let answer = (at, AssumptionAnswer::TakenOut);
                        shell.answer_assumption(&out, answer, place, window, cx);
                    })),
            ));
    }
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.compact)
        .child(words.child(line))
        .child(buttons)
        .into_any_element()
}

/// The box one assumption is rewritten in. Enter keeps it, Escape leaves it as
/// it was.
fn rewriting(
    card: &Rc<PlanCard>,
    at: usize,
    place: Place,
    edits: Option<&PlanEdits>,
    input: &Entity<InputState>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let number = at + 1;
    let first = at * PER_ASSUMPTION;
    let (escape, keep, leave) = (Rc::clone(card), Rc::clone(card), Rc::clone(card));
    v_flex()
        .id(id("rewriting", place, at))
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .capture_action(cx.listener(move |shell, _: &Escape, window, cx| {
            shell.leave_assumption(&escape, place, window, cx);
        }))
        .child(control(
            edits,
            first,
            div()
                .w_full()
                .min_w_0()
                .text_color(cx.theme().foreground)
                .child(
                    Input::new(input)
                        .id(id("box", place, at))
                        .aria_label(format!("Assumption {number}")),
                ),
        ))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.compact)
                .child(control(
                    edits,
                    first + 1,
                    design::button(id("keep", place, at), "Save", cx)
                        .accessibility_label(format!("Save assumption {number}"))
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.keep_assumption(&keep, place, window, cx);
                        })),
                ))
                .child(control(
                    edits,
                    first + 2,
                    design::button(id("leave", place, at), "Cancel", cx)
                        .ghost()
                        .accessibility_label(format!("Leave assumption {number} as it was"))
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.leave_assumption(&leave, place, window, cx);
                        })),
                )),
        )
        .into_any_element()
}
