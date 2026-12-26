//! Local-encryption unlock gate and one-time recovery key confirmation modal.
//!
//! Pure rendering over [`sovra_core::vault::VaultStatus`]; cryptographic operations
//! and persistence live in `sovra-providers` and `sovra-runtime`.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _,
    button::ButtonVariants as _,
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{
    AppContext as _, ClipboardItem, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Role, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window, div, prelude::FluentBuilder as _,
};
use sovra_core::Command;
use sovra_core::auth::{PasswordStrength, password_strength};
use sovra_core::vault::{VaultCommand, VaultStatus};

use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::shell::{Shell, logo};

/// Local form state for the Unlock screen and one-time recovery key modal.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent UI flags for unlock screen and recovery confirmation modal"
)]
pub(crate) struct UnlockUi {
    pub(crate) passphrase_input: Entity<InputState>,
    pub(crate) recovery_key_input: Entity<InputState>,
    pub(crate) new_passphrase_input: Entity<InputState>,
    pub(crate) confirm_passphrase_input: Entity<InputState>,
    pub(crate) recovery_mode: bool,
    pub(crate) local_error: Option<String>,
    pub(crate) recovery_saved_checked: bool,
    pub(crate) recovery_copied: bool,
    /// Focus the passphrase field once on entering the Unlock screen.
    pub(crate) pending_focus_passphrase: bool,
    /// Set when `VaultEvent::Unlocked` arrives while no window is open so
    /// [`Shell::reattach`] clears the text boxes before drawing.
    pub(crate) pending_clear: bool,
    _subscriptions: Vec<Subscription>,
}

impl UnlockUi {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let passphrase_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Enter your encryption passphrase")
                .masked(true)
        });
        let recovery_key_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX")
        });
        let new_passphrase_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("New passphrase (15+ characters)")
                .masked(true)
        });
        let confirm_passphrase_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Confirm new passphrase")
                .masked(true)
        });
        let subscriptions = vec![
            cx.subscribe_in(&passphrase_input, window, |shell, _, event, _, cx| {
                if matches!(
                    event,
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    }
                ) {
                    shell.submit_unlock_passphrase(cx);
                }
            }),
            cx.subscribe_in(
                &recovery_key_input,
                window,
                |shell, _, event, window, cx| {
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false,
                        }
                    ) {
                        if shell
                            .unlock
                            .new_passphrase_input
                            .read(cx)
                            .value()
                            .is_empty()
                        {
                            shell
                                .unlock
                                .new_passphrase_input
                                .read(cx)
                                .focus_handle(cx)
                                .focus(window, cx);
                        } else {
                            shell.submit_unlock_recovery(cx);
                        }
                    }
                },
            ),
            cx.subscribe_in(
                &new_passphrase_input,
                window,
                |shell, _, event, window, cx| match event {
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    } => {
                        if shell
                            .unlock
                            .confirm_passphrase_input
                            .read(cx)
                            .value()
                            .is_empty()
                        {
                            shell
                                .unlock
                                .confirm_passphrase_input
                                .read(cx)
                                .focus_handle(cx)
                                .focus(window, cx);
                        } else {
                            shell.submit_unlock_recovery(cx);
                        }
                    }
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &confirm_passphrase_input,
                window,
                |shell, _, event, _, cx| match event {
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    } => shell.submit_unlock_recovery(cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ),
        ];
        Self {
            passphrase_input,
            recovery_key_input,
            new_passphrase_input,
            confirm_passphrase_input,
            recovery_mode: false,
            local_error: None,
            recovery_saved_checked: false,
            recovery_copied: false,
            pending_focus_passphrase: false,
            pending_clear: false,
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn clear_inputs(&mut self, window: &mut Window, cx: &mut Context<Shell>) {
        for input in [
            &self.passphrase_input,
            &self.recovery_key_input,
            &self.new_passphrase_input,
            &self.confirm_passphrase_input,
        ] {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.local_error = None;
        self.recovery_mode = false;
        self.pending_clear = false;
    }

    pub(crate) fn focus_passphrase(&self, window: &mut Window, cx: &mut Context<Shell>) {
        self.passphrase_input
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
    }
}

impl Shell {
    pub(crate) fn submit_unlock_passphrase(&mut self, cx: &mut Context<Self>) {
        if self.state.vault.busy {
            return;
        }
        let passphrase = self.unlock.passphrase_input.read(cx).value().to_string();
        if passphrase.is_empty() {
            self.unlock.local_error = Some("Enter your passphrase to unlock Sovra.".into());
            cx.notify();
            return;
        }
        self.unlock.local_error = None;
        self.send_vault_command(VaultCommand::UnlockWithPassphrase { passphrase }, cx);
    }

    pub(crate) fn submit_unlock_recovery(&mut self, cx: &mut Context<Self>) {
        if self.state.vault.busy {
            return;
        }
        let recovery_key = self.unlock.recovery_key_input.read(cx).value().to_string();
        let new_passphrase = self
            .unlock
            .new_passphrase_input
            .read(cx)
            .value()
            .to_string();
        let confirm = self
            .unlock
            .confirm_passphrase_input
            .read(cx)
            .value()
            .to_string();
        if recovery_key.trim().is_empty() {
            self.unlock.local_error = Some("Enter your 32-character recovery key.".into());
            cx.notify();
            return;
        }
        let strength = password_strength(&new_passphrase);
        if !strength.accepted() {
            self.unlock.local_error = Some(strength.label().into());
            cx.notify();
            return;
        }
        if new_passphrase != confirm {
            self.unlock.local_error =
                Some("Those two passphrases don't match. Check for typos and try again.".into());
            cx.notify();
            return;
        }
        self.unlock.local_error = None;
        self.send_vault_command(
            VaultCommand::UnlockWithRecoveryKey {
                recovery_key,
                new_passphrase,
            },
            cx,
        );
    }

    pub(crate) fn send_vault_command(&mut self, command: VaultCommand, cx: &mut Context<Self>) {
        self.state.vault.busy = true;
        self.state.vault.error = None;
        if let Err(error) = cx.global::<RuntimeClient>().0.send(Command::Vault(command)) {
            self.state.vault.busy = false;
            self.state.vault.error = Some(error.to_string());
        }
        self.refresh(cx);
    }

    pub(crate) fn acknowledge_recovery_key(&mut self, cx: &mut Context<Self>) {
        self.state.vault.pending_recovery_key = None;
        self.unlock.recovery_saved_checked = false;
        self.unlock.recovery_copied = false;
        let _ = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Vault(VaultCommand::AcknowledgeRecoveryKey));
        self.refresh(cx);
    }
}

