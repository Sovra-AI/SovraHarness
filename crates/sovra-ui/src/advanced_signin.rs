//! Provider-specific sign-in setup available before entering the workspace.

use crate::{RuntimeClient, design};
use gpui_kit::component::{
    Disableable as _, Selectable as _, h_flex,
    input::{Input, InputState},
    v_flex,
};
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};
use sovra_core::advanced_signin::{MicrosoftCloud, SignInProgress, SignInProvider, SignInSetup};
use sovra_core::{AuthCommand, AuthEvent, Command};

#[derive(Clone, Copy, PartialEq, Eq)]
enum SignInStage {
    Idle,
    Working,
    Verification,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GoogleClientChoice {
    Configured,
    Custom,
}

pub(crate) struct AdvancedSignIn {
    provider: SignInProvider,
    profile_name: String,
    opened: bool,
    google_client: Option<GoogleClientChoice>,
    pending_setup: Option<SignInSetup>,
    provider_drafts: Vec<(SignInSetup, String)>,
    cloud: MicrosoftCloud,
    address: Entity<InputState>,
    client: Entity<InputState>,
    tenant: Entity<InputState>,
    email: Entity<InputState>,
    password: Entity<InputState>,
    code: Entity<InputState>,
    stage: SignInStage,
    confirm_forget: Option<SignInSetup>,
    wipe_credentials: bool,
    message: String,
}

impl AdvancedSignIn {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            provider: SignInProvider::SupabaseProject,
            profile_name: "work".into(),
            opened: false,
            google_client: None,
            pending_setup: None,
            provider_drafts: Vec::new(),
            cloud: MicrosoftCloud::default(),
            address: cx.new(|cx| {
                InputState::new(window, cx).placeholder("https://your-project.supabase.co")
            }),
            client: cx.new(|cx| InputState::new(window, cx).placeholder("sb_publishable_…")),
            tenant: cx.new(|cx| InputState::new(window, cx).placeholder("Directory (tenant) ID")),
            email: cx.new(|cx| InputState::new(window, cx).placeholder("you@example.com")),
            password: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Your project account password")
                    .masked(true)
            }),
            code: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Six-digit verification code")
                    .masked(true)
            }),
            stage: SignInStage::Idle,
            confirm_forget: None,
            wipe_credentials: false,
            message: SignInProvider::SupabaseProject.setup_hint().into(),
        }
    }

    pub(crate) fn opened(&mut self) {
        self.opened = true;
    }

    pub(crate) fn observed(
        &mut self,
        event: &AuthEvent,
        form_visible: bool,
        cx: &mut Context<Self>,
    ) {
        if matches!(
            event,
            AuthEvent::Failed { .. }
                | AuthEvent::SignedOut
                | AuthEvent::SignedIn { .. }
                | AuthEvent::AdvancedSignedOut { .. }
        ) {
            self.wipe_credentials = true;
        }
        match event {
            AuthEvent::Loaded { google_ready, .. } => {
                if *google_ready {
                    self.google_client
                        .get_or_insert(GoogleClientChoice::Configured);
                } else {
                    self.google_client = None;
                }
            }
            AuthEvent::GoogleSignInStarted { .. } if self.using_configured_google() => {
                self.message = "Finish signing in in your browser, then return to Sovra.".into();
            }
            AuthEvent::GoogleSignInCancelled if self.using_configured_google() => {
                self.stage = SignInStage::Idle;
                self.message = "Google sign-in was cancelled. You can try again.".into();
            }
            AuthEvent::AdvancedSetup(Some(setup)) if !self.opened => {
                self.pending_setup = Some(setup.clone());
                self.message = "Your connection details are ready. Choose Use saved sign-in to check your account, or choose Connect and sign in.".into();
            }
            AuthEvent::AdvancedSignedOut { message }
            | AuthEvent::AdvancedRecoverySent { message } => {
                self.stage = SignInStage::Idle;
                self.message.clone_from(message);
            }
            AuthEvent::AdvancedSignInProgress(progress) => {
                self.stage = if matches!(progress, SignInProgress::VerificationRequired) {
                    SignInStage::Verification
                } else {
                    SignInStage::Working
                };
                self.message = match progress {
                    SignInProgress::Checking => "Checking your connection…",
                    SignInProgress::VerificationRequired => "Enter the six-digit code from your authenticator app to finish signing in.",
                    SignInProgress::Browser { .. } => "Finish signing in in your browser. This screen will update when your account is verified.",
                }.into();
            }
            AuthEvent::Failed { message, .. }
                if form_visible || self.stage != SignInStage::Idle =>
            {
                self.stage = SignInStage::Idle;
                self.message.clone_from(message);
            }
            AuthEvent::SignedOut => {
                self.stage = SignInStage::Idle;
                self.message = "Sign-in stopped. Your connection details are still here.".into();
            }
            AuthEvent::SignedIn { .. } => self.stage = SignInStage::Idle,
            AuthEvent::AdvancedSetup(_)
            | AuthEvent::Server(_)
            | AuthEvent::LocalProfiles(_)
            | AuthEvent::Submitting
            | AuthEvent::AccountUpdated { .. }
            | AuthEvent::GoogleSignInStarted { .. }
            | AuthEvent::GoogleSignInCancelled
            | AuthEvent::Failed { .. } => {}
        }
        cx.notify();
    }

    fn update_hints(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (address, client, tenant) = match self.provider {
            SignInProvider::Firebase => (
                "your-project-id",
                "Web API Key from Firebase Project settings",
                "Optional Identity Platform tenant ID",
            ),
            SignInProvider::SupabaseProject => {
                ("https://your-project.supabase.co", "sb_publishable_…", "")
            }
            SignInProvider::Supabase => (
                "https://your-project.supabase.co",
                "Public client ID from OAuth Apps",
                "",
            ),
            SignInProvider::Google => (
                "",
                "Desktop app client ID ending in .apps.googleusercontent.com",
                "",
            ),
            SignInProvider::Entra => ("", "Application (client) ID", "Directory (tenant) ID"),
            SignInProvider::Oidc => (
                "https://sign-in.your-organisation.example",
                "Public client ID supplied by your organisation",
                "",
            ),
        };
        self.address
            .update(cx, |input, cx| input.set_placeholder(address, window, cx));
        self.client
            .update(cx, |input, cx| input.set_placeholder(client, window, cx));
        self.tenant
            .update(cx, |input, cx| input.set_placeholder(tenant, window, cx));
    }

    fn apply_setup(&mut self, setup: SignInSetup, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(choice) = &mut self.google_client {
            *choice = if setup.provider == SignInProvider::Google && !setup.client_id.is_empty() {
                GoogleClientChoice::Custom
            } else {
                GoogleClientChoice::Configured
            };
        }
        self.provider = setup.provider;
        self.cloud = setup.cloud;
        self.profile_name = setup.name;
        for (field, value) in [
            (&self.address, setup.address),
            (&self.client, setup.client_id),
            (&self.tenant, setup.tenant),
        ] {
            field.update(cx, |input, cx| input.set_value(value, window, cx));
        }
        self.update_hints(window, cx);
    }

    fn select_provider(
        &mut self,
        provider: SignInProvider,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.provider == provider {
            return;
        }
        self.provider_drafts.push((
            self.connection_setup(cx),
            self.email.read(cx).value().to_string(),
        ));
        let (setup, email) = if let Some(index) = self
            .provider_drafts
            .iter()
            .position(|(setup, _)| setup.provider == provider)
        {
            self.provider_drafts.swap_remove(index)
        } else {
            (
                SignInSetup {
                    provider,
                    ..Default::default()
                },
                String::new(),
            )
        };
        self.apply_setup(setup, window, cx);
        self.email
            .update(cx, |input, cx| input.set_value(email, window, cx));
        for field in [&self.password, &self.code] {
            field.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.confirm_forget = None;
        self.message = if self.using_configured_google() {
            String::new()
        } else {
            provider.setup_hint().into()
        };
        cx.notify();
    }

    fn using_configured_google(&self) -> bool {
        self.provider == SignInProvider::Google
            && self.google_client == Some(GoogleClientChoice::Configured)
    }

    fn connection_setup(&self, cx: &Context<Self>) -> SignInSetup {
        SignInSetup {
            name: self.profile_name.clone(),
            provider: self.provider,
            cloud: self.cloud,
            address: self.address.read(cx).value().to_string(),
            client_id: self.client.read(cx).value().to_string(),
            tenant: self.tenant.read(cx).value().to_string(),
        }
    }

    fn forget(&mut self, cx: &mut Context<Self>) {
        if self.stage != SignInStage::Idle {
            return;
        }
        let setup = self.connection_setup(cx);
        if self.confirm_forget.as_ref() != Some(&setup) {
            self.confirm_forget = None;
            self.message =
                "Connection details changed. Review them, then choose Remove saved sign-in again."
                    .into();
            cx.notify();
            return;
        }
        if let Err(message) = setup.validate() {
            self.message = message.into();
        } else if cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Auth(AuthCommand::ForgetAdvancedSignIn(setup)))
            .is_err()
        {
            self.message = "The saved sign-in could not be removed. Try again.".into();
        } else {
            self.confirm_forget = None;
            self.stage = SignInStage::Working;
            self.message = "Removing this connection's saved sign-in…".into();
        }
        cx.notify();
    }

    fn recover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.stage != SignInStage::Idle {
            return;
        }
        let setup = self.connection_setup(cx);
        if let Err(message) = setup.validate() {
            self.message = message.into();
        } else if cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Auth(AuthCommand::RecoverAdvancedSignIn {
                setup,
                email: self.email.read(cx).value().to_string(),
            }))
            .is_err()
        {
            self.message = "The reset request could not start. Try again.".into();
        } else {
            self.password
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.stage = SignInStage::Working;
            self.message = "Requesting a password reset email from your service…".into();
        }
        cx.notify();
    }

    fn submit(&mut self, restore: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.stage != SignInStage::Idle {
            return;
        }
        let setup = self.connection_setup(cx);
        if let Err(message) = setup.validate() {
            self.message = message.into();
        } else if cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Auth(if restore {
                AuthCommand::RestoreAdvancedSignIn(setup)
            } else if self.provider.is_project() {
                AuthCommand::StartProjectSignIn {
                    setup,
                    credentials: sovra_core::advanced_signin::SignInCredentials {
                        email: self.email.read(cx).value().to_string(),
                        password: self.password.read(cx).value().to_string(),
                    },
                }
            } else {
                AuthCommand::StartAdvancedSignIn(setup)
            }))
            .is_err()
        {
            self.message = "Sovra could not start sign-in. Please restart and try again.".into();
        } else {
            self.stage = SignInStage::Working;
            self.password
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.message = "Checking your connection…".into();
        }
        cx.notify();
    }

    fn verify_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let code = self.code.read(cx).value().to_string();
        if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
            self.message = "Enter the six-digit code from your authenticator app.".into();
        } else if cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Auth(AuthCommand::VerifyAdvancedSignIn { code }))
            .is_err()
        {
            self.message = "Verification could not start. Cancel and try again.".into();
        } else {
            self.code
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.stage = SignInStage::Working;
            self.message = "Checking your verification code…".into();
        }
        cx.notify();
    }
}

