//! The Connections tab. The first screen is one catalogue of the links this app
//! can use. Opening a card shows that link's existing setup. The runtime owns
//! the real clients; this view only shows state and sends plain commands.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputState},
    switch::Switch,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, canvas, div, fill, point, size,
};
use sovra_core::Command;
use sovra_core::connection_catalogue::{
    CatalogueCard, CatalogueGroup, CatalogueKind, CatalogueSources, ConnectionCatalogue, KINDS,
    LinkPhase, UpcomingCopy, catalogue_from, search_upcoming, whatsapp_phase,
};
use sovra_core::connections::{
    ChannelKind, ConnectionCommand, ConnectionsState, TelegramSettings, TelegramStatus,
    WhatsAppQrTicket, WhatsAppSettings, WhatsAppStatus,
};
use sovra_core::models::ProviderKind;

use crate::RuntimeClient;
use crate::design::{self, FitsPane as _, SovraStyled as _, Surface, TextRole};
use crate::models_view::{ModelsView, ShowLocalAi, caption, pill};
use crate::service_connect_view::{AddMode, needs_you_words};
use crate::settings_view::connection_section;

pub(crate) struct WhatsAppForm {
    pub(crate) phone: Entity<InputState>,
    pub(crate) telegram_token: Entity<InputState>,
}

impl WhatsAppForm {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<ModelsView>) -> Self {
        Self {
            phone: cx.new(|cx| {
                InputState::new(window, cx).placeholder("Phone number with country code")
            }),
            telegram_token: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Paste the token from @BotFather")
                    .masked(true)
            }),
        }
    }
}

