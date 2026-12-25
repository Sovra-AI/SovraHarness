//! One step of a run, as a person reads it: where it stands, and under that
//! what it did or why it did not work. In a try, a step that was shown and
//! not done says what it would do, with exactly what it would be given, where
//! each value will come from, what would put it back and which answer that
//! rests on.
//!
//! Every sentence about a step is written by `sovra_core::workflows::run_view`
//! and shown as it is. The step list and the card beside the picture both draw
//! a step through this file, so the two cannot say it two ways.

use std::fmt::Write as _;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::LocalZone;
use sovra_core::workflows::{StepView, WouldInput, WouldView};

use super::flow_canvas::{StepState, state_ink};
use super::parts::{self, Tone, shown};
use super::words;
use crate::design::{self, SovraStyled as _, TextRole};

/// "File: invoice.pdf".
fn given_words(given: &WouldInput) -> String {
    let mut letters = given.name.chars();
    let name: String = letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    });
    format!("{name}: {}", given.shown)
}

/// When a step started, how long it took and how often it was tried. `None`
/// for a step that has not started.
fn time_words(step: &StepView, zone: &LocalZone) -> Option<String> {
    let started = step.started_at?;
    let mut said = format!("Started {}", words::when_words(zone, started));
    if let Some(ended) = step.ended_at {
        said.push_str(" and took ");
        said.push_str(&words::took_words(started, ended));
    }
    said.push('.');
    if step.tries > 1 {
        // Writing into a string cannot fail.
        let _ = write!(said, " Tried {} times.", step.tries);
    }
    Some(said)
}

/// Everything about a step of a run as sentences, for a screen reader and a
/// phone: its state first.
pub(super) fn said(step: &StepView, zone: &LocalZone) -> Vec<String> {
    let mut said = vec![format!("{}.", step.state.words())];
    let Some(would) = &step.would else {
        said.extend(step.why.clone());
        said.extend(time_words(step, zone));
        return said;
    };
    said.push(would.sentence.clone());
    if !would.because.is_empty() {
        said.push(would.because.clone());
    }
    said.extend(would.assuming.iter().map(|one| assumes(one)));
    for given in &would.given {
        said.push(format!("{}.", given_words(given)));
        said.extend(given.comes_from.clone());
    }
    said.extend(would.put_back.clone());
    said.extend(would.covers.clone());
    if would.shortened {
        said.push(SHORTENED.to_owned());
    }
    said
}

const SHORTENED: &str = "Some of this is too long to show here, so it was cut.";

fn assumes(answer: &str) -> String {
    format!("Assumes: {answer}")
}

/// The state of a step: its icon and its word.
pub(super) fn state_tag(id: SharedString, step: &StepView, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    let state = StepState::from(step.state);
    let word = SharedString::from(state.words());
    h_flex()
        .id(id)
        .test_support()
        .role(Role::Label)
        .aria_label(word.clone())
        .flex_shrink_0()
        .items_center()
        .gap(t.space.hair)
        .sovra_text(TextRole::Caption, cx)
        .font_weight(FontWeight::SEMIBOLD)
        .child(design::status_icon(state.icon(), |icon| {
            icon.size(t.layout.icon_small)
                .flex_shrink_0()
                .text_color(state_ink(state, cx))
        }))
        .child(word)
        .into_any_element()
}

/// What stands under a step's state. `None` when there is nothing to say: a
/// step the run has not come to.
pub(super) fn details(
    prefix: &str,
    step: &StepView,
    zone: &LocalZone,
    cx: &App,
) -> Option<AnyElement> {
    let t = design::tokens(cx);
    let mut lines: Vec<AnyElement> = match &step.would {
        Some(would) => would_lines(prefix, would, cx),
        None => Vec::new(),
    };
    if step.would.is_none() {
        if let Some(why) = &step.why {
            let id = format!("{prefix}-why");
            lines.push(if wants_a_look(StepState::from(step.state)) {
                with_icon(id, IconName::CircleAlert, why.clone(), cx)
            } else {
                plain(id, why.clone(), cx)
            });
        }
        if let Some(time) = time_words(step, zone) {
            lines.push(quiet(format!("{prefix}-time"), time, cx));
        }
    }
    (!lines.is_empty()).then(|| {
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .children(lines)
            .into_any_element()
    })
}

