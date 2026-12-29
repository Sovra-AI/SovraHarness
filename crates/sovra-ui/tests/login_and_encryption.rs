//! Headless GPUI tests for Login UX improvements, opt-in local data encryption,
//! recovery key confirmation, the Unlock screen, chrome isolation, boot gating,
//! remote-control lock guard, Settings → Account & security, and `/lock` + `/encryption`.

use std::time::{Duration, Instant};

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, ScrollDelta, TestAppContext, point, px, size};
use sovra_core::advanced_signin::{SignInProvider, SignInSetup};
use sovra_core::auth::{AuthCommand, AuthEvent, AuthField, AuthProvider, AuthSession};
use sovra_core::development::{DevelopmentEvent, DevelopmentState, UiRequest};
use sovra_core::group::DeviceId;
use sovra_core::models::{InterfaceScale, UiLanguage};
use sovra_core::remote_control::{ErrorCode, PairedPhone, RemoteCommand, RemoteEvent, RemoteState};
use sovra_core::vault::{AutoLockDuration, UnlockMode, VaultCommand, VaultEvent, VaultStatus};
use sovra_core::{Command, Event, NavTab, ScreenRoute, Timestamp};
use sovra_runtime::Client;
use sovra_ui::Shell;

fn settle(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.run_until_parked();
}

fn drain(commands: &async_channel::Receiver<Command>) -> Vec<Command> {
    std::iter::from_fn(|| commands.try_recv().ok()).collect()
}

fn reveal(
    window: &mut gpui_kit::Window,
    scroller: &'static str,
    id: &'static str,
    cx: &mut gpui_kit::App,
) {
    for _ in 0..45 {
        window.render_frame(cx);
        let pane = window.find(scroller).bounds();
        let bounds = window.find(id).bounds();
        assert!(
            bounds.left() >= pane.left() - px(1.) && bounds.right() <= pane.right() + px(1.),
            "{id} exceeds {scroller} width: {bounds:?} in {pane:?}"
        );
        if bounds.top() >= pane.top() && bounds.bottom() <= pane.bottom() {
            return;
        }
        let delta = if bounds.top() < pane.top() {
            pane.top() - bounds.top()
        } else {
            pane.bottom() - bounds.bottom()
        };
        window.scroll(scroller, ScrollDelta::Pixels(point(px(0.), delta)), cx);
    }
    panic!("{id} must be reachable inside {scroller}");
}

fn run_slash_action(
    shell: &Entity<Shell>,
    command: &str,
    window: &mut gpui_kit::Window,
    cx: &mut gpui_kit::App,
) {
    shell.update(cx, |s, cx| s.select_tab(NavTab::Chat, cx));
    window.render_frame(cx);
    window.click("chat-composer-input", cx);
    window.input(command, cx);
    shell.update(cx, |s, cx| s.submit_composer(window, cx));
    window.render_frame(cx);
    assert!(
        window.find("chat-skill-help").visible(),
        "{command} should open skill help"
    );
    window.click("help-open-action", cx);
    window.render_frame(cx);
}

fn demo_session() -> AuthSession {
    AuthSession {
        account_id: "acct-ada".into(),
        email: "ada@example.com".into(),
        full_name: "Ada Lovelace".into(),
        provider: AuthProvider::Password,
        signed_in_at: Timestamp(10),
    }
}