impl ModelsView {
    pub(crate) fn send_connection(&mut self, command: ConnectionCommand, cx: &mut Context<Self>) {
        self.connections.notice = None;
        let _ = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Connections(command));
        cx.notify();
    }

    pub(crate) fn render_connections_section(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let state = &self.connections;
        let linked = state.whatsapp.is_linked();
        let phase = whatsapp_phase(&state.whatsapp);
        let phase_color = match phase {
            LinkPhase::Linked => cx.theme().success,
            LinkPhase::NeedsYou => cx.theme().danger,
            LinkPhase::NotLinked | LinkPhase::Working => t.text_secondary,
        };
        let copy = KINDS
            .iter()
            .find(|row| row.kind == CatalogueKind::WhatsApp)
            .expect("WhatsApp is one of the shipped connections");

        let mut section = v_flex()
            .id("settings-connections")
            .test_support()
            .w_full()
            .min_w_0()
            .p(t.space.medium)
            .gap(t.space.small)
            .sovra_surface(Surface::Matte, cx)
            .child(
                div()
                    .id("settings-connections-title")
                    .test_support()
                    .aria_label(copy.title)
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child(copy.title),
            )
            .child(
                div()
                    .min_w_0()
                    .sovra_text(TextRole::Body, cx)
                    .child(copy.sentence),
            )
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(t.space.small)
                    .child(
                        div()
                            .id("whatsapp-status-badge")
                            .test_support()
                            .aria_label(phase.label())
                            .min_w_0()
                            .text_color(phase_color)
                            .sovra_text(TextRole::Caption, cx)
                            .child(phase.label()),
                    )
                    .child(if linked {
                        design::button("whatsapp-disconnect-top", "Unlink WhatsApp", cx)
                            .small()
                            .ghost()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.send_connection(ConnectionCommand::DisconnectWhatsApp, cx);
                            }))
                    } else {
                        design::primary_button("whatsapp-connect-btn", "Connect WhatsApp", cx)
                            .small()
                            .icon(IconName::MessageCircle)
                            .tooltip("Show a code to scan with WhatsApp on your phone")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.send_connection(ConnectionCommand::StartWhatsAppPairing, cx);
                            }))
                    }),
            );

        if let Some(notice) = &state.notice {
            section = section.child(
                div()
                    .id("connections-notice")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(notice.clone())
                    .w_full()
                    .p(t.space.small)
                    .sovra_surface(Surface::Subtle, cx)
                    .sovra_text(TextRole::Caption, cx)
                    .child(notice.clone()),
            );
        }

        if let WhatsAppStatus::Connected { device, online } = &state.whatsapp {
            let settings = state.settings;
            let waiting_whatsapp = state.waiting_for_reconnect.contains(&ChannelKind::WhatsApp);
            section = section
                .child(
                    v_flex()
                        .id("whatsapp-connected-details")
                        .test_support()
                        .w_full()
                        .p(t.space.medium)
                        .gap(t.space.small)
                        .sovra_surface(Surface::Subtle, cx)
                        .child(
                            div()
                                .sovra_text(TextRole::SectionTitle, cx)
                                .child(format!("Linked to {}", device.phone_display)),
                        )
                        .child(caption(
                            if *online {
                                format!(
                                    "Shows as “{}” under Linked devices on your phone. Messages are end-to-end encrypted.",
                                    device.companion_name
                                )
                            } else if waiting_whatsapp {
                                "Not connected. Press Reconnect to try again.".to_owned()
                            } else {
                                "Reconnecting to WhatsApp…".to_owned()
                            },
                            cx,
                        ))
                        .children((!*online).then(|| {
                            reconnect_button("whatsapp-reconnect", ChannelKind::WhatsApp, cx)
                        }))
                        .child(
                            h_flex()
                                .w_full()
                                .flex_wrap()
                                .gap(t.space.medium)
                                .child(
                                    Switch::new("whatsapp-toggle-self-only")
                                        .checked(settings.only_self_chat)
                                        .label("Only answer in my own chat (“Message yourself”)")
                                        .on_click(cx.listener(
                                            move |view, checked: &bool, _, cx| {
                                                view.send_connection(
                                                    ConnectionCommand::UpdateWhatsAppSettings {
                                                        settings: WhatsAppSettings {
                                                            only_self_chat: *checked,
                                                            ..settings
                                                        },
                                                    },
                                                    cx,
                                                );
                                            },
                                        )),
                                )
                                .child(
                                    Switch::new("whatsapp-toggle-auto-reply")
                                        .checked(settings.auto_reply_enabled)
                                        .label("Answer WhatsApp messages automatically")
                                        .on_click(cx.listener(
                                            move |view, checked: &bool, _, cx| {
                                                view.send_connection(
                                                    ConnectionCommand::UpdateWhatsAppSettings {
                                                        settings: WhatsAppSettings {
                                                            auto_reply_enabled: *checked,
                                                            ..settings
                                                        },
                                                    },
                                                    cx,
                                                );
                                            },
                                        )),
                                ),
                        ),
                );
        }

        if !state.trusted_recipients.is_empty() {
            section = section.child(
                v_flex()
                    .id("trusted-recipients")
                    .test_support()
                    .w_full()
                    .gap(t.space.small)
                    .child(
                        div()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child("Sends without asking"),
                    )
                    .child(caption(
                        "Sovra sends to these chats straight away when you ask, without showing Send first. Press Ask first to go back to checking each message.",
                        cx,
                    ))
                    .children(state.trusted_recipients.iter().enumerate().map(
                        |(idx, trusted)| {
                            let channel = trusted.channel;
                            let recipient = trusted.recipient.clone();
                            let name = format!("{} · {}", trusted.label, channel.label());
                            h_flex()
                                .id(("trusted-recipient-row", idx))
                                .test_support()
                                .w_full()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(t.space.small)
                                .p(t.space.small)
                                .sovra_surface(Surface::Subtle, cx)
                                .child(
                                    div()
                                        .min_w_0()
                                        .sovra_text(TextRole::Body, cx)
                                        .truncate()
                                        .child(name.clone()),
                                )
                                .child(
                                    design::button(("trusted-recipient-ask", idx), "Ask first", cx)
                                        .small()
                                        .ghost()
                                        .accessibility_label(format!(
                                            "Ask me before Sovra sends to {name}"
                                        ))
                                        .on_click(cx.listener(move |view, _, _, cx| {
                                            view.send_connection(
                                                ConnectionCommand::TrustRecipient {
                                                    channel,
                                                    recipient: recipient.clone(),
                                                    trusted: false,
                                                },
                                                cx,
                                            );
                                        })),
                                )
                        },
                    )),
            );
        }

        if !state.recent_messages.is_empty() {
            section = section.child(
                v_flex()
                    .id("whatsapp-bridged-messages")
                    .test_support()
                    .w_full()
                    .gap(t.space.small)
                    .child(caption("Recent messages from your linked apps", cx))
                    .children(state.recent_messages.iter().enumerate().map(|(idx, msg)| {
                        v_flex()
                            .id(("whatsapp-msg-row", idx))
                            .test_support()
                            .w_full()
                            .p(t.space.small)
                            .gap(t.space.hair)
                            .sovra_surface(Surface::Subtle, cx)
                            .child(
                                div()
                                    .sovra_text(TextRole::Caption, cx)
                                    .text_color(cx.theme().link)
                                    .child(format!(
                                        "{} · {}",
                                        msg.sender_name,
                                        msg.channel.label()
                                    )),
                            )
                            .child(div().sovra_text(TextRole::Body, cx).child(msg.text.clone()))
                            .children(
                                msg.reply_text
                                    .clone()
                                    .map(|reply| caption(format!("Sovra: {reply}"), cx)),
                            )
                    })),
            );
        }

        section
    }

    /// Telegram: a bot of your own, connected with the token `@BotFather` gives you. You
    /// prove it is yours by sending it a code, then it answers you.
    pub(crate) fn render_telegram_section(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let state = &self.connections;
        let status = &state.telegram;
        let linked = status.is_linked();

        let mut section = connection_section(
            "settings-telegram",
            "Telegram",
            "Talk to Sovra from Telegram through a bot of your own. In Telegram, open @BotFather, send /newbot, and paste the token it gives you here.",
            cx,
        )
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(t.space.small)
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(t.space.compact)
                        .child(Icon::new(IconName::Send).small().text_color(cx.theme().link))
                        .child(div().sovra_text(TextRole::Body, cx).child("Telegram"))
                        .child(
                            div()
                                .id("telegram-status-badge")
                                .test_support()
                                .child(pill(status.badge_label().to_owned(), cx)),
                        ),
                )
                .children(linked.then(|| {
                    design::button("telegram-disconnect-btn", "Disconnect Telegram", cx)
                        .small()
                        .ghost()
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.send_connection(ConnectionCommand::DisconnectTelegram, cx);
                        }))
                })),
        );

        match status {
            TelegramStatus::Disconnected | TelegramStatus::Error { .. } => {
                if let TelegramStatus::Error { message } = status {
                    section = section.child(
                        caption(message.clone(), cx)
                            .id("telegram-error")
                            .test_support()
                            .role(gpui_kit::Role::Alert)
                            .aria_label(message.clone())
                            .text_color(cx.theme().danger),
                    );
                }
                section = section.child(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(
                            div().prefer_width(t.layout.filter_width).child(
                                Input::new(&self.whatsapp_form.telegram_token)
                                    .id("telegram-token-input")
                                    .aria_label("Telegram bot token")
                                    .small(),
                            ),
                        )
                        .child(
                            design::primary_button("telegram-connect-btn", "Connect Telegram", cx)
                                .small()
                                .icon(IconName::Send)
                                .on_click(cx.listener(|view, _, window, cx| {
                                    let token = view
                                        .whatsapp_form
                                        .telegram_token
                                        .read(cx)
                                        .value()
                                        .to_string();
                                    view.send_connection(
                                        ConnectionCommand::ConnectTelegram { token },
                                        cx,
                                    );
                                    view.whatsapp_form
                                        .telegram_token
                                        .update(cx, |input, cx| input.set_value("", window, cx));
                                })),
                        ),
                );
            }
            TelegramStatus::Connecting => {
                section = section.child(
                    caption("Checking the token with Telegram…", cx)
                        .id("telegram-connecting")
                        .test_support(),
                );
            }
            TelegramStatus::AwaitingOwner { bot_username, code } => {
                section = section.child(
                    v_flex()
                        .id("telegram-link-code")
                        .test_support()
                        .w_full()
                        .p(t.space.medium)
                        .gap(t.space.small)
                        .sovra_surface(Surface::Subtle, cx)
                        .child(
                            div()
                                .sovra_text(TextRole::SectionTitle, cx)
                                .child(format!("Your bot @{bot_username} is live")),
                        )
                        .child(caption(
                            format!(
                                "In Telegram, open @{bot_username}, press Start, and send it this code so it knows you are its owner:"
                            ),
                            cx,
                        ))
                        .child(
                            h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(t.space.small)
                                .child(
                                    // A status: the code is replaced after ten minutes
                                    // or a few wrong tries, and the new one is said.
                                    div()
                                        .id("telegram-code")
                                        .test_support()
                                        .role(gpui_kit::Role::Status)
                                        .aria_label(format!("Code {code}"))
                                        .px(t.space.small)
                                        .py(t.space.hair)
                                        .rounded(t.radius.input)
                                        .bg(t.nav_active_background)
                                        .sovra_text(TextRole::SectionTitle, cx)
                                        .text_color(cx.theme().link)
                                        .child(code.clone()),
                                )
                                .child({
                                    let code = code.clone();
                                    design::button("telegram-copy-code", "Copy code", cx)
                                        .small()
                                        .accessibility_label("Copy the code to paste into Telegram")
                                        .on_click(move |_, _, cx| {
                                            cx.write_to_clipboard(
                                                gpui_kit::ClipboardItem::new_string(code.clone()),
                                            );
                                        })
                                }),
                        )
                        .child(
                            caption(
                                "Send the numbers exactly as shown, with no spaces. The code works for about ten minutes and a few tries. If it changes here, send the new one.",
                                cx,
                            )
                            .whitespace_normal(),
                        ),
                );
            }
            TelegramStatus::Connected {
                bot_username,
                owner_name,
                online,
                ..
            } => {
                let settings = state.telegram_settings;
                section = section.child(
                    v_flex()
                        .id("telegram-connected-details")
                        .test_support()
                        .w_full()
                        .p(t.space.medium)
                        .gap(t.space.small)
                        .sovra_surface(Surface::Subtle, cx)
                        .child(
                            div()
                                .sovra_text(TextRole::SectionTitle, cx)
                                .child(format!("@{bot_username} answers {owner_name}")),
                        )
                        .child(caption(
                            if *online {
                                "Message your bot in Telegram and Sovra replies there.".to_owned()
                            } else if state.waiting_for_reconnect.contains(&ChannelKind::Telegram) {
                                "Not connected. Press Reconnect to try again.".to_owned()
                            } else {
                                "Reconnecting to Telegram…".to_owned()
                            },
                            cx,
                        ))
                        .children((!*online).then(|| {
                            reconnect_button("telegram-reconnect", ChannelKind::Telegram, cx)
                        }))
                        .child(
                            h_flex()
                                .w_full()
                                .flex_wrap()
                                .gap(t.space.medium)
                                .child(
                                    Switch::new("telegram-toggle-owner-only")
                                        .checked(settings.only_owner)
                                        .label("Only answer me, not other people who find the bot")
                                        .on_click(cx.listener(
                                            move |view, checked: &bool, _, cx| {
                                                view.send_connection(
                                                    ConnectionCommand::UpdateTelegramSettings {
                                                        settings: TelegramSettings {
                                                            only_owner: *checked,
                                                            ..settings
                                                        },
                                                    },
                                                    cx,
                                                );
                                            },
                                        )),
                                )
                                .child(
                                    Switch::new("telegram-toggle-auto-reply")
                                        .checked(settings.auto_reply_enabled)
                                        .label("Answer Telegram messages automatically")
                                        .on_click(cx.listener(
                                            move |view, checked: &bool, _, cx| {
                                                view.send_connection(
                                                    ConnectionCommand::UpdateTelegramSettings {
                                                        settings: TelegramSettings {
                                                            auto_reply_enabled: *checked,
                                                            ..settings
                                                        },
                                                    },
                                                    cx,
                                                );
                                            },
                                        )),
                                ),
                        ),
                );
            }
        }

        section
    }

    pub(crate) fn render_whatsapp_qr_modal(
        &self,
        state: &ConnectionsState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = design::tokens(cx);

        let body: AnyElement = match &state.whatsapp {
            WhatsAppStatus::AwaitingQrScan { ticket } => {
                self.render_scan_step(ticket, cx).into_any_element()
            }
            WhatsAppStatus::VerifyingHandshake { device_label } => caption(
                format!("{device_label} accepted the link. Finishing up…"),
                cx,
            )
            .id("whatsapp-finishing")
            .test_support()
            .into_any_element(),
            WhatsAppStatus::Error { message } => v_flex()
                .id("whatsapp-pairing-error")
                .test_support()
                .gap(t.space.small)
                .child(caption(message.clone(), cx).text_color(cx.theme().danger))
                .child(
                    design::primary_button("whatsapp-retry-btn", "Try again", cx)
                        .small()
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.send_connection(ConnectionCommand::StartWhatsAppPairing, cx);
                        })),
                )
                .into_any_element(),
            WhatsAppStatus::Disconnected
            | WhatsAppStatus::Connecting { .. }
            | WhatsAppStatus::Connected { .. } => caption("Contacting WhatsApp…", cx)
                .id("whatsapp-contacting")
                .test_support()
                .into_any_element(),
        };

        let instructions = "On your phone, open WhatsApp → Settings (or ⋮) → Linked devices → Link a device, then point the camera at the code. It will show as Sovra connection.";
        v_flex()
            .id("whatsapp-qr-modal")
            .test_support()
            .w_full()
            .min_w_0()
            .max_w_full()
            .p(t.space.medium)
            .gap(t.space.medium)
            .sovra_surface(Surface::Elevated, cx)
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.hair)
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .gap(t.space.small)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .sovra_text(TextRole::SectionTitle, cx)
                                    .child("Link WhatsApp to this computer"),
                            )
                            .child(
                                design::button("whatsapp-qr-close", "Cancel", cx)
                                    .small()
                                    .ghost()
                                    .flex_shrink_0()
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.send_connection(ConnectionCommand::CancelPairing, cx);
                                    })),
                            ),
                    )
                    .child(
                        caption(instructions, cx)
                            .id("whatsapp-link-instructions")
                            .test_support()
                            .aria_label(instructions)
                            .w_full()
                            .min_w_0()
                            .max_w_full()
                            .whitespace_normal(),
                    ),
            )
            .child(body)
    }

    fn render_scan_step(
        &self,
        ticket: &WhatsAppQrTicket,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let code_card: AnyElement = if ticket.has_qr() {
            render_qr_card(ticket, cx).into_any_element()
        } else {
            caption("Waiting for WhatsApp to issue a code…", cx)
                .id("whatsapp-qr-pending")
                .test_support()
                .into_any_element()
        };
        h_flex()
            .w_full()
            .flex_wrap()
            .items_start()
            .gap(t.space.medium)
            .child(code_card)
            .child(
                v_flex()
                    .prefer_width(t.layout.card_min_width)
                    .gap(t.space.small)
                    .child(
                        v_flex()
                            .gap(t.space.small)
                            .p(t.space.small)
                            .sovra_surface(Surface::Subtle, cx)
                            .child(
                                div()
                                    .sovra_text(TextRole::SectionTitle, cx)
                                    .child("Can't scan? Link with your phone number"),
                            )
                            .child(caption(
                                "Enter your WhatsApp number. Then on the phone choose “Link with phone number instead” and type the code shown here.",
                                cx,
                            ))
                            .child(
                                h_flex()
                                    .w_full()
                                    .flex_wrap()
                                    .gap(t.space.small)
                                    .child(
                                        div().prefer_width(t.layout.filter_width).child(
                                            Input::new(&self.whatsapp_form.phone)
                                                .id("whatsapp-phone-input")
                                                .aria_label("Phone number for the linking code")
                                                .small(),
                                        ),
                                    )
                                    .child(
                                        design::button("whatsapp-get-pair-code", "Get a code", cx)
                                            .small()
                                            .on_click(cx.listener(|view, _, _, cx| {
                                                let phone_number = view
                                                    .whatsapp_form
                                                    .phone
                                                    .read(cx)
                                                    .value()
                                                    .to_string();
                                                view.send_connection(
                                                    ConnectionCommand::RequestPairingCode {
                                                        phone_number,
                                                    },
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .children(ticket.pairing_code.clone().map(|code| {
                                let text = format!("Type this code on your phone: {code}");
                                div()
                                    .id("whatsapp-pairing-code-display")
                                    .test_support()
                                    .role(gpui_kit::Role::Status)
                                    .aria_label(text.clone())
                                    .px(t.space.small)
                                    .py(t.space.hair)
                                    .rounded(t.radius.input)
                                    .bg(t.nav_active_background)
                                    .sovra_text(TextRole::SectionTitle, cx)
                                    .text_color(cx.theme().link)
                                    .child(text)
                            })),
                    )
                    .child(
                        design::button("whatsapp-refresh-qr-btn", "New code", cx)
                            .small()
                            .ghost()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.send_connection(ConnectionCommand::RefreshWhatsAppQr, cx);
                            })),
                    ),
            )
    }
}

/// Brings a linked account that is not connected back now, keeping its link.
fn reconnect_button(
    id: &'static str,
    channel: ChannelKind,
    cx: &mut Context<ModelsView>,
) -> impl IntoElement + use<> {
    h_flex().child(
        design::button(id, "Reconnect", cx)
            .small()
            .accessibility_label(format!("Reconnect {}", channel.label()))
            .on_click(cx.listener(move |view, _, _, cx| {
                view.send_connection(ConnectionCommand::Reconnect { channel }, cx);
            })),
    )
}

/// QR codes have at most 177 modules a side, so the count always fits exactly.
fn cells_f32(count: usize) -> f32 {
    u16::try_from(count).map_or(f32::MAX, f32::from)
}

/// Paints the QR module grid on a canvas: one quad per run of dark modules, black on
/// white in both themes so phone cameras read it.
fn render_qr_card(ticket: &WhatsAppQrTicket, cx: &Context<ModelsView>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .items_center()
        .gap(t.space.hair)
        .child(scan_code(
            "whatsapp-qr-matrix",
            ticket.qr_matrix.clone(),
            cx,
        ))
        .child(caption(
            format!(
                "The code changes every {} seconds while this window is open.",
                ticket.expires_in_secs
            ),
            cx,
        ))
}

/// A scannable code drawn from its module grid, framed; shared by `WhatsApp` linking and
/// group invites.
pub(crate) fn scan_code(
    id: &'static str,
    matrix: Vec<Vec<bool>>,
    cx: &App,
) -> impl IntoElement + use<> {
    scan_code_named(id, "Pairing QR code", matrix, cx)
}

pub(crate) fn scan_code_named(
    id: &'static str,
    label: &'static str,
    matrix: Vec<Vec<bool>>,
    cx: &App,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let dark = t.scan_code_dark;
    let light = t.scan_code_light;
    let side = t.layout.scan_code;

    let grid = canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, (), window, _| {
            window.paint_quad(fill(bounds, light));
            let modules = matrix.len();
            if modules == 0 {
                return;
            }
            let (module, inset) = design::scan_code::geometry(
                bounds.size.width,
                u16::try_from(modules).expect("QR dimensions fit u16"),
            );
            let origin = bounds.origin + point(inset, inset);
            for (row, cells) in matrix.iter().enumerate() {
                let mut col = 0;
                while col < cells.len() {
                    if !cells[col] {
                        col += 1;
                        continue;
                    }
                    let start = col;
                    while col < cells.len() && cells[col] {
                        col += 1;
                    }
                    let run = cells_f32(col - start);
                    window.paint_quad(fill(
                        Bounds::new(
                            origin + point(module * cells_f32(start), module * cells_f32(row)),
                            size(module * run, module),
                        ),
                        dark,
                    ));
                }
            }
        },
    )
    .size_full()
    .flex_shrink_0();

    div()
        .id(id)
        .test_support()
        .aria_label(label)
        .w_full()
        .max_w(side)
        .flex_shrink_0()
        .rounded(t.radius.card)
        .border_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .id(format!("{id}-grid"))
                .test_support()
                .w_full()
                .aspect_ratio(1.)
                .child(grid),
        )
}

