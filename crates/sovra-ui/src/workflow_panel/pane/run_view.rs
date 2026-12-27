//! A run on screen, live or long over: how it stands, and its steps in the
//! picture and in the list.
//!
//! While a run is looked at, the picture and the list show the workflow the
//! run was made from, which can be another version than the one being worked
//! on, and neither can be changed. **Back to editing** in the bar over the
//! pane (`running.rs`) puts the workflow as it is now back.

use std::borrow::Cow;
use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
};
use sovra_core::workflow_desk::WorkflowView;
use sovra_core::workflow_runs::{MadeFrom, RunWatch, RunsState};
use sovra_core::workflows::{
    FlowScene, Report, RunId, Sentence, StepId, StepView, TryEnd, layout, sentences,
};

use super::{Tab, WorkflowPane};
use crate::design::{self, SovraStyled as _, Surface, TextRole, WidthClass};
use crate::workflow_panel::apps::{uses_an_app, what_a_try_does, what_a_try_is};
use crate::workflow_panel::flow_canvas::PictureFor;
use crate::workflow_panel::parts::{self, Sign, Tone};
use crate::workflow_panel::run_step::Around;
use crate::workflow_panel::{RunSteps, StepState, WorkflowApps, run_step, words};

/// What the picture and the list show.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) enum Drawn {
    /// The workflow as it is now, to be worked on.
    #[default]
    Working,
    /// The workflow a run was made from, and its sentences.
    Run { run: RunId, lines: Vec<Sentence> },
}

impl WorkflowPane {
    /// Whether a run is looked at, so nothing here can be changed.
    pub(super) const fn looking_at_a_run(&self) -> bool {
        self.running.shown.is_some()
    }

    /// The apps a try of the workflow the run on screen was made from really looks in.
    pub(super) fn run_looks_in(&self, runs: &RunsState) -> Vec<String> {
        runs.made_from()
            .and_then(MadeFrom::definition)
            .map(|definition| self.apps.a_try_looks_in(definition))
            .unwrap_or_default()
    }

    /// Draws the run that is looked at in the picture and the list, each step
    /// with its state. Nothing changes while the run has not arrived.
    pub(super) fn draw_run(&mut self, runs: &RunsState, cx: &mut Context<Self>) {
        let Some(watched) = self.shown_in(runs) else {
            return;
        };
        let made_from = runs.made_from().and_then(MadeFrom::definition);
        let in_apps = made_from.map(|definition| self.apps.of_steps(definition));
        let steps = RunSteps::new(
            &watched.steps,
            self.zone.clone(),
            Rc::new(in_apps.unwrap_or_default()),
            watched.trial,
        );
        let run = watched.run.clone();
        let states = watched
            .steps
            .iter()
            .map(|step| (step.step.clone(), StepState::from(step.state)))
            .collect();
        let drawn = matches!(&self.drawn, Drawn::Run { run: of, .. } if *of == run);
        if !drawn && let Some(definition) = made_from {
            let lines = sentences(definition, self.apps.actions(), &self.zone);
            let scene = layout(definition, self.apps.actions(), &self.zone);
            if self
                .selected
                .as_ref()
                .is_some_and(|step| definition.find(step).is_none())
            {
                self.select(None, cx);
            }
            self.list.update(cx, |list, cx| {
                list.set_editable(false, cx);
                // What the checker finds is about working on it.
                list.set_workflow(definition, &lines, &Report::default(), &scene, cx);
            });
            self.canvas.update(cx, |canvas, cx| {
                canvas.set_editable(false, cx);
                canvas.set_scene(scene, cx);
            });
            self.drawn = Drawn::Run { run, lines };
        } else if !drawn {
            // Sovra no longer has the workflow this run was made from, so
            // there is nothing to show its steps on.
            return;
        }
        self.list
            .update(cx, |list, cx| list.set_run(Some(steps), cx));
        self.canvas
            .update(cx, |canvas, cx| canvas.set_states(states, cx));
    }

    /// Puts the workflow as it is now back once no run is looked at, however
    /// that came about. Called as the pane is drawn.
    pub(super) fn settle_drawing(&mut self, cx: &mut Context<Self>) {
        if self.looking_at_a_run() || self.drawn == Drawn::Working {
            return;
        }
        if let Some(view) = self.open_view(cx).cloned() {
            let scene = layout(&view.definition, self.apps.actions(), &self.zone);
            self.draw_working(&view, scene, cx);
        }
    }

