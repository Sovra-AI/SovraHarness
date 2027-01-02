//! Exact recipient/content review in the chat transcript. Only real button input
//! sends approval commands; model-generated widgets cannot call these controls.

use crate::design::{self, SovraStyled as _, TextRole};
use crate::{RuntimeClient, Shell};
use gpui_kit::component::{ActiveTheme as _, button::ButtonVariants as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::Command;
use sovra_core::communications::{MessageDelivery, OutboundMessage};
use sovra_core::connections::ConnectionCommand;

/// After a real send, ask whether this chat may skip the review next time.
/// Once allowed, the same card offers to ask first again.
pub(crate) fn trust_prompt(
    message: &OutboundMessage,
    trusted: bool,
) -> Option<(String, &'static str)> {
    if !message.delivery.was_sent() {
        return None;
    }
    let who = &message.recipient_label;
    Some(if trusted {
        (
            format!("Sovra sends to {who} without asking you first."),
            "Ask me first next time",
        )
    } else {
        (
            format!("Next time, send messages to {who} without asking you first?"),
            "Yes, don't ask again",
        )
    })
}

/// What "Save" keeps: the message with who it was from and to, and how it went.
fn receipt(message: &OutboundMessage) -> String {
    format!(
        "{}\nFrom: {}\nTo: {} ({})\n\n{}\n\n{}",
        message.channel.label(),
        message.sender,
        message.recipient_label,
        message.recipient_display(),
        message.text,
        message.delivery.label()
    )
}

pub(crate) fn render(
    message: &OutboundMessage,
    index: usize,
    trusted: bool,
    short: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let status = if message.delivery == MessageDelivery::Expired {
        "Review expired. Reconnect in Settings if offline, then review again."
    } else {
        message.delivery.label()
    };
    // A second action row is taller than the conversation on a short window.
    // Tail-follow then clips Send, and a 30px scroll step cannot land on a
    // control that is only a few pixels shorter than the pane.
    let mut actions = h_flex().w_full().gap(if short {
        t.space.compact
    } else {
        t.space.small
    });
    actions = if short {
        actions.flex_nowrap()
    } else {
        actions.flex_wrap()
    };
    if message.delivery == MessageDelivery::Review {
        for (send, label) in [(true, "Send"), (false, "Cancel")] {
            let id = message.id.clone();
            let session_id = message.session_id.clone();
            let mut button = design::button(
                (
                    if send {
                        "message-review-send"
                    } else {
                        "message-review-cancel"
                    },
                    index,
                ),
                label,
                cx,
            )
            .accessibility_label(if send {
                "Send this exact message to the shown recipient"
            } else {
                "Cancel this message without sending"
            });
            if short {
                button = button.flex_1().min_w_0();
            }
            // Send and Cancel weigh the same. Cancel stands at the far end, so
            // the answer that sends nothing is never beside the one that does.
            if !send && !short {
                actions = actions.child(div().flex_1().min_w_0());
            }
            actions = actions.child(
                button
                    .on_click(move |_, _, cx| {
                        let _ = cx.global::<RuntimeClient>().0.send(Command::Connections(
                            ConnectionCommand::ReviewMessage {
                                id: id.clone(),
                                session_id: session_id.clone(),
                                send,
                            },
                        ));
                    })
                    .map(design::in_sight),
            );
        }
    }
    if message.delivery == MessageDelivery::Expired {
        let id = message.id.clone();
        let session_id = message.session_id.clone();
        let mut renew = design::button(("message-review-renew", index), "Review again", cx)
            .accessibility_label("Review this draft again without sending it");
        if short {
            renew = renew.flex_1().min_w_0();
        }
        actions = actions.child(
            renew
                .on_click(move |_, _, cx| {
                    let _ = cx.global::<RuntimeClient>().0.send(Command::Connections(
                        ConnectionCommand::RenewReview {
                            id: id.clone(),
                            session_id: session_id.clone(),
                        },
                    ));
                })
                .map(design::in_sight),
        );
    }
    let trust = trust_prompt(message, trusted).map(|(question, label)| {
        let channel = message.channel;
        let recipient = message.recipient.clone();
        v_flex()
            .id(("message-trust", index))
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .child(
                div()
                    .id(("message-trust-question", index))
                    .test_support()
                    .aria_label(question.clone())
                    .sovra_text(TextRole::Note, cx)
                    .text_color(t.text_secondary)
                    .whitespace_normal()
                    .child(question),
            )
            .child(
                design::button(("message-trust-toggle", index), label, cx)
                    .ghost()
                    .accessibility_label(if trusted {
                        "Ask me before Sovra sends to this chat again"
                    } else {
                        "Let Sovra send to this chat without asking me first"
                    })
                    .on_click(move |_, _, cx| {
                        let _ = cx.global::<RuntimeClient>().0.send(Command::Connections(
                            ConnectionCommand::TrustRecipient {
                                channel,
                                recipient: recipient.clone(),
                                trusted: !trusted,
                            },
                        ));
                    })
                    .map(design::in_sight),
            )
    });
    let (save_id, save_session) = (message.id.clone(), message.session_id.clone());
    let mut save = design::button(("message-review-save", index), "Save", cx)
        .ghost()
        .accessibility_label("Save this message and its receipt");
    if short {
        save = save.flex_1().min_w_0();
    }
    actions = actions.child(
        save
            // The receipt is written when Save is pressed, from the message as
            // it is then; drawing the card copies no text.
            .on_click(cx.listener(move |shell, _, _, cx| {
                let Some(message) = shell
                    .state
                    .connections
                    .outbound_messages
                    .iter()
                    .find(|message| message.id == save_id && message.session_id == save_session)
                else {
                    return;
                };
                let draft = sovra_core::artifacts::draft_from_reply(
                    &receipt(message),
                    sovra_core::artifacts::ArtifactSource {
                        session_id: message.session_id.clone(),
                        message_id: message.id.clone(),
                        author: "Sovra".into(),
                        shared_from: String::new(),
                        from_group: shell.state.from_group_in(&message.session_id).map(Box::new),
                    },
                    "Saved message",
                );
                let _ = cx.global::<RuntimeClient>().0.send(Command::Artifacts(
                    sovra_core::artifacts::ArtifactCommand::Save(draft),
                ));
            }))
            .map(design::in_sight),
    );
    // The edge says how the message stands: waiting for the person, not
    // sent, or sent.
    let standing = match message.delivery {
        MessageDelivery::Review => design::Standing::Needs,
        MessageDelivery::Sending => design::Standing::Working,
        MessageDelivery::Accepted { .. } | MessageDelivery::Delivered { .. } => {
            design::Standing::Ready
        }
        MessageDelivery::Expired | MessageDelivery::NotSent | MessageDelivery::Uncertain => {
            design::Standing::Stuck
        }
        MessageDelivery::Cancelled => design::Standing::Idle,
    };
    design::ask_card(("message-review", index), standing, cx)
        .when(short, |card| card.py(t.space.small).gap(t.space.compact))
        .child(design::ask_label(
            format!("{} message", message.channel.label()),
            standing,
            cx,
        ))
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(format!(
                    "To: {} ({})",
                    message.recipient_label,
                    message.recipient_display()
                )),
        )
        .child(
            // The exact words that go out, set apart on a rail and never cut.
            design::rail(
                [div()
                    .id(("message-review-text", index))
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .sovra_text(TextRole::Body, cx)
                    .text_color(cx.theme().foreground)
                    .whitespace_normal()
                    .child(message.text.clone())],
                cx,
            )
            .flex_none()
            .w_full(),
        )
        .child(design::ask_why(format!("From: {}", message.sender), cx))
        .child(
            div()
                .id(("message-review-status", index))
                .test_support()
                .aria_label(status)
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Note, cx)
                .text_color(t.text_secondary)
                .child(status),
        )
        .child(actions)
        .children(trust)
}