#[gpui_kit::test]
fn signup_strength_confirm_enter_and_opt_in_encryption_with_recovery_modal(
    cx: &mut TestAppContext,
) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1200.), px(900.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();

    // First-run signup screen (has_accounts: false) + saved advanced setup notice.
    events
        .send_blocking(Event::Auth(AuthEvent::Loaded {
            session: None,
            has_accounts: false,
            google_ready: false,
        }))
        .unwrap();
    events
        .send_blocking(Event::Vault(VaultEvent::Status(VaultStatus {
            loaded: true,
            enabled: false,
            locked: false,
            keychain_available: true,
            ..VaultStatus::default()
        })))
        .unwrap();
    events
        .send_blocking(Event::Auth(AuthEvent::AdvancedSetup(Some(SignInSetup {
            provider: SignInProvider::SupabaseProject,
            address: "https://org.supabase.co".into(),
            client_id: "sb_publishable_123".into(),
            ..SignInSetup::default()
        }))))
        .unwrap();
    settle(cx);

    // 1. Saved organization notice + Arabic localization of Advanced sign-in.
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("login-saved-advanced-notice").visible());
        assert_eq!(
            window.find("login-advanced-btn").label(),
            Some("Advanced sign-in")
        );
        sovra_ui::design::set_ui_language(UiLanguage::arabic(), cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("login-advanced-btn").label(),
            Some("تسجيل دخول متقدم")
        );
        sovra_ui::design::set_ui_language(UiLanguage::english(), cx);
        window.render_frame(cx);

        // 2. Progressive disclosure: email & password stay tucked behind checkbox until opted in.
        assert!(window.try_find("login-email-input").is_none());
        assert!(window.try_find("login-password-input").is_none());
        reveal(window, "sovra-login-screen", "login-name-input", cx);
        window.click("login-name-input", cx);
        window.input("Ada Lovelace", cx);

        reveal(
            window,
            "sovra-login-screen",
            "login-add-password-checkbox",
            cx,
        );
        window.click("login-add-password-checkbox", cx);
        window.render_frame(cx);

        // Live PasswordStrength + Confirm password mismatch blocks submit.
        reveal(window, "sovra-login-screen", "login-email-input", cx);
        window.click("login-email-input", cx);
        window.input("ada@example.com", cx);
        reveal(window, "sovra-login-screen", "login-password-input", cx);
        window.click("login-password-input", cx);
        window.input("short", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("login-password-strength").label(),
            Some("Too short — use at least 15 characters")
        );
        assert!(window.try_find("login-confirm-password-input").is_some());

        window.input("-passphrase-2026!", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("login-password-strength").label(),
            Some("Strong")
        );

        reveal(
            window,
            "sovra-login-screen",
            "login-confirm-password-input",
            cx,
        );
        window.click("login-confirm-password-input", cx);
        window.input("different-passphrase", cx);
        reveal(window, "sovra-login-screen", "login-submit-btn", cx);
        window.click("login-submit-btn", cx);
        window.render_frame(cx);
        assert!(
            window
                .find("login-error")
                .label()
                .unwrap()
                .contains("don't match")
        );
    })
    .unwrap();
    assert!(
        drain(&commands)
            .into_iter()
            .all(|cmd| !matches!(cmd, Command::Auth(AuthCommand::CreateAccount { .. }))),
        "mismatched passwords must not submit"
    );

    // 3. Fix confirm password, opt in to Local Data Encryption (reuses account password!), submit.
    cx.update_window(window.into(), |_, window, cx| {
        // Clear confirm field via select-all + input matching password.
        reveal(
            window,
            "sovra-login-screen",
            "login-confirm-password-input",
            cx,
        );
        window.click("login-confirm-password-input", cx);
        for _ in 0..25 {
            window.press("backspace", cx);
        }
        window.input("short-passphrase-2026!", cx);

        reveal(window, "sovra-login-screen", "login-encrypt-checkbox", cx);
        window.click("login-encrypt-checkbox", cx);
        window.render_frame(cx);
        assert!(window.try_find("login-encrypt-reuse-hint").is_some());
        assert!(window.try_find("login-unlock-ask").is_some());
        assert!(window.try_find("login-unlock-keychain").is_some());

        reveal(window, "sovra-login-screen", "login-submit-btn", cx);
        window.click("login-submit-btn", cx);
    })
    .unwrap();
    settle(cx);

    let sent = drain(&commands);
    assert!(sent.iter().any(|cmd| matches!(
        cmd,
        Command::Auth(AuthCommand::CreateAccount { full_name, email, password })
            if full_name == "Ada Lovelace"
                && email == "ada@example.com"
                && password == "short-passphrase-2026!"
    )));

    // 4. SignedIn automatically triggers VaultCommand::Enable with the chosen passphrase!
    events
        .send_blocking(Event::Auth(AuthEvent::SignedIn {
            session: demo_session(),
            new_account: true,
        }))
        .unwrap();
    settle(cx);

    let after_signin = drain(&commands);
    assert!(after_signin.iter().any(|cmd| matches!(
        cmd,
        Command::Vault(VaultCommand::Enable {
            passphrase,
            unlock_mode: UnlockMode::PassphraseEveryLaunch,
            auto_lock: AutoLockDuration::Off,
        }) if passphrase == "short-passphrase-2026!"
    )));

    // 5. RecoveryKeyReady shows one-time modal; Done disabled until checked; Acknowledge clears it.
    let key = "ABCD-EFGH-JKLM-NPQR-STUV-WXYZ-2345-6789";
    events
        .send_blocking(Event::Vault(VaultEvent::RecoveryKeyReady {
            recovery_key: key.into(),
        }))
        .unwrap();
    settle(cx);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("vault-recovery-modal").visible());
        assert_eq!(
            window.find("vault-recovery-done-btn").disabled(),
            Some(true)
        );
        // Recovery key must never leak into aria_label.
        assert_ne!(window.find("vault-recovery-key-display").label(), Some(key));
        reveal(
            window,
            "vault-recovery-modal",
            "vault-recovery-copy-btn",
            cx,
        );
        window.click("vault-recovery-copy-btn", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("vault-recovery-copy-btn").label(),
            Some("Copied")
        );

        reveal(
            window,
            "vault-recovery-modal",
            "vault-recovery-saved-checkbox",
            cx,
        );
        window.click("vault-recovery-saved-checkbox", cx);
        window.render_frame(cx);
        assert_ne!(
            window.find("vault-recovery-done-btn").disabled(),
            Some(true)
        );

        reveal(
            window,
            "vault-recovery-modal",
            "vault-recovery-done-btn",
            cx,
        );
        window.click("vault-recovery-done-btn", cx);
        window.render_frame(cx);
        assert!(window.try_find("vault-recovery-modal").is_none());
        assert!(window.find("sovra-main-workspace").visible());
    })
    .unwrap();
    assert!(
        drain(&commands)
            .into_iter()
            .any(|cmd| matches!(cmd, Command::Vault(VaultCommand::AcknowledgeRecoveryKey)))
    );

    // 6. Opening Advanced sign-in from signed-in workspace offers "Back to Sovra" -> MainWorkspace.
    cx.update_window(window.into(), |_, window, cx| {
        run_slash_action(&shell, "/advanced-sign-in", window, cx);
        assert_eq!(window.find("advanced-back").label(), Some("Back to Sovra"));
        window.click("advanced-back", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().route, ScreenRoute::MainWorkspace);
        assert!(window.find("sovra-main-workspace").visible());
    })
    .unwrap();

    // 7. Enter key on Name field submits name-only account creation cleanly on a fresh form.
    let (client2, commands2, events2) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client2, cx));
    let window2 = cx.open_window(size(px(1200.), px(900.)), |window, cx| {
        Root::new(cx.new(|cx| Shell::new(0, window, cx)), window, cx)
    });
    events2
        .send_blocking(Event::Auth(AuthEvent::Loaded {
            session: None,
            has_accounts: false,
            google_ready: false,
        }))
        .unwrap();
    settle(cx);
    drain(&commands2);
    cx.update_window(window2.into(), |_, window, cx| {
        reveal(window, "sovra-login-screen", "login-name-input", cx);
        window.click("login-name-input", cx);
        window.input("Grace Hopper", cx);
        window.press("enter", cx);
    })
    .unwrap();
    settle(cx);
    assert!(drain(&commands2).into_iter().any(|cmd| matches!(
        cmd,
        Command::Auth(AuthCommand::CreateAccount { full_name, email, password })
            if full_name == "Grace Hopper" && email.is_empty() && password.is_empty()
    )));
}

