//! Messages typed while the helper works, waiting above the Code composer: one
//! line each, so a short window keeps room for the box.

use super::*;
use sovra_core::code::inbox::{Delivery, QueuedMessage};

impl CodeView {
    pub(super) fn inbox_panel(
        session: &str,
        messages: &[QueuedMessage],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let mut panel = v_flex()
            .id("code-inbox")
            .test_support()
            .w_full()
            .min_w_0()
            .px(t.space.small)
            .py(t.space.compact)
            .gap(t.space.hair)
            .sovra_surface(Surface::Subtle, cx);
        for message in messages {
            let (tag, when) = match message.delivery {
                Delivery::Steer => ("Next step", "Goes in at the helper's next step"),
                Delivery::Queue => ("When done", "Waits until the helper finishes"),
                Delivery::Held => (
                    "Held",
                    "Kept when the helper stopped; sent only if you say so",
                ),
            };
            let mut row = h_flex()
                .id(("code-inbox-message", message.id))
                .test_support()
                .w_full()
                .min_w_0()
                .items_center()
                .gap(t.space.compact)
                .role(Role::Status)
                .aria_label(format!("{when}: {}", agents::inbox_words(message)))
                .child(
                    div()
                        .flex_shrink_0()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(tag),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .sovra_text(TextRole::Body, cx)
                        .child(agents::inbox_words(message)),
                );
            if message.delivery != Delivery::Steer {
                let (session_id, id) = (session.to_owned(), message.id);
                row = row.child(
                    design::button(("code-inbox-send", message.id), "Send now", cx)
                        .small()
                        .ghost()
                        .tooltip("Give it to the helper at its next step")
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.dispatch(
                                CodeCommand::SendQueued {
                                    session_id: session_id.clone(),
                                    id,
                                },
                                cx,
                            );
                        })),
                );
            }
            let (session_id, id) = (session.to_owned(), message.id);
            row = row.child(
                design::button(("code-inbox-remove", message.id), "", cx)
                    .small()
                    .ghost()
                    .icon(IconName::Close)
                    .accessibility_label(format!("Remove “{}”", message.text))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.dispatch(
                            CodeCommand::Unqueue {
                                session_id: session_id.clone(),
                                id,
                            },
                            cx,
                        );
                    })),
            );
            panel = panel.child(row);
        }
        panel.into_any_element()
    }
}
