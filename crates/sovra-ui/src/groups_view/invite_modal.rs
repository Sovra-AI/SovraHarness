//! `+ Invite` modal with 3 modes: Link & QR, 6-Digit Code (with inline emoji
//! SAS verification), and My Computer.

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, button::ButtonVariants as _,
    h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, ClipboardItem, Context, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, div, prelude::FluentBuilder as _,
};
use sovra_core::Timestamp;
use sovra_core::group::{
    GroupCommand, InviteKind, ROLE_CHOICES, Role, role_explained, role_name, time_left_label,
};

use crate::design::{self, SovraStyled as _, Surface, TextRole, WidthClass};
use crate::model_connection_editor::field;
use crate::models_view::{ModelsView, caption};

use super::{
    heading, invite_target_for_own_device, invite_target_for_person, now_millis,
    short_code_target_for_own_device, short_code_target_for_person, value, words,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum InviteMode {
    #[default]
    LinkAndQr,
    ShortCode,
    OwnDevice,
}

impl ModelsView {
    pub(super) fn render_invite_modal(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let manage = self.groups.can_manage();
        let mode = if !manage && self.groups_form.invite_mode != InviteMode::OwnDevice {
            InviteMode::OwnDevice
        } else {
            self.groups_form.invite_mode
        };
        let modal_title = if manage {
            "Invite to group"
        } else {
            "Add my other computer"
        };
        let single_row = self.groups_form.width_class >= WidthClass::Medium;
        let mut body = v_flex().w_full().min_w_0().gap(t.space.medium);

        // Single-row segmented mode bar
        let mut tabs = h_flex()
            .id("groups-invite-tabs")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.hair)
            .p(t.space.hair)
            .sovra_surface(Surface::Subtle, cx)
            .when(single_row, gpui_kit::Styled::flex_nowrap)
            .when(!single_row, gpui_kit::Styled::flex_wrap);
        if manage {
            tabs = tabs
                .child(
                    design::button("groups-invite-mode-link", "Link & QR", cx)
                        .small()
                        .flex_1()
                        .min_w_0()
                        .selected(mode == InviteMode::LinkAndQr)
                        .toggled(mode == InviteMode::LinkAndQr)
                        .accessibility_label("Invite with a link or QR code")
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.groups_form.invite_mode = InviteMode::LinkAndQr;
                            cx.notify();
                        })),
                )
                .child(
                    design::button("groups-invite-mode-code", "6-Digit Code", cx)
                        .small()
                        .flex_1()
                        .min_w_0()
                        .selected(mode == InviteMode::ShortCode)
                        .toggled(mode == InviteMode::ShortCode)
                        .accessibility_label("Invite with a nearby 6-digit code")
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.groups_form.invite_mode = InviteMode::ShortCode;
                            cx.notify();
                        })),
                );
        }
        tabs = tabs.child(
            design::button("groups-invite-mode-device", "My Computer", cx)
                .small()
                .flex_1()
                .min_w_0()
                .selected(mode == InviteMode::OwnDevice)
                .toggled(mode == InviteMode::OwnDevice)
                .accessibility_label("Link another one of your computers")
                .on_click(cx.listener(|view, _, _, cx| {
                    view.groups_form.invite_mode = InviteMode::OwnDevice;
                    cx.notify();
                })),
        );
        body = body.child(tabs);

        match mode {
            InviteMode::LinkAndQr => {
                body = body.child(self.render_invite_person_fields(cx)).child(
                    design::primary_button("groups-invite-member", "Create & copy invite link", cx)
                        .disabled(self.groups_form.copy_pending)
                        .on_click(cx.listener(|view, _, _, cx| {
                            let name = value(&view.groups_form.invite_name, cx);
                            let role = view.groups_form.invite_role;
                            let target = invite_target_for_person(&name, role);
                            view.create_and_copy_invite(
                                GroupCommand::InvitePerson { name, role },
                                target,
                                cx,
                            );
                        })),
                );
            }
            InviteMode::ShortCode => {
                body = body.child(self.render_invite_person_fields(cx)).child(
                    design::primary_button("groups-code-person", "Show 6-digit code", cx).on_click(
                        cx.listener(|view, _, _, cx| {
                            let name = value(&view.groups_form.invite_name, cx);
                            let role = view.groups_form.invite_role;
                            let target = short_code_target_for_person(&name, role);
                            view.request_short_code(
                                GroupCommand::ShowShortCode {
                                    kind: InviteKind::Person { name, role },
                                },
                                target,
                                cx,
                            );
                        }),
                    ),
                );
            }
            InviteMode::OwnDevice => {
                body = body
                    .child(words(
                        "On your other computer, open Sovra → Groups → Join a Group and paste this link or type the 6 digits.",
                        cx,
                    ))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap(t.space.small)
                            .child(
                                design::primary_button(
                                    "groups-invite-computer",
                                    "Create link for my computer",
                                    cx,
                                )
                                .disabled(self.groups_form.copy_pending)
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.create_and_copy_invite(
                                        GroupCommand::InviteComputer,
                                        invite_target_for_own_device(),
                                        cx,
                                    );
                                })),
                            )
                            .child(
                                design::button(
                                    "groups-code-computer",
                                    "Show 6-digit code (same Wi-Fi)",
                                    cx,
                                )
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.request_short_code(
                                        GroupCommand::ShowShortCode {
                                            kind: InviteKind::OwnDevice,
                                        },
                                        short_code_target_for_own_device(),
                                        cx,
                                    );
                                })),
                            ),
                    );
            }
        }

        // Generated invite link + QR code (scoped to the matching mode when known)
        let show_invite = self
            .groups_form
            .invite_target
            .as_ref()
            .is_none_or(|target| target.mode == mode);
        if show_invite && let Some((link, expires_at)) = self.groups.invite.clone() {
            let now = Timestamp(now_millis());
            let left = time_left_label(expires_at, now);
            let copied = self.groups_form.copied_link.as_ref() == Some(&link);
            let scope_label = self
                .groups_form
                .invite_target
                .as_ref()
                .map(|target| target.label.clone());
            let mut card = v_flex()
                .id("groups-invite-ready")
                .test_support()
                .w_full()
                .gap(t.space.small)
                .p(t.space.medium)
                .sovra_surface(Surface::Subtle, cx)
                .border_1()
                .border_color(cx.theme().primary)
                .children(scope_label.map(|label| {
                    caption(label.clone(), cx)
                        .id("groups-invite-scope")
                        .aria_label(label)
                        .test_support()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                }))
                .child(heading(
                    if copied {
                        "Invite link ready & copied"
                    } else {
                        "Invite link ready"
                    },
                    cx,
                ))
                .child(caption(
                    format!("Single-use link · expires in {left}. Send it privately."),
                    cx,
                ))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap(t.space.small)
                        .child(
                            div()
                                .id("groups-invite-link")
                                .role(gpui_kit::Role::Note)
                                .aria_label(format!("Invite link: {link}"))
                                .test_support()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .sovra_text(TextRole::Caption, cx)
                                .child(link.clone()),
                        )
                        .child(
                            design::button(
                                "groups-copy-link",
                                if copied { "Copied ✓" } else { "Copy link" },
                                cx,
                            )
                            .small()
                            .accessibility_label(if copied {
                                "Invite link copied to clipboard"
                            } else {
                                "Copy invite link to clipboard"
                            })
                            .on_click(cx.listener(
                                move |view, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                                    view.groups_form.copied_link = Some(link.clone());
                                    cx.notify();
                                },
                            )),
                        ),
                );
            if !self.groups.invite_qr.is_empty() {
                card = card.child(h_flex().justify_center().child(
                    crate::connections_view::scan_code(
                        "groups-invite-qr",
                        self.groups.invite_qr.clone(),
                        cx,
                    ),
                ));
            }
            body = body.child(card);
        }

        // Generated 6-digit code (scoped to the matching mode when known)
        let show_code = self
            .groups_form
            .short_code_target
            .as_ref()
            .is_none_or(|target| target.mode == mode);
        if show_code && let Some((code, expires_at)) = self.groups.short_code.clone() {
            let left = time_left_label(expires_at, Timestamp(now_millis()));
            let copied = self.groups_form.copied_code.as_ref() == Some(&code);
            let scope_label = self
                .groups_form
                .short_code_target
                .as_ref()
                .map(|target| target.label.clone());
            body = body.child(
                v_flex()
                    .id("groups-short-code-card")
                    .test_support()
                    .w_full()
                    .gap(t.space.compact)
                    .p(t.space.medium)
                    .sovra_surface(Surface::Subtle, cx)
                    .border_1()
                    .border_color(cx.theme().primary)
                    .children(scope_label.map(|label| {
                        caption(label.clone(), cx)
                            .id("groups-short-code-scope")
                            .aria_label(label)
                            .test_support()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    }))
                    .child(caption("Type this code on their computer (same Wi-Fi)", cx))
                    .child(
                        h_flex()
                            .w_full()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(t.space.small)
                            .child(
                                div()
                                    .id("groups-short-code")
                                    .test_support()
                                    .aria_label(code.clone())
                                    .sovra_text(TextRole::PageTitle, cx)
                                    .child(code.clone()),
                            )
                            .child(
                                design::button(
                                    "groups-copy-code",
                                    if copied { "Copied ✓" } else { "Copy code" },
                                    cx,
                                )
                                .small()
                                .accessibility_label(if copied {
                                    "6-digit code copied to clipboard"
                                } else {
                                    "Copy 6-digit code to clipboard"
                                })
                                .on_click(cx.listener(
                                    move |view, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            code.clone(),
                                        ));
                                        view.groups_form.copied_code = Some(code.clone());
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                    .child(caption(format!("Single guess · expires in {left}."), cx)),
            );
        }

        if let Some(check) = self.render_picture_check(cx) {
            body = body.child(check);
        }

        design::modal_scrim("groups-invite-modal", modal_title, cx)
            .track_focus(&self.groups_form.modal_focus)
            .test_support()
            .on_click(cx.listener(|view, _, _, cx| {
                view.groups_form.invite_modal = false;
                cx.notify();
            }))
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    view.groups_form.invite_modal = false;
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(
                v_flex()
                    .id("groups-invite-modal-panel")
                    .test_support()
                    .w_full()
                    .max_w(t.layout.modal_width)
                    .max_h_full()
                    .gap(t.space.medium)
                    .p(t.space.large)
                    .overflow_y_scroll()
                    .sovra_surface(Surface::Elevated, cx)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .sovra_text(TextRole::SectionTitle, cx)
                                    .child(modal_title),
                            )
                            .child(
                                design::button("groups-invite-close", "Close", cx)
                                    .ghost()
                                    .small()
                                    .accessibility_label("Close invite dialog")
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.groups_form.invite_modal = false;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .children(self.render_problem_banner(cx))
                    .child(body),
            )
            .into_any_element()
    }

    fn render_invite_person_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let chosen: Role = self.groups_form.invite_role;
        v_flex()
            .w_full()
            .gap(t.space.small)
            .child(field(
                "groups-invite-name",
                "Their name",
                &self.groups_form.invite_name,
                "Shown beside what they share.",
                cx,
            ))
            .child(
                v_flex()
                    .gap(t.space.compact)
                    .child(caption("Role", cx))
                    .child(h_flex().flex_wrap().gap(t.space.compact).children(
                        ROLE_CHOICES.into_iter().map(|role| {
                            design::button(
                                ("groups-invite-role", role as usize),
                                role_name(role),
                                cx,
                            )
                            .small()
                            .selected(role == chosen)
                            .toggled(role == chosen)
                            .accessibility_label(format!("Role: {}", role_name(role)))
                            .on_click(cx.listener(
                                move |view, _, _, cx| {
                                    view.groups_form.invite_role = role;
                                    cx.notify();
                                },
                            ))
                        }),
                    ))
                    .child(caption(role_explained(chosen), cx)),
            )
            .into_any_element()
    }
}
