//! Zero-group onboarding hero (`Sync My Computers`, `Start a Group`,
//! `Join with Link or Code`) and the non-destructive `+ Start or Join` modal
//! overlay used when already in a group.

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, button::ButtonVariants as _,
    h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::Timestamp;
use sovra_core::group::{GroupCommand, InvitePreview, PairingStage, Reachability};

use crate::design::{self, SovraStyled as _, Surface, TextRole, WidthClass};
use crate::model_connection_editor::field;
use crate::models_view::{ModelsView, caption};

use super::{
    Setup, Starting, default_computer_hint, heading, is_six_digits, now_millis, status_dot, value,
    words,
};

impl ModelsView {
    /// Three-card hero chooser + Personal / Start / Join forms. Used both for
    /// the empty state and inside the non-destructive modal overlay.
    pub(super) fn render_onboarding(&self, in_modal: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let content = match self.groups_form.setup {
            Setup::Choose => self.render_setup_cards(in_modal, cx),
            Setup::Personal => self.render_personal_group(in_modal, cx),
            Setup::Start => self.render_start_group(in_modal, cx),
            Setup::JoinLink | Setup::JoinCode => self.render_join_group(in_modal, cx),
        };
        let mut container = v_flex()
            .id(if in_modal {
                "groups-modal-body"
            } else {
                "groups-onboarding"
            })
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .child(content);
        if let Some(check) = self.render_picture_check(cx) {
            container = container.child(check);
        }
        container.into_any_element()
    }

