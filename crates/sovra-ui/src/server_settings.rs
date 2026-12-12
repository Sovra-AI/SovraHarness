//! Optional alpha server connection. A future enterprise plugin prepares counters;
//! the person sees the destination and exact values before choosing to share.

use crate::model_connection_editor::field;
use crate::models_view::caption;
use crate::{RuntimeClient, design};
use gpui_kit::component::{Disableable as _, h_flex, input::InputState, v_flex};
use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _, Window,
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
            section = section.child(caption(format!("Destination: {}", address.as_str()), cx));
        }
        if let Some(identity) = &self.state.identity {
            section = section.child(caption(
                format!("Signed in as {}", identity.display_name),
                cx,
            ));
        }
        if let Some(message) = &self.state.message {
            section = section.child(caption(message.clone(), cx));
        }
        if let Some(source) = &self.state.source {
            section = section.child(caption(format!("Prepared by: {source}"), cx));
        }
        if self.state.stats.counters.is_empty() {
            section = section.child(caption("No plugin has prepared stats to share.", cx));
        } else {
            let approved_address = self.state.address.clone();
            let approved_stats = self.state.stats.clone();
            let mut preview = v_flex().gap(t.space.small);
            for (name, count) in &self.state.stats.counters {
                preview = preview.child(caption(format!("{name}: {count}"), cx));
            }
            section = section.child(preview)
                .child(caption("Sends these counters, Sovra's version and the Alpha label to the destination above. No chats or files are included.", cx))
                .child(design::button("server-send-stats", "Send stats", cx)
                    .disabled(self.state.address.as_ref().is_none_or(|address| !self.state.may_send(address)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(address) = approved_address.clone() {
                            this.send(ServerCommand::SendStats { address, stats: approved_stats.clone() }, cx);
                        }
                    })));
        }
        section
    }
}