fn would_lines(prefix: &str, would: &WouldView, cx: &App) -> Vec<AnyElement> {
    let t = design::tokens(cx);
    let mut lines = vec![
        parts::words(
            SharedString::from(format!("{prefix}-would")),
            would.sentence.clone(),
            Role::Note,
            TextRole::Body,
            Tone::Plain,
            cx,
        )
        .into_any_element(),
    ];
    if !would.because.is_empty() {
        lines.push(quiet(
            format!("{prefix}-because"),
            would.because.clone(),
            cx,
        ));
    }
    lines.extend(would.assuming.iter().enumerate().map(|(at, one)| {
        with_icon(
            format!("{prefix}-assumes-{at}"),
            IconName::CircleQuestionMark,
            assumes(one),
            cx,
        )
    }));
    if !would.given.is_empty() {
        lines.push(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.hair)
                .pl(t.space.small)
                .border_l_1()
                .border_color(cx.theme().border)
                .children(would.given.iter().enumerate().map(|(at, given)| {
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .child(parts::words(
                            SharedString::from(format!("{prefix}-given-{at}")),
                            given_words(given),
                            Role::ListItem,
                            TextRole::Body,
                            Tone::Plain,
                            cx,
                        ))
                        .children(given.comes_from.as_ref().map(|from| {
                            quiet(format!("{prefix}-given-{at}-from"), from.clone(), cx)
                        }))
                }))
                .into_any_element(),
        );
    }
    lines.extend(would.covers.as_ref().map(|covers| {
        with_icon(
            format!("{prefix}-covers"),
            IconName::Hand,
            covers.clone(),
            cx,
        )
    }));
    // Words alone: the line also says it when nothing puts the step back.
    lines.extend(
        would
            .put_back
            .as_ref()
            .map(|back| plain(format!("{prefix}-way-back"), back.clone(), cx)),
    );
    if would.shortened {
        lines.push(quiet(format!("{prefix}-cut"), SHORTENED.to_owned(), cx));
    }
    lines
}

/// Whether the reason under a step tells of something that went wrong or is
/// left open. A person who said no, or a run that was stopped, is neither.
const fn wants_a_look(state: StepState) -> bool {
    match state {
        StepState::Failed
        | StepState::Refused
        | StepState::CannotTell
        | StepState::NeedsYou
        | StepState::NobodyAnswered => true,
        StepState::NotYet
        | StepState::NotReached
        | StepState::Waiting
        | StepState::Running
        | StepState::Done
        | StepState::PutBack
        | StepState::SaidNo
        | StepState::Skipped
        | StepState::WouldDo => false,
    }
}

fn plain(id: String, text: String, cx: &App) -> AnyElement {
    parts::words(
        SharedString::from(id),
        text,
        Role::Note,
        TextRole::Body,
        Tone::Plain,
        cx,
    )
    .into_any_element()
}

fn quiet(id: String, text: String, cx: &App) -> AnyElement {
    parts::words(
        SharedString::from(id),
        text,
        Role::Note,
        TextRole::Caption,
        Tone::Quiet,
        cx,
    )
    .into_any_element()
}

fn with_icon(id: String, icon: IconName, text: String, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    let text = shown(text);
    h_flex()
        .id(SharedString::from(id))
        .test_support()
        .role(Role::Note)
        .aria_label(text.clone())
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.compact)
        .sovra_text(TextRole::Body, cx)
        .child(
            Icon::new(icon)
                .size(t.layout.icon_small)
                .flex_shrink_0()
                .text_color(t.text_secondary),
        )
        .child(div().flex_1().min_w_0().whitespace_normal().child(text))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{StepState, wants_a_look};

    #[test]
    fn a_persons_own_no_is_not_marked_as_something_that_went_wrong() {
        for state in [StepState::SaidNo, StepState::Skipped, StepState::NotReached] {
            assert!(!wants_a_look(state), "{state:?}");
        }
        for state in [StepState::Failed, StepState::NobodyAnswered] {
            assert!(wants_a_look(state), "{state:?}");
        }
    }
}
