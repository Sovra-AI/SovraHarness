//! Messages typed while the helper works, waiting above the Code message box: each
//! is the person's own bubble with a dashed edge and no fill, under a line that
//! says when it goes in. The composer scrolls them in a short window.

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
            .flex_shrink_0();
        for message in messages {
            let when = match message.delivery {
                Delivery::Steer => "Goes in at the helper's next step",
                Delivery::Queue => "Waits until the helper finishes",
                Delivery::Held => "Kept when the helper stopped; sent only if you say so",
            };
            let words = agents::inbox_words(message);
            // Beside the bubble, as go back and fork stand beside a sent message.
            let mut buttons = h_flex().items_center().gap(t.space.hair);
            if message.delivery != Delivery::Steer {
                let (session_id, id) = (session.to_owned(), message.id);
                buttons = buttons.child(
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
            buttons = buttons.child(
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
            // The drawing's waiting message: the person's own bubble with no fill
            // and a dashed edge, under a line that says when it goes in.
            panel = panel.child(
                div()
                    .id(("code-inbox-message", message.id))
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .role(Role::Status)
                    .aria_label(format!("{when}: {words}"))
                    .child(
                        design::own_bubble(("code-inbox-bubble", message.id), words)
                            .waiting(true)
                            .caption(design::caption(
                                ("code-inbox-when", message.id),
                                "",
                                format!("You · waiting · {when}"),
                                cx,
                            ))
                            .beside(buttons),
                    ),
            );
        }
        panel.into_any_element()
    }
}