impl ModelsView {
    pub(crate) fn open_catalogue_kind(
        &mut self,
        kind: CatalogueKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.manual_form = None;
        self.discard_confirm = false;
        if kind == CatalogueKind::WebAddress && self.services_screen.mode == AddMode::RaspberryPi {
            self.services_screen.mode = AddMode::Paste;
        }
        // An account that only needs signing in again goes straight to it. A
        // saved setup that was never connected keeps its Connect, Edit setup and
        // Forget setup buttons: opening the card does not start a browser sign-in.
        if kind == CatalogueKind::Microsoft
            && matches!(
                self.microsoft.state,
                sovra_core::microsoft::MicrosoftState::NeedsSignIn(_)
            )
        {
            let _ = cx.global::<RuntimeClient>().0.send(Command::Microsoft(
                sovra_core::microsoft::MicrosoftCommand::Connect,
            ));
        }
        match kind {
            CatalogueKind::OnlineAi => self.open_openrouter_key_editor(window, cx),
            CatalogueKind::CompatibleService => self.open_openai_compatible_editor(window, cx),
            CatalogueKind::LocalAi
            | CatalogueKind::WhatsApp
            | CatalogueKind::Telegram
            | CatalogueKind::Google
            | CatalogueKind::GitHub
            | CatalogueKind::Microsoft
            | CatalogueKind::Storage
            | CatalogueKind::WebAddress => {
                self.connections_page = true;
                self.settings_open = false;
                self.home_open = false;
                self.open_kind = Some(kind);
                self.connection_form = None;
                self.form_subscriptions.clear();
                cx.notify();
            }
        }
    }

