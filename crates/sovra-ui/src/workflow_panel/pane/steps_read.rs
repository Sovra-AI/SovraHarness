//! The workflow read as steps: the same sentences the picture shows, as a
//! list, with what is still blank and what the checker found beside each step.
//!
//! The picture is never the only way to read a workflow. This list is plain
//! text in reading order, so a screen reader, a paired phone and a person at
//! a large text size all get the whole of it.

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, button::ButtonVariants as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::workflow_desk::WorkflowView;
use sovra_core::workflows::{Finding, FindingKind, Sentence, Severity, StepId};

use super::WorkflowPane;
use crate::design::{self, SovraStyled as _, TextRole};
use crate::workflow_panel::parts::{self, Sign, Tone};
use crate::workflow_panel::words;

/// The sign a finding is shown with.
pub(super) const fn sign_of(finding: &Finding) -> Sign {
    match (finding.severity, finding.kind) {
        (Severity::Warning, _) => Sign::WorthKnowing,
        (Severity::Error, FindingKind::Blank) => Sign::ToFillIn,
        (Severity::Error, _) => Sign::ToFix,
    }
}

/// What the checker found about `step`, or about the workflow as a whole for
/// `None`, in the order it found them.
pub(super) fn findings_for<'a>(
    view: &'a WorkflowView,
    step: Option<&'a StepId>,
) -> impl Iterator<Item = &'a Finding> {
    view.report
        .findings
        .iter()
        .filter(move |finding| finding.step.as_ref() == step)
}

impl WorkflowPane {
    /// One line under the picture about the step that is picked: what it
    /// still needs. It is where a person looks after adding a step.
    pub(super) fn picked_line(
        &self,
        view: &WorkflowView,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let step = self.selected.as_ref()?;
        let line = view
            .sentences
            .iter()
            .find(|line| line.step.as_ref() == Some(step))?;
        let t = design::tokens(cx);
        let found: Vec<&Finding> = findings_for(view, Some(step))
            .filter(|finding| finding.severity == Severity::Error)
            .collect();
        let said = if found.is_empty() {
            format!("Picked: {}", words::numbered(line))
        } else {
            format!("Picked: {} It is not finished yet.", words::numbered(line))
        };
        Some(
            v_flex()
                .id("workflow-picked")
                .test_support()
                .role(Role::Group)
                .aria_label("The step you picked")
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .gap(t.space.hair)
                .child(parts::said(
                    "workflow-picked-line",
                    said,
                    Role::Status,
                    Tone::Plain,
                    cx,
                ))
                .children(found.into_iter().enumerate().map(|(at, finding)| {
                    parts::signed(
                        ("workflow-picked-finding", at),
                        sign_of(finding),
                        finding.message.clone(),
                        cx,
                    )
                }))
                .into_any_element(),
        )
    }

    pub(super) fn steps_read(&self, view: &WorkflowView, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let open = self.steps_unfolded();
        let toggle = design::button("workflow-read-steps", "", cx)
            .ghost()
            .accessibility_label(if open {
                "Read it as steps. Showing. Press to hide"
            } else {
                "Read it as steps. Hidden. Press to show"
            })
            .justify_start()
            .gap(t.space.compact)
            .child(
                Icon::new(if open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .size(t.layout.icon_small)
                .flex_shrink_0(),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::Body, cx)
                    .child("Read it as steps"),
            )
            .on_click(cx.listener(|pane, _, _, cx| {
                pane.steps_open = Some(!pane.steps_unfolded());
                cx.notify();
            }));
        let mut section = v_flex()
            .id("workflow-steps")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.compact)
            .child(h_flex().w_full().min_w_0().child(toggle));
        if !open {
            return section.into_any_element();
        }
        let mut list = v_flex()
            .id("workflow-steps-list")
            .test_support()
            .role(Role::List)
            .aria_label("This workflow, step by step")
            .w_full()
            .min_w_0()
            .max_w(t.layout.reading_width)
            .gap(t.space.compact);
        // What is wrong with the workflow as a whole comes before its steps.
        for (at, finding) in findings_for(view, None).enumerate() {
            list = list.child(parts::signed(
                ("workflow-steps-whole", at),
                sign_of(finding),
                finding.message.clone(),
                cx,
            ));
        }
        for (at, line) in view.sentences.iter().enumerate() {
            list = list.child(Self::step_line(at, line, view, cx));
        }
        section = section.child(list);
        section.into_any_element()
    }

    fn step_line(
        at: usize,
        line: &Sentence,
        view: &WorkflowView,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let text = words::numbered(line);
        #[expect(
            clippy::cast_precision_loss,
            reason = "a step is never more than a handful of Ifs deep"
        )]
        let depth = line.depth.min(8) as f32;
        let found = line
            .step
            .as_ref()
            .into_iter()
            .flat_map(|step| findings_for(view, Some(step)))
            .enumerate()
            .map(|(found, finding)| {
                parts::signed(
                    ElementId::Name(SharedString::from(format!(
                        "workflow-steps-finding-{at}-{found}"
                    ))),
                    sign_of(finding),
                    finding.message.clone(),
                    cx,
                )
            });
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.hair)
            .pl(t.space.medium * depth)
            .child(parts::words(
                ("workflow-steps-line", at),
                text,
                Role::ListItem,
                TextRole::Body,
                Tone::Plain,
                cx,
            ))
            .children(found)
            .into_any_element()
    }
}
