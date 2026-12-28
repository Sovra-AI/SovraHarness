//! The pane's header: the workflow's name with one line under it that says how
//! it stands, the switch of a workflow that starts by itself, **Run**, **⋯**,
//! and the slot's own buttons. While a run goes, **Run** is **Stop**.
//!
//! Everything else that can be done with a workflow is behind **⋯**
//! (`menu.rs`).

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::Input;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::workflow_builder::{BUILDING_TITLE, Building};
use sovra_core::workflow_desk::WorkflowView;
use sovra_core::workflow_runs::RunsState;
use sovra_core::workflows::{FindingKind, RunId, StepState, WorkflowId};

use super::running::Stops;
use super::status::{self, AsksIn, Facts, Last, LeadsTo, Left, Mark, Run, Status};
use super::{Keyboard, Sheet, Stage, WorkflowPane};
use crate::design::{self, SovraStyled as _, TextRole};
use crate::shell::Shell;
use crate::side_pane::SidePane;
use crate::workflow_panel::parts;
use crate::workflow_panel::words;

impl WorkflowPane {
    /// `view` is `None` while the workflow is being opened, or could not be.
    pub(super) fn header(&self, view: Option<&WorkflowView>, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let b = &t.board;
        let status = (!matches!(self.stage, Stage::Failed(_))).then(|| self.status(view, cx));
        h_flex()
            .id("workflow-header")
            .test_support()
            .relative()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .pl(t.space.large)
            .pr(t.space.medium)
            .pt(if self.reading.low {
                t.space.small
            } else {
                t.space.medium
            })
            .pb(t.space.small)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    // Where the buttons are signs alone, the name gives way and not
                    // the row.
                    .flex_basis(if self.reading.narrow {
                        b.action
                    } else {
                        b.name_least
                    })
                    .child(self.name(view, cx))
                    .children(status.map(|status| Self::status_line(status, cx))),
            )
            .child(
                h_flex()
                    .id("workflow-actions")
                    .test_support()
                    .flex_shrink_0()
                    .max_w_full()
                    .items_center()
                    .gap(t.space.compact)
                    .children(view.and_then(|view| self.switch(view, cx)))
                    .children(self.main_button(view, cx))
                    .children(view.map(|_| self.menu_button(cx)))
                    .children(self.slot_buttons(cx)),
            )
            .into_any_element()
    }

    /// The name. Pressing it is the way to change it.
    fn name(&self, view: Option<&WorkflowView>, cx: &Context<Self>) -> AnyElement {
        let Some(view) = view else {
            let title = if self.build_shown(cx).is_some() {
                BUILDING_TITLE
            } else {
                "Workflow"
            };
            return div()
                .min_w_0()
                .truncate()
                .sovra_text(TextRole::Title, cx)
                .child(
                    design::paragraph(title)
                        .id("workflow-name")
                        .test_support()
                        .role(Role::Heading)
                        .aria_label(title),
                )
                .into_any_element();
        };
        if self.renaming {
            return Input::new(&self.name_input)
                .id("workflow-name-input")
                .aria_label("Name of this workflow. Enter saves it")
                .into_any_element();
        }
        let t = design::tokens(cx);
        let title = parts::shown(self.called(view, cx));
        design::text_button("workflow-name", "", cx)
            .accessibility_label(format!("{title}. Press to rename this workflow"))
            .tooltip("Rename")
            .max_w_full()
            .justify_start()
            .py_0()
            .text_color(cx.theme().foreground)
            // On the words themselves: a button gives what is in it a size.
            .child(
                div()
                    .min_w_0()
                    .text_left()
                    .truncate()
                    .sovra_text(TextRole::Title, cx)
                    .child(title),
            )
            .on_click(cx.listener(|pane, event: &ClickEvent, window, cx| {
                // The **Stop** of a build lay near here a moment ago.
                if event.click_count() == 1 {
                    pane.begin_rename(window, cx);
                }
            }))
            .map(design::in_sight)
            .map(|name| h_flex().w_full().min_w_0().px(t.space.hair).child(name))
            .into_any_element()
    }

    /// The one line that says how it stands, with the way to what it is about.
    fn status_line(status: Status, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let b = &t.board;
        let Status {
            words,
            in_full,
            mark,
            leads_to,
        } = status;
        let words = parts::shown(words);
        let read_out = in_full.map_or_else(|| words.clone(), parts::shown);
        let sign = match mark {
            Mark::Nothing => None,
            Mark::Busy => Some((IconName::LoaderCircle, b.accent)),
            Mark::You => Some((IconName::Hand, b.you)),
            Mark::Good => Some((IconName::CircleCheck, b.done)),
            Mark::Bad => Some((IconName::CircleAlert, b.failed)),
            Mark::Clock => Some((IconName::Clock, t.text_secondary)),
        };
        let ink = match mark {
            Mark::You => b.you,
            Mark::Nothing | Mark::Busy | Mark::Good | Mark::Bad | Mark::Clock => t.text_secondary,
        };
        let line = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(t.space.compact)
            .children(sign.map(|(icon, ink)| {
                design::status_icon(icon, |icon| {
                    icon.size(b.icon_small).flex_shrink_0().text_color(ink)
                })
            }))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::Detail, cx)
                    .text_color(ink)
                    .child(design::announced(
                        design::paragraph(words)
                            .id("workflow-status")
                            .test_support()
                            .role(Role::Status)
                            .aria_label(read_out),
                    )),
            );
        line.children(leads_to.map(|leads_to| {
            let (words, name) = match leads_to {
                LeadsTo::WhatIsLeft => ("Show me", "Show me what is left to do"),
                LeadsTo::TheQuestion => ("Answer", "Go to the question"),
            };
            design::text_button("workflow-status-go", words, cx)
                .flex_shrink_0()
                .accessibility_label(name)
                .mx_0()
                .py_0()
                .on_click(cx.listener(move |pane, _, _, cx| match leads_to {
                    LeadsTo::WhatIsLeft => pane.go_to_what_is_left(cx),
                    LeadsTo::TheQuestion => pane.go_to_the_question(cx),
                }))
                .map(design::in_sight)
        }))
        .into_any_element()
    }

    /// What the line is decided from, read from the desk, the runs and the chat.
    fn status(&self, view: Option<&WorkflowView>, cx: &Context<Self>) -> Status {
        let build = self.build_shown(cx);
        if view.is_none() && build.is_none() {
            return Status {
                words: "Opening\u{2026}".to_owned(),
                in_full: None,
                mark: Mark::Busy,
                leads_to: None,
            };
        }
        let runs = self.runs(cx);
        let being_built = build.map(|build| match (build.stands, build.patience) {
            (Building::Going, Some(patience)) if !self.reading.low => {
                format!("{} {patience}", build.says)
            }
            (Building::Going | Building::NothingYet, _) => build.says,
        });
        let Some(view) = view else {
            return status::status(&Facts {
                being_built,
                ..Facts::default()
            });
        };
        let run = runs.and_then(|runs| self.run_now(runs, cx));
        let left = view.report.errors().count();
        let only_to_choose = view
            .report
            .errors()
            .all(|finding| finding.kind == FindingKind::Blank);
        let left = match left {
            0 => Left::Nothing,
            count if only_to_choose => Left::ToFillIn(count),
            count => Left::ToPutRight(count),
        };
        status::status(&Facts {
            being_built,
            run,
            left,
            waits_for_a_yes: !view.proposals.is_empty() || view.waits_to_go_live,
            helper_works: self.is_being_built(),
            last: runs.and_then(|runs| self.last_run(runs, cx)),
            next: self.next_start(&view.id, cx).filter(|_| view.on),
            paused: view.starts_by_itself && !view.on,
        })
    }

    /// The run the line is about: the one on the board, and else one of this
    /// workflow that is going.
    fn run_now(&self, runs: &RunsState, cx: &Context<Self>) -> Option<Run> {
        let needs_you = |run: &RunId| runs.questions.iter().find(|one| one.run == *run);
        let asks_in = |run: &RunId| match needs_you(run) {
            Some(question) if !self.asks_in_the_pane(cx) => {
                let elsewhere = self
                    .shell
                    .upgrade()
                    .is_some_and(|shell| shell.read(cx).asks_in_another_chat(question));
                if elsewhere {
                    AsksIn::AnotherChat
                } else {
                    AsksIn::TheChat
                }
            }
            Some(question) if self.sheet == Sheet::None => AsksIn::RightHere {
                until: question
                    .expires_at
                    .filter(|_| self.is_tight() && self.run_on_screen().as_ref() == Some(run))
                    .map(|at| words::time_first_words(&self.zone, at, crate::shell::wall_time())),
            },
            Some(_) | None => AsksIn::ThePane,
        };
        if self.running.is_pressed() {
            return Some(Run::Coming);
        }
        if self.running.shown.is_none() {
            let going = self.others_going(runs);
            let row = going
                .iter()
                .find(|row| row.needs_you)
                .or_else(|| going.first())?;
            return Some(Run::Going {
                trial: row.trial,
                needs_you: row.needs_you,
                asks_in: asks_in(&row.run),
                waits_its_turn: row.waiting_its_turn,
                until: None,
            });
        }
        let Some(run) = self.shown_in(runs) else {
            return Some(Run::Coming);
        };
        if self.looking_at_the_past() {
            let when = run.started_at.map_or_else(
                || "An older run".to_owned(),
                |at| words::when_words(&self.zone, at, crate::shell::wall_time()),
            );
            return Some(Run::Past {
                when,
                status: run.status.clone(),
            });
        }
        run.in_progress.then(|| Run::Going {
            trial: run.trial,
            // The card says it as soon as the run does, and so does this line.
            needs_you: needs_you(&run.run).is_some()
                || run
                    .steps
                    .iter()
                    .any(|step| step.state == StepState::NeedsYou),
            asks_in: asks_in(&run.run),
            waits_its_turn: run.waiting_its_turn,
            until: super::running::only_waits(run).then(|| run.status.clone()),
        })
    }

    /// The newest run that is over: the one on the board when there is one.
    fn last_run(&self, runs: &RunsState, cx: &Context<Self>) -> Option<Last> {
        let now = crate::shell::wall_time();
        let ago = |at| self.zone.ago_words(at, now);
        if let Some(run) = self.shown_in(runs).filter(|run| !run.in_progress) {
            return Some(Last {
                status: run.status.clone(),
                ago: ago(run.ended_at.or(run.started_at)?),
                trial: run.trial,
            });
        }
        let row = self
            .listed_runs(cx)?
            .runs
            .iter()
            .find(|row| !row.in_progress && !row.trial)?;
        Some(Last {
            status: row.status.clone(),
            ago: ago(row.ended_at.or(row.started_at)?),
            trial: false,
        })
    }

    /// When it starts next by itself: "Next: Monday 28 December at 8:00."
    fn next_start(&self, workflow: &WorkflowId, cx: &Context<Self>) -> Option<String> {
        let shell = self.shell.upgrade()?;
        let workspace = shell.read(cx).workspace();
        let next = workspace.workflow_runs.next_start(workflow)?;
        Some(next.words(&self.zone, workspace.now()))
    }

    /// The switch, for a workflow that starts by itself. One that is run by
    /// hand has none: there is nothing it would switch.
    fn switch(&self, view: &WorkflowView, cx: &Context<Self>) -> Option<AnyElement> {
        if !view.starts_by_itself || self.looking_at_the_past() || self.build_shown(cx).is_some() {
            return None;
        }
        let on = view.on;
        // The switch is pressed for the workflow that was drawn with it.
        let read = view.hash;
        Some(
            div()
                .id("workflow-on-place")
                .flex_shrink_0()
                .px(design::tokens(cx).space.compact)
                .child(
                    Switch::new("workflow-on")
                        .checked(on)
                        .accessibility_label(if on {
                            "It starts by itself. Switch that off"
                        } else {
                            "It does not start by itself now. Switch that on"
                        })
                        .tooltip(if on {
                            "Starts by itself"
                        } else {
                            "Does not start by itself"
                        })
                        .on_click(cx.listener(move |pane, wanted: &bool, _, cx| {
                            if *wanted {
                                pane.turn_on(read, false, cx);
                            } else {
                                pane.turn_off(cx);
                            }
                        })),
                )
                .map(design::group_in_sight)
                .into_any_element(),
        )
    }

    /// A button with words beside the name, or its sign alone where the pane has no room
    /// for both. The one that matters is `loud`. Who hears it hears its name either way.
    pub(super) fn beside_the_name(
        &self,
        id: &'static str,
        sign: IconName,
        words: impl Into<SharedString>,
        loud: bool,
        cx: &Context<Self>,
    ) -> Button {
        let b = design::tokens(cx).board;
        let words = words.into();
        let shown = if self.reading.narrow {
            SharedString::default()
        } else {
            words.clone()
        };
        let button = if loud {
            design::action_button(id, shown, cx)
        } else {
            design::calm_button(id, shown, cx)
        };
        button
            .flex_shrink_0()
            .icon(Icon::new(sign).size(b.icon_small))
            .when(self.reading.narrow, |button| {
                button.size(b.action).px_0().tooltip(words)
            })
    }

    /// The one button: **Run**, and **Stop** while something of this workflow
    /// goes. Over an older run it leads back to the workflow as it is now.
    fn main_button(&self, view: Option<&WorkflowView>, cx: &Context<Self>) -> Option<AnyElement> {
        if let Some(build) = self.build_shown(cx) {
            return match build.stands {
                Building::Going => self.stop_building(cx),
                Building::NothingYet => Some(self.carry_on_button(cx)),
            };
        }
        let view = view?;
        if self.looking_at_the_past() {
            return Some(
                self.beside_the_name(
                    "workflow-back-to-now",
                    IconName::ArrowLeft,
                    "Back to now",
                    true,
                    cx,
                )
                .accessibility_label("Back to now: the workflow as it is, to work on")
                .on_click(cx.listener(|pane, _, _, cx| pane.leave_run(cx)))
                .map(design::in_sight)
                .into_any_element(),
            );
        }
        let runs = self.runs(cx);
        let going = runs.and_then(|runs| self.to_stop(runs));
        if let Some((what, many)) = going {
            let name = match (&what, many) {
                (Stops::All(_), many) => format!("Stop all {many} runs"),
                (Stops::One(_), _) => "Stop this run".to_owned(),
            };
            let label = if self.running.is_stopping() {
                "Stopping\u{2026}".to_owned()
            } else if many > 1 {
                name.clone()
            } else {
                "Stop".to_owned()
            };
            return Some(
                self.beside_the_name("workflow-stop", IconName::Square, label, false, cx)
                    .accessibility_label(name)
                    .on_click(cx.listener(move |pane, _, _, cx| pane.stop(what.clone(), cx)))
                    .map(design::in_sight)
                    .into_any_element(),
            );
        }
        let pressed = self.running.is_pressed();
        let again = runs
            .and_then(|runs| self.shown_in(runs))
            .is_some_and(|run| !run.in_progress);
        let read = view.hash;
        Some(
            div()
                .relative()
                .flex_shrink_0()
                .child(self.run_at.probe())
                .child(
                    self.beside_the_name(
                        "workflow-run",
                        IconName::Play,
                        if pressed {
                            "Starting\u{2026}"
                        } else if again {
                            "Run again"
                        } else {
                            "Run"
                        },
                        true,
                        cx,
                    )
                    .disabled(pressed)
                    .accessibility_label("Run this workflow now")
                    .on_click(cx.listener(move |pane, event: &ClickEvent, _, cx| {
                        // A double click is one press, however soon the first
                        // is over.
                        if event.click_count() == 1 {
                            pane.press_run(read, cx);
                        }
                    }))
                    .map(design::in_sight),
                )
                .into_any_element(),
        )
    }

    fn menu_button(&self, cx: &Context<Self>) -> AnyElement {
        div()
            .relative()
            .flex_shrink_0()
            .child(self.menu_at.probe())
            .child(
                design::quiet_icon_button(
                    "workflow-more",
                    IconName::Ellipsis,
                    "More you can do with this workflow",
                    cx,
                )
                .toggled(self.menu_open)
                .on_click(parts::pressed_once(cx.listener(|pane, _, _, cx| {
                    pane.running.stay();
                    pane.asking = None;
                    pane.menu_open = !pane.menu_open;
                    pane.keyboard = Some(if pane.menu_open {
                        Keyboard::Menu
                    } else {
                        Keyboard::Pane
                    });
                    cx.notify();
                })))
                .map(design::in_sight),
            )
            .into_any_element()
    }

    /// Full size, and Close, or Back to chat where the pane covers it. They are
    /// always the last.
    fn slot_buttons(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let (docked, full) = self.shell.upgrade().map_or((false, false), |shell| {
            let side = &shell.read(cx).side;
            (side.docked(), side.is_full(SidePane::Workflow))
        });
        let slot = |change: fn(&mut Shell, &mut Context<Shell>)| {
            let shell = self.shell.clone();
            move |_: &ClickEvent, _: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
                // The shell owns the slot, and it changes the pane in turn, so
                // this runs outside the pane's own update.
                shell.update(cx, change).ok();
            }
        };
        let mut buttons = Vec::new();
        // A pane that covers the chat already has all the room.
        if docked {
            buttons.push(
                design::quiet_icon_button(
                    "workflow-full",
                    if full {
                        IconName::Minimize2
                    } else {
                        IconName::Maximize2
                    },
                    if full {
                        "Show the chat beside it"
                    } else {
                        "Make it fill the window"
                    },
                    cx,
                )
                .on_click(slot(|shell, cx| {
                    shell.toggle_side_pane_full(SidePane::Workflow, cx);
                }))
                .map(design::in_sight)
                .into_any_element(),
            );
        }
        // **Close** on a card can lie where this one is a moment later. Two
        // quick presses there mean that one.
        let leave = parts::pressed_once(slot(Shell::leave_workflow));
        buttons.push(if docked {
            design::quiet_icon_button("workflow-close", IconName::X, "Close this workflow", cx)
                .on_click(leave)
                .map(design::in_sight)
                .into_any_element()
        } else if self.is_asked_in_chat(cx) {
            // The helper waits for an answer in the chat under this pane.
            self.beside_the_name(
                "workflow-close",
                IconName::MessageSquare,
                "Back to chat",
                true,
                cx,
            )
            .accessibility_label("Back to chat")
            .on_click(leave)
            .map(design::in_sight)
            .into_any_element()
        } else {
            design::quiet_icon_button("workflow-close", IconName::X, "Back to chat", cx)
                .on_click(leave)
                .map(design::in_sight)
                .into_any_element()
        });
        buttons
    }
}
