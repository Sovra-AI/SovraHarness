//! A workflow that Sovra's helper is making.
//!
//! The pane opens when the helper begins, before there is a workflow at all.
//! The board then fills in by a card at a time, in the same place and the same
//! look as it has after: a person can press a card and change it meanwhile.
//! What the line under the name says comes from
//! [`sovra_core::workflow_builder::watching`], and where the building stands
//! from the chat, so the two never disagree.

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, div,
};
use sovra_core::models::waiting::is_this_computer;
use sovra_core::workflow_builder::{
    BuildReply, BuildView, ChatNow, FirstThing, PlanCard, PlanFace, PlanId, PlanStanding,
    QUIET_AFTER_SECONDS, Watched, chat_now, first_look, watching, within_bounds,
};
use sovra_core::workflow_desk::{DeskCommand, DeskState, WorkflowView};
use sovra_core::workflows::{Definition, StepId, WorkflowId};
use sovra_core::{Command, LocalZone, WorkspaceState};

use super::{Keyboard, Sheet, WorkflowPane};
use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, Surface, TextRole, WidthClass};
use crate::shell::Shell;
use crate::side_pane::SidePane;
use crate::workflow_panel::parts::{self, Tone};
use crate::workflow_plan_card as plan_card;

/// How much room the pane has for what it says.
#[derive(Debug, Default)]
pub(super) struct Reading {
    /// The pane is low: it says the least that is enough.
    pub(super) low: bool,
    /// There is room for a sign and not for words on the buttons beside the name.
    pub(super) narrow: bool,
}

/// The build the pane shows, for the chat it sits beside.
pub(super) struct Watch {
    plan: PlanId,
    /// The workflow as it was before the last change to it.
    before: Option<Definition>,
    /// Nothing new came for [`QUIET_AFTER_SECONDS`].
    quiet: bool,
    /// Held so that the time goes on being counted.
    waits: Option<Task<()>>,
}

/// What the shell hands over with a build the pane is to show.
pub(crate) struct Shown<'a> {
    pub(crate) plan: &'a PlanId,
    /// The workflow it has come to.
    pub(crate) workflow: Option<WorkflowId>,
    /// The chat the pane sits beside.
    pub(crate) beside: &'a str,
    /// Whether asking the desk for the workflow could be sent at all.
    pub(crate) sent: bool,
}

impl WorkflowPane {
    // -----------------------------------------------------------------------
    // What the shell tells the pane
    // -----------------------------------------------------------------------

    /// Whether the pane shows the building of `plan`, with the workflow it has
    /// come to.
    pub(crate) fn watches(&self, plan: &PlanId, workflow: Option<&WorkflowId>) -> bool {
        self.watch.as_ref().is_some_and(|watch| watch.plan == *plan)
            && self.wanted.as_ref() == workflow
    }

    /// Shows a build beside its chat, from the approval on.
    pub(crate) fn watch(
        &mut self,
        shown: Shown<'_>,
        desk: &DeskState,
        zone: &LocalZone,
        cx: &mut Context<Self>,
    ) {
        let watch = self
            .watch
            .take()
            .filter(|watch| watch.plan == *shown.plan && self.beside == shown.beside)
            .unwrap_or_else(|| Watch {
                plan: shown.plan.clone(),
                before: None,
                quiet: false,
                waits: None,
            });
        let beside = shown.beside.to_owned();
        if let Some(id) = shown.workflow {
            self.show_as(id, (beside, Some(watch)), shown.sent, desk, zone, cx);
        } else {
            // What was typed about another workflow is kept for it.
            self.set_typed_aside(cx);
            self.clear(cx);
            self.beside = beside;
            self.watch = Some(watch);
        }
        self.count_quiet_time(cx);
        cx.notify();
    }

