//! The short form answered before a screen is made. Each question is a row of choices;
//! one button sends the answers, and anything left alone is for Sovra to decide.

use std::collections::HashSet;

use gpui_kit::component::{ActiveTheme as _, Selectable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::screens::ScreenQuestions;

use crate::Shell;
use crate::design::{self, SovraStyled as _, Surface, TextRole};

pub(crate) fn render(
    form: &ScreenQuestions,
    widget: usize,
    message: usize,
    answered: bool,
    chosen: &HashSet<(usize, usize, usize)>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let mut body = v_flex()
        .id(("screen-questions", widget))
        .test_support()
        .role(Role::Group)
        .aria_label("Questions about your screen")
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .p(t.space.medium)
        .sovra_surface(Surface::Subtle, cx);
    for (at, question) in form.questions.iter().enumerate() {
        let (several, count) = (question.several, question.choices.len());
        body = body.child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child(question.question.clone()),
                )
                .children(several.then(|| {
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child("Pick as many as you like")
                }))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.compact)
                        .children(question.choices.iter().enumerate().map(|(choice, text)| {
                            let key = (widget, at, choice);
                            let on = chosen.contains(&key);
                            let name = if text.detail.is_empty() {
                                text.label.clone()
                            } else {
                                format!("{}: {}", text.label, text.detail)
                            };
                            let mut card = v_flex()
                                .min_w_0()
                                .items_start()
                                .px(t.space.compact)
                                .py(t.space.compact)
                                .child(div().whitespace_normal().child(text.label.clone()));
                            if !text.detail.is_empty() {
                                card = card.child(
                                    div()
                                        .whitespace_normal()
                                        .sovra_text(TextRole::Caption, cx)
                                        .text_color(t.text_secondary)
                                        .child(text.detail.clone()),
                                );
                            }
                            let mut button = design::button(
                                ("screen-choice", widget * 1_000 + at * 10 + choice),
                                "",
                                cx,
                            )
                            .h_auto()
                            .max_w_full()
                            .selected(on)
                            .accessibility_label(name)
                            .child(card);
                            if on {
                                button = button.border_color(cx.theme().primary);
                            }
                            if answered {
                                return design::in_sight(button).into_any_element();
                            }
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
                                .map(design::in_sight)
                                .into_any_element()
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
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child("Or tell me in your own words below."),
                ),
        );
    }
    body.into_any_element()
}
