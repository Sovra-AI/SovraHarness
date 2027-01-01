//! What Sovra knows about a person. The page itself is drawn by the memory
//! view; this gives it its place, and the way back when it came from a chat.

use super::*;

/// The saved record a chat pointed to, with the way back to that chat.
pub(super) fn source_from_chat(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    shell.memory_view.update(cx, |view, _| {
        view.stands_in(&shell.knowledge_scroll, &shell.workspace().memory_status);
    });
    let page = v_flex()
        .id("sovra-memory-source-view")
        .role(gpui_kit::Role::ScrollView)
        .aria_label("Memory source")
        .test_support()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .items_center()
        .overflow_y_scroll()
        .p(t.space.medium)
        .child(
            v_flex()
                .id("knowledge-column")
                .test_support()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .max_w(t.layout.reading_width)
                .mx_auto()
                .gap(t.space.small)
                .child(
                    h_flex().child(design::in_sight(
                        design::text_button("memory-back-chat", "Back to the chat", cx)
                            .icon(IconName::ChevronLeft)
                            .on_click(cx.listener(move |shell, _, _, cx| {
                                shell.select_tab(sovra_core::NavTab::Chat, cx);
                            })),
                    )),
                )
                .child(crate::projects_view::parts::caption(
                    "memory-source-note",
                    "The reply points to this. That alone does not mean that the reply is right.",
                    cx,
                ))
                .child(shell.memory_view.clone()),
        );
    design::follows_keyboard(&shell.knowledge_scroll, page)
}

pub(super) fn render(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    shell.memory_view.update(cx, |view, _| {
        view.stands_in(&shell.knowledge_scroll, &shell.workspace().memory_status);
    });
    div()
        .id("knowledge-about-you")
        .test_support()
        .w_full()
        .min_w_0()
        .child(shell.memory_view.clone())
}
