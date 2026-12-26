//! Settings → Account & security: local account management (rename, password,
//! sign out) and local data encryption controls.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _,
    button::ButtonVariants as _,
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{
    AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Role, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, WeakEntity, Window, div, prelude::FluentBuilder as _,
};
use sovra_core::Command;
use sovra_core::auth::{AuthCommand, AuthEvent, AuthProvider, AuthState, password_strength};
use sovra_core::vault::{
    AutoLockDuration, UnlockMode, VaultCommand, VaultEvent, VaultStatus,
    default_encrypted_store_labels, default_outside_boundary_labels,
};

use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::models_view::caption;
use crate::settings_view::settings_section;
use crate::shell::Shell;
use crate::unlock::strength_color;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum AccountPanel {
    #[default]
    None,
    Rename,
    Password,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum VaultPanel {
    #[default]
    None,
    Enable,
    UnlockMode,
    ChangePassphrase,
    RegenKey,
    Disable,
}

pub(crate) struct SecuritySettings {
    shell: Option<WeakEntity<Shell>>,
    auth: AuthState,
    vault: VaultStatus,
    /// Optional helpful banner (e.g. when `/lock` was used before encryption was turned on).
    pub(crate) prompt_notice: Option<String>,
    /// Tracks the last prompt that auto-opened the Enable panel so Cancel stays closed.
    last_auto_opened_prompt: Option<String>,
    local_auth_error: Option<String>,
    local_vault_error: Option<String>,
    account_panel: AccountPanel,
    vault_panel: VaultPanel,
    boundary_details_open: bool,
    // Account forms
    rename_input: Entity<InputState>,
    set_password_email_input: Entity<InputState>,
    current_password_input: Entity<InputState>,
    new_password_input: Entity<InputState>,
    confirm_password_input: Entity<InputState>,
    // Enable encryption form (when vault is off)
    enable_passphrase_input: Entity<InputState>,
    enable_confirm_input: Entity<InputState>,
    enable_unlock_mode: UnlockMode,
    enable_auto_lock: AutoLockDuration,
    // Manage encryption forms (when vault is on)
    unlock_mode_pass_input: Entity<InputState>,
    change_current_pass_input: Entity<InputState>,
    change_new_pass_input: Entity<InputState>,
    change_confirm_pass_input: Entity<InputState>,
    regen_pass_input: Entity<InputState>,
    disable_pass_input: Entity<InputState>,
    disable_confirmed: bool,
    pending_wipe_secrets: bool,
    _subscriptions: Vec<Subscription>,
}

impl SecuritySettings {
    pub(crate) fn set_shell(&mut self, shell: WeakEntity<Shell>) {
        self.shell = Some(shell);
    }

    pub(crate) fn vault_enabled(&self) -> bool {
        self.vault.enabled
    }

    pub(crate) fn trigger_sign_out(entity: &Entity<Self>, cx: &mut gpui_kit::App) {
        if let Some(shell) = entity.read(cx).shell.as_ref().and_then(WeakEntity::upgrade) {
            shell.update(cx, Shell::logout);
        }
    }

    pub(crate) fn trigger_lock(entity: &Entity<Self>, cx: &mut gpui_kit::App) {
        if let Some(shell) = entity.read(cx).shell.as_ref().and_then(WeakEntity::upgrade) {
            shell.update(cx, Shell::lock_vault);
        }
    }

    fn is_name_only(&self) -> bool {
        self.auth
            .session()
            .is_some_and(|s| s.provider == AuthProvider::Password && s.email.trim().is_empty())
    }

    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let rename_input = cx.new(|cx| InputState::new(window, cx).placeholder("Your full name"));
        let set_password_email_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("you@example.com"));
        let current_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Current password")
                .masked(true)
        });
        let new_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("New password (15+ characters)")
                .masked(true)
        });
        let confirm_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Confirm new password")
                .masked(true)
        });
        let enable_passphrase_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Choose a passphrase (15+ characters)")
                .masked(true)
        });
        let enable_confirm_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Confirm passphrase")
                .masked(true)
        });
        let unlock_mode_pass_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Current encryption passphrase")
                .masked(true)
        });
        let change_current_pass_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Current passphrase")
                .masked(true)
        });
        let change_new_pass_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("New passphrase (15+ characters)")
                .masked(true)
        });
        let change_confirm_pass_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Confirm new passphrase")
                .masked(true)
        });
        let regen_pass_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Current encryption passphrase")
                .masked(true)
        });
        let disable_pass_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Current encryption passphrase")
                .masked(true)
        });

        let subscriptions = vec![
            cx.subscribe_in(
                &rename_input,
                window,
                |view, _, event: &InputEvent, _, cx| {
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false,
                        }
                    ) {
                        view.submit_rename(cx);
                    }
                },
            ),
            cx.subscribe_in(
                &set_password_email_input,
                window,
                |view, _, event: &InputEvent, window, cx| {
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false,
                        }
                    ) {
                        if view.new_password_input.read(cx).value().is_empty() {
                            view.new_password_input
                                .read(cx)
                                .focus_handle(cx)
                                .focus(window, cx);
                        } else {
                            view.submit_password_change(view.is_name_only(), window, cx);
                        }
                    }
                },
            ),
            cx.subscribe_in(
                &current_password_input,
                window,
                |view, _, event: &InputEvent, window, cx| {
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false,
                        }
                    ) {
                        if view.new_password_input.read(cx).value().is_empty() {
                            view.new_password_input
                                .read(cx)
                                .focus_handle(cx)
                                .focus(window, cx);
                        } else {
                            view.submit_password_change(view.is_name_only(), window, cx);
                        }
                    }
                },
            ),
            cx.subscribe_in(
                &new_password_input,
                window,
                |view, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    } => {
                        if view.confirm_password_input.read(cx).value().is_empty() {
                            view.confirm_password_input
                                .read(cx)
                                .focus_handle(cx)
                                .focus(window, cx);
                        } else {
                            view.submit_password_change(view.is_name_only(), window, cx);
                        }
                    }
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &confirm_password_input,
                window,
                |view, _, event: &InputEvent, window, cx| {
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false,
                        }
                    ) {
                        view.submit_password_change(view.is_name_only(), window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &enable_passphrase_input,
                window,
                |view, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    } => {
                        if view.enable_confirm_input.read(cx).value().is_empty() {
                            view.enable_confirm_input
                                .read(cx)
                                .focus_handle(cx)
                                .focus(window, cx);
                        } else {
                            view.submit_enable_encryption(window, cx);
                        }
                    }
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &enable_confirm_input,
                window,
                |view, _, event: &InputEvent, window, cx| {
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false,
                        }
                    ) {
                        view.submit_enable_encryption(window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &unlock_mode_pass_input,
                window,
                |view, _, event: &InputEvent, window, cx| {
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false,
                        }
                    ) {
                        view.submit_unlock_mode_switch(window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &change_current_pass_input,
                window,
                |view, _, event: &InputEvent, window, cx| {
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false,
                        }
                    ) {
                        if view.change_new_pass_input.read(cx).value().is_empty() {
                            view.change_new_pass_input
                                .read(cx)
                                .focus_handle(cx)
                                .focus(window, cx);
                        } else {
                            view.submit_change_passphrase(window, cx);
                        }
                    }
                },
            ),
            cx.subscribe_in(
                &change_new_pass_input,
                window,
                |view, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    } => {
                        if view.change_confirm_pass_input.read(cx).value().is_empty() {
                            view.change_confirm_pass_input
                                .read(cx)
                                .focus_handle(cx)
                                .focus(window, cx);
                        } else {
                            view.submit_change_passphrase(window, cx);
                        }
                    }
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &change_confirm_pass_input,
                window,
                |view, _, event: &InputEvent, window, cx| {
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false,
                        }
                    ) {
                        view.submit_change_passphrase(window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &regen_pass_input,
                window,
                |view, _, event: &InputEvent, window, cx| {
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false,
                        }
                    ) {
                        view.submit_regenerate_recovery(window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &disable_pass_input,
                window,
                |view, _, event: &InputEvent, window, cx| {
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false,
                        }
                    ) {
                        view.submit_disable_encryption(window, cx);
                    }
                },
            ),
        ];

        Self {
            shell: None,
            auth: AuthState::default(),
            vault: VaultStatus::default(),
            prompt_notice: None,
            last_auto_opened_prompt: None,
            local_auth_error: None,
            local_vault_error: None,
            account_panel: AccountPanel::None,
            vault_panel: VaultPanel::None,
            boundary_details_open: false,
            rename_input,
            set_password_email_input,
            current_password_input,
            new_password_input,
            confirm_password_input,
            enable_passphrase_input,
            enable_confirm_input,
            enable_unlock_mode: UnlockMode::PassphraseEveryLaunch,
            enable_auto_lock: AutoLockDuration::Off,
            unlock_mode_pass_input,
            change_current_pass_input,
            change_new_pass_input,
            change_confirm_pass_input,
            regen_pass_input,
            disable_pass_input,
            disable_confirmed: false,
            pending_wipe_secrets: false,
            _subscriptions: subscriptions,
        }
    }

    fn open_account_panel(
        &mut self,
        panel: AccountPanel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.wipe_secrets(window, cx);
        self.local_auth_error = None;
        self.local_vault_error = None;
        self.vault_panel = VaultPanel::None;
        self.disable_confirmed = false;
        self.account_panel = panel;
        match panel {
            AccountPanel::None => {}
            AccountPanel::Rename => {
                if let Some(session) = self.auth.session() {
                    let current = session.full_name.clone();
                    self.rename_input.update(cx, |input, cx| {
                        input.set_value(current, window, cx);
                    });
                }
                self.rename_input
                    .read(cx)
                    .focus_handle(cx)
                    .focus(window, cx);
            }
            AccountPanel::Password => {
                let first = if self.is_name_only() {
                    &self.set_password_email_input
                } else {
                    &self.current_password_input
                };
                first.read(cx).focus_handle(cx).focus(window, cx);
            }
        }
    }

    fn open_vault_panel(&mut self, panel: VaultPanel, window: &mut Window, cx: &mut Context<Self>) {
        self.wipe_secrets(window, cx);
        self.local_auth_error = None;
        self.local_vault_error = None;
        self.account_panel = AccountPanel::None;
        self.disable_confirmed = false;
        self.vault_panel = panel;
        let first = match panel {
            VaultPanel::None => None,
            VaultPanel::Enable => Some(&self.enable_passphrase_input),
            VaultPanel::UnlockMode => Some(&self.unlock_mode_pass_input),
            VaultPanel::ChangePassphrase => Some(&self.change_current_pass_input),
            VaultPanel::RegenKey => Some(&self.regen_pass_input),
            VaultPanel::Disable => Some(&self.disable_pass_input),
        };
        if let Some(input) = first {
            input.read(cx).focus_handle(cx).focus(window, cx);
        }
    }

    fn close_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.wipe_secrets(window, cx);
        self.account_panel = AccountPanel::None;
        self.vault_panel = VaultPanel::None;
        self.disable_confirmed = false;
        self.local_auth_error = None;
        self.local_vault_error = None;
    }

    pub(crate) fn observed_auth(&mut self, event: &AuthEvent, cx: &mut Context<Self>) {
        self.auth.apply(event);
        match event {
            AuthEvent::AccountUpdated { .. }
            | AuthEvent::SignedOut
            | AuthEvent::SignedIn { .. } => {
                self.local_auth_error = None;
                self.account_panel = AccountPanel::None;
                self.pending_wipe_secrets = true;
            }
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn observed_vault(&mut self, event: &VaultEvent, cx: &mut Context<Self>) {
        let was_enabled = self.vault.enabled;
        self.vault.apply(event);
        let status_succeeded = matches!(
            event,
            VaultEvent::Status(status)
                if !status.busy && status.error.is_none() && status.notice.is_some()
        );
        if self.vault.enabled != was_enabled
            || status_succeeded
            || matches!(
                event,
                VaultEvent::Locked | VaultEvent::Unlocked | VaultEvent::RecoveryKeyReady { .. }
            )
        {
            self.local_vault_error = None;
            self.prompt_notice = None;
            self.last_auto_opened_prompt = None;
            self.vault_panel = VaultPanel::None;
            self.disable_confirmed = false;
            self.pending_wipe_secrets = true;
        }
        if !self.vault.keychain_available
            && self.enable_unlock_mode == UnlockMode::OsKeychainAutoUnlock
        {
            self.enable_unlock_mode = UnlockMode::PassphraseEveryLaunch;
        }
        cx.notify();
    }

    fn wipe_secrets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for input in [
            &self.current_password_input,
            &self.new_password_input,
            &self.confirm_password_input,
            &self.enable_passphrase_input,
            &self.enable_confirm_input,
            &self.unlock_mode_pass_input,
            &self.change_current_pass_input,
            &self.change_new_pass_input,
            &self.change_confirm_pass_input,
            &self.regen_pass_input,
            &self.disable_pass_input,
        ] {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.pending_wipe_secrets = false;
    }

    fn send_auth(&mut self, command: AuthCommand, cx: &mut Context<Self>) {
        if crate::remote_control_view::decline_phone_action(
            "Manage your account directly on your computer.",
            cx,
        ) {
            return;
        }
        self.local_auth_error = None;
        if let Err(error) = cx.global::<RuntimeClient>().0.send(Command::Auth(command)) {
            self.local_auth_error = Some(error.to_string());
        }
        cx.notify();
    }

    fn send_vault(&mut self, command: VaultCommand, cx: &mut Context<Self>) {
        if !matches!(command, VaultCommand::Lock)
            && crate::remote_control_view::decline_phone_action(
                "Change encryption settings directly on your computer.",
                cx,
            )
        {
            return;
        }
        self.local_vault_error = None;
        self.vault.busy = true;
        self.vault.error = None;
        if let Err(error) = cx.global::<RuntimeClient>().0.send(Command::Vault(command)) {
            self.vault.busy = false;
            self.local_vault_error = Some(error.to_string());
        }
        cx.notify();
    }

    fn submit_rename(&mut self, cx: &mut Context<Self>) {
        let full_name = self.rename_input.read(cx).value().trim().to_owned();
        if full_name.is_empty() {
            self.local_auth_error = Some("Enter your name.".into());
            cx.notify();
            return;
        }
        self.send_auth(AuthCommand::RenameAccount { full_name }, cx);
    }

    fn submit_password_change(
        &mut self,
        is_name_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let new_password = self.new_password_input.read(cx).value().to_string();
        let confirm = self.confirm_password_input.read(cx).value().to_string();
        let strength = password_strength(&new_password);
        if !strength.accepted() {
            self.local_auth_error = Some(strength.label().into());
            cx.notify();
            return;
        }
        if new_password != confirm {
            self.local_auth_error =
                Some("Those two passwords don't match. Check for typos and try again.".into());
            cx.notify();
            return;
        }
        if is_name_only {
            let email = self
                .set_password_email_input
                .read(cx)
                .value()
                .trim()
                .to_owned();
            if let Err(msg) = sovra_core::auth::normalize_email(&email) {
                self.local_auth_error = Some(msg);
                cx.notify();
                return;
            }
            self.wipe_secrets(window, cx);
            self.send_auth(
                AuthCommand::SetPassword {
                    email,
                    new_password,
                },
                cx,
            );
        } else {
            let current_password = self.current_password_input.read(cx).value().to_string();
            if current_password.is_empty() {
                self.local_auth_error = Some("Enter your current password.".into());
                cx.notify();
                return;
            }
            self.wipe_secrets(window, cx);
            self.send_auth(
                AuthCommand::ChangePassword {
                    current_password,
                    new_password,
                },
                cx,
            );
        }
    }

    fn submit_enable_encryption(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vault.busy {
            return;
        }
        let passphrase = self.enable_passphrase_input.read(cx).value().to_string();
        let confirm = self.enable_confirm_input.read(cx).value().to_string();
        let strength = password_strength(&passphrase);
        if !strength.accepted() {
            self.local_vault_error = Some(strength.label().into());
            cx.notify();
            return;
        }
        if passphrase != confirm {
            self.local_vault_error =
                Some("Those two passphrases don't match. Check for typos and try again.".into());
            cx.notify();
            return;
        }
        let unlock_mode = if self.vault.keychain_available {
            self.enable_unlock_mode
        } else {
            UnlockMode::PassphraseEveryLaunch
        };
        let auto_lock = self.enable_auto_lock;
        self.wipe_secrets(window, cx);
        self.send_vault(
            VaultCommand::Enable {
                passphrase,
                unlock_mode,
                auto_lock,
            },
            cx,
        );
    }

    fn submit_change_passphrase(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vault.busy {
            return;
        }
        let current_passphrase = self.change_current_pass_input.read(cx).value().to_string();
        let new_passphrase = self.change_new_pass_input.read(cx).value().to_string();
        let confirm = self.change_confirm_pass_input.read(cx).value().to_string();
        if current_passphrase.is_empty() {
            self.local_vault_error = Some("Enter your current passphrase.".into());
            cx.notify();
            return;
        }
        let strength = password_strength(&new_passphrase);
        if !strength.accepted() {
            self.local_vault_error = Some(strength.label().into());
            cx.notify();
            return;
        }
        if new_passphrase != confirm {
            self.local_vault_error =
                Some("Those two passphrases don't match. Check for typos and try again.".into());
            cx.notify();
            return;
        }
        self.wipe_secrets(window, cx);
        self.send_vault(
            VaultCommand::ChangePassphrase {
                current_passphrase,
                new_passphrase,
            },
            cx,
        );
    }

    fn submit_unlock_mode_switch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vault.busy {
            return;
        }
        let current_passphrase = self.unlock_mode_pass_input.read(cx).value().to_string();
        if current_passphrase.is_empty() {
            self.local_vault_error = Some("Enter your current passphrase to confirm.".into());
            cx.notify();
            return;
        }
        let unlock_mode = match self.vault.unlock_mode {
            UnlockMode::PassphraseEveryLaunch => UnlockMode::OsKeychainAutoUnlock,
            UnlockMode::OsKeychainAutoUnlock => UnlockMode::PassphraseEveryLaunch,
        };
        self.wipe_secrets(window, cx);
        self.send_vault(
            VaultCommand::SetUnlockMode {
                current_passphrase,
                unlock_mode,
            },
            cx,
        );
    }

    fn submit_regenerate_recovery(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vault.busy {
            return;
        }
        let current_passphrase = self.regen_pass_input.read(cx).value().to_string();
        if current_passphrase.is_empty() {
            self.local_vault_error = Some("Enter your current passphrase to confirm.".into());
            cx.notify();
            return;
        }
        self.wipe_secrets(window, cx);
        self.send_vault(
            VaultCommand::RegenerateRecoveryKey { current_passphrase },
            cx,
        );
    }

    fn submit_disable_encryption(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vault.busy {
            return;
        }
        let current_passphrase = self.disable_pass_input.read(cx).value().to_string();
        if current_passphrase.is_empty() {
            self.local_vault_error = Some("Enter your current passphrase to confirm.".into());
            cx.notify();
            return;
        }
        if !self.disable_confirmed {
            self.local_vault_error = Some("Confirm that you want to turn off encryption.".into());
            cx.notify();
            return;
        }
        self.wipe_secrets(window, cx);
        self.send_vault(VaultCommand::Disable { current_passphrase }, cx);
    }

    fn render_account_card(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let session = self.auth.session();
        let name = session.map_or_else(
            || "Signed in".to_owned(),
            |s| {
                if s.full_name.trim().is_empty() {
                    s.email.clone()
                } else {
                    s.full_name.clone()
                }
            },
        );
        let email = session.map(|s| s.email.clone()).filter(|e| !e.is_empty());
        let provider_label = session.map_or("Local account", |s| match s.provider {
            AuthProvider::Password => "Local account",
            AuthProvider::Google => "Google",
            AuthProvider::Federated => "Organization",
            AuthProvider::Guest => "Guest",
        });
        let is_local_password_account =
            session.is_some_and(|s| s.provider == AuthProvider::Password);
        let is_name_only = is_local_password_account && email.is_none();
        let auth_error = self
            .local_auth_error
            .clone()
            .or_else(|| self.auth.error.as_ref().map(|(_, msg)| msg.clone()));
        let auth_notice = self.auth.notice.clone();
        let new_pw = self.new_password_input.read(cx).value().to_string();
        let pw_strength = (!new_pw.is_empty()).then(|| password_strength(&new_pw));
        let rename_open = self.account_panel == AccountPanel::Rename;
        let password_open = self.account_panel == AccountPanel::Password;

        v_flex()
            .id("settings-account-card")
            .test_support()
            .w_full()
            .p(t.space.medium)
            .gap(t.space.small)
            .sovra_surface(Surface::Subtle, cx)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(t.space.small)
                    .child(
                        v_flex()
                            .min_w_0()
                            .flex_1()
                            .gap(t.space.hair)
                            .child(
                                div()
                                    .id("settings-account-name")
                                    .test_support()
                                    .aria_label(name.clone())
                                    .sovra_text(TextRole::SectionTitle, cx)
                                    .truncate()
                                    .child(name),
                            )
                            .when_some(email, |col, email| {
                                col.child(
                                    caption(email.clone(), cx)
                                        .id("settings-account-email")
                                        .test_support()
                                        .aria_label(email),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("settings-account-provider")
                            .test_support()
                            .role(Role::Status)
                            .aria_label(provider_label)
                            .px(t.space.small)
                            .py(t.space.hair)
                            .rounded(t.radius.pill)
                            .bg(t.tiles.neutral.background)
                            .text_color(t.tiles.neutral.foreground)
                            .sovra_text(TextRole::Caption, cx)
                            .child(provider_label),
                    ),
            )
            .when_some(auth_notice, |card, notice| {
                card.child(design::announced(
                    h_flex()
                        .id("settings-auth-notice")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(notice.clone())
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap(t.space.compact)
                        .child(
                            Icon::new(IconName::CircleCheck)
                                .small()
                                .text_color(t.accent.green),
                        )
                        .child(div().flex_1().min_w_0().child(caption(notice, cx))),
                ))
            })
            .when_some(auth_error, |card, error| {
                card.child(design::announced(
                    caption(error.clone(), cx)
                        .id("settings-auth-error")
                        .test_support()
                        .role(Role::Alert)
                        .aria_label(error)
                        .text_color(cx.theme().danger),
                ))
            })
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(t.space.small)
                    .when(is_local_password_account, |row| {
                        row.child(
                            design::button("settings-rename-toggle", "Rename", cx)
                                .small()
                                .selected(rename_open)
                                .toggled(rename_open)
                                .on_click(cx.listener(|view, _, window, cx| {
                                    if view.account_panel == AccountPanel::Rename {
                                        view.close_panels(window, cx);
                                    } else {
                                        view.open_account_panel(AccountPanel::Rename, window, cx);
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            design::button(
                                "settings-password-toggle",
                                if is_name_only {
                                    "Add password"
                                } else {
                                    "Change password"
                                },
                                cx,
                            )
                            .small()
                            .selected(password_open)
                            .toggled(password_open)
                            .on_click(cx.listener(
                                |view, _, window, cx| {
                                    if view.account_panel == AccountPanel::Password {
                                        view.close_panels(window, cx);
                                    } else {
                                        view.open_account_panel(AccountPanel::Password, window, cx);
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .child(
                        design::button("settings-sign-out-btn", "Sign out", cx)
                            .ghost()
                            .small()
                            .on_click(cx.listener(|view, _, _, cx| {
                                if let Some(shell) =
                                    view.shell.as_ref().and_then(WeakEntity::upgrade)
                                {
                                    shell.update(cx, Shell::logout);
                                }
                            })),
                    ),
            )
            .when(rename_open && is_local_password_account, |card| {
                card.child(
                    v_flex()
                        .id("settings-rename-panel")
                        .test_support()
                        .w_full()
                        .gap(t.space.compact)
                        .pt(t.space.small)
                        .border_t_1()
                        .border_color(t.material_border)
                        .child(caption("New display name", cx))
                        .child(
                            Input::new(&self.rename_input)
                                .id("settings-rename-input")
                                .aria_label("New display name")
                                .w_full(),
                        )
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap(t.space.small)
                                .child(
                                    design::primary_button(
                                        "settings-rename-submit",
                                        "Save name",
                                        cx,
                                    )
                                    .small()
                                    .on_click(cx.listener(
                                        |view, _, _, cx| {
                                            view.submit_rename(cx);
                                        },
                                    )),
                                )
                                .child(
                                    design::button("settings-rename-cancel", "Cancel", cx)
                                        .ghost()
                                        .small()
                                        .on_click(cx.listener(|view, _, window, cx| {
                                            view.close_panels(window, cx);
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
            })
            .when(password_open && is_local_password_account, |card| {
                card.child(
                    v_flex()
                        .id("settings-password-panel")
                        .test_support()
                        .w_full()
                        .gap(t.space.compact)
                        .pt(t.space.small)
                        .border_t_1()
                        .border_color(t.material_border)
                        .when(is_name_only, |form| {
                            form.child(caption("Email address for sign-in", cx)).child(
                                Input::new(&self.set_password_email_input)
                                    .id("settings-set-password-email")
                                    .aria_label("Email address")
                                    .w_full(),
                            )
                        })
                        .when(!is_name_only, |form| {
                            form.child(caption("Current password", cx)).child(
                                Input::new(&self.current_password_input)
                                    .id("settings-current-password-input")
                                    .aria_label("Current password")
                                    .mask_toggle()
                                    .w_full(),
                            )
                        })
                        .child(caption("New password", cx))
                        .child(
                            Input::new(&self.new_password_input)
                                .id("settings-new-password-input")
                                .aria_label("New password")
                                .mask_toggle()
                                .w_full(),
                        )
                        .when_some(pw_strength, |form, strength| {
                            form.child(
                                div()
                                    .id("settings-account-password-strength")
                                    .test_support()
                                    .role(Role::Status)
                                    .aria_label(strength.label())
                                    .text_color(strength_color(strength, cx))
                                    .sovra_text(TextRole::Caption, cx)
                                    .child(strength.label()),
                            )
                        })
                        .child(caption("Confirm new password", cx))
                        .child(
                            Input::new(&self.confirm_password_input)
                                .id("settings-confirm-password-input")
                                .aria_label("Confirm new password")
                                .mask_toggle()
                                .w_full(),
                        )
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap(t.space.small)
                                .child(
                                    design::primary_button(
                                        "settings-password-submit",
                                        if is_name_only {
                                            "Save password"
                                        } else {
                                            "Change password"
                                        },
                                        cx,
                                    )
                                    .small()
                                    .on_click(cx.listener(
                                        move |view, _, window, cx| {
                                            view.submit_password_change(is_name_only, window, cx);
                                        },
                                    )),
                                )
                                .child(
                                    design::button("settings-password-cancel", "Cancel", cx)
                                        .ghost()
                                        .small()
                                        .on_click(cx.listener(|view, _, window, cx| {
                                            view.close_panels(window, cx);
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
            })
    }

    fn render_encryption_card(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let vault = &self.vault;
        let busy = vault.busy;
        let status_label = if vault.enabled {
            "Encryption on"
        } else {
            "Off"
        };
        let (pill_bg, pill_fg) = if vault.enabled {
            (t.status_pill_background, cx.theme().foreground)
        } else {
            (t.tiles.neutral.background, t.tiles.neutral.foreground)
        };
        let summary_text = if vault.enabled {
            "Your chats, saved memories, attachments, and coding sessions are locked on this computer."
        } else {
            "Lock your chats, saved memories, attachments, and coding sessions on this computer whenever Sovra is closed or locked."
        };
        let protected = if vault.encrypted_stores.is_empty() {
            default_encrypted_store_labels()
        } else {
            vault.encrypted_stores.clone()
        };
        let outside = if vault.outside_boundary.is_empty() {
            default_outside_boundary_labels()
        } else {
            vault.outside_boundary.clone()
        };
        let error = self
            .local_vault_error
            .clone()
            .or_else(|| vault.error.clone());

        v_flex()
            .id("settings-local-encryption")
            .test_support()
            .w_full()
            .p(t.space.medium)
            .gap(t.space.small)
            .sovra_surface(Surface::Subtle, cx)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(t.space.small)
                    .child(
                        h_flex()
                            .items_center()
                            .gap(t.space.compact)
                            .child(
                                Icon::new(IconName::Lock)
                                    .small()
                                    .text_color(if vault.enabled {
                                        t.accent.green
                                    } else {
                                        t.text_secondary
                                    }),
                            )
                            .child(
                                div()
                                    .sovra_text(TextRole::SectionTitle, cx)
                                    .child("Local data encryption"),
                            ),
                    )
                    .child(
                        h_flex()
                            .id("settings-vault-status-pill")
                            .test_support()
                            .role(Role::Status)
                            .aria_label(status_label)
                            .items_center()
                            .gap(t.space.compact)
                            .px(t.space.small)
                            .py(t.space.hair)
                            .rounded(t.radius.pill)
                            .bg(pill_bg)
                            .text_color(pill_fg)
                            .sovra_text(TextRole::Caption, cx)
                            .when(vault.enabled, |pill| {
                                pill.child(
                                    Icon::new(IconName::CircleCheck)
                                        .size(t.layout.icon_small)
                                        .text_color(t.accent.green),
                                )
                            })
                            .child(status_label),
                    ),
            )
            .child(
                caption(summary_text, cx)
                    .id("settings-vault-summary")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(summary_text),
            )
            .when_some(self.prompt_notice.clone(), |card, prompt| {
                card.child(
                    caption(prompt.clone(), cx)
                        .id("settings-vault-prompt")
                        .test_support()
                        .role(Role::Note)
                        .aria_label(prompt),
                )
            })
            .when_some(vault.notice.clone(), |card, notice| {
                card.child(design::announced(
                    h_flex()
                        .id("settings-vault-notice")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(notice.clone())
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap(t.space.compact)
                        .child(
                            Icon::new(IconName::CircleCheck)
                                .small()
                                .text_color(t.accent.green),
                        )
                        .child(div().flex_1().min_w_0().child(caption(notice, cx))),
                ))
            })
            .when_some(error, |card, message| {
                card.child(design::announced(
                    caption(message.clone(), cx)
                        .id("settings-vault-error")
                        .test_support()
                        .role(Role::Alert)
                        .aria_label(message)
                        .text_color(cx.theme().danger),
                ))
            })
            .child(
                h_flex().child(
                    design::button(
                        "settings-vault-boundary-toggle",
                        "What's protected & what isn't",
                        cx,
                    )
                    .ghost()
                    .small()
                    .icon(if self.boundary_details_open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .toggled(self.boundary_details_open)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.boundary_details_open = !view.boundary_details_open;
                        cx.notify();
                    })),
                ),
            )
            .when(self.boundary_details_open, |card| {
                card.child(
                    v_flex()
                        .id("settings-vault-boundary-details")
                        .test_support()
                        .w_full()
                        .gap(t.space.small)
                        .p(t.space.small)
                        .sovra_surface(Surface::Matte, cx)
                        .child(
                            v_flex()
                                .w_full()
                                .gap(t.space.hair)
                                .child(
                                    div()
                                        .sovra_text(TextRole::Caption, cx)
                                        .child("What's protected"),
                                )
                                .children(protected.into_iter().map(|item| {
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .items_start()
                                        .gap(t.space.compact)
                                        .child(
                                            Icon::new(IconName::Check)
                                                .small()
                                                .text_color(t.accent.green),
                                        )
                                        .child(div().flex_1().min_w_0().child(caption(item, cx)))
                                })),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .gap(t.space.hair)
                                .child(
                                    div()
                                        .sovra_text(TextRole::Caption, cx)
                                        .child("What stays outside"),
                                )
                                .children(outside.into_iter().map(|item| {
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .items_start()
                                        .gap(t.space.compact)
                                        .child(
                                            Icon::new(IconName::Info)
                                                .small()
                                                .text_color(t.text_secondary),
                                        )
                                        .child(div().flex_1().min_w_0().child(caption(item, cx)))
                                })),
                        ),
                )
            })
            .map(|card| {
                if vault.enabled {
                    card.child(self.render_encryption_enabled_controls(busy, cx))
                } else if self.vault_panel == VaultPanel::Enable {
                    card.child(self.render_encryption_enable_form(busy, cx))
                } else {
                    card.child(
                        h_flex().pt(t.space.compact).child(
                            design::primary_button(
                                "settings-encrypt-open-btn",
                                "Turn on encryption",
                                cx,
                            )
                            .disabled(busy)
                            .on_click(cx.listener(
                                |view, _, window, cx| {
                                    view.open_vault_panel(VaultPanel::Enable, window, cx);
                                    cx.notify();
                                },
                            )),
                        ),
                    )
                }
            })
    }

    fn render_encryption_enable_form(
        &self,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let pass = self.enable_passphrase_input.read(cx).value().to_string();
        let strength = (!pass.is_empty()).then(|| password_strength(&pass));
        let keychain_ok = self.vault.keychain_available;

        v_flex()
            .id("settings-encrypt-enable-form")
            .test_support()
            .w_full()
            .gap(t.space.small)
            .pt(t.space.small)
            .border_t_1()
            .border_color(t.material_border)
            .child(caption("Encryption passphrase", cx))
            .child(
                Input::new(&self.enable_passphrase_input)
                    .id("settings-encrypt-passphrase-input")
                    .aria_label("Encryption passphrase")
                    .mask_toggle()
                    .disabled(busy)
                    .w_full(),
            )
            .when_some(strength, |form, strength| {
                form.child(
                    div()
                        .id("settings-encrypt-strength")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(strength.label())
                        .text_color(strength_color(strength, cx))
                        .sovra_text(TextRole::Caption, cx)
                        .child(strength.label()),
                )
            })
            .child(caption("Confirm encryption passphrase", cx))
            .child(
                Input::new(&self.enable_confirm_input)
                    .id("settings-encrypt-confirm-input")
                    .aria_label("Confirm encryption passphrase")
                    .mask_toggle()
                    .disabled(busy)
                    .w_full(),
            )
            .map(|form| {
                if keychain_ok {
                    form.child(caption("When Sovra opens", cx)).child(
                        h_flex()
                            .w_full()
                            .flex_wrap()
                            .gap(t.space.compact)
                            .child(
                                design::button("settings-enable-unlock-ask", "Ask every time", cx)
                                    .small()
                                    .selected(
                                        self.enable_unlock_mode
                                            == UnlockMode::PassphraseEveryLaunch,
                                    )
                                    .toggled(
                                        self.enable_unlock_mode
                                            == UnlockMode::PassphraseEveryLaunch,
                                    )
                                    .disabled(busy)
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.enable_unlock_mode = UnlockMode::PassphraseEveryLaunch;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                design::button(
                                    "settings-enable-unlock-keychain",
                                    "Unlock automatically on this computer",
                                    cx,
                                )
                                .small()
                                .selected(
                                    self.enable_unlock_mode == UnlockMode::OsKeychainAutoUnlock,
                                )
                                .toggled(
                                    self.enable_unlock_mode == UnlockMode::OsKeychainAutoUnlock,
                                )
                                .disabled(busy)
                                .on_click(cx.listener(
                                    |view, _, _, cx| {
                                        view.enable_unlock_mode = UnlockMode::OsKeychainAutoUnlock;
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                } else {
                    let note = "Sovra will ask for your passphrase when it opens.";
                    form.child(
                        caption(note, cx)
                            .id("settings-enable-unlock-note")
                            .test_support()
                            .role(Role::Note)
                            .aria_label(note),
                    )
                }
            })
            .child(caption("Auto-lock after inactivity", cx))
            .child(
                h_flex().w_full().flex_wrap().gap(t.space.compact).children(
                    AutoLockDuration::ALL
                        .into_iter()
                        .enumerate()
                        .map(|(idx, duration)| {
                            design::button(("settings-enable-autolock", idx), duration.label(), cx)
                                .small()
                                .selected(self.enable_auto_lock == duration)
                                .toggled(self.enable_auto_lock == duration)
                                .disabled(busy)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.enable_auto_lock = duration;
                                    cx.notify();
                                }))
                        }),
                ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button(
                            "settings-encrypt-enable-btn",
                            if busy {
                                "Encrypting…"
                            } else {
                                "Turn on encryption"
                            },
                            cx,
                        )
                        .disabled(busy)
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.submit_enable_encryption(window, cx);
                        })),
                    )
                    .child(
                        design::button("settings-encrypt-cancel-btn", "Cancel", cx)
                            .ghost()
                            .disabled(busy)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.close_panels(window, cx);
                                cx.notify();
                            })),
                    ),
            )
    }

    fn render_encryption_enabled_controls(
        &self,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let vault = &self.vault;
        let show_unlock_switch =
            vault.keychain_available || vault.unlock_mode == UnlockMode::OsKeychainAutoUnlock;
        let unlock_summary = match vault.unlock_mode {
            UnlockMode::PassphraseEveryLaunch => "Asks for your passphrase when Sovra opens",
            UnlockMode::OsKeychainAutoUnlock => "Unlocks automatically on this computer",
        };
        let auto_lock_summary = match vault.auto_lock {
            AutoLockDuration::Off => "Auto-lock is off".to_owned(),
            other => format!("Auto-locks after {}", other.label()),
        };
        let status_line = format!("{unlock_summary} · {auto_lock_summary}");
        let unlock_switch_prompt = match vault.unlock_mode {
            UnlockMode::PassphraseEveryLaunch => {
                "Enter your current passphrase to unlock Sovra automatically on this computer."
            }
            UnlockMode::OsKeychainAutoUnlock => {
                "Enter your current passphrase to ask for your passphrase every time Sovra opens."
            }
        };
        let new_pass = self.change_new_pass_input.read(cx).value().to_string();
        let new_strength = (!new_pass.is_empty()).then(|| password_strength(&new_pass));

        v_flex()
            .w_full()
            .gap(t.space.small)
            .pt(t.space.small)
            .border_t_1()
            .border_color(t.material_border)
            .child(
                caption(status_line.clone(), cx)
                    .id("settings-vault-unlock-mode-status")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(status_line),
            )
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button("settings-vault-lock-btn", "Lock Sovra", cx)
                            .icon(IconName::Lock)
                            .small()
                            .disabled(busy)
                            .on_click(cx.listener(|view, _, _, cx| {
                                if let Some(shell) =
                                    view.shell.as_ref().and_then(WeakEntity::upgrade)
                                {
                                    shell.update(cx, Shell::lock_vault);
                                }
                            })),
                    )
                    .child(
                        design::button(
                            "settings-vault-change-pass-toggle",
                            "Change passphrase",
                            cx,
                        )
                        .small()
                        .selected(self.vault_panel == VaultPanel::ChangePassphrase)
                        .toggled(self.vault_panel == VaultPanel::ChangePassphrase)
                        .disabled(busy)
                        .on_click(cx.listener(|view, _, window, cx| {
                            if view.vault_panel == VaultPanel::ChangePassphrase {
                                view.close_panels(window, cx);
                            } else {
                                view.open_vault_panel(VaultPanel::ChangePassphrase, window, cx);
                            }
                            cx.notify();
                        })),
                    ),
            )
            .child(
                v_flex()
                    .id("settings-vault-autolock")
                    .test_support()
                    .w_full()
                    .gap(t.space.compact)
                    .child(caption("Auto-lock after inactivity", cx))
                    .child(
                        h_flex().w_full().flex_wrap().gap(t.space.compact).children(
                            AutoLockDuration::ALL
                                .into_iter()
                                .enumerate()
                                .map(|(idx, duration)| {
                                    design::button(
                                        ("settings-vault-autolock-btn", idx),
                                        duration.label(),
                                        cx,
                                    )
                                    .small()
                                    .selected(vault.auto_lock == duration)
                                    .toggled(vault.auto_lock == duration)
                                    .disabled(busy)
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.send_vault(
                                            VaultCommand::SetAutoLock {
                                                auto_lock: duration,
                                            },
                                            cx,
                                        );
                                    }))
                                }),
                        ),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(t.space.compact)
                    .when(show_unlock_switch, |row| {
                        row.child(
                            design::button(
                                "settings-vault-unlock-mode-toggle",
                                "Switch unlock method",
                                cx,
                            )
                            .ghost()
                            .small()
                            .selected(self.vault_panel == VaultPanel::UnlockMode)
                            .toggled(self.vault_panel == VaultPanel::UnlockMode)
                            .disabled(busy)
                            .on_click(cx.listener(|view, _, window, cx| {
                                if view.vault_panel == VaultPanel::UnlockMode {
                                    view.close_panels(window, cx);
                                } else {
                                    view.open_vault_panel(VaultPanel::UnlockMode, window, cx);
                                }
                                cx.notify();
                            })),
                        )
                    })
                    .child(
                        design::button("settings-vault-regen-key-toggle", "New recovery key", cx)
                            .ghost()
                            .small()
                            .selected(self.vault_panel == VaultPanel::RegenKey)
                            .toggled(self.vault_panel == VaultPanel::RegenKey)
                            .disabled(busy)
                            .on_click(cx.listener(|view, _, window, cx| {
                                if view.vault_panel == VaultPanel::RegenKey {
                                    view.close_panels(window, cx);
                                } else {
                                    view.open_vault_panel(VaultPanel::RegenKey, window, cx);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        design::button(
                            "settings-vault-disable-toggle",
                            "Turn off encryption…",
                            cx,
                        )
                        .ghost()
                        .small()
                        .selected(self.vault_panel == VaultPanel::Disable)
                        .toggled(self.vault_panel == VaultPanel::Disable)
                        .disabled(busy)
                        .on_click(cx.listener(|view, _, window, cx| {
                            if view.vault_panel == VaultPanel::Disable {
                                view.close_panels(window, cx);
                            } else {
                                view.open_vault_panel(VaultPanel::Disable, window, cx);
                            }
                            cx.notify();
                        })),
                    ),
            )
            .map(|col| match self.vault_panel {
                VaultPanel::None | VaultPanel::Enable => col,
                VaultPanel::ChangePassphrase => col.child(
                    v_flex()
                        .id("settings-vault-change-pass-panel")
                        .test_support()
                        .w_full()
                        .gap(t.space.compact)
                        .p(t.space.small)
                        .sovra_surface(Surface::Matte, cx)
                        .child(caption("Current passphrase", cx))
                        .child(
                            Input::new(&self.change_current_pass_input)
                                .id("settings-vault-current-pass")
                                .aria_label("Current passphrase")
                                .mask_toggle()
                                .disabled(busy)
                                .w_full(),
                        )
                        .child(caption("New passphrase", cx))
                        .child(
                            Input::new(&self.change_new_pass_input)
                                .id("settings-vault-new-pass")
                                .aria_label("New passphrase")
                                .mask_toggle()
                                .disabled(busy)
                                .w_full(),
                        )
                        .when_some(new_strength, |form, strength| {
                            form.child(
                                div()
                                    .id("settings-vault-change-strength")
                                    .test_support()
                                    .role(Role::Status)
                                    .aria_label(strength.label())
                                    .text_color(strength_color(strength, cx))
                                    .sovra_text(TextRole::Caption, cx)
                                    .child(strength.label()),
                            )
                        })
                        .child(caption("Confirm new passphrase", cx))
                        .child(
                            Input::new(&self.change_confirm_pass_input)
                                .id("settings-vault-confirm-pass")
                                .aria_label("Confirm new passphrase")
                                .mask_toggle()
                                .disabled(busy)
                                .w_full(),
                        )
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap(t.space.small)
                                .child(
                                    design::primary_button(
                                        "settings-vault-change-pass-submit",
                                        "Update passphrase",
                                        cx,
                                    )
                                    .small()
                                    .disabled(busy)
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.submit_change_passphrase(window, cx);
                                    })),
                                )
                                .child(
                                    design::button(
                                        "settings-vault-change-pass-cancel",
                                        "Cancel",
                                        cx,
                                    )
                                    .ghost()
                                    .small()
                                    .disabled(busy)
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.close_panels(window, cx);
                                        cx.notify();
                                    })),
                                ),
                        ),
                ),
                VaultPanel::UnlockMode => col.child(
                    v_flex()
                        .id("settings-vault-unlock-mode-panel")
                        .test_support()
                        .w_full()
                        .gap(t.space.compact)
                        .p(t.space.small)
                        .sovra_surface(Surface::Matte, cx)
                        .child(caption(unlock_switch_prompt, cx))
                        .child(
                            Input::new(&self.unlock_mode_pass_input)
                                .id("settings-vault-unlock-passphrase")
                                .aria_label("Current encryption passphrase")
                                .mask_toggle()
                                .disabled(busy)
                                .w_full(),
                        )
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap(t.space.small)
                                .child(
                                    design::primary_button(
                                        "settings-vault-unlock-confirm-btn",
                                        "Save unlock method",
                                        cx,
                                    )
                                    .small()
                                    .disabled(busy)
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.submit_unlock_mode_switch(window, cx);
                                    })),
                                )
                                .child(
                                    design::button("settings-vault-unlock-cancel", "Cancel", cx)
                                        .ghost()
                                        .small()
                                        .disabled(busy)
                                        .on_click(cx.listener(|view, _, window, cx| {
                                            view.close_panels(window, cx);
                                            cx.notify();
                                        })),
                                ),
                        ),
                ),
                VaultPanel::RegenKey => col.child(
                    v_flex()
                        .id("settings-vault-regen-key-panel")
                        .test_support()
                        .w_full()
                        .gap(t.space.compact)
                        .p(t.space.small)
                        .sovra_surface(Surface::Matte, cx)
                        .child(caption(
                            "Your previous recovery key will stop working as soon as a new one is created.",
                            cx,
                        ))
                        .child(
                            Input::new(&self.regen_pass_input)
                                .id("settings-vault-regen-pass")
                                .aria_label("Current encryption passphrase")
                                .mask_toggle()
                                .disabled(busy)
                                .w_full(),
                        )
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap(t.space.small)
                                .child(
                                    design::primary_button(
                                        "settings-vault-regen-submit",
                                        "Create new recovery key",
                                        cx,
                                    )
                                    .small()
                                    .disabled(busy)
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.submit_regenerate_recovery(window, cx);
                                    })),
                                )
                                .child(
                                    design::button("settings-vault-regen-cancel", "Cancel", cx)
                                        .ghost()
                                        .small()
                                        .disabled(busy)
                                        .on_click(cx.listener(|view, _, window, cx| {
                                            view.close_panels(window, cx);
                                            cx.notify();
                                        })),
                                ),
                        ),
                ),
                VaultPanel::Disable => col.child(
                    v_flex()
                        .id("settings-vault-disable-panel")
                        .test_support()
                        .w_full()
                        .gap(t.space.compact)
                        .p(t.space.small)
                        .sovra_surface(Surface::Matte, cx)
                        .child(caption(
                            "Removes encryption from your saved Sovra data on this computer and deletes your recovery key.",
                            cx,
                        ))
                        .child(
                            Input::new(&self.disable_pass_input)
                                .id("settings-vault-disable-pass")
                                .aria_label("Current encryption passphrase")
                                .mask_toggle()
                                .disabled(busy)
                                .w_full(),
                        )
                        .child(
                            Checkbox::new("settings-vault-disable-confirm")
                                .cursor_pointer()
                                .label("I understand my local data will no longer be encrypted")
                                .checked(self.disable_confirmed)
                                .on_click(cx.listener(|view, checked: &bool, _, cx| {
                                    view.disable_confirmed = *checked;
                                    cx.notify();
                                })),
                        )
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap(t.space.small)
                                .child(
                                    design::button(
                                        "settings-vault-disable-submit",
                                        "Turn off encryption",
                                        cx,
                                    )
                                    .danger()
                                    .small()
                                    .disabled(busy || !self.disable_confirmed)
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.submit_disable_encryption(window, cx);
                                    })),
                                )
                                .child(
                                    design::button("settings-vault-disable-cancel", "Cancel", cx)
                                        .ghost()
                                        .small()
                                        .disabled(busy)
                                        .on_click(cx.listener(|view, _, window, cx| {
                                            view.close_panels(window, cx);
                                            cx.notify();
                                        })),
                                ),
                        ),
                ),
            })
    }
}

impl Render for SecuritySettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_wipe_secrets {
            self.wipe_secrets(window, cx);
        }
        if !self.vault.enabled
            && self.prompt_notice.is_some()
            && self.last_auto_opened_prompt != self.prompt_notice
        {
            self.last_auto_opened_prompt.clone_from(&self.prompt_notice);
            self.open_vault_panel(VaultPanel::Enable, window, cx);
        } else if self.prompt_notice.is_none() {
            self.last_auto_opened_prompt = None;
        }
        settings_section(
            "settings-account-security",
            "Account & security",
            "Manage your Sovra account, sign out, or lock your local data on this computer.",
            cx,
        )
        .child(self.render_account_card(cx))
        .child(self.render_encryption_card(cx))
    }
}
