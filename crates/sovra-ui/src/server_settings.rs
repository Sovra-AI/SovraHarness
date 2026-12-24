//! Optional alpha server connection. A future enterprise plugin prepares counters;
//! the person sees the destination and exact values before choosing to share.

use crate::model_connection_editor::field;
use crate::models_view::caption;
use crate::{RuntimeClient, design};
use gpui_kit::component::{Disableable as _, h_flex, input::InputState, v_flex};
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};
use sovra_core::server::{ServerCommand, ServerState};

pub(crate) struct ServerSettings {
    state: ServerState,
    address: Entity<InputState>,
    key: Entity<InputState>,
}

impl ServerSettings {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://stats.example.com"));
        let key = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Access key from your server")
                .masked(true)
        });
        Self {
            state: ServerState::default(),
            address,
            key,
        }
    }

    pub(crate) fn observed(&mut self, state: &ServerState, cx: &mut Context<Self>) {
        self.state.clone_from(state);
        cx.notify();
    }

    fn send(&mut self, command: ServerCommand, cx: &mut Context<Self>) {
        if matches!(
            command,
            ServerCommand::SignIn { .. } | ServerCommand::SendStats { .. } | ServerCommand::Load
        ) {
            self.state.busy = true;
        }
        if let Err(error) = cx
            .global::<RuntimeClient>()
            .0
            .send(sovra_core::Command::Auth(sovra_core::AuthCommand::Server(
                command,
            )))
        {
            self.state.message = Some(error.to_string());
            self.state.busy = false;
        }
        cx.notify();
    }
}

impl Render for ServerSettings {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = design::tokens(cx);
        let mut section = crate::settings_view::settings_section(
            "alpha-server-settings", "Server connection · Alpha",
            "Optional connection for an enterprise stats plugin. Signing in does not start tracking or sharing.", cx,
        )
        .child(field("server-address", "Server address", &self.address, "Use the address supplied by your organization or plugin.", cx))
        .child(field("server-access-key", "Access key", &self.key, "Stored securely on this computer. Never shared with plugin code.", cx))
        .child(h_flex().flex_wrap().gap(t.space.small)
            .child(design::button("server-sign-in", "Sign in", cx)
                .disabled(self.state.busy)
                .on_click(cx.listener(|this, _, window, cx| {
                    let typed = this.address.read(cx).value().to_string();
                        let address = if typed.trim().is_empty() {
                            this.state.address.as_ref().map_or_else(String::new, |address| address.as_str().to_owned())
                        } else { typed };
                    let access_key = sovra_core::models::ModelSecret(this.key.read(cx).value().to_string());
                    this.key.update(cx, |input, cx| input.set_value("", window, cx));
                    this.send(ServerCommand::SignIn { address, access_key }, cx);
                })))
            .child(design::button("server-restore", "Use saved connection", cx)
                .disabled(self.state.busy)
                .on_click(cx.listener(|this, _, _, cx| this.send(ServerCommand::Load, cx))))
            .child(design::button("server-sign-out", "Sign out", cx)
                .on_click(cx.listener(|this, _, _, cx| this.send(ServerCommand::SignOut, cx)))));
        if self.state.busy {
            section = section.child(
                design::button("server-cancel", "Cancel", cx)
                    .on_click(cx.listener(|this, _, _, cx| this.send(ServerCommand::Cancel, cx))),
            );
        }
        if let Some(address) = &self.state.address {
            let text = format!("Destination: {}", address.as_str());
            section = section.child(
                caption(text.clone(), cx)
                    .id("server-destination")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(text),
            );
        }
        if let Some(identity) = &self.state.identity {
            let text = format!("Signed in as {}", identity.display_name);
            section = section.child(
                caption(text.clone(), cx)
                    .id("server-identity")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(text),
            );
        }
        if let Some(message) = &self.state.message {
            section = section.child(
                caption(message.clone(), cx)
                    .id("server-message")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(message.clone()),
            );
        }
        if let Some(source) = &self.state.source {
            let text = format!("Prepared by: {source}");
            section = section.child(
                caption(text.clone(), cx)
                    .id("server-source")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(text),
            );
        }
        if self.state.stats.counters.is_empty() {
            let text = "No plugin has prepared stats to share.";
            section = section.child(
                caption(text, cx)
                    .id("server-no-stats")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(text),
            );
        } else {
            let approved_address = self.state.address.clone();
            let approved_stats = self.state.stats.clone();
            let mut preview = v_flex().gap(t.space.small);
            for (slot, (name, count)) in self.state.stats.counters.iter().enumerate() {
                let text = format!("{name}: {count}");
                preview = preview.child(
                    caption(text.clone(), cx)
                        .id(("server-counter", slot))
                        .test_support()
                        .role(Role::Note)
                        .aria_label(text),
                );
            }
            let send_help = "Sends these counters, Sovra's version and the Alpha label to the destination above. No chats or files are included.";
            section = section
                .child(preview)
                .child(
                    caption(send_help, cx)
                        .id("server-send-help")
                        .test_support()
                        .role(Role::Note)
                        .aria_label(send_help),
                )
                .child(
                    design::button("server-send-stats", "Send stats", cx)
                        .disabled(
                            self.state
                                .address
                                .as_ref()
                                .is_none_or(|address| !self.state.may_send(address)),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(address) = approved_address.clone() {
                                this.send(
                                    ServerCommand::SendStats {
                                        address,
                                        stats: approved_stats.clone(),
                                    },
                                    cx,
                                );
                            }
                        })),
                );
        }
        section
    }
}
