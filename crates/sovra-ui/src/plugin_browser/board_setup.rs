//! A board plugin's setup, in the order the official guides give it: pick the
//! board, follow its first steps, let this computer in with an SSH key, then
//! **Start developing** opens the Code workspace with a project for that board.
//! The SSH work happens in the runtime (`CodeCommand::CheckBoardAccess` and
//! `AddBoardKey`); this file only shows where it stands.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Disableable as _, Icon, button::ButtonVariants as _, h_flex, input::Input, v_flex,
};
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
};
use sovra_core::{
    Command,
    code::{
        CodeCommand, DeviceKind, DeviceModel,
        board_access::{self, BoardAccess},
    },
    models::ModelSecret,
};

use crate::{
    RuntimeClient,
    design::{self, SovraStyled as _, TextRole},
    shell::Shell,
};

/// The "Which model is it?" choice that leaves the family's pin reference in use.
pub(super) const NOT_SURE: &str = "not-sure";

impl Shell {
    /// Opens (or closes) the setup panel for one board, with its usual address filled in.
    pub(crate) fn toggle_board_setup(
        &mut self,
        model: &'static DeviceModel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.plugins.board == Some(model.id) {
            self.plugins.board = None;
            // A password typed and not sent does not outlive the panel.
            self.plugins
                .board_password
                .update(cx, |input, cx| input.set_value("", window, cx));
        } else {
            self.plugins.board = Some(model.id);
            self.plugins.key_tried = None;
            self.plugins.board_exact = None;
            let mut choices =
                vec![crate::widgets::select::Choice::new(NOT_SURE, "Not sure").readable()];
            choices.extend(
                sovra_core::code::exact_models(model.id)
                    .into_iter()
                    .map(|board| {
                        crate::widgets::select::Choice::new(board.id, board.name).readable()
                    }),
            );
            self.plugins.board_model.update(cx, |select, cx| {
                select.set_items(
                    gpui_kit::component::searchable_list::SearchableVec::new(choices),
                    window,
                    cx,
                );
                select.set_selected_value(&NOT_SURE.to_owned(), window, cx);
            });
            self.plugins.board_address.update(cx, |input, cx| {
                input.set_value(model.address_hint, window, cx);
            });
            self.plugins
                .board_password
                .update(cx, |input, cx| input.set_value("", window, cx));
            // Look for the board straight away at its usual address, so most people
            // never press a button before they see where they stand.
            if model.kind == DeviceKind::Linux {
                self.board_command(
                    CodeCommand::CheckBoardAccess {
                        address: model.address_hint.to_owned(),
                    },
                    cx,
                );
            }
        }
        cx.notify();
    }

    /// Opens Plugins at a board's plugin, with its setup open when the plugin is on,
    /// so every way in (the Skills page, a chat shortcut) ends at the same place.
    pub(crate) fn show_board(
        &mut self,
        model_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_tab(sovra_core::NavTab::Plugins, cx);
        let Some(model) = sovra_core::code::device_model(model_id) else {
            return;
        };
        let enabled = sovra_core::plugins::OFFICIAL_PLUGINS
            .iter()
            .find(|plugin| plugin.boards.contains(&model.id))
            .is_some_and(|plugin| {
                let id = plugin.id();
                self.plugins
                    .state
                    .library
                    .installed
                    .iter()
                    .any(|installed| installed.entry.id == id && installed.enabled)
            });
        if enabled && self.plugins.board != Some(model.id) {
            self.toggle_board_setup(model, window, cx);
        }
    }

    fn board_command(&mut self, command: CodeCommand, cx: &mut Context<Self>) {
        if cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Code(command))
            .is_err()
        {
            self.plugins.board_notice =
                Some("Sovra isn't ready yet. Try again in a moment.".into());
        } else {
            self.plugins.board_notice = None;
        }
        cx.notify();
    }

    fn board_address(&self, cx: &gpui_kit::App) -> String {
        self.plugins
            .board_address
            .read(cx)
            .value()
            .trim()
            .to_owned()
    }
}

/// What a board's sign-in looks like to the person, from `CodeState::board_access`.
fn access_line(access: Option<&BoardAccess>) -> String {
    match access {
        None => "Press Check again to look for your board at this address.".into(),
        Some(BoardAccess::Checking) => "Looking for your board…".into(),
        Some(BoardAccess::Adding) => "Signing in to your board…".into(),
        Some(BoardAccess::ConfirmIdentity { .. }) => {
            "A board answered at this address that this computer has never met. Nothing has been sent to it yet."
                .into()
        }
        Some(BoardAccess::NeedsKey { .. }) => {
            "Found your board. Type its password once so Sovra can sign in by itself from now on."
                .into()
        }
        Some(BoardAccess::Ready) => "Connected. Sovra can put your projects on this board.".into(),
        Some(BoardAccess::Failed(message)) => message.clone(),
    }
}