    /// Starts to wait for the next step anew.
    fn count_quiet_time(&mut self, cx: &mut Context<Self>) {
        let Some(watch) = &mut self.watch else {
            return;
        };
        watch.quiet = false;
        watch.waits = Some(cx.spawn(async move |pane, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(QUIET_AFTER_SECONDS))
                .await;
            let _ = pane.update(cx, |pane, cx| {
                if let Some(watch) = &mut pane.watch {
                    watch.quiet = true;
                    cx.notify();
                }
            });
        }));
    }

    /// The open workflow is there, or has changed: the time in which nothing
    /// new came is counted anew.
    pub(super) fn note_progress(&mut self, view: &WorkflowView, cx: &mut Context<Self>) {
        let building = self.is_being_built();
        let Some(watch) = &mut self.watch else {
            return;
        };
        if watch.before.as_ref() == Some(&view.definition) {
            return;
        }
        let before = watch.before.replace(view.definition.clone());
        if !building {
            return;
        }
        // The last of what was not there, in the order it is read. Somebody who
        // comes to the building of it sees where it has got to.
        let known = |step: &StepId| {
            before
                .as_ref()
                .is_some_and(|before| before.find(step).is_some())
        };
        let came = view
            .definition
            .outline()
            .into_iter()
            .rev()
            .map(|row| row.step.id())
            .find(|step| !known(step))
            .cloned();
        if let Some(step) = came {
            self.board.update(cx, |board, cx| board.step_came(step, cx));
        }
        self.count_quiet_time(cx);
    }

    /// The helper goes on after it had stopped: what was open in the board's
    /// place makes room for it. A card that is open stays: it can be worked on
    /// meanwhile.
    pub(super) fn make_way(&mut self, cx: &mut Context<Self>) {
        self.sheet = Sheet::None;
        self.asking = None;
        self.menu_open = false;
        self.happened = None;
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Reading the chat
    // -----------------------------------------------------------------------

    /// The plan the pane shows the building of, as its card in the chat has it.
    fn plan<'a>(&self, state: &'a WorkspaceState) -> Option<&'a PlanCard> {
        let watch = self.watch.as_ref()?;
        (state.session_id == self.beside)
            .then(|| plan_card::card_of(state, &watch.plan))
            .flatten()
    }

    /// What there is to say and show of the building. `None` once there is only
    /// the workflow.
    ///
    /// `ai_here`: the AI that answers in this chat runs on this computer. The
    /// shell asks while it draws itself, when nobody can ask the shell, and needs
    /// only whether there is something to show.
    fn build_view(&self, state: &WorkspaceState, ai_here: bool) -> Option<BuildView> {
        let open = state
            .workflow_desk
            .open
            .as_deref()
            .filter(|view| Some(&view.id) == self.wanted.as_ref());
        if open.is_some_and(|view| view.on) {
            return None;
        }
        let quiet = self.watch.as_ref().is_some_and(|watch| watch.quiet);
        let face = match self.plan(state) {
            Some(card) => plan_card::face_of(state, card),
            // Opened from somewhere else, beside another chat.
            None if self.is_being_built() => PlanFace::Building {
                workflow: self.wanted.clone(),
            },
            None => return None,
        };
        watching(&Watched {
            face: &face,
            draft: open.map(|view| &view.definition),
            quiet,
            ai_here,
        })
    }

    /// The same, for the pane's own drawing.
    pub(super) fn build_shown(&self, cx: &App) -> Option<BuildView> {
        let shell = self.shell.upgrade()?;
        self.build_view(shell.read(cx).workspace(), self.ai_is_here(cx))
    }

    /// Whether the pane says what the chat says, as it does over a chat it covers.
    pub(crate) fn repeats_the_chat(&self) -> bool {
        self.watch.is_some()
    }

    /// Whether there is a building to show beside the chat `state` is of.
    pub(crate) fn shows_a_build(&self, state: &WorkspaceState) -> bool {
        self.build_view(state, false).is_some()
    }

    /// Whether the AI that answers in this chat runs on this computer.
    fn ai_is_here(&self, cx: &App) -> bool {
        let Some(shell) = self.shell.upgrade() else {
            return false;
        };
        let models = shell.read(cx).models_state(cx);
        models
            .preferences
            .active
            .as_ref()
            .and_then(|active| {
                models
                    .connections
                    .iter()
                    .find(|connection| connection.id == active.connection_id)
            })
            .is_some_and(is_this_computer)
    }

    /// What to say when the helper ended before the workflow was done, and
    /// whether it can be told to carry on. `None` when nothing is missing.
    pub(super) fn ended_short(&self, view: &WorkflowView, cx: &App) -> Option<(String, bool)> {
        if self.running.shown.is_some() || self.running.is_pressed() || self.is_being_built() {
            return None;
        }
        let shell = self.shell.upgrade()?;
        let state = shell.read(cx).workspace();
        let Some(card) = self.plan(state) else {
            return self.broke_off_without_a_plan(view, state);
        };
        let face = plan_card::face_of(state, card);
        let short = plan_card::falls_short(card, &face, state);
        let carry_on = plan_card::can_carry_on(card, &face, state);
        let stopped = matches!(face, PlanFace::StoppedShort { .. });
        if !(carry_on || stopped || short.is_some()) {
            return None;
        }
        let look = first_look(view, Some(&face), short, carry_on)?;
        Some((look.says, look.next == FirstThing::CarryOn))
    }

    /// The same for a workflow that was asked for in the person's own words:
    /// there is no plan it could be carried on from.
    fn broke_off_without_a_plan(
        &self,
        view: &WorkflowView,
        state: &WorkspaceState,
    ) -> Option<(String, bool)> {
        let watch = self
            .watch
            .as_ref()
            .filter(|_| state.session_id == self.beside)?;
        let PlanStanding::Built {
            workflow,
            reply: BuildReply::BrokeOff,
        } = state.workflow_plans.standing(&watch.plan)?
        else {
            return None;
        };
        let face = PlanFace::StoppedShort {
            workflow: workflow.clone(),
            known: false,
        };
        first_look(view, Some(&face), None, false).map(|look| (look.says, false))
    }

    /// Whether the pane covers the chat.
    fn covers(&self, cx: &App) -> bool {
        self.shell
            .upgrade()
            .is_some_and(|shell| shell.read(cx).side.covers_chat())
    }

    /// What the chat under this pane says now.
    fn chat_says(&self, cx: &App) -> Option<ChatNow> {
        self.watch.as_ref().filter(|_| self.covers(cx))?;
        let shell = self.shell.upgrade()?;
        let state = shell.read(cx).workspace();
        chat_now(&state.messages, plan_card::working(state))
    }

    /// Whether the helper asks something in the chat this pane covers, so that
    /// the way back there is what stands out.
    pub(super) fn is_asked_in_chat(&self, cx: &App) -> bool {
        self.chat_says(cx).is_some_and(|now| now.asks)
    }

    /// Escape while the pane covers the chat and only shows how the building
    /// goes: there is nothing in it to lose, so it leads back.
    pub(super) fn escape_leads_back(&self, cx: &App) -> bool {
        self.covers(cx) && self.build_shown(cx).is_some()
    }

    /// Whether the pane is so small, or its text so large, that there is room for
    /// one row of buttons and one step.
    pub(crate) const fn is_tight(&self) -> bool {
        self.reading.low && matches!(self.width_class, WidthClass::Compact)
    }

    // -----------------------------------------------------------------------
    // Drawing
    // -----------------------------------------------------------------------

    /// **Stop** while the helper builds. It is the same Stop as that of the chat
    /// beside the pane, which is the one that writes only when the building was
    /// begun there.
    pub(super) fn stop_building(&self, cx: &Context<Self>) -> Option<AnyElement> {
        self.watch.as_ref()?;
        let shell = self.shell.clone();
        Some(
            self.beside_the_name("workflow-build-stop", IconName::Square, "Stop", false, cx)
                .accessibility_label("Stop building. What was made is kept")
                .on_click(parts::pressed_once(move |_, window, cx| {
                    shell
                        .update(cx, |shell, cx| shell.stop_generating(window, cx))
                        .ok();
                }))
                .map(design::in_sight)
                .into_any_element(),
        )
    }

    /// **Carry on**, as the plan's card has it.
    pub(super) fn carry_on_button(&self, cx: &Context<Self>) -> AnyElement {
        let shell = self.shell.clone();
        let pane = cx.entity().downgrade();
        div()
            .child(
                self.beside_the_name("workflow-carry-on", IconName::Play, "Carry on", true, cx)
                    .accessibility_label("Carry on building this workflow")
                    .on_click(parts::pressed_once(move |_, window, cx| {
                        // The button goes; the keyboard stays with the pane.
                        pane.update(cx, |pane, _| pane.keyboard = Some(Keyboard::Pane))
                            .ok();
                        shell
                            .update(cx, |shell, cx| shell.carry_on_building(window, cx))
                            .ok();
                    }))
                    .map(design::in_sight),
            )
            .into_any_element()
    }

    /// Where the cards will be, until the first of them is there: the plan the
    /// person approved, or a few empty places. Neither is ever shown as done:
    /// which step does what a line of the plan says is not known.
    pub(super) fn first_steps(&self, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let b = &t.board;
        let lines: Vec<String> = self
            .shell
            .upgrade()
            .and_then(|shell| {
                let card = self.plan(shell.read(cx).workspace())?;
                Some(card.lines.iter().map(|line| within_bounds(line)).collect())
            })
            .unwrap_or_default();
        let place = || {
            div()
                .w_full()
                .max_w(b.card_width)
                .min_w_0()
                .flex_shrink_0()
                .rounded(b.card_radius)
                .border_1()
                .border_dashed()
                .border_color(b.wire_ink)
        };
        let join = || {
            div()
                .flex_shrink_0()
                .w(b.wire)
                .h(b.wire_short)
                .bg(b.wire_ink)
        };
        let places: Vec<AnyElement> = if lines.is_empty() {
            (0..3)
                .map(|_| place().h(b.tile * 1.6).into_any_element())
                .collect()
        } else {
            lines
                .into_iter()
                .enumerate()
                .map(|(at, line)| {
                    place()
                        .px(b.card_padding)
                        .py(b.card_padding)
                        .child(parts::words(
                            ("workflow-build-plan-line", at),
                            line,
                            Role::ListItem,
                            TextRole::Body,
                            Tone::Quiet,
                            cx,
                        ))
                        .into_any_element()
                })
                .collect()
        };
        v_flex()
            .id("workflow-build-plan")
            .test_support()
            .role(Role::List)
            .aria_label("Your plan")
            .w_full()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .items_center()
            .px(t.space.medium)
            .py(t.space.large)
            .children(places.into_iter().enumerate().flat_map(|(at, place)| {
                (at > 0)
                    .then(|| join().into_any_element())
                    .into_iter()
                    .chain([place])
            }))
            .into_any_element()
    }

    /// One line at the foot of a pane that covers the chat: what the helper
    /// says there now.
    pub(super) fn foot(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let now = self.chat_says(cx)?;
        let building = self.build_shown(cx).is_some();
        // The line takes its room from the picture. It is worth that when the
        // person is asked something, and else only while there is no other word
        // of how it goes. With hardly room for one step, that step comes first.
        let steps_come_first = self.is_tight() && self.is_being_built();
        if !now.asks && (!building || steps_come_first) {
            return None;
        }
        let t = design::tokens(cx);
        let said = format!("Sovra's helper: {}", parts::shown(now.text));
        let (icon, ink, edge) = if now.asks {
            (
                IconName::MessageCircleQuestionMark,
                t.board.you,
                t.board.you_soft,
            )
        } else {
            (
                IconName::MessageSquare,
                t.text_secondary,
                gpui_kit::transparent_black(),
            )
        };
        Some(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .items_center()
                .gap(t.space.compact)
                .px(t.space.small)
                .py(t.space.compact)
                .border_t_1()
                .border_color(edge)
                .sovra_surface(Surface::Subtle, cx)
                .child(
                    Icon::new(icon)
                        .size(t.layout.icon_small)
                        .flex_shrink_0()
                        .text_color(ink),
                )
                .child(
                    div()
                        .id("workflow-chat-says")
                        .test_support()
                        .role(Role::Note)
                        .aria_label(if now.asks {
                            format!("{said} Press Back to chat to answer")
                        } else {
                            said.clone()
                        })
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .sovra_text(TextRole::Body, cx)
                        .child(said),
                )
                .into_any_element(),
        )
    }
}