impl Render for AdvancedSignIn {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.wipe_credentials {
            self.password
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.code
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.wipe_credentials = false;
        }
        if let Some(setup) = self.pending_setup.take() {
            self.apply_setup(setup, window, cx);
        }
        let t = design::tokens(cx);
        let mut choices = h_flex().w_full().flex_wrap().gap(t.space.small);
        for provider in SignInProvider::ALL {
            let id = match provider {
                SignInProvider::Supabase => "advanced-provider-supabase-oauth",
                SignInProvider::SupabaseProject => "advanced-provider-supabase-project",
                SignInProvider::Firebase => "advanced-provider-firebase",
                SignInProvider::Google => "advanced-provider-google",
                SignInProvider::Entra => "advanced-provider-entra",
                SignInProvider::Oidc => "advanced-provider-oidc",
            };
            choices = choices.child(
                design::button(id, provider.label(), cx)
                    .selected(self.provider == provider)
                    .disabled(self.stage != SignInStage::Idle)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_provider(provider, window, cx);
                    })),
            );
        }
        let mut form = v_flex()
            .id("advanced-sign-in-form")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .max_w(t.layout.reading_width)
            .gap(t.space.medium)
            .child(design::page_header(
                "Advanced sign-in",
                "Connect to the service that manages your account.",
                cx,
            ))
            .child(choices);
        if self.using_configured_google() {
            form = form.child(design::paragraph(
                "Sign in with your Google account in your browser.",
            ));
            if !self.message.is_empty() {
                form = form.child(
                    design::paragraph(self.message.clone())
                        .id("advanced-sign-in-status")
                        .role(Role::Status)
                        .aria_label(self.message.clone())
                        .test_support(),
                );
            }
            if self.stage == SignInStage::Idle {
                return form
                    .child(
                        design::primary_button(
                            "advanced-google-connect",
                            "Continue with Google",
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if cx
                                .global::<RuntimeClient>()
                                .0
                                .send(Command::Auth(AuthCommand::StartGoogleSignIn))
                                .is_ok()
                            {
                                this.stage = SignInStage::Working;
                                this.message = "Opening Google in your browser…".into();
                            } else {
                                this.message =
                                    "Google sign-in could not start. Restart Sovra and try again."
                                        .into();
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        design::button(
                            "advanced-google-custom",
                            "Use my own Google Cloud client",
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.google_client = Some(GoogleClientChoice::Custom);
                            this.message.clear();
                            cx.notify();
                        })),
                    );
            }
            return form.child(
                design::button("advanced-google-cancel", "Cancel sign-in", cx).on_click(
                    cx.listener(|this, _, _, cx| {
                        if cx
                            .global::<RuntimeClient>()
                            .0
                            .send(Command::Auth(AuthCommand::CancelGoogleSignIn))
                            .is_err()
                        {
                            this.stage = SignInStage::Idle;
                            this.message =
                                "Sovra lost its connection. Restart Sovra and try again.".into();
                            cx.notify();
                        }
                    }),
                ),
            );
        }
        if self.provider == SignInProvider::Google && self.google_client.is_some() {
            form = form.child(
                design::button("advanced-google-default", "Use Sovra’s Google sign-in", cx)
                    .disabled(self.stage != SignInStage::Idle)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.google_client = Some(GoogleClientChoice::Configured);
                        this.message.clear();
                        cx.notify();
                    })),
            );
        }
        form = form.child(design::paragraph(self.provider.setup_hint()));
        if self.provider.needs_address() {
            let label = if self.provider == SignInProvider::Firebase {
                "Project ID"
            } else if matches!(
                self.provider,
                SignInProvider::Supabase | SignInProvider::SupabaseProject
            ) {
                "Project URL"
            } else {
                "Sign-in server address"
            };
            form = form.child(design::paragraph(label)).child(
                Input::new(&self.address)
                    .id("advanced-address")
                    .aria_label(label)
                    .disabled(self.stage != SignInStage::Idle)
                    .w_full(),
            );
        }
        let client_label = match self.provider {
            SignInProvider::Firebase => "Web API Key",
            SignInProvider::SupabaseProject => "Publishable key (or legacy anon key)",
            SignInProvider::Supabase
            | SignInProvider::Google
            | SignInProvider::Entra
            | SignInProvider::Oidc => "Application (public client) ID",
        };
        form = form.child(design::paragraph(client_label)).child(
            Input::new(&self.client)
                .id("advanced-client-id")
                .aria_label(client_label)
                .disabled(self.stage != SignInStage::Idle)
                .w_full(),
        );
        if matches!(
            self.provider,
            SignInProvider::Entra | SignInProvider::Firebase
        ) {
            let tenant_label = if self.provider == SignInProvider::Firebase {
                "Tenant ID (optional)"
            } else {
                "Directory (tenant) ID"
            };
            form = form.child(design::paragraph(tenant_label)).child(
                Input::new(&self.tenant)
                    .id("advanced-tenant-id")
                    .aria_label(tenant_label)
                    .disabled(self.stage != SignInStage::Idle)
                    .w_full(),
            );
            let mut clouds = h_flex().flex_wrap().gap(t.space.small);
            for (index, cloud) in MicrosoftCloud::ALL.into_iter().enumerate() {
                clouds = clouds.child(
                    design::button(("advanced-cloud", index), cloud.label(), cx)
                        .selected(self.cloud == cloud)
                        .disabled(self.stage != SignInStage::Idle)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.cloud = cloud;
                            cx.notify();
                        })),
                );
            }
            if self.provider == SignInProvider::Entra {
                form = form.child(clouds);
            }
        }
        if self.provider.is_project() {
            form = form.child(design::paragraph("Account email"))
                .child(Input::new(&self.email).id("advanced-email").aria_label("Project account email").disabled(self.stage != SignInStage::Idle).w_full())
                .child(design::paragraph("Account password"))
                .child(Input::new(&self.password).id("advanced-password").aria_label("Project account password").mask_toggle().disabled(self.stage != SignInStage::Idle).w_full())
                .child(design::paragraph("Your password is sent only to this project's sign-in service. Use an existing account. Administrator keys and service-account files do not belong here."));
        } else {
            form = form.child(design::paragraph("Use a public desktop app registration. Your password stays on that service's sign-in page."));
        }
        form = form.child(
            design::paragraph(self.message.clone())
                .id("advanced-sign-in-status")
                .role(Role::Status)
                .aria_label(self.message.clone())
                .test_support(),
        );
        if self.provider.is_project() {
            form = form.child(
                design::button("advanced-recover", "Send password reset email", cx)
                    .disabled(self.stage != SignInStage::Idle)
                    .on_click(cx.listener(|this, _, window, cx| this.recover(window, cx))),
            );
        }
        if self.stage == SignInStage::Verification {
            form = form
                .child(design::paragraph("Verification code"))
                .child(
                    Input::new(&self.code)
                        .id("advanced-verification-code")
                        .aria_label("Authenticator verification code")
                        .w_full(),
                )
                .child(
                    design::primary_button("advanced-verify", "Verify and sign in", cx)
                        .on_click(cx.listener(|this, _, window, cx| this.verify_code(window, cx))),
                );
        }
        form = form.child(
            design::primary_button("advanced-connect", "Connect and sign in", cx)
                .disabled(self.stage != SignInStage::Idle)
                .on_click(cx.listener(|this, _, window, cx| this.submit(false, window, cx))),
        );
        form = form.child(
            design::button("advanced-use-saved", "Use saved sign-in", cx)
                .disabled(self.stage != SignInStage::Idle)
                .on_click(cx.listener(|this, _, window, cx| this.submit(true, window, cx))),
        );
        if self.confirm_forget.is_some() {
            form = form.child(design::paragraph("Remove this connection's saved sign-in from this computer? You will need to sign in again. Your files are kept."))
                .child(design::button("advanced-forget-confirm", "Remove sign-in", cx).disabled(self.stage != SignInStage::Idle)
                    .on_click(cx.listener(|this, _, _, cx| this.forget(cx))))
                .child(design::button("advanced-forget-cancel", "Keep sign-in", cx).disabled(self.stage != SignInStage::Idle)
                    .on_click(cx.listener(|this, _, _, cx| { this.confirm_forget = None; cx.notify(); })));
        } else {
            form = form.child(
                design::button("advanced-forget", "Remove saved sign-in…", cx)
                    .disabled(self.stage != SignInStage::Idle)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.confirm_forget = Some(this.connection_setup(cx));
                        cx.notify();
                    })),
            );
        }
        if self.stage != SignInStage::Idle {
            form = form.child(
                design::button("advanced-cancel", "Cancel sign-in", cx).on_click(cx.listener(
                    |_, _, _, cx| {
                        let _ = cx
                            .global::<RuntimeClient>()
                            .0
                            .send(Command::Auth(AuthCommand::CancelAdvancedSignIn));
                    },
                )),
            );
        }
        form
    }
}