pub(crate) fn strength_color(strength: PasswordStrength, cx: &gpui_kit::App) -> gpui_kit::Hsla {
    let t = design::tokens(cx);
    match strength {
        PasswordStrength::TooShort => cx.theme().danger,
        PasswordStrength::Weak => t.accent.amber,
        PasswordStrength::Good | PasswordStrength::Strong => cx.theme().success,
    }
}

pub(crate) fn render_unlock_screen(
    unlock: &UnlockUi,
    vault: &VaultStatus,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let busy = vault.busy;
    let error = unlock.local_error.clone().or_else(|| vault.error.clone());
    let (title, subtitle) = if unlock.recovery_mode {
        (
            "Recover access to Sovra",
            "Use your saved recovery key to unlock Sovra and set a new passphrase.",
        )
    } else {
        (
            "Sovra is locked",
            "Enter your passphrase to open Sovra and access your chats and files.",
        )
    };

    v_flex()
        .id("sovra-unlock-screen")
        .test_support()
        .role(Role::ScrollView)
        .aria_label("Unlock Sovra")
        .flex_1()
        .min_h_0()
        .w_full()
        .items_center()
        .overflow_y_scroll()
        .p(t.space.large)
        .child(
            v_flex()
                .id("unlock-glass-card")
                .test_support()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .my_auto()
                .max_w(t.layout.dialog_width)
                .sovra_surface(Surface::Glass, cx)
                .items_center()
                .gap(t.space.small)
                .p(t.space.large)
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .items_center()
                        .gap(t.space.small)
                        .pb(t.space.small)
                        .child(logo("unlock-logo", t.layout.logo_hero))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(t.space.compact)
                                .child(
                                    div()
                                        .id("unlock-title")
                                        .test_support()
                                        .role(Role::Heading)
                                        .aria_label(title)
                                        .sovra_text(TextRole::PageTitle, cx)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .id("unlock-subtitle")
                                        .test_support()
                                        .role(Role::Note)
                                        .aria_label(subtitle)
                                        .text_color(t.text_secondary)
                                        .sovra_text(TextRole::Body, cx)
                                        .child(design::paragraph(subtitle)),
                                ),
                        ),
                )
                .map(|card| {
                    if unlock.recovery_mode {
                        card.child(render_recovery_form(unlock, busy, error, cx))
                    } else {
                        card.child(render_passphrase_form(unlock, busy, error, cx))
                    }
                }),
        )
}