    pub(crate) fn render_connections_page(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.connections.qr_modal_open {
            let modal = self
                .render_whatsapp_qr_modal(&self.connections, cx)
                .into_any_element();
            return self.connections_frame(cx, modal);
        }
        if let Some(kind) = self.open_kind {
            let editor = self.render_open_connection(kind, cx);
            return self.connections_frame(cx, editor);
        }
        let catalogue = self.render_catalogue(cx);
        self.connections_frame(cx, catalogue)
    }

    fn current_catalogue(&self) -> ConnectionCatalogue {
        let mut catalogue = catalogue_from(&CatalogueSources {
            connections: &self.state.connections,
            catalogs: &self.state.catalogs,
            whatsapp: &self.connections.whatsapp,
            telegram: &self.connections.telegram,
            google: &self.google.state,
            github: &self.github.state,
            microsoft: &self.microsoft.state,
            storage: &self.storage,
            services: &self.services.services,
            probed: &self.connections.probed,
        });
        catalogue.apply_google_sign_in(&self.google);
        catalogue
    }

    /// Sidebar count for the Connections tab, from the same catalogue the page shows.
    pub(crate) fn connection_nav_summary(&self) -> Option<String> {
        self.current_catalogue().nav_summary()
    }

    fn connections_frame(&self, cx: &mut Context<Self>, body: AnyElement) -> AnyElement {
        let t = design::tokens(cx);
        let narrow = !self.width_class.fits_detail_pane();
        let column = if self.open_kind.is_some() {
            t.layout.reading_width
        } else {
            t.layout.page_width
        };
        v_flex()
            .id("connections-page")
            .test_support()
            .size_full()
            .min_w_0()
            .min_h_0()
            .p(if narrow {
                t.space.small
            } else {
                t.space.medium
            })
            .child(
                v_flex()
                    .id("connections-scroll")
                    .role(gpui_kit::Role::ScrollView)
                    .aria_label("Connections")
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .overflow_y_scroll()
                    .test_support()
                    .child(
                        v_flex()
                            .id("connections-column")
                            .test_support()
                            .w_full()
                            .max_w(column)
                            .min_w_0()
                            .mx_auto()
                            .gap(t.space.medium)
                            .child(body),
                    )
                    .map(|page| design::follows_keyboard(&self.connections_scroll, page)),
            )
            .into_any_element()
    }