    /// Draws the workflow as it is now in the picture and the list, to be
    /// worked on.
    pub(super) fn draw_working(
        &mut self,
        view: &WorkflowView,
        scene: FlowScene,
        cx: &mut Context<Self>,
    ) {
        self.drawn = Drawn::Working;
        if self
            .selected
            .as_ref()
            .is_some_and(|step| view.definition.find(step).is_none())
        {
            self.selected = None;
        }
        let selected = self.selected.clone();
        let picture = self.picture_for(view);
        let (newest, drawing) = (self.newest(), self.drawing(&view.definition));
        // The desk's own sentences, except where an app is in them: the list then says
        // what the picture beside it says, however lately the app changed.
        let lines = if uses_an_app(&view.definition) {
            Cow::Owned(sentences(&view.definition, self.apps.actions(), &self.zone))
        } else {
            Cow::Borrowed(&view.sentences)
        };
        self.list.update(cx, |list, cx| {
            list.set_editable(true, cx);
            list.set_run(None, cx);
            list.set_workflow(&view.definition, &lines, &view.report, &scene, cx);
            list.set_selected(selected.clone(), cx);
        });
        self.canvas.update(cx, |canvas, cx| {
            canvas.set_editable(picture != PictureFor::Building, cx);
            canvas.set_states(std::collections::HashMap::new(), cx);
            match picture {
                PictureFor::Work => canvas.set_scene(scene, cx),
                PictureFor::FirstLook | PictureFor::Building => {
                    canvas.set_drawing(drawing, picture, newest, cx);
                }
            }
            canvas.set_selected(selected, cx);
        });
    }

    // -----------------------------------------------------------------------
    // Drawing
    // -----------------------------------------------------------------------

    /// How the run stands, in its own words, and when it is a try that ended,
    /// whether it worked and what it could not check.
    pub(super) fn run_card(&self, view: &WorkflowView, cx: &Context<Self>) -> Option<AnyElement> {
        let shown = self.running.shown.as_ref()?;
        let runs = self.runs(cx)?;
        let t = design::tokens(cx);
        let looks_in = self.run_looks_in(runs);
        let card = v_flex()
            .id("workflow-run-card")
            .test_support()
            .role(Role::Group)
            .aria_label(if shown.trial {
                what_a_try_is(&looks_in)
            } else {
                "This run"
            })
            .w_full()
            .max_w(t.layout.reading_width)
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.compact)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx);
        let Some(watched) = self.shown_in(runs) else {
            return Some(
                card.child(parts::said(
                    "workflow-run-status",
                    "Opening this run…",
                    Role::Status,
                    Tone::Quiet,
                    cx,
                ))
                .into_any_element(),
            );
        };
        let not_kept = match runs.made_from() {
            Some(MadeFrom::NotKept { words }) => Some(words.clone()),
            Some(MadeFrom::Kept(_)) | None => None,
        };
        Some(
            card.child(parts::said(
                "workflow-run-status",
                watched.status.clone(),
                Role::Status,
                Tone::Plain,
                cx,
            ))
            .children(about_words(watched, &self.zone).map(|about| {
                parts::words(
                    "workflow-run-about",
                    about,
                    Role::Note,
                    TextRole::Caption,
                    Tone::Quiet,
                    cx,
                )
            }))
            // Once it has ended, what it did not do is said with how it went.
            .children((watched.trial && watched.in_progress).then(|| {
                parts::words(
                    "workflow-run-simulated",
                    if looks_in.is_empty() {
                        "This is a try. Nothing is changed and nothing is sent.".to_owned()
                    } else {
                        format!("This is a try. {}", what_a_try_does(&looks_in))
                    },
                    Role::Note,
                    TextRole::Body,
                    Tone::Plain,
                    cx,
                )
            }))
            .children(
                [
                    ("workflow-run-damage", watched.damage.as_ref()),
                    ("workflow-run-set-aside", watched.set_aside.as_ref()),
                ]
                .into_iter()
                .filter_map(|(id, words)| {
                    Some(parts::said(
                        id,
                        words?.clone(),
                        Role::Alert,
                        Tone::Plain,
                        cx,
                    ))
                }),
            )
            .children(not_kept.map(|words| {
                parts::words(
                    "workflow-run-not-kept",
                    words,
                    Role::Note,
                    TextRole::Body,
                    Tone::Plain,
                    cx,
                )
            }))
            .children(
                watched
                    .definition
                    .filter(|made_from| *made_from != view.hash)
                    .map(|_| {
                        parts::words(
                            "workflow-run-other-version",
                            if watched.trial {
                                "You have changed the workflow since this try. Its steps are \
                                 shown as they were tried."
                            } else {
                                "The workflow is not the same any more. The steps of this run \
                                 are shown as they were when it started."
                            },
                            Role::Note,
                            TextRole::Caption,
                            Tone::Quiet,
                            cx,
                        )
                    }),
            )
            .children(self.others_line(cx))
            .children(Self::trial_end(watched, cx))
            .into_any_element(),
        )
    }

    /// For a try that has ended: whether it worked, why not, and what it did
    /// and did not check, in the core's own sentences.
    fn trial_end(watched: &RunWatch, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut parts_ = Vec::new();
        if let Some(result) = &watched.trial_result {
            let (words, sign) = how_a_try_ended(result.end());
            parts_.push(parts::heading("workflow-run-result", words, cx).into_any_element());
            // Why it ended early, and what to do to see the rest. It stands
            // in no other place of the run.
            parts_.extend(result.ended_early.as_ref().map(|early| {
                parts::words(
                    "workflow-run-ended-early",
                    early.words.clone(),
                    Role::Note,
                    TextRole::Body,
                    Tone::Plain,
                    cx,
                )
                .into_any_element()
            }));
            parts_.extend(result.problems.iter().enumerate().map(|(at, problem)| {
                parts::signed(("workflow-run-problem", at), sign, problem.clone(), cx)
                    .into_any_element()
            }));
        }
        if !watched.trial_notes.is_empty() {
            parts_.push(
                parts::words(
                    "workflow-run-notes",
                    "What the try did and did not check",
                    Role::Heading,
                    TextRole::Body,
                    Tone::Quiet,
                    cx,
                )
                .into_any_element(),
            );
            parts_.extend(watched.trial_notes.iter().enumerate().map(|(at, note)| {
                parts::words(
                    ("workflow-run-note", at),
                    note.text.clone(),
                    Role::ListItem,
                    TextRole::Body,
                    Tone::Plain,
                    cx,
                )
                .into_any_element()
            }));
        }
        parts_
    }

    /// Whether the run that is looked at has steps to show. It has none when
    /// Sovra no longer has the workflow it was made from.
    pub(super) fn has_steps_to_show(&self, cx: &Context<Self>) -> bool {
        !self.looking_at_a_run()
            || self
                .runs(cx)
                .and_then(RunsState::made_from)
                .is_none_or(|made_from| made_from.definition().is_some())
    }

    /// The step that is picked in the picture, as the run has it. The list
    /// says the same under each step, so it is for the picture alone.
    pub(super) fn run_step(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let Drawn::Run { lines, .. } = &self.drawn else {
            return None;
        };
        if self.tab(cx) != Tab::Flow {
            return None;
        }
        let watched = self.shown_in(self.runs(cx)?)?;
        let t = design::tokens(cx);
        let frame = v_flex()
            .id("workflow-run-step")
            .test_support()
            .min_w_0()
            .min_h_0()
            .gap(t.space.compact)
            .p(t.space.small)
            .rounded(t.radius.card)
            .border_1()
            .border_color(cx.theme().border)
            .sovra_surface(Surface::Matte, cx);
        let frame = if self.width_class >= WidthClass::Expanded {
            frame
                .flex_shrink_0()
                .w(t.workflow.pane_editor_width)
                .overflow_y_scroll()
        } else {
            frame.w_full().flex_shrink_0()
        };
        let picked = self
            .selected
            .as_ref()
            .and_then(|step| find(&watched.steps, step));
        let Some(step) = picked else {
            return Some(
                frame
                    .child(parts::words(
                        "workflow-run-hint",
                        if watched.trial {
                            "Press a step to see what it would do."
                        } else {
                            "Press a step to see what it did."
                        },
                        Role::Note,
                        TextRole::Body,
                        Tone::Quiet,
                        cx,
                    ))
                    .into_any_element(),
            );
        };
        let app = runs_app(&self.apps, self.runs(cx), &step.step);
        let around = Around {
            zone: &self.zone,
            app: app.as_deref(),
            trial: watched.trial,
        };
        let sentence = lines
            .iter()
            .find(|line| line.step.as_ref() == Some(&step.step))
            .map(words::numbered)
            .unwrap_or_default();
        Some(
            frame
                .child(h_flex().w_full().min_w_0().child(parts::heading(
                    "workflow-run-step-title",
                    sentence,
                    cx,
                )))
                .child(run_step::state_tag(
                    SharedString::from("workflow-run-step-state"),
                    step,
                    around,
                    cx,
                ))
                .children(run_step::details("workflow-run-step", step, around, cx))
                .into_any_element(),
        )
    }
}