fn render_passphrase_form(
    unlock: &UnlockUi,
    busy: bool,
    error: Option<String>,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .w_full()
        .gap(t.space.small)
        .child(
            design::paragraph("Encryption passphrase")
                .id("unlock-passphrase-label")
                .sovra_text(TextRole::Caption, cx),
        )
        .child(
            Input::new(&unlock.passphrase_input)
                .id("unlock-passphrase-input")
                .aria_label("Encryption passphrase")
                .mask_toggle()
                .disabled(busy)
                .prefix(
                    Icon::new(IconName::Lock)
                        .small()
                        .text_color(t.text_secondary),
                ),
        )
        .when_some(error, |form, message| {
            form.child(design::announced(
                div()
                    .id("unlock-error")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(message.clone())
                    .w_full()
                    .text_color(cx.theme().danger)
                    .sovra_text(TextRole::Caption, cx)
                    .child(design::paragraph(message)),
            ))
        })
        .child(
            design::primary_button(
                "unlock-submit-btn",
                if busy { "Unlocking…" } else { "Unlock" },
                cx,
            )
            .w_full()
            .disabled(busy)
            .on_click(cx.listener(|shell, _, _, cx| {
                shell.submit_unlock_passphrase(cx);
            })),
        )
        .child(
            design::button(
                "unlock-use-recovery-btn",
                "Forgot passphrase? Use recovery key",
                cx,
            )
            .ghost()
            .w_full()
            .disabled(busy)
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.unlock.recovery_mode = true;
                shell.unlock.local_error = None;
                shell.state.vault.error = None;
                shell
                    .unlock
                    .recovery_key_input
                    .read(cx)
                    .focus_handle(cx)
                    .focus(window, cx);
                cx.notify();
            })),
        )
}

fn render_recovery_form(
    unlock: &UnlockUi,
    busy: bool,
    error: Option<String>,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let new_pass = unlock.new_passphrase_input.read(cx).value().to_string();
    let strength = (!new_pass.is_empty()).then(|| password_strength(&new_pass));
    let key_hint = "Spaces, dashes, and letter case don't matter.";

    v_flex()
        .w_full()
        .gap(t.space.small)
        .child(
            design::paragraph("Recovery key")
                .id("unlock-recovery-key-label")
                .sovra_text(TextRole::Caption, cx),
        )
        .child(
            Input::new(&unlock.recovery_key_input)
                .id("unlock-recovery-key-input")
                .aria_label("Recovery key")
                .disabled(busy),
        )
        .child(
            div()
                .id("unlock-recovery-key-hint")
                .test_support()
                .role(Role::Note)
                .aria_label(key_hint)
                .w_full()
                .text_color(t.text_secondary)
                .sovra_text(TextRole::Caption, cx)
                .child(design::paragraph(key_hint)),
        )
        .child(
            design::paragraph("New passphrase")
                .id("unlock-new-passphrase-label")
                .sovra_text(TextRole::Caption, cx),
        )
        .child(
            Input::new(&unlock.new_passphrase_input)
                .id("unlock-new-passphrase-input")
                .aria_label("New passphrase")
                .mask_toggle()
                .disabled(busy)
                .prefix(
                    Icon::new(IconName::Lock)
                        .small()
                        .text_color(t.text_secondary),
                ),
        )
        .when_some(strength, |form, strength| {
            form.child(
                div()
                    .id("unlock-new-passphrase-strength")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(strength.label())
                    .w_full()
                    .text_color(strength_color(strength, cx))
                    .sovra_text(TextRole::Caption, cx)
                    .child(design::paragraph(strength.label())),
            )
        })
        .child(
            design::paragraph("Confirm new passphrase")
                .id("unlock-confirm-passphrase-label")
                .sovra_text(TextRole::Caption, cx),
        )
        .child(
            Input::new(&unlock.confirm_passphrase_input)
                .id("unlock-confirm-passphrase-input")
                .aria_label("Confirm new passphrase")
                .mask_toggle()
                .disabled(busy)
                .prefix(
                    Icon::new(IconName::Lock)
                        .small()
                        .text_color(t.text_secondary),
                ),
        )
        .when_some(error, |form, message| {
            form.child(design::announced(
                div()
                    .id("unlock-error")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(message.clone())
                    .w_full()
                    .text_color(cx.theme().danger)
                    .sovra_text(TextRole::Caption, cx)
                    .child(design::paragraph(message)),
            ))
        })
        .child(
            design::primary_button(
                "unlock-recover-submit-btn",
                if busy {
                    "Recovering…"
                } else {
                    "Recover & set new passphrase"
                },
                cx,
            )
            .w_full()
            .disabled(busy)
            .on_click(cx.listener(|shell, _, _, cx| {
                shell.submit_unlock_recovery(cx);
            })),
        )
        .child(
            design::button("unlock-back-passphrase-btn", "Back to passphrase", cx)
                .ghost()
                .w_full()
                .disabled(busy)
                .on_click(cx.listener(|shell, _, window, cx| {
                    shell.unlock.recovery_mode = false;
                    shell.unlock.local_error = None;
                    shell.state.vault.error = None;
                    shell.unlock.focus_passphrase(window, cx);
                    cx.notify();
                })),
        )
}