#[gpui_kit::test]
fn unlock_screen_boot_gating_recovery_chrome_isolation_and_remote_guard(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1200.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();

    // 1. Event::Ready must load Vault & Auth FIRST — never workspace data before unlock & auth!
    events
        .send_blocking(Event::Ready {
            version: "2.0.0".into(),
        })
        .unwrap();
    settle(cx);
    let boot = drain(&commands);
    assert!(boot.contains(&Command::Vault(VaultCommand::Load)));
    assert!(boot.contains(&Command::Auth(AuthCommand::Load)));
    assert!(
        boot.iter().all(|cmd| !matches!(
            cmd,
            Command::Teams(_)
                | Command::Projects(_)
                | Command::Artifacts(_)
                | Command::Connections(_)
                | Command::Mcp(_)
                | Command::Schedule(_)
                | Command::Group(_)
        )),
        "workspace loads must wait until unlocked & signed in"
    );

    // 2. Locked vault routes to Unlock screen, hides workspace chrome, keeps Development badge!
    let dev_gen = "dev-gen-1".to_owned();
    let phone_id = DeviceId([7; 32]);
    events
        .send_blocking(Event::Development(DevelopmentEvent::State(
            DevelopmentState {
                enabled: true,
                generation: Some(dev_gen),
                ..DevelopmentState::default()
            },
        )))
        .unwrap();
    events
        .send_blocking(Event::RemoteControl(Box::new(RemoteEvent::State(
            RemoteState {
                generation: Some(phone_id),
                connected_phone: Some(phone_id),
                session: Some(phone_id),
                phones: vec![PairedPhone {
                    device: phone_id,
                    name: "Phone".into(),
                }],
                ..RemoteState::default()
            },
        ))))
        .unwrap();
    events
        .send_blocking(Event::Vault(VaultEvent::Status(VaultStatus {
            loaded: true,
            enabled: true,
            locked: true,
            has_recovery_key: true,
            ..VaultStatus::default()
        })))
        .unwrap();
    settle(cx);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().route, ScreenRoute::Unlock);
        assert!(window.find("sovra-unlock-screen").visible());
        assert_eq!(window.find("unlock-title").label(), Some("Sovra is locked"));
        assert_eq!(
            window.find("unlock-subtitle").label(),
            Some("Enter your passphrase to open Sovra and access your chats and files.")
        );
        // Workspace chrome hidden while locked; Development mode indicator remains visible!
        assert!(window.try_find("status-model").is_none());
        assert!(window.try_find("notifications-bell").is_none());
        assert!(window.try_find("remote-control-badge").is_none());
        assert!(window.try_find("development-mode-badge").is_some());
    })
    .unwrap();

    // 3. Remote-control phone request is refused while locked!
    drain(&commands);
    events
        .send_blocking(Event::RemoteControl(Box::new(RemoteEvent::UiRequest {
            generation: phone_id,
            phone: phone_id,
            session: phone_id,
            request_id: 99,
            revision: None,
            request: UiRequest::Inspect {},
            deadline: Instant::now() + Duration::from_secs(3),
        })))
        .unwrap();
    settle(cx);
    let reply = drain(&commands).into_iter().find_map(|cmd| match cmd {
        Command::RemoteControl(RemoteCommand::UiReply { result, .. }) => Some(result),
        _ => None,
    });
    assert_eq!(reply.unwrap().unwrap_err().code, ErrorCode::Disabled);

    // 4. Passphrase submit -> Failed shows unlock-error alert.
    cx.update_window(window.into(), |_, window, cx| {
        window.click("unlock-passphrase-input", cx);
        window.input("wrong-passphrase-attempt", cx);
        window.press("enter", cx);
    })
    .unwrap();
    settle(cx);
    assert!(drain(&commands).into_iter().any(|cmd| matches!(
        cmd,
        Command::Vault(VaultCommand::UnlockWithPassphrase { passphrase })
            if passphrase == "wrong-passphrase-attempt"
    )));
    events
        .send_blocking(Event::Vault(VaultEvent::Failed {
            message: "That passphrase isn't right.".into(),
        }))
        .unwrap();
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("unlock-error").label(),
            Some("That passphrase isn't right.")
        );

        // 5. Switch to Recovery mode, verify dynamic title/subtitle, live strength, then submit.
        window.click("unlock-use-recovery-btn", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("unlock-title").label(),
            Some("Recover access to Sovra")
        );
        assert_eq!(
            window.find("unlock-subtitle").label(),
            Some("Use your saved recovery key to unlock Sovra and set a new passphrase.")
        );
        window.click("unlock-back-passphrase-btn", cx);
        window.render_frame(cx);
        assert_eq!(window.find("unlock-title").label(), Some("Sovra is locked"));
        window.click("unlock-use-recovery-btn", cx);
        window.render_frame(cx);

        window.click("unlock-recovery-key-input", cx);
        window.input("ABCD-EFGH-JKLM-NPQR-STUV-WXYZ-2345-6789", cx);
        window.click("unlock-new-passphrase-input", cx);
        window.input("brand-new-strong-passphrase!", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("unlock-new-passphrase-strength").label(),
            Some("Strong")
        );
        window.click("unlock-confirm-passphrase-input", cx);
        window.input("brand-new-strong-passphrase!", cx);
        window.click("unlock-recover-submit-btn", cx);
    })
    .unwrap();
    settle(cx);
    assert!(drain(&commands).into_iter().any(|cmd| matches!(
        cmd,
        Command::Vault(VaultCommand::UnlockWithRecoveryKey {
            recovery_key,
            new_passphrase,
        }) if recovery_key == "ABCD-EFGH-JKLM-NPQR-STUV-WXYZ-2345-6789"
            && new_passphrase == "brand-new-strong-passphrase!"
    )));

    // 6. Unlocked + SignedIn opens workspace and triggers all deferred workspace data loads!
    events
        .send_blocking(Event::Vault(VaultEvent::Unlocked))
        .unwrap();
    events
        .send_blocking(Event::Auth(AuthEvent::Loaded {
            session: Some(demo_session()),
            has_accounts: true,
            google_ready: false,
        }))
        .unwrap();
    settle(cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.workspace().route),
        ScreenRoute::MainWorkspace
    );
    let post_unlock = drain(&commands);
    assert!(post_unlock.iter().any(|c| matches!(c, Command::Teams(_))));
    assert!(
        post_unlock
            .iter()
            .any(|c| matches!(c, Command::Projects(_)))
    );
    assert!(
        post_unlock
            .iter()
            .any(|c| matches!(c, Command::Artifacts(_)))
    );
    assert!(post_unlock.iter().any(|c| matches!(c, Command::Mcp(_))));
}

