//! The bands at the top of the pane: a change Sovra's helper suggested that
//! waits for an answer, and changes that are not in use yet.

use gpui_kit::component::{Disableable as _, button::ButtonVariants, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::workflow_desk::{DeskCommand, StaysOff, WorkflowView};
use sovra_core::workflows::Sentence;

use super::WorkflowPane;
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::workflow_panel::parts::{self, Sign, Tone};
use crate::workflow_panel::words::{self, LineMark};

impl WorkflowPane {
    /// The oldest suggestion that waits: what it would let the workflow do,
    /// the steps before and after, and the two answers side by side.
    pub(super) fn proposal_band(view: &WorkflowView, cx: &Context<Self>) -> Option<AnyElement> {
        let proposal = view.proposals.first()?;
        let t = design::tokens(cx);
        let waiting = view.proposals.len();
        let id = proposal.id;
        let answer = |label: &'static str, name: &'static str, accept: bool| {
            // The same size and the same look: saying no is as easy as yes.
            design::button(name, label, cx)
                .flex_1()
                .on_click(cx.listener(move |pane, _, _, cx| {
                    if accept {
                        pane.accept(id, cx);
                    } else {
                        // A no changes nothing, whatever was read.
                        pane.ask(
                            |workflow| DeskCommand::DeclineProposal {
                                id: workflow,
                                proposal: id,
                            },
                            cx,
                        );
                    }
                }))
                .map(design::in_sight)
        };
        Some(
            v_flex()
                .id("workflow-proposal")
                .test_support()
                .role(Role::Group)
                .aria_label("A change Sovra's helper suggests")
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .gap(t.space.small)
                .p(t.space.medium)
                .sovra_surface(Surface::HeroBanner, cx)
                .child(parts::said(
                    "workflow-proposal-title",
                    "Sovra's helper suggests a change that lets this workflow do more",
                    Role::Heading,
                    Tone::Plain,
                    cx,
                ))
                .children((waiting > 1).then(|| {
                    parts::words(
                        "workflow-proposal-count",
                        format!("1 of {waiting}. The others wait behind this one."),
                        Role::Note,
                        TextRole::Caption,
                        Tone::Quiet,
                        cx,
                    )
                }))
                // What it widens comes first, and by itself.
                .children(proposal.widens.iter().enumerate().map(|(at, more)| {
                    parts::signed(
                        ("workflow-proposal-widens", at),
                        Sign::CanDo,
                        more.words.clone(),
                        cx,
                    )
                }))
                .child(Self::before_and_after(
                    ("workflow-proposal-before", "Now", &proposal.before),
                    (
                        "workflow-proposal-after",
                        "With this change",
                        &proposal.after,
                    ),
                    cx,
                ))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap(t.space.small)
                        .child(answer("Accept", "workflow-proposal-accept", true))
                        .child(answer("Decline", "workflow-proposal-decline", false)),
                )
                .into_any_element(),
        )
    }

    /// The steps before and after a change, each list with its name and title
    /// in its own scrolling box, so a long workflow never pushes the answers
    /// out of reach.
    fn before_and_after(
        (before_name, before_title, before): (&'static str, &'static str, &[Sentence]),
        (after_name, after_title, after): (&'static str, &'static str, &[Sentence]),
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let taken_out = words::mark_lines(before, after, LineMark::TakenOut);
        let new = words::mark_lines(after, before, LineMark::New);
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_start()
            .gap(t.space.small)
            .child(Self::lines(
                before_name,
                before_title,
                before,
                &taken_out,
                cx,
            ))
            .child(Self::lines(after_name, after_title, after, &new, cx))
            .into_any_element()
    }

    fn lines(
        name: &'static str,
        title: &'static str,
        lines: &[Sentence],
        marks: &[LineMark],
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let line_id = |at: usize| ElementId::Name(SharedString::from(format!("{name}-line-{at}")));
        v_flex()
            .id(name)
            .test_support()
            .role(Role::Group)
            .aria_label(title)
            .flex_1()
            .min_w_0()
            .flex_basis(t.layout.card_min_width)
            .gap(t.space.hair)
            .p(t.space.small)
            .sovra_surface(Surface::Matte, cx)
            .child(
                div()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(title),
            )
            .child(
                v_flex()
                    .id(SharedString::from(format!("{name}-scroll")))
                    .w_full()
                    .min_w_0()
                    .max_h(t.workflow.pane_list_max_height)
                    .overflow_y_scroll()
                    .gap(t.space.hair)
                    .children(
                        lines
                            .iter()
                            .zip(marks)
                            .enumerate()
                            .map(|(at, (line, mark))| {
                                let text = words::numbered(line);
                                // The mark is a word in front of the line and part of
                                // what is read out, never a colour alone.
                                let read = match mark.word() {
                                    Some(word) => format!("{word}: {text}"),
                                    None => text.clone(),
                                };
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .items_start()
                                    .gap(t.space.compact)
                                    .pl(t.space.medium * depth(line))
                                    .children(mark.word().map(|word| {
                                        parts::tag(
                                            SharedString::from(format!("{name}-mark-{at}")),
                                            word,
                                            true,
                                            cx,
                                        )
                                    }))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .sovra_text(TextRole::Body, cx)
                                            .child(
                                                design::paragraph(text)
                                                    .id(line_id(at))
                                                    .test_support()
                                                    .role(Role::ListItem)
                                                    .aria_label(read),
                                            ),
                                    )
                            }),
                    ),
            )
            .into_any_element()
    }

    /// On, and changed since it was turned on: what the changes let it do,
    /// and the way to put them into use.
    pub(super) fn changes_band(
        &self,
        view: &WorkflowView,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !view.changes_not_in_use {
            return None;
        }
        let t = design::tokens(cx);
        let blocked = !view.turn_on_blockers.is_empty();
        // What reads differently from the version in use. A new name alone
        // changes no line, and then there is nothing to put side by side.
        let differs = match &view.in_use_reads {
            Some(Ok(in_use)) if *in_use != view.sentences => Some(in_use),
            Some(Ok(_) | Err(_)) | None => None,
        };
        Some(
            v_flex()
                .id("workflow-changes")
                .test_support()
                .role(Role::Group)
                .aria_label("Changes not in use yet")
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .gap(t.space.small)
                .p(t.space.medium)
                .sovra_surface(Surface::Subtle, cx)
                .child(parts::heading(
                    "workflow-changes-title",
                    "Changes not in use yet",
                    cx,
                ))
                .child(parts::words(
                    "workflow-changes-what",
                    match &view.in_use_reads {
                        // Nothing is known of what differs, and the version in
                        // use is not run either: the desk says why.
                        Some(Err(why)) => why.clone(),
                        // Other words in a question, another file in the same
                        // folder, a step taken out or another order let it
                        // do no more, and are changes all the same.
                        Some(Ok(_)) | None if view.widened_since_on.is_empty() => {
                            "The workflow still runs as it was when you turned it on. Nothing \
                             here lets it do more than that. Read the steps before you use this \
                             version."
                                .to_owned()
                        }
                        Some(Ok(_)) | None => {
                            "The workflow still runs as it was when you turned it on. The \
                             version here can do more:"
                                .to_owned()
                        }
                    },
                    Role::Note,
                    TextRole::Body,
                    Tone::Plain,
                    cx,
                ))
                .children(view.widened_since_on.iter().enumerate().map(|(at, more)| {
                    parts::signed(
                        ("workflow-changes-widens", at),
                        Sign::CanDo,
                        more.words.clone(),
                        cx,
                    )
                }))
                .children(differs.map(|in_use| {
                    Self::before_and_after(
                        ("workflow-changes-in-use", "The version in use", in_use),
                        ("workflow-changes-here", "The version here", &view.sentences),
                        cx,
                    )
                }))
                .child(
                    h_flex().w_full().min_w_0().flex_wrap().child(
                        design::button("workflow-use-version", "Use this version", cx)
                            // Under a run on screen it is out of sight, and
                            // the way to it stands out in the row above.
                            .when(!self.looking_at_a_run(), ButtonVariants::primary)
                            .disabled(blocked)
                            .on_click(cx.listener(|pane, _, _, cx| pane.use_this_version(cx)))
                            .map(design::in_sight),
                    ),
                )
                .children(blocked.then(|| {
                    parts::words(
                        "workflow-changes-blocked",
                        not_yet(view),
                        Role::Note,
                        TextRole::Body,
                        Tone::Quiet,
                        cx,
                    )
                }))
                .into_any_element(),
        )
    }
}

/// Why **Use this version** cannot be pressed. When only a try is missing it
/// says so here: **Try it** stands in the row above.
fn not_yet(view: &WorkflowView) -> &'static str {
    let only = |kinds: &[StaysOff]| {
        view.turn_on_blockers
            .iter()
            .all(|reason| kinds.contains(&reason.kind))
    };
    if only(&[StaysOff::NotTried]) {
        "Try it once before you use this version. Press Try it."
    } else if only(&[StaysOff::NotTried, StaysOff::TryEndedEarly]) {
        "The last try ended early. Press Try it and go to its end before you use this version."
    } else if only(&[StaysOff::NotTried, StaysOff::TryFailed]) {
        "The last try did not work, so this version cannot be used yet. Fix what it showed and \
         press Try it again."
    } else {
        "This version cannot be used yet. What stops it is listed under “What this can do”."
    }
}

/// How far in a line sits, as a number to multiply a space by.
fn depth(line: &Sentence) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a step is never more than a handful of Ifs deep"
    )]
    let depth = line.depth.min(8) as f32;
    depth
}