/// One-time recovery key card shown right after enabling local encryption or
/// generating a fresh recovery key.
pub(crate) fn render_recovery_key_modal(
    recovery_key: &str,
    saved_checked: bool,
    copied: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let key_for_copy = recovery_key.to_owned();
    let groups: Vec<String> = recovery_key.split('-').map(str::to_owned).collect();
    let explanation = "Write this down or save it in a password manager. If you forget your passphrase, this recovery key is the only way to unlock your encrypted data.";
    let reassurance =
        "Take your time — this key is shown only once so nobody else can read it later.";

    v_flex()
        .id("vault-recovery-modal")
        .test_support()
        .role(Role::Dialog)
        .aria_label("Save your recovery key")
        .flex_1()
        .min_h_0()
        .w_full()
        .items_center()
        .overflow_y_scroll()
        .p(t.space.large)
        .child(
            v_flex()
                .id("vault-recovery-card")
                .test_support()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .my_auto()
                .max_w(t.layout.dialog_width)
                .sovra_surface(Surface::Glass, cx)
                .gap(t.space.medium)
                .p(t.space.large)
                .child(
                    v_flex()
                        .w_full()
                        .gap(t.space.compact)
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .gap(t.space.small)
                                .child(
                                    Icon::new(IconName::ShieldCheck)
                                        .size(t.layout.icon_medium)
                                        .text_color(t.accent.green),
                                )
                                .child(
                                    div()
                                        .id("vault-recovery-title")
                                        .test_support()
                                        .role(Role::Heading)
                                        .aria_label("Save your recovery key")
                                        .flex_1()
                                        .min_w_0()
                                        .sovra_text(TextRole::PageTitle, cx)
                                        .child("Save your recovery key"),
                                ),
                        )
                        .child(
                            div()
                                .id("vault-recovery-explanation")
                                .test_support()
                                .role(Role::Note)
                                .aria_label(explanation)
                                .text_color(t.text_secondary)
                                .sovra_text(TextRole::Body, cx)
                                .child(design::paragraph(explanation)),
                        )
                        .child(
                            div()
                                .id("vault-recovery-reassurance")
                                .test_support()
                                .role(Role::Note)
                                .aria_label(reassurance)
                                .text_color(t.text_secondary)
                                .sovra_text(TextRole::Caption, cx)
                                .child(design::paragraph(reassurance)),
                        ),
                )
                .child(
                    // Never put the actual recovery key in `aria_label`.
                    h_flex()
                        .id("vault-recovery-key-display")
                        .test_support()
                        .role(Role::Note)
                        .aria_label("One-time recovery key")
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .justify_center()
                        .gap(t.space.compact)
                        .p(t.space.medium)
                        .sovra_surface(Surface::Subtle, cx)
                        .font_family(cx.theme().mono_font_family.clone())
                        .sovra_text(TextRole::SectionTitle, cx)
                        .children(groups.into_iter().map(|group| {
                            div()
                                .px(t.space.compact)
                                .py(t.space.hair)
                                .rounded(t.radius.small)
                                .bg(t.tiles.neutral.background)
                                .whitespace_nowrap()
                                .child(group)
                        })),
                )
                .child(
                    design::button(
                        "vault-recovery-copy-btn",
                        if copied {
                            "Copied"
                        } else {
                            "Copy recovery key"
                        },
                        cx,
                    )
                    .icon(if copied {
                        IconName::Check
                    } else {
                        IconName::Copy
                    })
                    .w_full()
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(key_for_copy.clone()));
                        shell.unlock.recovery_copied = true;
                        cx.notify();
                    })),
                )
                .child(
                    Checkbox::new("vault-recovery-saved-checkbox")
                        .cursor_pointer()
                        .label("I saved my recovery key somewhere safe")
                        .checked(saved_checked)
                        .on_click(cx.listener(|shell, checked: &bool, _, cx| {
                            shell.unlock.recovery_saved_checked = *checked;
                            cx.notify();
                        })),
                )
                .child(
                    design::primary_button("vault-recovery-done-btn", "Continue to Sovra", cx)
                        .w_full()
                        .disabled(!saved_checked)
                        .on_click(cx.listener(|shell, _, _, cx| {
                            shell.acknowledge_recovery_key(cx);
                        })),
                ),
        )
}