    /// Modal backdrop wrapping onboarding when the user clicks `+ Start or Join`
    /// while already belonging to one or more groups. Never drops the active group.
    pub(super) fn render_start_or_join_modal(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let max_width = if self.groups_form.setup == Setup::Choose {
            t.layout.reading_width
        } else {
            t.layout.modal_width
        };
        design::modal_scrim("groups-start-or-join-modal", "Start or join a group", cx)
            .track_focus(&self.groups_form.modal_focus)
            .test_support()
            .on_click(cx.listener(|view, _, _, cx| {
                view.groups_form.start_or_join_modal = false;
                view.groups_form.starting = None;
                cx.notify();
            }))
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    view.groups_form.start_or_join_modal = false;
                    view.groups_form.starting = None;
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(
                v_flex()
                    .id("groups-start-or-join-panel")
                    .test_support()
                    .w_full()
                    .max_w(max_width)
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
                            .gap(t.space.small)
                            .child(
                                div()
                                    .sovra_text(TextRole::SectionTitle, cx)
                                    .child("Start or join a group"),
                            )
                            .child(
                                design::button("groups-modal-close", "Close", cx)
                                    .ghost()
                                    .small()
                                    .accessibility_label("Close start or join dialog")
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.groups_form.start_or_join_modal = false;
                                        view.groups_form.starting = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .children(self.render_problem_banner(cx))
                    .child(self.render_onboarding(true, cx)),
            )
            .into_any_element()
    }

    fn render_setup_cards(&self, in_modal: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let side_by_side = self.groups_form.width_class >= WidthClass::Medium;
        let mut root = v_flex().w_full().min_w_0().gap(t.space.medium);
        if !in_modal {
            root = root.child(words(
                "Share notes, files, projects, helpers, and AI directly between your computers — private to your group, no cloud account needed.",
                cx,
            ));
        }

        let personal_card = v_flex()
            .id("groups-personal")
            .test_support()
            .flex_1()
            .min_w_0()
            .justify_between()
            .gap(t.space.medium)
            .p(t.space.large)
            .sovra_surface(Surface::Matte, cx)
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.small)
                    .child(heading("Sync My Computers", cx))
                    .child(words(
                        "Create a private “Personal” group just for you, then link your other laptop or desktop.",
                        cx,
                    )),
            )
            .child(
                design::primary_button("groups-choose-personal", "Sync My Computers", cx)
                    .w_full()
                    .accessibility_label("Create a personal group to sync your own computers")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.groups_form.setup = Setup::Personal;
                        cx.notify();
                    })),
            );

        let start_card = v_flex()
            .id("groups-start")
            .test_support()
            .flex_1()
            .min_w_0()
            .justify_between()
            .gap(t.space.medium)
            .p(t.space.large)
            .sovra_surface(Surface::Matte, cx)
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.small)
                    .child(heading("Start a Group", cx))
                    .child(words(
                        "Create a private space for your family, friends, or team. You'll get an invite link and QR code right after.",
                        cx,
                    )),
            )
            .child(
                design::button("groups-choose-start", "Start a Group", cx)
                    .w_full()
                    .accessibility_label("Start a new group")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.groups_form.setup = Setup::Start;
                        cx.notify();
                    })),
            );

        let join_card = v_flex()
            .id("groups-join")
            .test_support()
            .flex_1()
            .min_w_0()
            .justify_between()
            .gap(t.space.medium)
            .p(t.space.large)
            .sovra_surface(Surface::Matte, cx)
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.small)
                    .child(heading("Join a Group", cx))
                    .child(words(
                        "Paste an invite link someone sent you, or enter a 6-digit code if they're in the same room.",
                        cx,
                    )),
            )
            .child(
                design::button("groups-choose-join", "Join a Group", cx)
                    .w_full()
                    .accessibility_label("Join an existing group with a link or code")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.groups_form.setup = Setup::JoinLink;
                        cx.notify();
                    })),
            );

        let cards: AnyElement = if side_by_side {
            h_flex()
                .w_full()
                .min_w_0()
                .items_stretch()
                .gap(t.space.medium)
                .child(personal_card)
                .child(start_card)
                .child(join_card)
                .into_any_element()
        } else {
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.medium)
                .child(personal_card)
                .child(start_card)
                .child(join_card)
                .into_any_element()
        };
        root = root.child(cards);
        root.into_any_element()
    }

    fn render_personal_group(&self, in_modal: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let form = &self.groups_form;
        let busy = form.starting == Some(Starting::Create);
        v_flex()
            .id("groups-personal-form")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(heading("Sync My Computers", cx))
            .child(words(
                "We'll create a private group called “Personal” and immediately show a link and 6-digit code for your other computer.",
                cx,
            ))
            .child(field(
                "groups-personal-computer-name",
                "This computer",
                &form.computer_name,
                default_computer_hint(),
                cx,
            ))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button(
                            "groups-personal-create",
                            if busy {
                                "Creating…"
                            } else {
                                "Create & Link Computer"
                            },
                            cx,
                        )
                        .disabled(busy)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.submit_create_personal_group(cx);
                        })),
                    )
                    .child(Self::back_to_choose(in_modal, cx)),
            )
            .into_any_element()
    }

    fn render_start_group(&self, in_modal: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let form = &self.groups_form;
        let busy = form.starting == Some(Starting::Create);
        let empty_name = value(&form.group_name, cx).is_empty();
        v_flex()
            .id("groups-start-form")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(heading("Start a new group", cx))
            .child(words(
                "Pick a name for your group. You can invite people or link another computer right after.",
                cx,
            ))
            .child(field(
                "groups-start-name",
                "Group name",
                &form.group_name,
                "Everyone in the group sees this name (for example: Family or Design Team).",
                cx,
            ))
            .child(field(
                "groups-start-your-name",
                "Your name",
                &form.your_name,
                "How others in this group will see you.",
                cx,
            ))
            .child(field(
                "groups-start-computer-name",
                "This computer",
                &form.computer_name,
                default_computer_hint(),
                cx,
            ))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button(
                            "groups-create",
                            if busy { "Starting…" } else { "Start Group" },
                            cx,
                        )
                        .disabled(busy || empty_name)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.submit_create_group(cx);
                        })),
                    )
                    .child(Self::back_to_choose(in_modal, cx)),
            )
            .into_any_element()
    }

    fn render_join_group(&self, in_modal: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let form = &self.groups_form;
        let by_code = form.setup == Setup::JoinCode;
        let waiting = self.groups.join_waiting.clone();
        let joining = matches!(self.groups.pairing, PairingStage::Connecting)
            || waiting.is_some()
            || form.starting == Some(Starting::Join);
        let now = Timestamp(now_millis());
        let link_value = value(&form.join_link, cx);
        let code_value = value(&form.join_code, cx);
        let preview = (!by_code)
            .then(|| InvitePreview::of(&link_value, now))
            .flatten();
        let link_is_bad = matches!(preview, Some(Err(_)));
        let code_valid = is_six_digits(&code_value);
        let reach = self.groups.network.reach;

        let mut join = v_flex()
            .id("groups-join-form")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .child(heading("Join a group", cx))
            .child(
                h_flex()
                    .id("groups-join-way")
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::button("groups-join-way-link", "Invite Link", cx)
                            .small()
                            .selected(!by_code)
                            .toggled(!by_code)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.groups_form.setup = Setup::JoinLink;
                                cx.notify();
                            })),
                    )
                    .child(
                        design::button("groups-join-way-code", "6-Digit Code", cx)
                            .small()
                            .selected(by_code)
                            .toggled(by_code)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.groups_form.setup = Setup::JoinCode;
                                cx.notify();
                            })),
                    ),
            );
        if by_code {
            join = join.child(field(
                "groups-join-code",
                "6-digit code",
                &form.join_code,
                "Type the six digits shown on their screen. Both computers must be on the same Wi-Fi.",
                cx,
            ));
        } else {
            let mut link_field = field(
                "groups-join-link",
                "Invite link",
                &form.join_link,
                "Paste the whole sovra://join link from their message or email.",
                cx,
            );
            match &preview {
                Some(Ok(invite)) => {
                    link_field = link_field.child(
                        div()
                            .id("groups-join-preview")
                            .role(gpui_kit::Role::Status)
                            .aria_label(invite.sentence(now))
                            .test_support()
                            .p(t.space.compact)
                            .sovra_surface(Surface::Subtle, cx)
                            .sovra_text(TextRole::Body, cx)
                            .child(format!("✓ {}", invite.sentence(now))),
                    );
                }
                Some(Err(error)) => {
                    link_field = link_field.child(
                        div()
                            .id("groups-join-preview")
                            .role(gpui_kit::Role::Status)
                            .aria_label(error.advice())
                            .test_support()
                            .p(t.space.compact)
                            .sovra_surface(Surface::Subtle, cx)
                            .sovra_text(TextRole::Body, cx)
                            .text_color(cx.theme().danger)
                            .child(error.advice()),
                    );
                }
                None => {}
            }
            join = join.child(link_field);
        }
        if matches!(reach, Reachability::Offline | Reachability::SameNetworkOnly) {
            join = join.child(
                h_flex()
                    .id("groups-join-reach")
                    .test_support()
                    .items_center()
                    .gap(t.space.small)
                    .p(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx)
                    .child(status_dot(cx.theme().warning, cx))
                    .child(words(format!("{}. {}", reach.title(), reach.detail()), cx)),
            );
        }
        join = join
            .child(field(
                "groups-join-computer-name",
                "This computer",
                &form.computer_name,
                default_computer_hint(),
                cx,
            ))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .items_center()
                    .child(if by_code {
                        design::primary_button(
                            "groups-join-code-button",
                            if joining {
                                "Connecting…"
                            } else {
                                "Join Group"
                            },
                            cx,
                        )
                        .disabled(joining || !code_valid)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.submit_join_by_code(cx);
                        }))
                    } else {
                        design::primary_button(
                            "groups-join-button",
                            if joining {
                                "Connecting…"
                            } else {
                                "Join Group"
                            },
                            cx,
                        )
                        .disabled(joining || link_value.is_empty() || link_is_bad)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.submit_join_by_link(cx);
                        }))
                    })
                    .child(Self::back_to_choose(in_modal, cx))
                    .children((joining && waiting.is_none()).then(|| caption("Connecting…", cx))),
            )
            .children(waiting.map(|waiting| {
                v_flex()
                    .id("groups-join-waiting")
                    .role(gpui_kit::Role::Status)
                    .aria_label(waiting.message())
                    .test_support()
                    .w_full()
                    .gap(t.space.small)
                    .p(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx)
                    .border_1()
                    .border_color(cx.theme().primary)
                    .child(heading("Waiting for the other computer…", cx))
                    .child(words(waiting.message(), cx))
                    .child(
                        design::button("groups-join-stop", "Stop trying", cx)
                            .small()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.send_for_pairing(GroupCommand::CancelPairing, cx);
                            })),
                    )
            }));
        join.into_any_element()
    }

    pub(super) fn render_picture_check(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let PairingStage::ConfirmCode { code, here, .. } = &self.groups.pairing else {
            return None;
        };
        let t = design::tokens(cx);
        let pictures: String = code
            .emoji
            .iter()
            .map(|(picture, _)| *picture)
            .collect::<Vec<_>>()
            .join("  ");
        let mut check = v_flex()
            .id("groups-picture-check")
            .test_support()
            .w_full()
            .gap(t.space.small)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .border_1()
            .border_color(cx.theme().primary)
            .child(heading("Check both screens match", cx))
            .child(words(
                "Do both screens show the exact same four pictures and digits?",
                cx,
            ))
            .child(
                div()
                    .id("groups-pictures")
                    .test_support()
                    .aria_label(code.spoken())
                    .sovra_text(TextRole::PageTitle, cx)
                    .child(pictures),
            )
            .child(caption(format!("{} · {}", code.spoken(), code.digits), cx));
        check = match here {
            None => check.child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button("groups-pictures-match", "Yes, they match", cx)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.send_for_pairing(
                                    GroupCommand::ConfirmCode { matches: true },
                                    cx,
                                );
                            })),
                    )
                    .child(
                        design::button("groups-pictures-differ", "No, cancel", cx).on_click(
                            cx.listener(|view, _, _, cx| {
                                view.send_for_pairing(
                                    GroupCommand::ConfirmCode { matches: false },
                                    cx,
                                );
                            }),
                        ),
                    ),
            ),
            Some(_) => check.child(caption("Waiting for the other person to confirm…", cx)),
        };
        Some(check.into_any_element())
    }

    fn back_to_choose(_in_modal: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        design::button("groups-setup-back", "Back", cx)
            .ghost()
            .on_click(cx.listener(|view, _, _, cx| {
                view.groups_form.setup = Setup::Choose;
                view.groups_form.starting = None;
                cx.notify();
            }))
    }
}