#[gpui_kit::test]
fn settings_account_security_and_lock_encryption_skills(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(900.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();

    events
        .send_blocking(Event::Auth(AuthEvent::Loaded {
            session: Some(demo_session()),
            has_accounts: true,
            google_ready: false,
        }))
        .unwrap();
    events
        .send_blocking(Event::Vault(VaultEvent::Status(VaultStatus {
            loaded: true,
            enabled: false,
            locked: false,
            keychain_available: true,
            ..VaultStatus::default()
        })))
        .unwrap();
    settle(cx);
    drain(&commands);

    // 1. Opening Account & security directly keeps Enable form & boundary details collapsed.
    cx.update_window(window.into(), |_, window, cx| {
        window.click("sidebar-user-profile", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Settings);
        assert!(window.find("settings-account-security").visible());
        assert_eq!(
            window.find("settings-vault-status-pill").label(),
            Some("Off")
        );
        assert!(window.try_find("settings-vault-boundary-details").is_none());
        assert!(window.try_find("settings-encrypt-enable-form").is_none());
        assert!(window.try_find("settings-encrypt-open-btn").is_some());

        // Toggle "What's protected & what isn't" disclosure.
        reveal(
            window,
            "settings-sections",
            "settings-vault-boundary-toggle",
            cx,
        );
        window.click("settings-vault-boundary-toggle", cx);
        window.render_frame(cx);
        assert!(window.try_find("settings-vault-boundary-details").is_some());
        window.click("settings-vault-boundary-toggle", cx);
        window.render_frame(cx);
        assert!(window.try_find("settings-vault-boundary-details").is_none());

        // Enter-key submission for Account Rename in Security Settings.
        reveal(window, "settings-sections", "settings-rename-toggle", cx);
        window.click("settings-rename-toggle", cx);
        window.render_frame(cx);
        for _ in 0..20 {
            window.press("backspace", cx);
        }
        window.input("Ada Byron", cx);
        window.press("enter", cx);
    })
    .unwrap();
    settle(cx);
    assert!(drain(&commands).into_iter().any(|cmd| matches!(
        cmd,
        Command::Auth(AuthCommand::RenameAccount { full_name }) if full_name == "Ada Byron"
    )));

    // 2. `/lock` while unencrypted opens Account & security with prompt + auto-opened Enable form.
    cx.update_window(window.into(), |_, window, cx| {
        run_slash_action(&shell, "/lock", window, cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Settings);
        assert!(window.find("settings-account-security").visible());
        assert!(window.find("settings-local-encryption").visible());
        assert_eq!(
            window.find("settings-vault-status-pill").label(),
            Some("Off")
        );
        assert!(window.try_find("settings-vault-prompt").is_some());
        assert!(window.try_find("settings-encrypt-enable-form").is_some());
        assert!(window.try_find("sidebar-lock-btn").is_none());

        // Cancel closes Enable form, then re-open via primary CTA and submit via Enter stepping!
        reveal(
            window,
            "settings-sections",
            "settings-encrypt-cancel-btn",
            cx,
        );
        window.click("settings-encrypt-cancel-btn", cx);
        window.render_frame(cx);
        assert!(window.try_find("settings-encrypt-enable-form").is_none());

        reveal(window, "settings-sections", "settings-encrypt-open-btn", cx);
        window.click("settings-encrypt-open-btn", cx);
        window.render_frame(cx);
        window.input("my-local-vault-passphrase!", cx);
        window.render_frame(cx);
        assert_eq!(
            window
                .try_find("settings-encrypt-strength")
                .and_then(|n| n.label().map(str::to_owned))
                .as_deref(),
            Some("Strong"),
            "enable passphrase input should have received auto-focused typing"
        );
        // Enter in passphrase advances focus to confirm input without error.
        window.press("enter", cx);
    })
    .unwrap();
    settle(cx);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("settings-vault-error").is_none());
        assert_eq!(
            window.find("settings-encrypt-confirm-input").focused(),
            Some(true),
            "Enter in passphrase should advance focus to confirm input"
        );
        window.input("my-local-vault-passphrase!", cx);
        window.render_frame(cx);
        // Enter in confirm submits Enable encryption cleanly!
        window.press("enter", cx);
    })
    .unwrap();
    settle(cx);
    let sent = drain(&commands);
    assert!(
        sent.iter().any(|cmd| matches!(
            cmd,
            Command::Vault(VaultCommand::Enable { passphrase, .. })
                if passphrase == "my-local-vault-passphrase!"
        )),
        "expected VaultCommand::Enable, got: {sent:?}"
    );

    // 3. Vault now enabled -> status pill updates, sidebar lock button appears, auto-lock & lock work.
    events
        .send_blocking(Event::Vault(VaultEvent::Status(VaultStatus {
            loaded: true,
            enabled: true,
            locked: false,
            keychain_available: true,
            has_recovery_key: true,
            ..VaultStatus::default()
        })))
        .unwrap();
    settle(cx);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("settings-vault-status-pill").label(),
            Some("Encryption on")
        );
        assert!(
            window
                .try_find("settings-vault-unlock-mode-status")
                .is_some()
        );
        assert!(window.try_find("sidebar-lock-btn").is_some());

        // Mutual exclusion: opening Change Passphrase closes RegenKey.
        reveal(
            window,
            "settings-sections",
            "settings-vault-regen-key-toggle",
            cx,
        );
        window.click("settings-vault-regen-key-toggle", cx);
        window.render_frame(cx);
        assert!(window.try_find("settings-vault-regen-key-panel").is_some());
        assert!(
            window
                .try_find("settings-vault-change-pass-panel")
                .is_none()
        );

        reveal(
            window,
            "settings-sections",
            "settings-vault-change-pass-toggle",
            cx,
        );
        window.click("settings-vault-change-pass-toggle", cx);
        window.render_frame(cx);
        assert!(
            window
                .try_find("settings-vault-change-pass-panel")
                .is_some()
        );
        assert!(window.try_find("settings-vault-regen-key-panel").is_none());
    })
    .unwrap();

    // Panel auto-closes when VaultEvent::Status arrives with a success notice.
    events
        .send_blocking(Event::Vault(VaultEvent::Status(VaultStatus {
            loaded: true,
            enabled: true,
            locked: false,
            keychain_available: true,
            has_recovery_key: true,
            busy: false,
            error: None,
            notice: Some("Encryption passphrase updated.".into()),
            ..VaultStatus::default()
        })))
        .unwrap();
    settle(cx);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .try_find("settings-vault-change-pass-panel")
                .is_none()
        );
        assert_eq!(
            window.find("settings-vault-notice").label(),
            Some("Encryption passphrase updated.")
        );

        // Change auto-lock to 15 minutes (index 1).
        reveal(window, "settings-sections", "settings-vault-autolock", cx);
        window.click(("settings-vault-autolock-btn", 1usize), cx);
    })
    .unwrap();
    settle(cx);
    assert!(drain(&commands).into_iter().any(|cmd| matches!(
        cmd,
        Command::Vault(VaultCommand::SetAutoLock {
            auto_lock: AutoLockDuration::Minutes15,
        })
    )));

    // 4. `/encryption` navigates to Account & security; `/lock` now dispatches VaultCommand::Lock!
    cx.update_window(window.into(), |_, window, cx| {
        run_slash_action(&shell, "/encryption", window, cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Settings);
        assert!(window.find("settings-account-security").visible());

        run_slash_action(&shell, "/lock", window, cx);
    })
    .unwrap();
    settle(cx);
    assert!(
        drain(&commands)
            .into_iter()
            .any(|cmd| matches!(cmd, Command::Vault(VaultCommand::Lock)))
    );

    // 5. Explicit Sign out button signs out cleanly (open Account & security via sidebar profile).
    cx.update_window(window.into(), |_, window, cx| {
        window.click("sidebar-user-profile", cx);
        window.render_frame(cx);
        reveal(window, "settings-sections", "settings-sign-out-btn", cx);
        window.click("settings-sign-out-btn", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().route, ScreenRoute::Login);
    })
    .unwrap();
    assert!(
        drain(&commands)
            .into_iter()
            .any(|cmd| matches!(cmd, Command::Auth(AuthCommand::SignOut)))
    );
}

