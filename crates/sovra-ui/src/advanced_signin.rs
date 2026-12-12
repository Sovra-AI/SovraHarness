//! Provider-specific sign-in setup available before entering the workspace.

use crate::{RuntimeClient, design};
use gpui_kit::component::{
    Disableable as _, Selectable as _, h_flex,
    input::{Input, InputState},
    v_flex,
};
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, TestSupportExt as _, Window,
};
use sovra_core::advanced_signin::{MicrosoftCloud, SignInProgress, SignInProvider, SignInSetup};
use sovra_core::{AuthCommand, AuthEvent, Command};

pub(crate) struct AdvancedSignIn {
    provider: SignInProvider,
    profile_name: String,
    opened: bool,
    pending_setup: Option<SignInSetup>,
    cloud: MicrosoftCloud,
    address: Entity<InputState>,
    client: Entity<InputState>,
    tenant: Entity<InputState>,
    busy: bool,
    message: String,
}

impl AdvancedSignIn {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            provider: SignInProvider::default(),
            profile_name: "work".into(),
            opened: false,
            pending_setup: None,
            cloud: MicrosoftCloud::default(),
            address: cx.new(|cx| InputState::new(window, cx).placeholder("https://your-project.supabase.co")),
            client: cx.new(|cx| InputState::new(window, cx).placeholder("Public client ID from your app registration")),
            tenant: cx.new(|cx| InputState::new(window, cx).placeholder("Directory (tenant) ID")),
            busy: false,
            message: "Choose where your account is managed. Your password stays on that service's sign-in page.".into(),
        }
    }

    pub(crate) fn opened(&mut self) {
        self.opened = true;
    }

    pub(crate) fn observed(&mut self, event: &AuthEvent, cx: &mut Context<Self>) {
        match event {
            AuthEvent::AdvancedSetup(Some(setup)) if !self.opened => {
                self.pending_setup = Some(setup.clone());
                self.message = "Your connection details are ready. Choose Use saved sign-in to check your account, or sign in again in your browser.".into();
            }
            AuthEvent::AdvancedSignedOut { message } => {
                self.busy = false;
                self.message.clone_from(message);
            }
            AuthEvent::AdvancedSignInProgress(progress) => {
                self.busy = true;
                self.message = match progress {
                    SignInProgress::Checking => "Checking your connection…",
                    SignInProgress::Browser { .. } => "Finish signing in in your browser. This screen will update when your account is verified.",
                }.into();
            }
            AuthEvent::Failed { message, .. } if self.busy => {
                self.busy = false;
                self.message.clone_from(message);
            }
            AuthEvent::SignedOut => {
                self.busy = false;
                self.message = "Sign-in stopped. Your connection details are still here.".into();
            }
            AuthEvent::SignedIn { .. } => self.busy = false,
            AuthEvent::AdvancedSetup(_)
            | AuthEvent::Server(_)
            | AuthEvent::LocalProfiles(_)
            | AuthEvent::Loaded { .. }
            | AuthEvent::Submitting
            | AuthEvent::GoogleSignInStarted { .. }
            | AuthEvent::GoogleSignInCancelled
            | AuthEvent::Failed { .. } => {}
        }
        cx.notify();
    }

    fn submit(&mut self, restore: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let setup = SignInSetup {
            name: self.profile_name.clone(),
            provider: self.provider,
            cloud: self.cloud,
            address: self.address.read(cx).value().to_string(),
            client_id: self.client.read(cx).value().to_string(),
            tenant: self.tenant.read(cx).value().to_string(),
        };
        if let Err(message) = setup.validate() {
            self.message = message.into();
        } else if cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Auth(if restore {
                AuthCommand::RestoreAdvancedSignIn(setup)
            } else {
                AuthCommand::StartAdvancedSignIn(setup)
            }))
            .is_err()
        {
            self.message = "Sovra could not start sign-in. Please restart and try again.".into();
        } else {
            self.busy = true;
            self.message = "Checking your connection…".into();
        }
        cx.notify();
    }
}

impl Render for AdvancedSignIn {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(setup) = self.pending_setup.take() {
            self.provider = setup.provider;
            self.cloud = setup.cloud;
            self.profile_name.clone_from(&setup.name);
            self.address.update(cx, |input, cx| {
                input.set_value(setup.address.clone(), window, cx)
            });
            self.client.update(cx, |input, cx| {
                input.set_value(setup.client_id.clone(), window, cx)
            });
            self.tenant.update(cx, |input, cx| {
                input.set_value(setup.tenant.clone(), window, cx)
            });
        }
        let t = design::tokens(cx);
        let mut choices = h_flex().w_full().flex_wrap().gap(t.space.small);
        for (index, provider) in SignInProvider::ALL.into_iter().enumerate() {
            choices = choices.child(
                design::button(("advanced-provider", index), provider.label(), cx)
                    .selected(self.provider == provider)
                    .disabled(self.busy)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.provider = provider;
                        this.message = provider.setup_hint().into();
                        cx.notify();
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
            .child(choices)
            .child(design::paragraph(self.provider.setup_hint()));
        if self.provider.needs_address() {
            let label = if self.provider == SignInProvider::Supabase {
                "Project URL"
            } else {
                "Sign-in server address"
            };
            form = form.child(design::paragraph(label)).child(
                Input::new(&self.address)
                    .id("advanced-address")
                    .aria_label(label)
                    .disabled(self.busy)
                    .w_full(),
            );
        }
        form = form
            .child(design::paragraph("Application (public client) ID"))
            .child(
                Input::new(&self.client)
                    .id("advanced-client-id")
                    .aria_label("Application public client ID")
                    .disabled(self.busy)
                    .w_full(),
            );
        if self.provider == SignInProvider::Entra {
            form = form
                .child(design::paragraph("Directory (tenant) ID"))
                .child(
                    Input::new(&self.tenant)
                        .id("advanced-tenant-id")
                        .aria_label("Directory tenant ID")
                        .disabled(self.busy)
                        .w_full(),
                );
            let mut clouds = h_flex().flex_wrap().gap(t.space.small);
            for (index, cloud) in MicrosoftCloud::ALL.into_iter().enumerate() {
                clouds = clouds.child(
                    design::button(("advanced-cloud", index), cloud.label(), cx)
                        .selected(self.cloud == cloud)
                        .disabled(self.busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.cloud = cloud;
                            cx.notify();
                        })),
                );
            }
            form = form.child(clouds);
        }
        form = form.child(design::paragraph("Use a public desktop app registration. API keys, database passwords and administrator keys do not belong here."))
            .child(design::paragraph(self.message.clone()).id("advanced-sign-in-status").test_support())
            .child(design::primary_button("advanced-connect", "Connect and sign in", cx).disabled(self.busy)
                .on_click(cx.listener(|this, _, _, cx| this.submit(false, cx))));
        form = form.child(
            design::button("advanced-use-saved", "Use saved sign-in", cx)
                .disabled(self.busy)
                .on_click(cx.listener(|this, _, _, cx| this.submit(true, cx))),
        );
        if self.busy {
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
