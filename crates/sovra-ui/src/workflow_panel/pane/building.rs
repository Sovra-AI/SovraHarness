//! A workflow that Sovra's helper is making, and the first look at it after.
//!
//! The pane opens when the person presses **Build it**, before there is a
//! workflow at all. Until the first step is there it shows the plan they
//! approved, in faint boxes; then the picture, which grows by a step at a time.
//! While that goes on the pane is only looked at: it asks nothing, warns of
//! nothing and has no buttons but the ones to stop, to make it larger and to
//! put it away. What it says comes from
//! [`sovra_core::workflow_builder::watching`], and where the plan stands from
//! the plan's own card in the chat, so the two never disagree.
//!
//! When it is over, the header says in one sentence what is next and has one
//! button that stands out for it ([`FirstLook`]).

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, div,
};
use sovra_core::models::waiting::is_this_computer;
use sovra_core::workflow_builder::{
    BUILDING_TITLE, BuildView, Building, ChatNow, FirstLook, FirstThing, PlanCard, PlanFace,
    PlanId, QUIET_AFTER_SECONDS, Watched, chat_now, first_look, to_choose, watching, within_bounds,
};
use sovra_core::workflow_desk::{DeskCommand, DeskState, WorkflowView};
use sovra_core::workflows::{Definition, FindingKind, Newest, WorkflowId, layout_as, newest};
use sovra_core::{Command, LocalZone, NavTab, WorkspaceState};

use super::{Keyboard, Sheet, WorkflowPane};
use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, Surface, TextRole, WidthClass};
use crate::shell::Shell;
use crate::side_pane::SidePane;
use crate::workflow_panel::fixes::Fix;
use crate::workflow_panel::flow_canvas::{Drawing, PictureFor};
use crate::workflow_panel::parts::{self, Sign, Tone};
use crate::workflow_plan_card as plan_card;

/// How the pane shows a workflow that is read before it is worked on.
#[derive(Debug, Default)]
pub(super) struct Reading {
    /// This workflow was shown to be read, while it was being built or right
    /// after, and its picture stays the one for reading.
    pub(super) calm: bool,
    /// Whether the person picked a tab since then.
    pub(super) tab_chosen: bool,
    /// The pane is low: its title and what it says share a line.
    pub(super) low: bool,
}

impl Reading {
    /// Another workflow is shown, in the same pane.
    pub(super) const fn start_again(&mut self) {
        self.calm = false;
        self.tab_chosen = false;
    }
}

/// The build the pane shows, for the chat it sits beside.
pub(super) struct Watch {
    plan: PlanId,
    /// The workflow as it was before the last change to it.
    before: Option<Definition>,
    newest: Option<Newest>,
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
                newest: None,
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

    /// The open workflow is there, or has changed: what is newest in it.
    pub(super) fn note_progress(&mut self, view: &WorkflowView, cx: &mut Context<Self>) {
        let building = self.is_being_built();
        if building || self.watch.is_some() || first_look(view, None, None, false).is_some() {
            self.reading.calm = true;
        }
        let Some(watch) = &mut self.watch else {
            return;
        };
        if watch.before.as_ref() == Some(&view.definition) {
            return;
        }
        let empty = Definition::draft(view.id.clone(), "");
        watch.newest = newest(watch.before.as_ref().unwrap_or(&empty), &view.definition);
        watch.before = Some(view.definition.clone());
        if building {
            self.count_quiet_time(cx);
        }
    }

    /// What the picture of this workflow is for now.
    pub(super) fn picture_for(&self, view: &WorkflowView) -> PictureFor {
        if self.is_being_built() && !view.on {
            PictureFor::Building
        } else if self.reading.calm {
            PictureFor::FirstLook
        } else {
            PictureFor::Work
        }
    }

    pub(super) fn newest(&self) -> Option<Newest> {
        self.watch.as_ref()?.newest.clone()
    }

    /// Draws `definition` in whichever shape the picture asks for.
    pub(super) fn drawing(&self, definition: &Definition) -> Drawing {
        let (definition, catalogue, zone) = (
            definition.clone(),
            self.catalogue.clone(),
            self.zone.clone(),
        );
        Rc::new(move |shape| layout_as(&definition, &catalogue, &zone, shape))
    }

    /// The building goes on after it had stopped: what was open over the
    /// workflow makes room for it.
    pub(super) fn make_way(&mut self) {
        self.sheet = Sheet::None;
        self.more_open = false;
        self.renaming = false;
        self.selected = None;
        self.running.start_over();
        self.leave_runs_tab();
        self.reading.tab_chosen = false;
        self.happened = None;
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

    /// What stands over a workflow the helper made, until it is turned on. Not
    /// while a run is started or looked at, which speaks for itself.
    pub(super) fn first_look<'a>(&self, view: &'a WorkflowView, cx: &App) -> Option<FirstLook<'a>> {
        if self.looking_at_a_run() || self.running.is_pressed() || self.is_being_tried(cx) {
            return None;
        }
        let shell = self.shell.upgrade()?;
        let state = shell.read(cx).workspace();
        let Some(card) = self.plan(state) else {
            return first_look(view, None, None, false);
        };
        let face = plan_card::face_of(state, card);
        let short = plan_card::falls_short(card, &face, state);
        let carry_on = plan_card::can_carry_on(card, &face, state);
        first_look(view, Some(&face), short, carry_on)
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
    const fn is_tight(&self) -> bool {
        self.reading.low && matches!(self.width_class, WidthClass::Compact)
    }

