//! The sign-in gate: a name on a new account, optional email and password,
//! opt-in local data encryption, continuing as a guest, and Google Sign-In via
//! the browser (RFC 8252 loopback hand-off).
//!
//! Pure rendering over [`sovra_core::AuthState`] and [`sovra_core::vault::VaultStatus`];
//! every decision lives in the core reducer and the runtime.

use gpui_kit::assets::IconName; // full Lucide catalog; component::IconName is a small subset
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _,
    button::ButtonVariants as _,
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputState},
    v_flex,
};
use gpui_kit::{
    Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
    prelude::FluentBuilder as _,
};
use sovra_core::auth::{AuthField, AuthPhase, AuthState, password_strength};
use sovra_core::models::{ChromeKey, ModelCommand, UiLanguage};
use sovra_core::vault::{UnlockMode, VaultStatus};

use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::shell::{Shell, logo};
use crate::unlock::strength_color;

pub(crate) struct LoginInputs<'a> {
    pub(crate) name: &'a Entity<InputState>,
    pub(crate) add_password: bool,
    pub(crate) email: &'a Entity<InputState>,
    pub(crate) password: &'a Entity<InputState>,
    pub(crate) confirm_password: &'a Entity<InputState>,
    pub(crate) encrypt_enabled: bool,
    pub(crate) encrypt_unlock_mode: UnlockMode,
    pub(crate) encrypt_passphrase: &'a Entity<InputState>,
    pub(crate) encrypt_confirm: &'a Entity<InputState>,
}

pub(crate) fn render_login_screen(
    inputs: &LoginInputs<'_>,
    auth: &AuthState,
    vault: &VaultStatus,
    creating: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let (title, subtitle) = if creating {
        (
            design::chrome(cx, ChromeKey::LoginCreateTitle),
            design::chrome(cx, ChromeKey::LoginCreateSubtitle),
        )
    } else {
        (
            design::chrome(cx, ChromeKey::LoginWelcomeTitle),
            design::chrome(cx, ChromeKey::LoginWelcomeSubtitle),
        )
    };

    v_flex()
        .id("sovra-login-screen")
        .test_support()
        .role(Role::ScrollView)
        .aria_label("Sign in")
        .flex_1()
        .min_h_0()
        .w_full()
        .items_center()
        .overflow_y_scroll()
        .p(t.space.large)
        .child(
            v_flex()
                .id("login-glass-card")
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
                .child(language_switch(cx))
                .child({
                    let mut row = h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .items_center()
                        .gap(t.space.small)
                        .pb(t.space.small);
                    if design::is_rtl(cx) {
                        row = row.flex_row_reverse();
                    }
                    row.child(logo("login-logo", t.layout.logo_hero)).child(
                        design::page_header(title, subtitle, cx)
                            .id("login-welcome-title")
                            .test_support()
                            .aria_label(title)
                            .flex_1()
                            .min_w_0(),
                    )
                })
                .map(|card| match &auth.phase {
                    AuthPhase::WaitingForGoogle { auth_url } => {
                        card.child(google_waiting(auth_url, cx))
                    }
                    AuthPhase::Unknown
                    | AuthPhase::SignedOut
                    | AuthPhase::Submitting
                    | AuthPhase::SignedIn(_) => {
                        card.child(login_form(inputs, auth, vault, creating, cx))
                    }
                }),
        )
}

fn advanced_signin_label(cx: &Context<Shell>) -> &'static str {
    if design::ui_language(cx).tag() == "ar" {
        "تسجيل دخول متقدم"
    } else {
        "Advanced sign-in"
    }
}

