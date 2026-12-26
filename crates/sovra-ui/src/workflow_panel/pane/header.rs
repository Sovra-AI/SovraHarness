//! The pane's header: the workflow's name, its state in a line, the switch
//! that turns it on, Try it and Run (`running.rs`), Undo and Redo, and the
//! ways into its card and versions.
//!
//! Over a workflow Sovra's helper has made, and that was never on, it is
//! shorter: one sentence, the one thing to do next, and the rest under
//! **More** (`building.rs`).

use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    Disableable as _, Selectable as _, Sizable as _, button::ButtonVariants, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::workflow_builder::{FirstLook, FirstThing};
use sovra_core::workflow_desk::{
    Asked, DeskCommand, DeskRefusal, StaysOff, TurnOnReason, WorkflowView,
};
use sovra_core::workflows::WorkflowId;

use super::running::{self, Next};
use super::{Sheet, WorkflowPane};
use crate::design::{self, SovraStyled as _, TextRole, WidthClass};
use crate::side_pane::SidePane;
use crate::workflow_panel::EditorSubject;
use crate::workflow_panel::parts::{self, Sign, Tone};
use crate::workflow_panel::words;

impl WorkflowPane {
    /// `view` is `None` while the workflow is being opened, or could not be.
    pub(super) fn header(
        &self,
        view: Option<&WorkflowView>,
        refusal: Option<&DeskRefusal>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let look = view.and_then(|view| self.first_look(view, cx));
        let look = look.as_ref();
        let settled = look.is_none();
        let asks = matches!(self.sheet, Sheet::HelperBuilt { .. });
        v_flex()
            .id("workflow-header")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.compact)
            .child(self.title_row(view, cx))
            .children(view.map(|view| self.state_row(view, look, cx)))
            .children(
                view.zip(look)
                    .and_then(|(view, look)| Self::first_thing(look, view, cx)),
            )
            .children(view.map(|view| self.actions(view, look, cx)))
            .children(view.and_then(|view| self.run_lines(view, cx)))
            .children(
                view.filter(|_| settled)
                    .and_then(|view| self.blockers(view, cx)),
            )
            // Sovra's helper built parts of it, and nobody was asked about
            // those one by one. It is said here, beside the switch, until the
            // person has turned the workflow on for the first time. The question
            // before that has it too, and then it is said there.
            .children(
                view.filter(|view| settled && !asks && view.helper_built)
                    .map(|_| {
                        parts::signed(
                            "workflow-helper-built",
                            Sign::WorthKnowing,
                            super::sheets::HELPER_BUILT,
                            cx,
                        )
                    }),
            )
            // What was refused that is not about a step in the picture: turning
            // on, a version, deleting. It stays until the next thing that is done.
            .children(
                refusal
                    .filter(|refusal| refusal.asked != Asked::Edit)
                    .map(|refusal| {
                        parts::said(
                            "workflow-refused",
                            refusal.words(),
                            Role::Alert,
                            Tone::Plain,
                            cx,
                        )
                    }),
            )
            .children(self.problem.as_ref().map(|problem| {
                parts::said(
                    "workflow-problem",
                    problem.clone(),
                    Role::Alert,
                    Tone::Plain,
                    cx,
                )
            }))
            .into_any_element()
    }

    /// The name, and the slot's own buttons.
    fn title_row(&self, view: Option<&WorkflowView>, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let name = match view {
            Some(_) if self.renaming => h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(t.space.compact)
                .child(
                    div().flex_1().min_w_0().child(
                        Input::new(&self.name_input)
                            .id("workflow-name-input")
                            .aria_label("Name of this workflow"),
                    ),
                )
                .child(
                    design::button("workflow-name-save", "Save", cx)
                        .accessibility_label("Save the new name")
                        .on_click(cx.listener(|pane, _, _, cx| pane.commit_name(cx)))
                        .map(design::in_sight),
                )
                .into_any_element(),
            Some(view) => {
                let title = parts::shown(view.definition.title.clone());
                // The name is the way to change it: pressing it opens a box
                // in its place.
                design::button("workflow-name", "", cx)
                    .ghost()
                    .accessibility_label(format!("{title}. Press to rename this workflow"))
                    .tooltip("Rename")
                    .flex_1()
                    .min_w_0()
                    .justify_start()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_left()
                            .truncate()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child(title),
                    )
                    // The **Stop** of a build lay here a moment ago.
                    .on_click(cx.listener(|pane, event: &ClickEvent, window, cx| {
                        if event.click_count() == 1 {
                            pane.begin_rename(window, cx);
                        }
                    }))
                    .map(design::in_sight)
                    .into_any_element()
            }
            None => div()
                .flex_1()
                .min_w_0()
                .sovra_text(TextRole::SectionTitle, cx)
                .child("Workflow")
                .into_any_element(),
        };
        self.top_row(name, None, cx)
    }

    /// `name`, `first` when there is one, and the slot's own buttons: Full size,
    /// and Close or Back to chat, which are always the last.
    pub(super) fn top_row(
        &self,
        name: AnyElement,
        first: Option<AnyElement>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let (docked, full) = self.shell.upgrade().map_or((false, false), |shell| {
            let side = &shell.read(cx).side;
            (side.docked(), side.is_full(SidePane::Workflow))
        });
        let asked_in_chat = self.is_asked_in_chat(cx);
        let slot = |change: fn(&mut crate::shell::Shell, &mut Context<crate::shell::Shell>)| {
            let shell = self.shell.clone();
            move |_: &ClickEvent, _: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
                // The shell owns the slot, and it changes the pane in turn, so
                // this runs outside the pane's own update.
                shell.update(cx, change).ok();
            }
        };
        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(t.space.compact)
            .child(name)
            .children(first)
            // A pane that covers the chat already has all the room.
            .when(docked, |row| {
                row.child(
                    design::button(
                        "workflow-full",
                        if full { "Show the chat" } else { "Full size" },
                        cx,
                    )
                    .accessibility_label(if full {
                        "Make the workflow smaller and show the chat beside it"
                    } else {
                        "Make the workflow fill the window"
                    })
                    .on_click(slot(|shell, cx| {
                        shell.toggle_side_pane_full(SidePane::Workflow, cx);
                    }))
                    .map(design::in_sight),
                )
            })
            .child(
                design::button(
                    "workflow-close",
                    if docked { "Close" } else { "Back to chat" },
                    cx,
                )
                // Read out, each starts with the words on the button, so a
                // person who speaks to their computer can say what they see.
                .accessibility_label(if docked {
                    "Close this workflow"
                } else {
                    "Back to chat"
                })
                .tooltip(if self.watch.is_some() {
                    "Every change is saved. Open it again from the plan in the chat, or from \
                     Workflows."
                } else {
                    "Every change is saved. Open it again from Workflows."
                })
                // The helper waits for an answer in the chat under this pane.
                .when(asked_in_chat, ButtonVariants::primary)
                // **Close** on a step and **Back** on a run can lie where this
                // one is a moment later. Two quick presses there mean those.
                .on_click(parts::pressed_once(slot(
                    crate::shell::Shell::leave_workflow,
                )))
                .map(design::in_sight),
            )
            .into_any_element()
    }

    /// When it starts next by itself: "Next: Monday 28 December at 8:00."
    fn next_start(&self, workflow: &WorkflowId, cx: &Context<Self>) -> Option<String> {
        let shell = self.shell.upgrade()?;
        let workspace = shell.read(cx).workspace();
        let next = workspace.workflow_runs.next_start(workflow)?;
        Some(next.words(&self.zone, workspace.now()))
    }

    /// The state in plain words, when it starts next by itself, and what just
    /// happened beside it.
    fn state_row(
        &self,
        view: &WorkflowView,
        look: Option<&FirstLook<'_>>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let status = if let Some(look) = look {
            Some(look.says.clone())
        } else if self.is_being_tried(cx) && running::next(view) == Next::Try {
            Some("Being tried now".to_owned())
        } else {
            words::status_line(view)
        };
        let next = self.next_start(&view.id, cx).filter(|_| view.on);
        let status = match (status, next) {
            (Some(status), Some(next)) => Some(format!("{status}. {next}")),
            (status, next) => status.or(next),
        };
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.hair)
            .children(status.map(|status| {
                parts::said("workflow-status", status, Role::Status, Tone::Plain, cx)
            }))
            .children(self.happened.as_ref().map(|happened| {
                parts::said(
                    "workflow-happened",
                    happened.clone(),
                    Role::Status,
                    Tone::Quiet,
                    cx,
                )
            }))
            .into_any_element()
    }

    fn actions(
        &self,
        view: &WorkflowView,
        look: Option<&FirstLook<'_>>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        // A narrow pane keeps the row short by showing icons for the two
        // everyone knows. The others keep their words: an icon would not say.
        let short = self.width_class == WidthClass::Compact;
        // At the first look a narrow pane keeps these for later.
        let tidy = look.is_some() && self.width_class < WidthClass::Expanded;
        let blocked = !view.on && !view.turn_on_blockers.is_empty();
        let on = view.on;
        // The switch is pressed for the workflow that was drawn with it.
        let read = view.hash;
        let switch = Switch::new("workflow-on")
            .checked(on)
            .label(words::on_word(on))
            .accessibility_label(if on {
                "This workflow is on. Turn it off"
            } else if blocked {
                "This workflow is off. It cannot be turned on yet"
            } else {
                "This workflow is off. Turn it on"
            })
            .disabled(blocked)
            .on_click(cx.listener(move |pane, wanted: &bool, _, cx| {
                if *wanted {
                    pane.turn_on(read, false, cx);
                } else {
                    pane.turn_off(cx);
                }
            }));
        let row = h_flex()
            .id("workflow-actions")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            // At the first look the button for what is next comes first, and it
            // is **Turn on** once there is nothing before that.
            .children(look.is_none().then(|| {
                div()
                    .id("workflow-on-place")
                    .flex_shrink_0()
                    .child(switch)
                    .map(design::group_in_sight)
            }))
            .children(look.and_then(|look| self.first_button(look, view, cx)))
            .children(match look.map(|look| &look.next) {
                // Only the person knows whether something is missing. When
                // nothing is, they go on without the helper.
                Some(FirstThing::CarryOn)
                    if matches!(running::next(view), Next::Try | Next::TurnOn) =>
                {
                    self.run_buttons(view, false, cx)
                }
                Some(FirstThing::CarryOn | FirstThing::Finish(_)) => Vec::new(),
                Some(FirstThing::Try | FirstThing::TurnOn | FirstThing::Nothing) | None => {
                    self.run_buttons(view, true, cx)
                }
            })
            .children(
                (!tidy)
                    .then(|| self.undo_and_redo(view, short, cx))
                    .into_iter()
                    .flatten(),
            )
            .child(
                design::button("workflow-can-do", "What this can do", cx)
                    // What stops the changes being used is listed there.
                    .when(
                        view.on && running::next(view) == Next::Finish,
                        ButtonVariants::primary,
                    )
                    .selected(self.sheet == Sheet::CanDo)
                    .on_click(cx.listener(|pane, _, _, cx| {
                        if pane.sheet == Sheet::CanDo {
                            pane.close_sheet(cx);
                        } else {
                            pane.open_sheet(Sheet::CanDo, cx);
                        }
                    }))
                    .map(design::in_sight),
            )
            .children((!tidy).then(|| self.versions_button(cx)))
            .child(
                design::button("workflow-more", "More", cx)
                    .selected(self.more_open)
                    .accessibility_label(if self.more_open {
                        "Hide the other things you can do with this workflow"
                    } else {
                        "More things you can do with this workflow"
                    })
                    .on_click(cx.listener(|pane, _, _, cx| {
                        pane.running.stay();
                        pane.more_open = !pane.more_open;
                        cx.notify();
                    }))
                    .map(design::in_sight),
            );
        if !self.more_open {
            return row.into_any_element();
        }
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .child(row)
            .child(
                h_flex()
                    .id("workflow-more-actions")
                    .test_support()
                    .role(Role::Group)
                    .aria_label("More")
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .children(
                        tidy.then(|| self.undo_and_redo(view, false, cx))
                            .into_iter()
                            .flatten(),
                    )
                    .children(tidy.then(|| self.versions_button(cx)))
                    .children(look.map(|_| {
                        design::button("workflow-limits", "Its limits", cx)
                            .tooltip("How long it may run, and how much it may do")
                            .on_click(cx.listener(|pane, _, _, cx| {
                                pane.go_to(EditorSubject::Limits, cx);
                            }))
                            .map(design::in_sight)
                    }))
                    .child(
                        design::button("workflow-keep-version", "Keep this version", cx)
                            .small()
                            .tooltip("Keeps the workflow as it is now, so you can come back to it")
                            .on_click(cx.listener(|pane, _, _, cx| {
                                pane.more_open = false;
                                pane.ask(|id| DeskCommand::KeepVersion { id }, cx);
                            }))
                            .map(design::in_sight),
                    )
                    .child(
                        design::button("workflow-delete", "Delete", cx)
                            .small()
                            .accessibility_label("Delete this workflow")
                            .on_click(cx.listener(|pane, _, _, cx| {
                                pane.open_sheet(Sheet::Delete { sure: false }, cx);
                            }))
                            .map(design::in_sight),
                    ),
            )
            .into_any_element()
    }

    fn undo_and_redo(
        &self,
        view: &WorkflowView,
        short: bool,
        cx: &Context<Self>,
    ) -> [AnyElement; 2] {
        [
            design::bar_button("workflow-undo", "Undo", IconName::Undo2, short, cx)
                .disabled(!view.can_undo || self.looking_at_a_run())
                .on_click(cx.listener(|pane, _, _, cx| {
                    pane.ask(|id| DeskCommand::Undo { id }, cx);
                }))
                .map(design::in_sight)
                .into_any_element(),
            design::bar_button("workflow-redo", "Redo", IconName::Redo2, short, cx)
                .disabled(!view.can_redo || self.looking_at_a_run())
                .on_click(cx.listener(|pane, _, _, cx| {
                    pane.ask(|id| DeskCommand::Redo { id }, cx);
                }))
                .map(design::in_sight)
                .into_any_element(),
        ]
    }

    fn versions_button(&self, cx: &Context<Self>) -> AnyElement {
        design::button("workflow-versions", "Versions", cx)
            .selected(matches!(self.sheet, Sheet::Versions { .. }))
            .on_click(cx.listener(|pane, _, _, cx| {
                if matches!(pane.sheet, Sheet::Versions { .. }) {
                    pane.close_sheet(cx);
                } else {
                    pane.open_sheet(Sheet::Versions { restore: None }, cx);
                }
            }))
            .map(design::in_sight)
            .into_any_element()
    }

    /// Why the switch is off and cannot be pressed, each reason as a sentence
    /// beside it, with the way to put it right. A tooltip alone would hide them
    /// from a keyboard and a phone.
    fn blockers(&self, view: &WorkflowView, cx: &Context<Self>) -> Option<AnyElement> {
        // A try that is going is what one of the reasons asks for.
        let trying = self.is_being_tried(cx);
        let reasons: Vec<(usize, &TurnOnReason)> = view
            .turn_on_blockers
            .iter()
            .enumerate()
            .filter(|(_, reason)| {
                !(trying
                    && matches!(
                        reason.kind,
                        StaysOff::NotTried | StaysOff::TryFailed | StaysOff::TryEndedEarly
                    ))
            })
            .collect();
        if view.on || reasons.is_empty() {
            return None;
        }
        let t = design::tokens(cx);
        Some(
            v_flex()
                .id("workflow-blockers")
                .test_support()
                .role(Role::Group)
                .aria_label("Before it can be turned on")
                .w_full()
                .min_w_0()
                .gap(t.space.hair)
                .child(parts::words(
                    "workflow-blockers-title",
                    "Before it can be turned on",
                    Role::Heading,
                    TextRole::Body,
                    Tone::Quiet,
                    cx,
                ))
                .children(reasons.into_iter().flat_map(|(at, reason)| {
                    let line = parts::signed(
                        ("workflow-blocker", at),
                        Sign::ToFix,
                        reason.text.clone(),
                        cx,
                    )
                    .into_any_element();
                    std::iter::once(line).chain(self.way_on(view, at, reason, cx))
                }))
                .into_any_element(),
        )
    }

    /// The way to put one of those reasons right, chosen by what kind of
    /// reason it is. **Try it** and the way to a change that is all that is
    /// left stand in the row above already.
    fn way_on(
        &self,
        view: &WorkflowView,
        at: usize,
        reason: &TurnOnReason,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        // The editor that is open has the ways to what is left in it.
        if self.editing(cx) || self.looking_at_a_run() {
            return None;
        }
        let next = running::next(view);
        match &reason.kind {
            StaysOff::ToFix {
                finding,
                step,
                input,
            } => {
                let found = view
                    .report
                    .errors()
                    .find(|one| one.kind == *finding && one.step == *step && one.input == *input)?;
                Self::ways_to_fix(
                    &format!("workflow-blocker-go-{at}"),
                    found,
                    &view.definition,
                    at == 0 && next == Next::Finish,
                    cx,
                )
            }
            StaysOff::MoreToFix => Some(
                div()
                    .child(
                        design::button("workflow-blockers-all", "See all of them", cx)
                            .on_click(
                                cx.listener(|pane, _, _, cx| pane.open_sheet(Sheet::CanDo, cx)),
                            )
                            .map(design::in_sight),
                    )
                    .into_any_element(),
            ),
            StaysOff::SuggestionWaiting => (next != Next::Answer).then(|| {
                div()
                    .child(design::in_sight(Self::see_the_change(cx)))
                    .into_any_element()
            }),
            StaysOff::Changed
            | StaysOff::NotTried
            | StaysOff::TryFailed
            | StaysOff::TryEndedEarly
            | StaysOff::CannotTry => None,
        }
    }
}