    fn render_catalogue(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let catalogue = self.current_catalogue();
        let columns = crate::skill_library::columns(self.width_class);
        let count = |phase: LinkPhase| {
            catalogue
                .cards()
                .iter()
                .filter(|card| card.phase == phase)
                .count()
        };
        let (linked, needs_you, working) = (
            count(LinkPhase::Linked),
            count(LinkPhase::NeedsYou),
            count(LinkPhase::Working),
        );
        let available = catalogue.cards().len() - linked - needs_you - working;
        let chip = |id: &'static str, icon: IconName, text: String, color: Hsla, cx: &App| {
            h_flex()
                .id(id)
                .test_support()
                .aria_label(text.clone())
                .flex_shrink_0()
                .items_center()
                .gap(t.space.compact)
                .px(t.space.small)
                .py(t.space.hair)
                .rounded(t.radius.pill)
                .border_1()
                .border_color(t.material_border)
                .bg(t.subtle)
                .child(design::status_icon(icon, |icon| {
                    icon.size(t.layout.icon_small).text_color(color)
                }))
                .child(div().sovra_text(TextRole::Caption, cx).child(text))
        };
        let mut summary = h_flex()
            .id("connections-summary")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.small)
            .child(chip(
                "connections-summary-linked",
                IconName::CircleCheck,
                format!("{linked} linked"),
                cx.theme().success,
                cx,
            ));
        if needs_you > 0 {
            summary = summary.child(chip(
                "connections-summary-needs-you",
                IconName::CircleAlert,
                needs_you_words(needs_you),
                cx.theme().danger,
                cx,
            ));
        }
        if working > 0 {
            summary = summary.child(chip(
                "connections-summary-working",
                IconName::LoaderCircle,
                format!("{working} working on it"),
                t.text_secondary,
                cx,
            ));
        }
        summary = summary.child(chip(
            "connections-summary-available",
            IconName::Plus,
            format!("{available} ready to add"),
            t.text_secondary,
            cx,
        ));

        let mut page = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.large)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_end()
                    .justify_between()
                    .gap(t.space.medium)
                    .child(div().flex_1().min_w_0().child(design::page_header(
                        "Connections",
                        "Link the apps, accounts and storage you already use. Each link is separate, and you can switch any of them off.",
                        cx,
                    )))
                    .child(
                        design::button("connections-refresh", "Check links", cx)
                            .icon(IconName::CircleCheck)
                            .tooltip("Ask every linked service whether it still works")
                            .flex_shrink_0()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.send_connection(ConnectionCommand::Refresh, cx);
                            })),
                    ),
            )
            .child(Self::render_phone_install_connections(cx))
            .child(summary);

        let query = self.connection_search.read(cx).value().to_string();
        let found = catalogue.search(&query);
        let planned = search_upcoming(&query);
        page = page.child(
            div().w_full().max_w(t.layout.reading_width).child(
                Input::new(&self.connection_search)
                    .id("connection-search")
                    .aria_label("Find a connection")
                    .prefix(
                        Icon::new(IconName::Search)
                            .small()
                            .text_color(t.text_secondary),
                    )
                    .cleanable(true),
            ),
        );
        if found.is_empty() && planned.is_empty() {
            return page
                .child(Self::render_no_connection_found(&query, cx))
                .into_any_element();
        }
        for group in CatalogueGroup::ALL {
            let mut cells: Vec<AnyElement> = Vec::new();
            for hit in found.iter().filter(|hit| hit.kind.group() == group) {
                cells.push(Self::render_catalogue_card(
                    catalogue.card(hit.kind),
                    hit.because_of
                        .as_ref()
                        .map(|name| format!("Matches your link “{name}”"))
                        .or_else(|| hit.app.map(|app| format!("You can connect {app} here"))),
                    hit.app.is_some(),
                    cx,
                ));
            }
            // Planned links sit after the shipped ones in their section.
            for copy in planned.iter().filter(|copy| copy.group == group) {
                cells.push(Self::render_upcoming_card(copy, cx));
            }
            // A search hides sections with nothing in them.
            if cells.is_empty() {
                continue;
            }
            page = page.child(
                v_flex()
                    .id(gpui_kit::SharedString::from(format!(
                        "connections-group-{}",
                        group.slug()
                    )))
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.small)
                    .child(
                        div()
                            .min_w_0()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child(group.title()),
                    )
                    .child(caption(group.sentence(), cx))
                    .child(crate::skill_library::grid(cells, columns, cx)),
            );
        }
        page.into_any_element()
    }

    /// Nothing matched: say so, offer the way to add any other app, and a way back.
    fn render_no_connection_found(query: &str, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let typed = query.trim();
        v_flex()
            .id("connections-no-match")
            .test_support()
            .w_full()
            .min_w_0()
            .p(t.space.large)
            .gap(t.space.small)
            .sovra_surface(Surface::Matte, cx)
            .child(
                div()
                    .id("connections-no-match-title")
                    .aria_label(format!("Nothing here matches “{typed}”"))
                    .test_support()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child(format!("Nothing here matches “{typed}”")),
            )
            .child(caption(
                "Try an everyday word, like email, photos, phone or code. Many other apps give \
                 you an address for connecting them. Add it here.",
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::button("connections-no-match-add-tool", "Add another app", cx)
                            .primary()
                            .icon(IconName::Plus)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.open_catalogue_kind(CatalogueKind::WebAddress, window, cx);
                            })),
                    )
                    .child(
                        design::button("connections-no-match-clear", "Show everything", cx)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.connection_search.update(cx, |input, cx| {
                                    input.set_value("", window, cx);
                                });
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_catalogue_card(
        card: &CatalogueCard,
        found_for: Option<String>,
        lists_apps: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let slug = card.kind.slug();
        let kind = card.kind;
        let phase = card.phase.label();
        let (color, status_icon) = match card.phase {
            LinkPhase::Linked => (cx.theme().success, IconName::CircleCheck),
            LinkPhase::NeedsYou => (cx.theme().danger, IconName::CircleAlert),
            LinkPhase::Working => (t.text_secondary, IconName::LoaderCircle),
            LinkPhase::NotLinked => (t.text_secondary, IconName::Circle),
        };
        let tone = t.tiles.categories[match kind.group() {
            CatalogueGroup::Ai => 0,
            CatalogueGroup::Chat => 1,
            CatalogueGroup::Accounts => 2,
            CatalogueGroup::Storage => 3,
            CatalogueGroup::Tools => 4,
        }];
        let mut tile = v_flex()
            .id(gpui_kit::SharedString::from(format!(
                "connection-card-{slug}"
            )))
            .test_support()
            .size_full()
            .min_w_0()
            .p(t.space.medium)
            .gap(t.space.small)
            .sovra_surface(Surface::Matte, cx);
        // The edge says at a glance which links work and which need a look.
        tile = match card.phase {
            LinkPhase::Linked => tile.border_color(cx.theme().success.opacity(0.55)),
            LinkPhase::NeedsYou => tile.border_color(cx.theme().danger.opacity(0.6)),
            LinkPhase::NotLinked | LinkPhase::Working => tile,
        };
        let action = design::button(
            gpui_kit::SharedString::from(format!("connection-action-{slug}")),
            card.action,
            cx,
        );
        let action = match card.phase {
            LinkPhase::NotLinked | LinkPhase::NeedsYou => action.primary(),
            LinkPhase::Linked | LinkPhase::Working => action,
        };
        tile.child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.medium)
                .child(crate::skill_library::tile(kind_icon(kind), tone, cx))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(t.space.hair)
                        .child(
                            div()
                                .id(gpui_kit::SharedString::from(format!(
                                    "connection-title-{slug}"
                                )))
                                .aria_label(card.title)
                                .test_support()
                                .min_w_0()
                                .sovra_text(TextRole::SectionTitle, cx)
                                .child(card.title),
                        )
                        .child(
                            h_flex()
                                .id(gpui_kit::SharedString::from(format!(
                                    "connection-status-{slug}"
                                )))
                                .aria_label(phase)
                                .test_support()
                                .min_w_0()
                                .items_center()
                                .gap(t.space.compact)
                                .text_color(color)
                                .child(design::status_icon(status_icon, |icon| {
                                    icon.size(t.layout.icon_small)
                                }))
                                .child(div().sovra_text(TextRole::Caption, cx).child(phase)),
                        ),
                ),
        )
        .child(
            div()
                .id(gpui_kit::SharedString::from(format!(
                    "connection-sentence-{slug}"
                )))
                .aria_label(card.sentence)
                .test_support()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child(card.sentence),
        )
        .children(found_for.map(|words| {
            div()
                .id(gpui_kit::SharedString::from(format!(
                    "connection-match-{slug}"
                )))
                .aria_label(words.clone())
                .test_support()
                .w_full()
                .min_w_0()
                .truncate()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(words)
        }))
        // Keeps every card's button on the same line within a row.
        .child(div().flex_1())
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .justify_end()
                .child(
                    action
                        .flex_shrink_0()
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.open_catalogue_kind(kind, window, cx);
                            // Looked for by name: the list it is in is open already.
                            if lists_apps && view.services_screen.mode == AddMode::Closed {
                                view.services_screen.mode = AddMode::Paste;
                            }
                        })),
                ),
        )
        .into_any_element()
    }

    /// A planned link, greyed out: readable, but it cannot be opened yet.
    ///
    /// Greyed with the neutral tile and secondary text rather than lowered opacity,
    /// so the words keep the theme's readable contrast in both themes.
    fn render_upcoming_card(copy: &UpcomingCopy, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let slug = copy.slug;
        let status = UpcomingCopy::STATUS;
        v_flex()
            .id(gpui_kit::SharedString::from(format!(
                "connection-card-{slug}"
            )))
            .test_support()
            .size_full()
            .min_w_0()
            .p(t.space.medium)
            .gap(t.space.small)
            .sovra_surface(Surface::Matte, cx)
            .bg(t.subtle)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.medium)
                    .child(crate::skill_library::tile(
                        IconName::Cloud,
                        t.tiles.neutral,
                        cx,
                    ))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(t.space.hair)
                            .child(
                                div()
                                    .id(gpui_kit::SharedString::from(format!(
                                        "connection-title-{slug}"
                                    )))
                                    .aria_label(copy.title)
                                    .test_support()
                                    .min_w_0()
                                    .sovra_text(TextRole::SectionTitle, cx)
                                    .text_color(t.text_secondary)
                                    .child(copy.title),
                            )
                            .child(
                                h_flex()
                                    .id(gpui_kit::SharedString::from(format!(
                                        "connection-status-{slug}"
                                    )))
                                    .aria_label(status)
                                    .test_support()
                                    .min_w_0()
                                    .items_center()
                                    .gap(t.space.compact)
                                    .text_color(t.text_secondary)
                                    .child(design::status_icon(IconName::CalendarClock, |icon| {
                                        icon.size(t.layout.icon_small)
                                    }))
                                    .child(div().sovra_text(TextRole::Caption, cx).child(status)),
                            ),
                    ),
            )
            .child(
                div()
                    .id(gpui_kit::SharedString::from(format!(
                        "connection-sentence-{slug}"
                    )))
                    .aria_label(copy.sentence)
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .text_color(t.text_secondary)
                    .child(copy.sentence),
            )
            .child(div().flex_1())
            .child(
                h_flex().w_full().min_w_0().justify_end().child(
                    design::button(
                        gpui_kit::SharedString::from(format!("connection-action-{slug}")),
                        status,
                        cx,
                    )
                    .disabled(true)
                    .tooltip("Not ready yet. It will appear here when it is.")
                    .flex_shrink_0(),
                ),
            )
            .into_any_element()
    }

    fn render_open_connection(
        &mut self,
        kind: CatalogueKind,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let editor = match kind {
            CatalogueKind::LocalAi | CatalogueKind::CompatibleService
                if self
                    .connection_form
                    .as_ref()
                    .is_some_and(|form| form.key_entry) =>
            {
                self.render_online_editor(cx)
            }
            CatalogueKind::OnlineAi => self.render_online_editor(cx),
            CatalogueKind::CompatibleService => self.render_connection_form(cx).into_any_element(),
            CatalogueKind::LocalAi => Self::render_local_editor(cx),
            CatalogueKind::WhatsApp => self.render_connections_section(cx).into_any_element(),
            CatalogueKind::Telegram => self.render_telegram_section(cx).into_any_element(),
            CatalogueKind::Google => self.google_card.clone().map_or_else(
                || caption("Google is not available in this window.", cx).into_any_element(),
                |card| div().w_full().min_w_0().child(card).into_any_element(),
            ),
            CatalogueKind::Microsoft => self.microsoft_card.clone().map_or_else(
                || caption("Microsoft 365 is not available in this window.", cx).into_any_element(),
                IntoElement::into_any_element,
            ),
            CatalogueKind::GitHub => self.github_card.clone().map_or_else(
                || caption("GitHub is not available in this window.", cx).into_any_element(),
                |card| div().w_full().min_w_0().child(card).into_any_element(),
            ),
            CatalogueKind::Storage => self.render_storage_section(cx),
            CatalogueKind::WebAddress => self.render_service_connect_section(cx).into_any_element(),
        };
        let feedback = matches!(
            kind,
            CatalogueKind::OnlineAi | CatalogueKind::CompatibleService | CatalogueKind::LocalAi
        )
        .then(|| {
            if let Some(error) = &self.state.error {
                Some(
                    div()
                        .id("connection-model-error")
                        .test_support()
                        .aria_label(error.clone())
                        .child(caption(error.clone(), cx).text_color(cx.theme().danger)),
                )
            } else {
                self.state.notice.as_ref().map(|notice| {
                    div()
                        .id("connection-model-notice")
                        .test_support()
                        .aria_label(notice.clone())
                        .child(caption(notice.clone(), cx))
                })
            }
        })
        .flatten();
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::button(
                            "connections-back",
                            if self.discard_confirm {
                                "Discard what you typed and go back"
                            } else {
                                "All connections"
                            },
                            cx,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            // Never lose work on one press: a half-filled form
                            // asks first, as Remove and Unlink do.
                            let typing = view.storage_form_has_typing(cx)
                                || view
                                    .connection_form
                                    .as_ref()
                                    .is_some_and(|form| form.has_typing(cx))
                                || view
                                    .manual_form
                                    .as_ref()
                                    .is_some_and(|form| form.has_typing(cx));
                            if typing && !view.discard_confirm {
                                view.discard_confirm = true;
                                cx.notify();
                                return;
                            }
                            view.discard_confirm = false;
                            view.open_kind = None;
                            view.drop_storage_form();
                            view.storage_remove_confirm = None;
                            view.connection_form = None;
                            view.form_subscriptions.clear();
                            view.manual_form = None;
                            cx.notify();
                        })),
                    )
                    .children(self.discard_confirm.then(|| {
                        design::button("connections-back-stay", "Keep editing", cx)
                            .ghost()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.discard_confirm = false;
                                cx.notify();
                            }))
                    })),
            )
            .children(feedback)
            .child(editor)
            .into_any_element()
    }

    fn render_online_editor(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(form) = &self.connection_form else {
            return caption("Open this link again to add an online AI.", cx).into_any_element();
        };
        if form.key_entry || form.original.kind == ProviderKind::OpenRouter {
            self.render_key_form(form, cx).into_any_element()
        } else {
            self.render_connection_form(cx).into_any_element()
        }
    }

    fn render_local_editor(cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(caption(
                "A free AI can stay on this computer. Setting it up opens the model list so you can download one.",
                cx,
            ))
            .child(
                design::primary_button("connection-local-setup", "Set up on this computer", cx)
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(ShowLocalAi);
                    })),
            )
            .into_any_element()
    }
}

/// The picture on each kind's card.
fn kind_icon(kind: CatalogueKind) -> IconName {
    match kind {
        CatalogueKind::OnlineAi => IconName::Globe,
        CatalogueKind::LocalAi => IconName::Cpu,
        CatalogueKind::CompatibleService => IconName::Plug,
        CatalogueKind::WhatsApp => IconName::MessageCircle,
        CatalogueKind::Telegram => IconName::Send,
        CatalogueKind::Google => IconName::Mail,
        CatalogueKind::GitHub => IconName::Code,
        CatalogueKind::Microsoft => IconName::Briefcase,
        CatalogueKind::Storage => IconName::Cloud,
        CatalogueKind::WebAddress => IconName::Puzzle,
    }
}