fn login_form(
    inputs: &LoginInputs<'_>,
    auth: &AuthState,
    vault: &VaultStatus,
    creating: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let busy = auth.busy();
    let error_field = auth.error.as_ref().map(|(field, _)| *field);
    let show_credentials = !creating || inputs.add_password;
    let password_value = inputs.password.read(cx).value().to_string();
    let has_account_password = show_credentials && !password_value.is_empty();
    let password_strength_value =
        (creating && has_account_password).then(|| password_strength(&password_value));
    let encrypt_pass_value = inputs.encrypt_passphrase.read(cx).value().to_string();
    let encrypt_strength_value = (creating
        && inputs.encrypt_enabled
        && !vault.enabled
        && !has_account_password
        && !encrypt_pass_value.is_empty())
    .then(|| password_strength(&encrypt_pass_value));
    let guest_hint = design::chrome(cx, ChromeKey::LoginGuestHint);

    let submit_label = match (busy, creating) {
        (true, true) => design::chrome(cx, ChromeKey::LoginCreating),
        (true, false) => design::chrome(cx, ChromeKey::LoginSigningIn),
        (false, true) => design::chrome(cx, ChromeKey::LoginCreateStart),
        (false, false) => design::chrome(cx, ChromeKey::LoginSignIn),
    };

    let name_label_color = if error_field == Some(AuthField::FullName) {
        cx.theme().danger
    } else {
        cx.theme().foreground
    };
    let email_label_color = if error_field == Some(AuthField::Email) {
        cx.theme().danger
    } else {
        cx.theme().foreground
    };
    let password_label_color = if error_field == Some(AuthField::Password) {
        cx.theme().danger
    } else {
        cx.theme().foreground
    };

    v_flex()
        .w_full()
        .gap(t.space.small)
        .child(
            div()
                .w_full()
                .text_color(t.text_secondary)
                .sovra_text(TextRole::Caption, cx)
                .child(design::paragraph(if creating {
                    design::chrome(cx, ChromeKey::LoginHintCreate)
                } else {
                    design::chrome(cx, ChromeKey::LoginHintSignIn)
                })),
        )
        .when(auth.has_saved_advanced_setup, |form| {
            form.child(
                v_flex()
                    .id("login-saved-advanced-notice")
                    .test_support()
                    .w_full()
                    .p(t.space.small)
                    .gap(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx)
                    .child(
                        div()
                            .id("login-saved-advanced-note")
                            .test_support()
                            .role(Role::Note)
                            .aria_label("Saved organization sign-in available")
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(design::paragraph(
                                "Saved organization sign-in available — open Advanced sign-in",
                            )),
                    )
                    .child(
                        design::button("login-advanced-btn", advanced_signin_label(cx), cx)
                            .small()
                            .disabled(busy)
                            .on_click(cx.listener(|shell, _, _, cx| shell.open_advanced_signin(cx))),
                    ),
            )
        })
        .when(auth.has_accounts, |form| {
            form.child(
                design::button(
                    "login-account-mode",
                    design::chrome(
                        cx,
                        if creating {
                            ChromeKey::LoginUseExisting
                        } else {
                            ChromeKey::LoginCreateAnother
                        },
                    ),
                    cx,
                )
                .ghost()
                .w_full()
                .disabled(busy)
                .on_click(cx.listener(|shell, _, window, cx| {
                    shell.switch_login_form(window, cx);
                })),
            )
        })
        .when(!creating && !auth.local_profiles.is_empty(), |form| {
            let divider_label = "Or sign in with email & password";
            form.child(
                v_flex().w_full().gap(t.space.small).children(
                    auth.local_profiles
                        .iter()
                        .enumerate()
                        .map(|(index, profile)| {
                            let account_id = profile.account_id.clone();
                            let label = format!(
                                "{} · {}",
                                design::chrome(cx, ChromeKey::LoginSignIn),
                                profile.full_name
                            );
                            design::button(("login-local-profile", index), "", cx)
                                .w_full()
                                .min_w_0()
                                .justify_start()
                                .icon(IconName::User)
                                .accessibility_label(label.clone())
                                .tooltip(label.clone())
                                .child(div().min_w_0().w_full().truncate().child(label))
                                .disabled(busy)
                                .on_click(cx.listener(move |shell, _, _, cx| {
                                    shell.continue_local_profile(account_id.clone(), cx);
                                }))
                        }),
                ),
            )
            .child(
                div()
                    .id("login-or-email-divider")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(divider_label)
                    .w_full()
                    .pt(t.space.compact)
                    .text_color(t.text_secondary)
                    .sovra_text(TextRole::Caption, cx)
                    .child(design::paragraph(divider_label)),
            )
        })
        .when(creating, |form| {
            form.child(
                design::paragraph(design::chrome(cx, ChromeKey::LoginName))
                    .id("login-name-label")
                    .text_color(name_label_color)
                    .sovra_text(TextRole::Caption, cx),
            )
            .child(
                Input::new(inputs.name)
                    .id("login-name-input")
                    .aria_label(design::chrome(cx, ChromeKey::LoginName))
                    .prefix(
                        Icon::new(IconName::User)
                            .small()
                            .text_color(t.text_secondary),
                    ),
            )
            .child(
                Checkbox::new("login-add-password-checkbox")
                    .cursor_pointer()
                    .label("Add an email and password (optional)")
                    .checked(inputs.add_password)
                    .disabled(busy)
                    .on_click(cx.listener(|shell, checked: &bool, window, cx| {
                        shell.toggle_login_add_password(*checked, window, cx);
                    })),
            )
        })
        .when(show_credentials, |form| {
            form.child(
                design::paragraph(design::chrome(cx, ChromeKey::LoginEmail))
                    .id("login-email-label")
                    .text_color(email_label_color)
                    .sovra_text(TextRole::Caption, cx),
            )
            .child(
                Input::new(inputs.email)
                    .id("login-email-input")
                    .aria_label(design::chrome(cx, ChromeKey::LoginEmail))
                    .prefix(
                        Icon::new(IconName::Mail)
                            .small()
                            .text_color(t.text_secondary),
                    ),
            )
            .child(
                design::paragraph(design::chrome(cx, ChromeKey::LoginPassword))
                    .id("login-password-label")
                    .text_color(password_label_color)
                    .sovra_text(TextRole::Caption, cx),
            )
            .child(
                Input::new(inputs.password)
                    .id("login-password-input")
                    .aria_label(design::chrome(cx, ChromeKey::LoginPassword))
                    .mask_toggle()
                    .prefix(
                        Icon::new(IconName::Lock)
                            .small()
                            .text_color(t.text_secondary),
                    ),
            )
            .when_some(password_strength_value, |form, strength| {
                form.child(
                    div()
                        .id("login-password-strength")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(strength.label())
                        .w_full()
                        .text_color(strength_color(strength, cx))
                        .sovra_text(TextRole::Caption, cx)
                        .child(design::paragraph(strength.label())),
                )
            })
            .when(creating && has_account_password, |form| {
                form.child(
                    design::paragraph("Confirm password")
                        .id("login-confirm-password-label")
                        .text_color(password_label_color)
                        .sovra_text(TextRole::Caption, cx),
                )
                .child(
                    Input::new(inputs.confirm_password)
                        .id("login-confirm-password-input")
                        .aria_label("Confirm password")
                        .mask_toggle()
                        .prefix(
                            Icon::new(IconName::Lock)
                                .small()
                                .text_color(t.text_secondary),
                        ),
                )
            })
        })
        .when(creating && !vault.enabled, |form| {
            let keychain_ok = vault.keychain_available;
            let encrypt_mode = inputs.encrypt_unlock_mode;
            let encrypt_desc = "Locks your chats, memory, files, and coding sessions on this computer whenever Sovra is closed or locked.";
            form.child(
                v_flex()
                    .id("login-encrypt-card")
                    .test_support()
                    .w_full()
                    .p(t.space.compact)
                    .gap(t.space.compact)
                    .sovra_surface(Surface::Subtle, cx)
                    .child(
                        Checkbox::new("login-encrypt-checkbox")
                            .cursor_pointer()
                            .label("Encrypt Sovra's local data on this computer")
                            .checked(inputs.encrypt_enabled)
                            .disabled(busy)
                            .on_click(cx.listener(|shell, checked: &bool, _, cx| {
                                shell.login_encrypt_enabled = *checked;
                                shell.state.auth.error = None;
                                cx.notify();
                            })),
                    )
                    .when(inputs.encrypt_enabled, |card| {
                        card.child(
                            div()
                                .id("login-encrypt-description")
                                .test_support()
                                .role(Role::Note)
                                .aria_label(encrypt_desc)
                                .w_full()
                                .text_color(t.text_secondary)
                                .sovra_text(TextRole::Caption, cx)
                                .child(design::paragraph(encrypt_desc)),
                        )
                        .map(|card| {
                            if has_account_password {
                                card.child(
                                    div()
                                        .id("login-encrypt-reuse-hint")
                                        .test_support()
                                        .role(Role::Note)
                                        .aria_label(
                                            "Uses your account password above to encrypt local data.",
                                        )
                                        .w_full()
                                        .text_color(t.text_secondary)
                                        .sovra_text(TextRole::Caption, cx)
                                        .child(design::paragraph(
                                            "Uses your account password above to encrypt local data.",
                                        )),
                                )
                            } else {
                                card.child(
                                    design::paragraph("Encryption passphrase")
                                        .id("login-encrypt-passphrase-label")
                                        .sovra_text(TextRole::Caption, cx),
                                )
                                .child(
                                    Input::new(inputs.encrypt_passphrase)
                                        .id("login-encrypt-passphrase-input")
                                        .aria_label("Encryption passphrase")
                                        .mask_toggle()
                                        .disabled(busy)
                                        .prefix(
                                            Icon::new(IconName::Lock)
                                                .small()
                                                .text_color(t.text_secondary),
                                        ),
                                )
                                .when_some(encrypt_strength_value, |c, strength| {
                                    c.child(
                                        div()
                                            .id("login-encrypt-strength")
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
                                    design::paragraph("Confirm encryption passphrase")
                                        .id("login-encrypt-confirm-label")
                                        .sovra_text(TextRole::Caption, cx),
                                )
                                .child(
                                    Input::new(inputs.encrypt_confirm)
                                        .id("login-encrypt-confirm-input")
                                        .aria_label("Confirm encryption passphrase")
                                        .mask_toggle()
                                        .disabled(busy)
                                        .prefix(
                                            Icon::new(IconName::Lock)
                                                .small()
                                                .text_color(t.text_secondary),
                                        ),
                                )
                            }
                        })
                        .map(|card| {
                            if keychain_ok {
                                card.child(
                                    h_flex()
                                        .w_full()
                                        .flex_wrap()
                                        .gap(t.space.compact)
                                        .child(
                                            design::button(
                                                "login-unlock-ask",
                                                "Ask when Sovra opens",
                                                cx,
                                            )
                                            .small()
                                            .selected(
                                                encrypt_mode == UnlockMode::PassphraseEveryLaunch,
                                            )
                                            .toggled(
                                                encrypt_mode == UnlockMode::PassphraseEveryLaunch,
                                            )
                                            .disabled(busy)
                                            .on_click(cx.listener(|shell, _, _, cx| {
                                                shell.login_encrypt_unlock_mode =
                                                    UnlockMode::PassphraseEveryLaunch;
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            design::button(
                                                "login-unlock-keychain",
                                                "Unlock automatically on this computer",
                                                cx,
                                            )
                                            .small()
                                            .selected(
                                                encrypt_mode == UnlockMode::OsKeychainAutoUnlock,
                                            )
                                            .toggled(
                                                encrypt_mode == UnlockMode::OsKeychainAutoUnlock,
                                            )
                                            .disabled(busy)
                                            .on_click(cx.listener(|shell, _, _, cx| {
                                                shell.login_encrypt_unlock_mode =
                                                    UnlockMode::OsKeychainAutoUnlock;
                                                cx.notify();
                                            })),
                                        ),
                                )
                            } else {
                                let note = "Sovra will ask for your passphrase when it opens.";
                                card.child(
                                    div()
                                        .id("login-unlock-ask-note")
                                        .test_support()
                                        .role(Role::Note)
                                        .aria_label(note)
                                        .w_full()
                                        .text_color(t.text_secondary)
                                        .sovra_text(TextRole::Caption, cx)
                                        .child(design::paragraph(note)),
                                )
                            }
                        })
                    }),
            )
        })
        .when_some(auth.notice.clone(), |form, notice| {
            form.child(design::announced(
                div()
                    .id("login-notice")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(notice.clone())
                    .w_full()
                    .text_color(t.text_secondary)
                    .sovra_text(TextRole::Caption, cx)
                    .child(design::paragraph(notice)),
            ))
        })
        .when_some(auth.error.clone(), |form, (_, message)| {
            form.child(design::announced(
                div()
                    .id("login-error")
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
            design::primary_button("login-submit-btn", submit_label, cx)
                .w_full()
                .disabled(busy)
                .on_click(cx.listener(|shell, _, window, cx| {
                    shell.submit_login_in(window, cx);
                })),
        )
        .child(
            design::button(
                "login-guest-btn",
                design::chrome(cx, ChromeKey::LoginContinueGuest),
                cx,
            )
            .ghost()
            .w_full()
            .disabled(busy)
            .on_click(cx.listener(|shell, _, _, cx| {
                shell.continue_as_guest(cx);
            })),
        )
        .child(
            div()
                .id("login-guest-hint")
                .test_support()
                .role(Role::Note)
                .aria_label(guest_hint)
                .w_full()
                .min_w_0()
                .text_color(t.text_secondary)
                .sovra_text(TextRole::Caption, cx)
                .child(design::paragraph(guest_hint)),
        )
        .when(!auth.has_saved_advanced_setup, |form| {
            form.child(
                design::button("login-advanced-btn", advanced_signin_label(cx), cx)
                    .ghost()
                    .w_full()
                    .disabled(busy)
                    .on_click(cx.listener(|shell, _, _, cx| shell.open_advanced_signin(cx))),
            )
        })
        // Only offered when this copy can sign in with Google; otherwise the button
        // would lead to an error about setup the person cannot do yet.
        .when(auth.google_ready, |form| {
            form.child(
                design::button(
                    "login-google-btn",
                    design::chrome(cx, ChromeKey::LoginGoogle),
                    cx,
                )
                .w_full()
                .disabled(busy)
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.start_google_signin(cx);
                })),
            )
        })
}

/// English or Arabic, before anything else, so nobody has to read a language they
/// don't know to get in. Every other language is in Settings.
fn language_switch(cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let current = design::ui_language(cx);
    let choices = [
        (
            UiLanguage::english(),
            "login-language-en",
            "English",
            "Show Sovra in English",
        ),
        (
            UiLanguage::arabic(),
            "login-language-ar",
            "العربية",
            "اعرض Sovra بالعربية",
        ),
    ];
    h_flex()
        .id("login-language")
        .test_support()
        .w_full()
        .flex_wrap()
        .justify_end()
        .gap(t.space.compact)
        .children(choices.into_iter().map(|(language, id, label, a11y)| {
            let selected = current.tag() == language.tag();
            design::button(id, label, cx)
                .small()
                .selected(selected)
                .accessibility_label(a11y)
                .on_click(move |_, _, cx| {
                    design::set_ui_language(language.clone(), cx);
                    let _ =
                        cx.global::<crate::RuntimeClient>()
                            .0
                            .send(sovra_core::Command::Models(ModelCommand::SetLanguage {
                                language: language.clone(),
                            }));
                    cx.refresh_windows();
                })
        }))
}

/// The browser hand-off: Google is open in the person's browser; the loopback
/// listener finishes the sign-in and this screen updates by itself.
fn google_waiting(auth_url: &str, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let copy_url = auth_url.to_owned();
    v_flex()
        .id("login-google-waiting")
        .test_support()
        .w_full()
        .items_center()
        .gap(t.space.small)
        .child(
            div().sovra_text(TextRole::Body, cx).child(
                design::paragraph(design::chrome(cx, ChromeKey::LoginGoogleWaiting))
                    .id("google-waiting-title"),
            ),
        )
        .child(
            div()
                .text_color(t.text_secondary)
                .sovra_text(TextRole::Caption, cx)
                .child(
                    design::paragraph(design::chrome(cx, ChromeKey::LoginGoogleWaitingHint))
                        .id("google-waiting-hint"),
                ),
        )
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .gap(t.space.small)
                .justify_center()
                .child(
                    design::button(
                        "login-google-open-again-btn",
                        design::chrome(cx, ChromeKey::LoginOpenAgain),
                        cx,
                    )
                    .on_click(cx.listener(|_, _, _, cx| Shell::open_google_page(cx))),
                )
                .child(
                    design::button(
                        "login-google-copy-link",
                        design::chrome(cx, ChromeKey::LoginCopyLink),
                        cx,
                    )
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                            copy_url.clone(),
                        ));
                    }),
                )
                .child(
                    design::button(
                        "login-google-cancel-btn",
                        design::chrome(cx, ChromeKey::LoginCancel),
                        cx,
                    )
                    .on_click(cx.listener(|shell, _, _, cx| {
                        shell.cancel_google_signin(cx);
                    })),
                ),
        )
}
