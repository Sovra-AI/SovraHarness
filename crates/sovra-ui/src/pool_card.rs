//! Computer-pool cards in chat: setup, the computers, and a job.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, h_flex, progress::Progress, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::pool::PoolCard;

use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::shell::Shell;

pub(crate) fn render(
    card: &PoolCard,
    index: usize,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let facts = card.facts();
    let title = facts.first().map_or("Computer pool", String::as_str);
    let follow_up = card.action().to_owned();
    let mut body = v_flex()
        .id(("pool-card", index))
        .test_support()
        .aria_label(title.to_owned())
        .w_full()
        .min_w_0()
        .max_w(t.layout.card_max_width)
        .sovra_surface(Surface::Matte, cx)
        .p(t.space.medium)
        .gap(t.space.small)
        .child(header(index, title, cx));
    for (nth, fact) in facts.iter().enumerate().skip(1) {
        body = body.child(fact_row(index, nth, fact, cx));
    }
    if let Some(percent) = card.progress_percent() {
        let label = format!("Progress {percent}%");
        body = body.child(
            Progress::new(SharedString::from(format!("pool-progress-{index}")))
                .w_full()
                .accessibility_label(label)
                .value(f32::from(percent)),
        );
    }
    body.child(
        h_flex().w_full().min_w_0().flex_wrap().child(
            design::primary_button(("pool-action", index), follow_up.clone(), cx)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.send_prompt_text(&follow_up, window, cx);
                }))
                .map(design::in_sight),
        ),
    )
}

fn header(index: usize, title: &str, cx: &Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    h_flex()
        .id(SharedString::from(format!("pool-fact-{index}-0")))
        .test_support()
        .aria_label(title.to_owned())
        .w_full()
        .min_w_0()
        .items_center()
        .gap(t.space.small)
        .child(
            Icon::new(IconName::Cpu)
                .small()
                .text_color(cx.theme().primary)
                .flex_shrink_0(),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .whitespace_normal()
                .sovra_text(TextRole::SectionTitle, cx)
                .child(title.to_owned()),
        )
}

fn fact_row(index: usize, nth: usize, fact: &str, cx: &Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let (icon, tone) = marker(fact, cx);
    h_flex()
        .id(SharedString::from(format!("pool-fact-{index}-{nth}")))
        .test_support()
        .aria_label(fact.to_owned())
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .p(t.space.compact)
        .rounded(t.radius.small)
        .sovra_surface(Surface::Subtle, cx)
        .child(design::status_icon(icon, |icon| {
            icon.small().text_color(tone).flex_shrink_0()
        }))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(fact.to_owned()),
        )
}

fn marker(fact: &str, cx: &Context<Shell>) -> (IconName, gpui_kit::Hsla) {
    let theme = cx.theme();
    let lost = fact.contains("Lost") || fact.contains("Failed");
    let done = fact.contains("Done")
        || fact.contains("Finished")
        || fact.contains("Can be reached")
        || fact.contains("Brought back");
    let working = fact.contains("Working") || fact.contains("Running");
    if lost {
        (IconName::CircleX, theme.danger)
    } else if done {
        (IconName::CircleCheck, theme.success)
    } else if working {
        (IconName::LoaderCircle, theme.primary)
    } else {
        (IconName::Circle, theme.muted_foreground)
    }
}
