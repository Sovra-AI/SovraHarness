//! **Make something new**: one press for each kind of thing Sovra can write. It
//! opens Chat with the start of a sentence, which the person finishes.

use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, assets::IconName, div,
    prelude::FluentBuilder as _,
};
use sovra_core::artifacts::ArtifactKind;

use super::{ArtifactsView, kind_icon};
use crate::design::{
    self, SovraStyled as _, TextRole,
    library::{LIBRARY, make_tone},
};

/// What is made, its name here, and the start of the sentence.
const MAKES: [(ArtifactKind, &str, &str); 7] = [
    (
        ArtifactKind::Document,
        "Document",
        "Write a document about ",
    ),
    (
        ArtifactKind::Checklist,
        "Checklist",
        "Make a checklist for ",
    ),
    (ArtifactKind::Table, "Table", "Make a table of "),
    (ArtifactKind::Webpage, "Web page", "Make a web page for "),
    (ArtifactKind::Picture, "Picture", "Draw a picture of "),
    (ArtifactKind::Diagram, "Diagram", "Draw a diagram of "),
    (ArtifactKind::Code, "Code", "Write a program that "),
];

impl ArtifactsView {
    pub(super) fn make_something(&self, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let tones = &t.board.kinds;
        let tones = [
            tones.file,
            tones.ask,
            tones.start,
            tones.talk,
            tones.app,
            tones.stop,
            tones.flow,
        ];
        let makes = MAKES
            .into_iter()
            .zip(tones)
            .map(|((kind, name, words), tone)| {
                let (ground, sign) = make_tone(tone, cx);
                (kind_icon(kind), name, words, ground, sign)
            })
            .chain([(IconName::Plus, "Other", "", t.matte, t.text_secondary)])
            .enumerate()
            .map(|(index, (icon, name, words, ground, sign))| {
                let lit = design::library::lifted(ground, cx.theme().foreground);
                let group = gpui_kit::SharedString::from(format!("make-{index}"));
                design::library::plain_button(("artifact-make", index), cx)
                    .group(group.clone())
                    .w_full()
                    .h_auto()
                    .p_0()
                    .accessibility_label(if words.is_empty() {
                        "Make something else".to_owned()
                    } else {
                        let name = if name == "Code" { "program" } else { name };
                        format!("Make a new {}", name.to_lowercase())
                    })
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(t.space.compact)
                            .child(
                                h_flex()
                                    .w_full()
                                    .h(LIBRARY.make)
                                    .items_center()
                                    .justify_center()
                                    .rounded(LIBRARY.frame_radius)
                                    .bg(ground)
                                    .group_hover(group, move |tile| tile.bg(lit))
                                    .child(Icon::new(icon).size(LIBRARY.sign).text_color(sign)),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .text_left()
                                    .px(t.space.compact)
                                    .sovra_text(TextRole::Detail, cx)
                                    .child(name),
                            ),
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        let Some(shell) = view.shell.upgrade() else {
                            return;
                        };
                        view.past_notice(cx);
                        shell.update(cx, |shell, cx| {
                            shell.open_regular_chat(window, cx);
                            if !words.is_empty() {
                                // The start of another sentence, still as it was put
                                // there, is nobody's message to ask about.
                                let held = shell.draft_in_the_box(cx);
                                if MAKES.iter().any(|make| make.2.trim() == held.trim()) {
                                    shell.rewrite_words("", window, cx);
                                }
                                shell.offer_words_to_sovra(words, window, cx);
                            }
                        });
                    }))
                    .map(design::in_sight)
            });
        // Eight stand in one, two or four even rows.
        let columns = [8, 4, 2]
            .into_iter()
            .find(|columns| *columns <= self.makes)
            .unwrap_or(2);
        v_flex()
            .id("artifact-makes")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label("Make something new")
            .relative()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(
                div()
                    .sovra_text(TextRole::Detail, cx)
                    .text_color(t.text_secondary)
                    .child("Make something new"),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .grid()
                    .grid_cols(u16::try_from(columns).unwrap_or(2))
                    .gap(t.space.small)
                    .children(makes),
            )
            .child(design::columns_probe(
                cx,
                design::ColumnFit {
                    min: LIBRARY.make_least,
                    gap: t.space.small,
                    inset: gpui_kit::Rems::ZERO,
                    most: MAKES.len() + 1,
                },
                |view: &mut Self| &mut view.makes,
            ))
            .into_any_element()
    }
}
