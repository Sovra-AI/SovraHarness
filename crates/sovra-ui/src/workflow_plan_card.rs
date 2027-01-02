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
//!
//! The pane that shows the building asks this file where the plan stands
//! ([`face_of`], [`falls_short`], [`can_carry_on`]), so that the card and the pane say the same.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, FocusHandle, Focusable as _,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window, div,
};
use sovra_core::workflow_builder::{
    ASK_AGAIN, AssumptionAnswer, BUILD_IT, CHANGE_THE_PLAN, FallsShort, Needs, PlanCard,
    PlanCommand, PlanFace, PlanId, PlanStanding, within_bounds, without_it,
};
use sovra_core::workflow_desk::WorkflowRow;
use sovra_core::{AgUiWidget, Command, Pressed, WorkspaceState};

use crate::RuntimeClient;
use crate::design::{self, FitsPane as _, SovraStyled as _, TextRole};
use crate::shell::Shell;
use crate::workflow_needs;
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
        }
    }

    fn answer(&self, at: usize) -> &AssumptionAnswer {
        self.answers.get(at).unwrap_or(&AssumptionAnswer::AsItWas)
    }

    /// The assumptions of `card` that stand, as the person has them now.
    fn standing<'a>(&'a self, card: &'a PlanCard) -> Vec<&'a str> {
        card.assumptions
            .iter()
            .enumerate()
            .filter_map(|(at, was)| match self.answer(at) {
                AssumptionAnswer::AsItWas => Some(was.as_str()),
                AssumptionAnswer::Changed { to } => Some(to.as_str()),
                AssumptionAnswer::TakenOut => None,
            })
            .collect()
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

    /// **Carry on**, here and in the pane beside the chat.
    pub(crate) fn carry_on_building(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The plan is Sovra's own helper's to build.
        self.state.set_room(sovra_core::teams::TeamRoom::ordinary());
        self.send_prompt_text(BUILD_IT, window, cx);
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
        let edits = self.plan_edits(card, cx);
        let message = edits.message_for_a_change(&typed);
        let rewritten = edits.answers.iter().filter_map(|answer| match answer {
            AssumptionAnswer::Changed { to } => Some(to.clone()),
            AssumptionAnswer::AsItWas | AssumptionAnswer::TakenOut => None,
        });
        let rewritten: Vec<String> = rewritten.collect();
        self.put_in_message_box(&typed, &message, window, cx);
        // What the person rewrote can still hold the group's words that stood there.
        if self.state.from_group_at(place.message).is_some() {
            self.put_not_typed(rewritten);
        }
    }

    /// **Leave it out**: asks for the plan again without `app`, with what the person
    /// already did on this card. What they are writing in the message box stays there.
    pub(crate) fn plan_without(
        &mut self,
        card: &Rc<PlanCard>,
        app: &str,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.keep_assumption(card, place, window, cx) {
            return;
        }
        let asked = without_it(app);
        let message = self.plan_edits(card, cx).message_for_a_change(&asked);
        // The AI wrote part of it, whatever the person changed on the card.
        let of = Pressed::Of(self.state.from_group_at(place.message));
        self.send_words_of(of, &message, window, cx);
        self.return_to_message_box(window, cx);
    }

    /// The keyboard stays with the card whose button is about to go.
    pub(crate) fn keep_plan_in_focus(
        &mut self,
        card: &Rc<PlanCard>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.plan_edits(card, cx).focus.focus(window, cx);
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

/// Whether the chat on screen has an answer on its way, or one to come.
pub(crate) fn working(state: &WorkspaceState) -> bool {
    state.is_generating || !state.queued_prompts.is_empty()
}

/// What `card`, in the chat on screen, says now.
pub(crate) fn face_of(state: &WorkspaceState, card: &PlanCard) -> PlanFace {
    state.workflow_plans.face(card, working(state))
}

/// The card of `plan` in the chat on screen.
pub(crate) fn card_of<'a>(state: &'a WorkspaceState, plan: &PlanId) -> Option<&'a PlanCard> {
    state
        .messages
        .iter()
        .rev()
        .flat_map(|message| &message.widgets)
        .find_map(|widget| match widget {
            AgUiWidget::WorkflowPlan(card) if card.plan == *plan => Some(card),
            _ => None,
        })
}

/// Whether the helper can be sent on. What was made can be gone on with only
/// while it is there.
pub(crate) fn can_carry_on(card: &PlanCard, face: &PlanFace, state: &WorkspaceState) -> bool {
    let made = face.workflow().filter(|_| !gone(face, state));
    let steps = made
        .and_then(|made| state.workflow_desk.row(made))
        .and_then(|row| row.steps);
    let short = falls_short(card, face, state).is_some_and(FallsShort::can_carry_on);
    (face.can_carry_on(steps) || short) && (made.is_some() || face.workflow().is_none())
}

/// Whether what the helper made has clearly less in it than `card` says.
pub(crate) fn falls_short(
    card: &PlanCard,
    face: &PlanFace,
    state: &WorkspaceState,
) -> Option<FallsShort> {
    FallsShort::of(face, card.lines.len(), made_row(face, state))
}

