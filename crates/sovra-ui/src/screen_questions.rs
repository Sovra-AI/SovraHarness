//! The short form answered before a screen is made. Each question is a row of choices;
//! one button sends the answers, and anything left alone is for Sovra to decide.

use std::collections::HashSet;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Selectable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, FontWeight, IntoElement as _, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, div, relative,
};
use sovra_core::screens::ScreenQuestions;

use crate::Shell;
use crate::design::{self, SovraStyled as _, TextRole};

pub(crate) fn render(
    form: &ScreenQuestions,
    widget: usize,
    message: usize,
    answered: bool,
    chosen: &HashSet<(usize, usize, usize)>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    // The card that asks: the edge of something that waits for the person, and
    // a quiet one once it has its answers.
    let standing = if answered {
        design::Standing::Idle
    } else {
        design::Standing::Needs
    };
    let mut body = design::ask_card(("screen-questions", widget), standing, cx)
        .role(Role::Group)
        .aria_label("Questions about your screen");
    for (at, question) in form.questions.iter().enumerate() {
        let (several, count) = (question.several, question.choices.len());
        body = body.child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Body, cx)
                        .font_weight(FontWeight::MEDIUM)
                        .child(question.question.clone()),
                )
                .children(several.then(|| design::ask_why("Pick as many as you like", cx)))
                .child(
                    // Two choices side by side where the card has room for
                    // two, one under the other where it has not.
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .items_stretch()
                        .gap(t.space.small)
                        .children(question.choices.iter().enumerate().map(|(choice, text)| {
                            let key = (widget, at, choice);
                            let on = chosen.contains(&key);
                            let name = if text.detail.is_empty() {
                                text.label.clone()
                            } else {
                                format!("{}: {}", text.label, text.detail)
                            };
                            let detail =
                                (!text.detail.is_empty()).then(|| text.detail.clone().into());
                            let button = design::choice_row(
                                ("screen-choice", widget * 1_000 + at * 10 + choice),
                                text.label.clone(),
                                detail,
                                cx,
                            )
                            .h_full()
                            .selected(on)
                            .accessibility_label(name)
                            // Chosen is said by a tick and a deeper ground,
                            // not by a colour alone.
                            .when(on, |button| {
                                button.icon(IconName::Check).bg(cx.theme().button_active)
                            });
                            let cell = div()
                                .flex_grow(1.)
                                .flex_shrink(1.)
                                // As wide as a card's least, so two stand in a
                                // row only where both fit; never three, and
                                // never wider than the card.
                                .flex_basis(t.layout.card_min_width)
                                .min_w(relative(0.4))
                                .max_w_full();
                            if answered {
                                return cell.child(design::in_sight(button));
                            }
                            cell.child(
                                button
                                    .on_click(cx.listener(move |shell, _, _, cx| {
                                        let answers = &mut shell.chat.screen_answers;
                                        if !answers.remove(&key) {
                                            if !several {
                                                for other in 0..count {
                                                    answers.remove(&(widget, at, other));
                                                }
                                            }
                                            answers.insert(key);
                                        }
                                        shell.chat.remeasure_message(message);
                                        shell.refresh_transcript(cx);
                                    }))
                                    .map(design::in_sight),
                            )
                        })),
                ),
        );
    }
    if !answered {
        let form = form.clone();
        let any = chosen.iter().any(|(of, _, _)| *of == widget);
        body = body.child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .child(
                    design::primary_button(
                        ("screen-answers-send", widget),
                        if any { "Build it" } else { "You choose for me" },
                        cx,
                    )
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        let answers = &shell.chat.screen_answers;
                        let text = form.answer(|question, choice| {
                            answers.contains(&(widget, question, choice))
                        });
                        shell.send_prompt_text(&text, window, cx);
                    }))
                    .map(design::in_sight),
                )
                .child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Small, cx)
                        .text_color(t.text_secondary)
                        .child("Or tell me in your own words below."),
                ),
        );
    }
    body.into_any_element()
}