    /// Whether the picture is what is seen first, at every width, until the
    /// person picks another tab.
    pub(super) const fn shows_picture_first(&self) -> bool {
        self.reading.calm && !self.reading.tab_chosen
    }

    // -----------------------------------------------------------------------
    // Drawing: while it is being built
    // -----------------------------------------------------------------------

    /// Everything in the pane while the workflow is being built.
    pub(super) fn building_parts(&self, build: &BuildView, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = design::tokens(cx);
        let mut parts = vec![self.building_header(build, cx)];
        if !build.has_steps {
            parts.extend(self.planned(cx));
            return parts;
        }
        parts.push(
            div()
                .id("workflow-picture")
                .test_support()
                .w_full()
                .min_w_0()
                // As tall as what is left, and not as what is in it.
                .min_h_0()
                .flex_grow_1()
                .flex_shrink_0()
                .flex_basis(t.workflow.build_picture_min_height)
                .child(self.canvas.clone())
                .into_any_element(),
        );
        if let Some(first) = self
            .open_view(cx)
            .and_then(|view| to_choose(&view.definition).into_iter().next())
        {
            parts.push(Self::choose_next(&first.asks, cx));
        }
        parts
    }

    /// The title with the few buttons there are, and what is going on.
    fn building_header(&self, build: &BuildView, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let going = build.stands == Building::Going;
        let title = div()
            .min_w_0()
            .truncate()
            .sovra_text(TextRole::SectionTitle, cx)
            .child(
                design::paragraph(BUILDING_TITLE)
                    .id("workflow-build-title")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(BUILDING_TITLE),
            );
        let says = if self.is_tight() && going {
            // The number of steps, and the whole of it for who has it read out.
            div()
                .min_w_0()
                .truncate()
                .sovra_text(TextRole::Body, cx)
                .child(design::announced(
                    design::paragraph(build.short.clone())
                        .id("workflow-build-says")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(build.says.clone()),
                ))
        } else {
            parts::said(
                "workflow-build-says",
                build.says.clone(),
                Role::Status,
                Tone::Plain,
                cx,
            )
        };
        let says = h_flex()
            .min_w_0()
            .items_start()
            .gap(t.space.compact)
            .child(design::status_icon(
                if going {
                    IconName::LoaderCircle
                } else {
                    IconName::TriangleAlert
                },
                |icon| {
                    icon.size(t.layout.icon_small)
                        .flex_shrink_0()
                        .text_color(t.text_secondary)
                },
            ))
            .child(div().flex_1().min_w_0().child(says));
        // The chat that is writing is the one this pane sits beside only when
        // the plan was approved there: this is the same Stop as that chat's.
        let stop = (going && self.watch.is_some()).then(|| {
            let shell = self.shell.clone();
            design::button("workflow-build-stop", "Stop", cx)
                .accessibility_label("Stop building. What was made is kept")
                .on_click(parts::pressed_once(move |_, window, cx| {
                    shell
                        .update(cx, |shell, cx| shell.stop_generating(window, cx))
                        .ok();
                }))
                .map(design::in_sight)
                .into_any_element()
        });
        let (name, under) = if self.reading.low {
            // A low pane has one line for both, and the picture gets the rest.
            let line = h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(t.space.small)
                .when(self.width_class >= WidthClass::Medium, |row| {
                    row.child(title)
                })
                .child(says.flex_1());
            (line.into_any_element(), None)
        } else {
            (title.flex_1().into_any_element(), Some(says.w_full()))
        };
        v_flex()
            .id("workflow-header")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.compact)
            .child(self.top_row(name, stop, cx))
            .children(under)
            .children(build.patience.map(|patience| {
                parts::said(
                    "workflow-build-patience",
                    patience,
                    Role::Status,
                    Tone::Quiet,
                    cx,
                )
            }))
            .children((build.stands == Building::NothingYet).then(|| self.carry_on_button(cx)))
            .into_any_element()
    }

    /// **Carry on**, as the plan's card has it.
    fn carry_on_button(&self, cx: &Context<Self>) -> AnyElement {
        let shell = self.shell.clone();
        let pane = cx.entity().downgrade();
        div()
            .child(
                design::button("workflow-carry-on", "Carry on", cx)
                    .when(!self.is_asked_in_chat(cx), ButtonVariants::primary)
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

    /// The plan the person approved, until there is a step to show. Its lines
    /// are never shown as done, and never as a step: which step does what a
    /// line says is not known.
    fn planned(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let shell = self.shell.upgrade()?;
        let card = self.plan(shell.read(cx).workspace())?;
        Some(
            v_flex()
                .id("workflow-build-plan")
                .test_support()
                .role(Role::List)
                .aria_label("Your plan")
                .w_full()
                .max_w(t.layout.reading_width)
                .mx_auto()
                .min_w_0()
                .flex_shrink_0()
                .gap(t.space.small)
                .child(parts::words(
                    "workflow-build-plan-title",
                    "Your plan",
                    Role::Heading,
                    TextRole::Body,
                    Tone::Quiet,
                    cx,
                ))
                .children(card.lines.iter().enumerate().map(|(at, line)| {
                    div()
                        .w_full()
                        .min_w_0()
                        .p(t.space.small)
                        .rounded(t.radius.card)
                        .border_1()
                        .border_dashed()
                        .border_color(t.workflow.plan_border)
                        .child(parts::words(
                            ("workflow-build-plan-line", at),
                            within_bounds(line),
                            Role::ListItem,
                            TextRole::Body,
                            Tone::Quiet,
                            cx,
                        ))
                }))
                .into_any_element(),
        )
    }

    /// What the helper left for the person: Sovra's words, and then the
    /// question in a block of its own, since the helper wrote it.
    fn choose_next(asks: &str, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .id("workflow-choose-next")
            .test_support()
            .role(Role::Group)
            .aria_label("You choose this next")
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.hair)
            .p(t.space.small)
            .rounded(t.radius.card)
            .border_1()
            .border_color(t.workflow.blank_border)
            .bg(t.workflow.blank)
            .child(parts::signed(
                "workflow-choose-next-title",
                Sign::ToFillIn,
                "You choose this next:",
                cx,
            ))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .pl(t.space.small)
                    .border_l_2()
                    .border_color(t.workflow.blank_border)
                    .child(parts::words(
                        "workflow-choose-next-asks",
                        within_bounds(asks),
                        Role::Blockquote,
                        TextRole::Body,
                        Tone::Plain,
                        cx,
                    )),
            )
            .into_any_element()
    }

    /// One line at the foot of a pane that covers the chat: what the helper
    /// says there now. `building` is whether the building is what the pane
    /// shows, and not yet the workflow with what is next for it.
    pub(super) fn foot(&self, building: bool, cx: &Context<Self>) -> Option<AnyElement> {
        let now = self.chat_says(cx)?;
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
                cx.theme().warning,
                t.workflow.blank_border,
            )
        } else {
            (IconName::MessageSquare, t.text_secondary, cx.theme().border)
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

    // -----------------------------------------------------------------------
    // Drawing: the first look after it
    // -----------------------------------------------------------------------

    /// What the one next thing is about, when the sentence over it does not
    /// say it all.
    pub(super) fn first_thing(
        look: &FirstLook<'_>,
        view: &WorkflowView,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let FirstThing::Finish(finding) = &look.next else {
            return None;
        };
        let blank = (finding.kind == FindingKind::Blank)
            .then(|| {
                to_choose(&view.definition).into_iter().find(|blank| {
                    finding.step.as_ref() == Some(&blank.step)
                        && finding
                            .input
                            .as_ref()
                            .is_none_or(|input| *input == blank.input)
                })
            })
            .flatten();
        Some(match blank {
            Some(blank) => Self::choose_next(&blank.asks, cx),
            None => parts::signed(
                "workflow-first-finding",
                Sign::ToFix,
                finding.message.clone(),
                cx,
            )
            .into_any_element(),
        })
    }

    /// The button of that one next thing. **Try it** and **Turn on** are the
    /// header's own.
    pub(super) fn first_button(
        &self,
        look: &FirstLook<'_>,
        view: &WorkflowView,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        match &look.next {
            FirstThing::CarryOn => Some(self.carry_on_button(cx)),
            FirstThing::Finish(finding) => {
                let fix = Fix::all(finding, &view.definition, self.clock())
                    .into_iter()
                    .next()?;
                let words = fix.words(&view.definition);
                let button = if finding.kind == FindingKind::Blank {
                    design::button("workflow-first", "Choose it now", cx)
                        .accessibility_label(format!("Choose it now. {words}"))
                } else {
                    design::button("workflow-first", words, cx)
                };
                let stands_out = !self.is_asked_in_chat(cx) && !self.editing(cx);
                let pane = cx.entity().downgrade();
                Some(
                    button
                        .when(stands_out, ButtonVariants::primary)
                        .on_click(parts::pressed_once(move |_, window, cx| {
                            pane.update(cx, |pane, cx| pane.put_right(fix.clone(), window, cx))
                                .ok();
                        }))
                        .map(design::in_sight)
                        .into_any_element(),
                )
            }
            FirstThing::Try | FirstThing::TurnOn | FirstThing::Nothing => None,
        }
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
        if self.state.active_tab == NavTab::Chat {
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