/// Whether **Start developing** may open the workspace: a USB board always may, a
/// board reached over SSH once its key works.
fn can_start(model: &DeviceModel, access: Option<&BoardAccess>) -> bool {
    match model.kind {
        DeviceKind::Linux => matches!(access, Some(BoardAccess::Ready)),
        DeviceKind::MicroPython | DeviceKind::Arduino => true,
    }
}

pub(super) fn panel(
    model: &'static DeviceModel,
    shell: &Shell,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let name = model.name.split(" (").next().unwrap_or(model.name);
    let address = shell.board_address(cx);
    let access = shell.workspace().code.board_access.get(&address).cloned();
    let working = matches!(access, Some(BoardAccess::Checking | BoardAccess::Adding));

    let mut steps = v_flex().w_full().min_w_0().gap(t.space.compact);
    if let Some(guide) = board_access::guide(model.id) {
        for (number, step) in guide.steps.iter().enumerate() {
            steps = steps.child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.small)
                    .child(
                        div()
                            .flex_shrink_0()
                            .sovra_text(TextRole::Caption, cx)
                            .child(format!("{}.", number + 1)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .whitespace_normal()
                            .sovra_text(TextRole::Body, cx)
                            .child(*step),
                    ),
            );
        }
        let url = guide.url;
        steps = steps.child(
            design::button("plugin-board-guide", "Open the official guide", cx)
                .ghost()
                .self_start()
                .icon(IconName::ExternalLink)
                .accessibility_label(format!("Open the official {name} guide in your browser"))
                .on_click(move |_, _, cx| cx.open_url(url)),
        );
    }

    let exact_models = !sovra_core::code::exact_models(model.id).is_empty();
    let mut body = v_flex()
        .id("plugin-board-setup")
        .test_support()
        .w_full()
        .min_w_0()
        .max_w(t.layout.reading_width)
        .gap(t.space.medium)
        .p(t.space.medium)
        .rounded(t.radius.card)
        .border_1()
        .border_color(t.material_border_strong)
        .child(
            div()
                .sovra_text(TextRole::SectionTitle, cx)
                .child(format!("Connect your {name}")),
        )
        .child(steps)
        // Optional: the exact model gives the helper that board's own pins (a 26-pin
        // original Pi, a Compute Module's carrier board, a Pico W's light).
        .children(exact_models.then(|| {
            let current_model = shell
                .plugins
                .board_model
                .read(cx)
                .selected_value()
                .and_then(|value| {
                    if value == NOT_SURE {
                        Some("Not sure")
                    } else {
                        sovra_core::code::exact_models(model.id)
                            .into_iter()
                            .find(|board| board.id == value.as_str())
                            .map(|board| board.name)
                    }
                })
                .unwrap_or("Not sure");
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .child("Which model is it? (optional, it's printed on the board)"),
                )
                .child(
                    gpui_kit::component::select::Select::new(&shell.plugins.board_model)
                        .cursor_pointer()
                        .id("plugin-board-model")
                        .accessibility_label(format!(
                            "Which {name} model it is (optional): {current_model}"
                        )),
                )
        }));

    if model.kind == DeviceKind::Linux {
        let needs_password = match &access {
            Some(BoardAccess::NeedsKey { .. }) => true,
            Some(BoardAccess::Failed(_)) => shell.plugins.key_tried.as_deref() == Some(&address),
            Some(
                BoardAccess::Checking
                | BoardAccess::Adding
                | BoardAccess::Ready
                | BoardAccess::ConfirmIdentity { .. },
            )
            | None => false,
        };
        body = body
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.compact)
                    .child(
                        div()
                            .sovra_text(TextRole::Caption, cx)
                            .child("Your board's address"),
                    )
                    .child(
                        Input::new(&shell.plugins.board_address)
                            .id("plugin-board-address")
                            .aria_label(format!("{name} address, as user@address")),
                    )
                    .child(
                        design::button("plugin-board-check", "Check again", cx)
                            .self_start()
                            .icon(IconName::RefreshCw)
                            .disabled(working || address.is_empty())
                            .on_click(cx.listener(|shell, _, _, cx| {
                                let address = shell.board_address(cx);
                                shell.board_command(CodeCommand::CheckBoardAccess { address }, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .id("plugin-board-status")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(access_line(access.as_ref()))
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(access_line(access.as_ref())),
            );
        if let Some(BoardAccess::ConfirmIdentity { fingerprint }) = &access {
            let fingerprint = fingerprint.clone();
            body = body.child(
                v_flex()
                    .id("plugin-board-identity")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.compact)
                    .child(
                        div()
                            .id("plugin-board-identity-warning")
                            .test_support()
                            .role(Role::Alert)
                            .aria_label("Is this your board? If you are on your own network and it is the board you just switched on, it is. On a shared or public network, stop here.")
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Body, cx)
                            .child(
                                "Is this your board? If you are on your own network and it is the board you just switched on, it is. On a shared or public network, stop here.",
                            ),
                    )
                    .child(
                        div()
                            .id("plugin-board-fingerprint")
                            .test_support()
                            .role(Role::Note)
                            .aria_label(format!("The board's identity code: {fingerprint}"))
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(format!("The board's identity code: {fingerprint}")),
                    )
                    .child(
                        design::primary_button("plugin-board-trust", "Yes, this is my board", cx)
                            .self_start()
                            .icon(IconName::Check)
                            .accessibility_label(format!(
                                "Yes, this is my {name}: remember it and carry on"
                            ))
                            .on_click(cx.listener(move |shell, _, _, cx| {
                                let address = shell.board_address(cx);
                                shell.board_command(
                                    CodeCommand::TrustBoard {
                                        address,
                                        fingerprint: fingerprint.clone(),
                                    },
                                    cx,
                                );
                            })),
                    ),
            );
        }
        if needs_password {
            body = body.child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.compact)
                    .child(
                        div()
                            .sovra_text(TextRole::Caption, cx)
                            .child("Your board's password (used once, never saved)"),
                    )
                    .child(
                        Input::new(&shell.plugins.board_password)
                            .id("plugin-board-password")
                            .aria_label(format!("{name} password, used once to add the key")),
                    )
                    .child(
                        design::primary_button("plugin-board-add-key", "Sign in to my board", cx)
                            .self_start()
                            .icon(IconName::Key)
                            .disabled(working)
                            .on_click(cx.listener(|shell, _, window, cx| {
                                let address = shell.board_address(cx);
                                let password = ModelSecret(
                                    shell.plugins.board_password.read(cx).value().to_string(),
                                );
                                shell.plugins.board_password.update(cx, |input, cx| {
                                    input.set_value("", window, cx);
                                });
                                shell.plugins.key_tried = Some(address.clone());
                                shell.board_command(
                                    CodeCommand::AddBoardKey { address, password },
                                    cx,
                                );
                            })),
                    ),
            );
        }
    }

    if let Some(notice) = shell.plugins.board_notice.clone() {
        body = body.child(
            div()
                .id("plugin-board-notice")
                .test_support()
                .role(Role::Alert)
                .aria_label(notice.clone())
                .sovra_text(TextRole::Caption, cx)
                .child(notice),
        );
    }

    let ready = can_start(model, access.as_ref());
    let start_address = (model.kind == DeviceKind::Linux).then(|| address.clone());
    body.child(
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .child(
                design::primary_button("plugin-board-start", "Start developing", cx)
                    .icon(IconName::Code)
                    .accessibility_label(format!(
                        "Start developing: open the Code workspace with a new {name} project"
                    ))
                    .disabled(!ready)
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.plugins.board = None;
                        shell
                            .plugins
                            .board_password
                            .update(cx, |input, cx| input.set_value("", window, cx));
                        let exact = shell.plugins.board_exact.clone();
                        shell.code_for_board(model.id, start_address.clone(), exact, cx);
                    })),
            )
            .children((!ready).then(|| {
                h_flex()
                    .min_w_0()
                    .gap(t.space.small)
                    .child(
                        Icon::new(IconName::Info)
                            .flex_shrink_0()
                            .size(t.layout.icon_small)
                            .text_color(t.text_secondary),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child("Connect your board first."),
                    )
                    .into_any_element()
            })),
    )
}

#[cfg(test)]
mod tests {
    use super::{access_line, can_start};
    use sovra_core::code::{board_access::BoardAccess, device_model};

    #[test]
    fn a_linux_board_starts_only_once_its_key_works() {
        let pi = device_model("raspberry-pi").expect("pi");
        assert!(!can_start(pi, None));
        assert!(!can_start(
            pi,
            Some(&BoardAccess::NeedsKey {
                public_key: String::new()
            })
        ));
        assert!(can_start(pi, Some(&BoardAccess::Ready)));
        let pico = device_model("raspberry-pi-pico").expect("pico");
        assert!(can_start(pico, None));
        assert!(
            access_line(Some(&BoardAccess::NeedsKey {
                public_key: String::new()
            }))
            .contains("password once")
        );
    }

    #[test]
    fn a_board_never_met_cannot_be_started_until_it_is_confirmed() {
        let pi = device_model("raspberry-pi").expect("pi");
        let unknown = BoardAccess::ConfirmIdentity {
            fingerprint: "SHA256:abc".into(),
        };
        assert!(!can_start(pi, Some(&unknown)));
        assert!(access_line(Some(&unknown)).contains("Nothing has been sent"));
    }
}