#[gpui_kit::test]
fn login_and_unlock_responsive_matrix(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (client, _commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                sovra_ui::design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                Root::new(cx.new(|cx| Shell::new(0, window, cx)), window, cx)
            });

            // Login screen with opt-in local encryption expanded + error field alert.
            events
                .send_blocking(Event::Auth(AuthEvent::Loaded {
                    session: None,
                    has_accounts: false,
                    google_ready: false,
                }))
                .unwrap();
            settle(cx);

            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "sovra-login-screen", "login-encrypt-checkbox", cx);
                window.click("login-encrypt-checkbox", cx);
            })
            .unwrap();
            events
                .send_blocking(Event::Auth(AuthEvent::Failed {
                    field: AuthField::FullName,
                    message: "Enter your name.".into(),
                }))
                .unwrap();
            settle(cx);

            cx.update_window(window.into(), |_, window, cx| {
                // Keychain unavailable: unlock-mode button pair is hidden, replaced by calm note.
                assert!(window.try_find("login-unlock-ask").is_none());
                assert!(window.try_find("login-unlock-keychain").is_none());
                for id in [
                    "login-name-input",
                    "login-encrypt-passphrase-input",
                    "login-unlock-ask-note",
                    "login-error",
                    "login-submit-btn",
                ] {
                    reveal(window, "sovra-login-screen", id, cx);
                }
            })
            .unwrap();

            // Unlock screen in passphrase and recovery modes.
            events
                .send_blocking(Event::Vault(VaultEvent::Status(VaultStatus {
                    loaded: true,
                    enabled: true,
                    locked: true,
                    has_recovery_key: true,
                    ..VaultStatus::default()
                })))
                .unwrap();
            settle(cx);

            cx.update_window(window.into(), |_, window, cx| {
                for id in [
                    "unlock-title",
                    "unlock-passphrase-input",
                    "unlock-submit-btn",
                    "unlock-use-recovery-btn",
                ] {
                    reveal(window, "sovra-unlock-screen", id, cx);
                }
                window.click("unlock-use-recovery-btn", cx);
                for id in [
                    "unlock-recovery-key-input",
                    "unlock-new-passphrase-input",
                    "unlock-confirm-passphrase-input",
                    "unlock-recover-submit-btn",
                    "unlock-back-passphrase-btn",
                ] {
                    reveal(window, "sovra-unlock-screen", id, cx);
                }
                window.remove_window();
            })
            .unwrap();
        }
    }
}