/// The workflow this plan made, as the list has it.
fn made_row<'a>(face: &PlanFace, state: &'a WorkspaceState) -> Option<&'a WorkflowRow> {
    state.workflow_desk.row(face.workflow()?)
}

/// The card as the chat draws it.
pub(crate) fn render(
    card: &PlanCard,
    place: Place,
    shell: &Shell,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let Shell { state, chat, .. } = shell;
    let t = design::tokens(cx);
    let face = face_of(state, card);
    let card = Rc::new(card.clone());
    let edits = chat.plan_edits.get(&card.plan);
    let waiting = face == PlanFace::Waiting;
    // The card that asks: flat, with the edge of something that waits for the
    // person while the plan does, and a quiet edge once it has its answer.
    let edge = if waiting {
        design::Standing::Needs
    } else {
        design::Standing::Idle
    };
    let mut body = design::ask_card(("workflow-plan", place.widget), edge, cx)
        .max_w(t.layout.card_max_width)
        .role(Role::Group)
        .aria_label("The plan for a workflow")
        .child(
            parts::heading(
                ("workflow-plan-title", place.widget),
                "Here is the plan",
                cx,
            )
            .sovra_text(TextRole::Small, cx)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(edge.tone(cx).ink),
        )
        .child(
            v_flex()
                .id(("workflow-plan-lines", place.widget))
                .test_support()
                .role(Role::List)
                .aria_label("What it will do")
                .w_full()
                .min_w_0()
                .children(card.lines.iter().enumerate().map(|(at, line)| {
                    let last = at + 1 == card.lines.len();
                    planned(id("line", place, at), at + 1, line, last, cx)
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
                .p(t.cockpit.inset)
                .rounded(t.cockpit.row_radius)
                .bg(t.board.canvas)
                .child(parts::heading(
                    ("workflow-plan-assumed-title", place.widget),
                    "What I assumed",
                    cx,
                ))
                .children(rows),
        );
    }
    // What it needs of the person's apps, as they are now. A plan that has its answer
    // needs nothing more.
    let needs = if waiting {
        let standing = edits.map_or_else(
            || card.assumptions.iter().map(String::as_str).collect(),
            |edits| edits.standing(&card),
        );
        chat.apps.needs_of(shell, &card, &standing, cx)
    } else {
        Needs::default()
    };
    if !needs.is_empty() {
        let at = workflow_needs::Place::Plan(place, Rc::clone(&card));
        body = body.child(workflow_needs::render(&needs, &at, shell, cx));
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
    let waits = needs.why_it_waits();
    if let Some(why) = waits.clone() {
        body = body.child(parts::words(
            ("workflow-plan-waits", place.widget),
            why,
            Role::Note,
            TextRole::Body,
            Tone::Plain,
            cx,
        ));
    }
    if let Some(actions) = actions(&card, &face, place, (state, edits, waits), cx) {
        body = body.child(actions);
    }
    body.child(standing(&card, &face, place, state, cx))
        .into_any_element()
}

/// One line of the plan with its number, joined to the one after it as the
/// cards of the workflow will be.
fn planned(name: ElementId, number: usize, line: &str, last: bool, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    let b = &t.board;
    let text = parts::shown(within_bounds(line));
    h_flex()
        .w_full()
        .min_w_0()
        .items_stretch()
        .gap(t.space.small)
        .child(
            v_flex()
                .flex_shrink_0()
                .items_center()
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .size(b.tile_small)
                        .rounded_full()
                        .bg(b.hover)
                        .sovra_text(TextRole::Detail, cx)
                        .text_color(t.text_secondary)
                        .child(number.to_string()),
                )
                .when(!last, |rail| {
                    rail.child(div().flex_1().w(b.wire).min_h(t.space.small).bg(b.wire_ink))
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .pt(t.space.hair)
                .when(!last, |words| words.pb(t.space.medium))
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .text_color(cx.theme().foreground)
                .child(
                    design::paragraph(text.clone())
                        .id(name)
                        .test_support()
                        .role(Role::ListItem)
                        .aria_label(format!("{number}. {text}")),
                ),
        )
        .into_any_element()
}

/// Under the plan, in Sovra's own words: what pressing does, or what became of
/// it. An icon goes with each, and the words say it by themselves.
fn standing(
    card: &PlanCard,
    face: &PlanFace,
    place: Place,
    state: &WorkspaceState,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let short = falls_short(card, face, state);
    let icon = match face {
        PlanFace::Built { .. } if short.is_some() => IconName::TriangleAlert,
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
        let made = made_row(face, state);
        match short.zip(made) {
            Some((short, made)) => short.said_of(made),
            None => face.said_of(made),
        }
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
            TextRole::Detail,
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
    (state, edits, waits): (&WorkspaceState, Option<&PlanEdits>, Option<String>),
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let t = design::tokens(cx);
    let row = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.small);
    if *face == PlanFace::Waiting {
        if edits.is_some_and(|edits| edits.pressed) {
            return None;
        }
        let (build, change, not_now) = (Rc::clone(card), Rc::clone(card), Rc::clone(card));
        let row = row
            .child(
                design::primary_button(("workflow-plan-build", place.widget), "Build it", cx)
                    .map(|button| design::resting(button, waits.is_some(), cx))
                    .when_some(waits, |button, why| {
                        button.accessibility_label(format!("Build it. {why}"))
                    })
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.build_plan(&build, place, window, cx);
                    }))
                    .map(design::in_sight),
            )
            .child(
                design::button(
                    ("workflow-plan-change-plan", place.widget),
                    "Change the plan",
                    cx,
                )
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.change_plan(&change, place, window, cx);
                }))
                .map(design::in_sight),
            )
            .child(
                design::quiet_button(
                    ("workflow-plan-not-now", place.widget),
                    None,
                    "Not now",
                    None,
                    cx,
                )
                .mx_0()
                .on_click(cx.listener(move |shell, _, window, cx| {
                    let command = PlanCommand::NotNow {
                        session_id: shell.state.session_id.clone(),
                        plan: not_now.plan.clone(),
                    };
                    shell.answer_plan(&not_now, command, place, window, cx);
                }))
                .map(design::in_sight),
            );
        return Some(row.into_any_element());
    }
    let made = face.workflow().filter(|_| !gone(face, state));
    if let PlanFace::Building { workflow } = face {
        // Beside this chat, and with the plan as long as there is no step.
        let (plan, workflow) = (card.plan.clone(), workflow.clone());
        return Some(
            row.child(
                design::button(
                    ("workflow-plan-watch", place.widget),
                    "Show it being built",
                    cx,
                )
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.show_build(&plan, workflow.as_ref(), cx);
                }))
                .map(design::in_sight),
            )
            .into_any_element(),
        );
    }
    let carry_on = can_carry_on(card, face, state);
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
                        shell.carry_on_building(window, cx);
                        shell.return_to_message_box(window, cx);
                    }))
                    .map(design::in_sight),
            )
        })
        .when_some(made.cloned(), |row, workflow| {
            let open = ("workflow-plan-open", place.widget);
            row.child(
                if carry_on {
                    design::button(open, "Open the workflow", cx)
                } else {
                    design::primary_button(open, "Open the workflow", cx)
                }
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.open_workflow(workflow.clone(), cx);
                }))
                .map(design::in_sight),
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
                }))
                .map(design::in_sight),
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
        return rewriting(card, at, place, &typing.input, cx);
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
    let mut buttons = h_flex()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.large);
    if taken_out {
        let back = Rc::clone(card);
        buttons = buttons.child(
            design::text_button(id("put-back", place, at), "Put it back", cx)
                .accessibility_label(format!("Put back assumption {number}"))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    let answer = (at, AssumptionAnswer::AsItWas);
                    shell.answer_assumption(&back, answer, place, window, cx);
                }))
                .map(design::in_sight),
        );
    } else {
        let (rewrite, out) = (Rc::clone(card), Rc::clone(card));
        buttons = buttons
            .child(
                design::text_button(id("change", place, at), "Change", cx)
                    .accessibility_label(format!("Change assumption {number}"))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.rewrite_assumption(&rewrite, at, place, window, cx);
                    }))
                    .map(design::in_sight),
            )
            .child(
                design::text_button(id("take-out", place, at), "Take out", cx)
                    .accessibility_label(format!("Take out assumption {number}"))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        let answer = (at, AssumptionAnswer::TakenOut);
                        shell.answer_assumption(&out, answer, place, window, cx);
                    }))
                    .map(design::in_sight),
            );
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
    input: &Entity<InputState>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let number = at + 1;
    let (escape, keep, leave) = (Rc::clone(card), Rc::clone(card), Rc::clone(card));
    v_flex()
        .id(id("rewriting", place, at))
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .capture_action(cx.listener(move |shell, _: &Escape, window, cx| {
            shell.leave_assumption(&escape, place, window, cx);
        }))
        .child(
            div()
                .w_full()
                .min_w_0()
                .text_color(cx.theme().foreground)
                .child(
                    // The same field as an answer in own words: the canvas
                    // ground inside its edge, at least 36 high.
                    Input::new(input)
                        .id(id("box", place, at))
                        .aria_label(format!("Assumption {number}"))
                        .min_h(t.layout.control_height)
                        .bg(t.board.canvas)
                        .rounded(t.cockpit.line_radius),
                ),
        )
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .child(
                    design::button(id("keep", place, at), "Save", cx)
                        .accessibility_label(format!("Save assumption {number}"))
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.keep_assumption(&keep, place, window, cx);
                        }))
                        .map(design::in_sight),
                )
                .child(
                    design::quiet_button(id("leave", place, at), None, "Cancel", None, cx)
                        .mx_0()
                        .accessibility_label(format!("Leave assumption {number} as it was"))
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.leave_assumption(&leave, place, window, cx);
                        }))
                        .map(design::in_sight),
                ),
        )
        .into_any_element()
}