impl Shell {
    /// Opens the pane for the build of the chat on screen, when there is one the
    /// person did not put away. Looked at on each render, so that no way of
    /// coming to a chat can forget it. Nobody is moved by it: no page or chat is
    /// changed, and beside the chat the keyboard stays where it is.
    pub(crate) fn follow_builds(&mut self, cx: &mut Context<Self>) {
        let session = self.state.session_id.clone();
        let Some(build) = self.workflows.builds.to_show(&session).cloned() else {
            return;
        };
        let there = {
            let pane = self.workflow_pane.read(cx);
            pane.beside() == session && pane.watches(&build.plan, build.workflow.as_ref())
        };
        if !there {
            self.side.open(SidePane::Workflow);
            let sent = build.workflow.as_ref().is_none_or(|id| {
                cx.global::<RuntimeClient>()
                    .0
                    .send(Command::WorkflowDesk(DeskCommand::Open { id: id.clone() }))
                    .is_ok()
            });
            let zone = self.state.local_zone_or_utc();
            let desk = &self.state.workflow_desk;
            let shown = Shown {
                plan: &build.plan,
                workflow: build.workflow,
                beside: &session,
                sent,
            };
            self.workflow_pane
                .update(cx, |pane, cx| pane.watch(shown, desk, &zone, cx));
            // The window may be in the middle of drawing itself. What it keeps of a
            // pane that is told of a change then is right again one frame later, so
            // there has to be one.
            let pane = self.workflow_pane.clone();
            cx.defer(move |cx| pane.update(cx, |_, cx| cx.notify()));
        }
        if self.state.showing_chat() {
            self.workflows.builds.shown(&session);
        }
    }

    /// **Show it being built**, on the plan's card.
    pub(crate) fn show_build(
        &mut self,
        plan: &PlanId,
        workflow: Option<&WorkflowId>,
        cx: &mut Context<Self>,
    ) {
        let session = self.state.session_id.clone();
        self.workflows.builds.ask_for(&session, plan, workflow);
        self.side.ask(SidePane::Workflow);
        self.follow_builds(cx);
        cx.notify();
    }
}