/// The heading over the end of a try, and the sign the reasons under it take.
/// Only a try that did not work has something to put right: when nobody
/// answered, or a person said no or stopped it, the workflow did as it says.
const fn how_a_try_ended(end: TryEnd) -> (&'static str, Sign) {
    match end {
        TryEnd::Worked => ("The try worked", Sign::WorthKnowing),
        TryEnd::DidNotWork => ("The try did not work", Sign::ToFix),
        TryEnd::NobodyAnswered | TryEnd::SaidNo | TryEnd::Stopped => {
            ("The try ended early", Sign::WorthKnowing)
        }
    }
}

/// The connected app `step` of the run on screen is in, when it is in one.
fn runs_app(apps: &WorkflowApps, runs: Option<&RunsState>, step: &StepId) -> Option<String> {
    let definition = runs?.made_from().and_then(MadeFrom::definition)?;
    apps.of_steps(definition).remove(step)
}

fn find<'a>(steps: &'a [StepView], step: &StepId) -> Option<&'a StepView> {
    steps.iter().find(|one| one.step == *step)
}

fn about_words(watched: &RunWatch, zone: &sovra_core::LocalZone) -> Option<String> {
    let said = words::run_words(
        watched.started_by.as_ref(),
        watched.started_at,
        watched.ended_at,
        zone,
    );
    (!said.is_empty()).then_some(said)
}
