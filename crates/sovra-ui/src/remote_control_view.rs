//! Native phone pairing controls and dispatch using the shared observed UI primitives.
use crate::{
    RuntimeClient,
    design::{self, SovraStyled as _, TextRole},
    models_view::{ModelsView, caption},
    settings_view::{settings_page, settings_section},
    shell::Shell,
};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
};
use sovra_core::{
    Command, NavTab,
    development::UiRequest,
    group::DeviceId,
    remote_control::{ErrorCode, RemoteCommand, RemoteFailure},
};
use std::hash::{Hash as _, Hasher as _};

#[derive(Default)]
enum RemoteInput {
    #[default]
    Local,
    Phone,
    Declined(&'static str),
}
impl gpui_kit::Global for RemoteInput {}

pub(crate) fn is_remote_input(cx: &App) -> bool {
    matches!(
        cx.try_global::<RemoteInput>(),
        Some(RemoteInput::Phone | RemoteInput::Declined(_))
    )
}

/// Return a reason to the paired phone when an action needs the computer.
pub(crate) fn decline_phone_action(message: &'static str, cx: &mut App) -> bool {
    if !is_remote_input(cx) {
        return false;
    }
    cx.set_global(RemoteInput::Declined(message));
    true
}

pub(crate) fn set_remote_input(on: bool, cx: &mut App) {
    cx.set_global(if on {
        RemoteInput::Phone
    } else {
        RemoteInput::Local
    });
}

// Older phones click Chat or Code once when a refresh finds that page gone.
// That click looks like a tap. Protect only the page just left, for the same
// phone session, and let an immediate second tap through.
#[derive(Default)]
pub(crate) struct PhoneNavigation {
    left: Option<(DeviceId, NavTab, std::time::Instant)>,
}

impl PhoneNavigation {
    pub(crate) fn changing_tab(
        &mut self,
        from: NavTab,
        to: NavTab,
        session: Option<DeviceId>,
        cx: &App,
    ) {
        if is_remote_input(cx) {
            self.left = None;
        } else if from != to && matches!(from, NavTab::Chat | NavTab::Code) {
            self.left = session.map(|id| (id, from, cx.background_executor().now()));
        } else if self.left.is_some_and(|(_, tab, _)| tab == to) {
            self.left = None;
        }
    }

    pub(crate) fn decline_return(
        &mut self,
        tab: NavTab,
        session: Option<DeviceId>,
        cx: &mut App,
    ) -> bool {
        // Allow time for the two-second poll and its round trips over a relay.
        const REFRESH_WINDOW: std::time::Duration = std::time::Duration::from_secs(10);
        if is_remote_input(cx)
            && let Some((owner, previous, at)) = self.left.take()
            && Some(owner) == session
            && previous == tab
            && cx.background_executor().now().duration_since(at) < REFRESH_WINDOW
        {
            cx.set_global(RemoteInput::Declined(
                "Another page just opened on your computer. Tap again to switch back.",
            ));
            return true;
        }
        false
    }
}

impl Shell {
    pub(crate) fn open_remote_control(&mut self, cx: &mut Context<Self>) {
        self.select_tab(NavTab::Settings, cx);
        self.models().update(cx, |view, cx| {
            view.remote_only = true;
            cx.notify();
        });
    }
}

impl ModelsView {
    fn send_remote(&mut self, command: RemoteCommand, cx: &mut Context<Self>) {
        if is_remote_input(cx) {
            self.remote_control.error =
                Some("Change this setting directly on your computer.".into());
            cx.notify();
            return;
        }
        let command = match command {
            RemoteCommand::Start | RemoteCommand::PairAnother => {
                let draft = self.remote_name.read(cx).value();
                if draft.trim()
                    == self
                        .remote_control
                        .computer_name
                        .as_deref()
                        .unwrap_or_default()
                {
                    command
                } else {
                    RemoteCommand::NamedPairing(draft.to_string())
                }
            }
            other => other,
        };
        match &command {
            RemoteCommand::Stop => {
                if let Some(generation) = self.remote_control.generation {
                    self.remote_revoked_generation = Some(generation);
                }
                self.remote_control.generation = None;
            }
            RemoteCommand::Forget { device } => {
                self.remote_forgotten_phone = Some(*device);
                self.remote_control
                    .phones
                    .retain(|phone| phone.device != *device);
            }
            RemoteCommand::Start
            | RemoteCommand::CancelPairing
            | RemoteCommand::SaveComputerName(_)
            | RemoteCommand::NamedPairing(_)
            | RemoteCommand::PairAnother
            | RemoteCommand::UiReply { .. } => {}
        }
        let _ = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::RemoteControl(command));
        cx.notify();
    }

    pub(crate) fn render_remote_page(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        settings_page(
            v_flex()
                .w_full()
                .min_w_0()
                .max_w(t.layout.reading_width)
                .mx_auto()
                .gap(t.space.medium)
                .child(
                    design::button("remote-back-settings", "Back to Settings", cx).on_click(
                        cx.listener(|view, _, _, cx| {
                            view.remote_only = false;
                            cx.notify();
                        }),
                    ),
                )
                .child(self.render_computer_name(cx))
                .child(self.render_remote_section(cx))
                .into_any_element(),
            cx,
        )
    }

    fn render_computer_name(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let actions = h_flex()
            .flex_wrap()
            .gap(design::tokens(cx).space.small)
            .child(
                design::primary_button("remote-save-name", "Save name", cx).on_click(cx.listener(
                    |view, _, _, cx| {
                        let name = view.remote_name.read(cx).value().to_string();
                        view.send_remote(RemoteCommand::SaveComputerName(name), cx);
                    },
                )),
            );
        let mut card = settings_section("this-computer", "This computer",
            "Give this computer a name you’ll recognize. On your phone, tap the name to switch computers.", cx)
            .child(crate::model_connection_editor::field(
                "remote-computer-name", "Computer name", &self.remote_name,
                "Paired phones get the name when they reconnect. Leave blank to use the default.", cx,
            ))
            .child(actions);
        if let Some(error) = &self.remote_control.name_error {
            card = card.child(
                caption(error.clone(), cx)
                    .id("remote-name-error")
                    .test_support()
                    .role(gpui_kit::Role::Alert)
                    .aria_label(error.clone())
                    .text_color(cx.theme().danger),
            );
        } else if let Some(name) = &self.remote_control.computer_name {
            let label = if name.is_empty() {
                "Using the default name".to_owned()
            } else {
                format!("Saved name · {name}")
            };
            card = card.child(
                caption(label.clone(), cx)
                    .id("remote-saved-name")
                    .test_support()
                    .role(gpui_kit::Role::Note)
                    .aria_label(label),
            );
        }
        card
    }

    fn render_remote_section(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let enabled = self.remote_control.generation.is_some();
        let paired = !self.remote_control.phones.is_empty();
        let mut actions = h_flex().flex_wrap().gap(t.space.small);
        if !enabled || !paired || self.remote_control.invitation.is_some() {
            actions = actions.child(
                design::button(
                    "remote-control-toggle",
                    if enabled {
                        "Cancel pairing"
                    } else {
                        "Start phone control"
                    },
                    cx,
                )
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.send_remote(
                        if enabled && paired {
                            RemoteCommand::CancelPairing
                        } else if enabled {
                            RemoteCommand::Stop
                        } else {
                            RemoteCommand::Start
                        },
                        cx,
                    );
                })),
            );
        }
        if enabled && self.remote_control.invitation.is_none() {
            actions = actions.child(
                design::button(
                    "remote-control-pair",
                    if paired {
                        "Pair another phone"
                    } else {
                        "Create pairing code"
                    },
                    cx,
                )
                .on_click(
                    cx.listener(|view, _, _, cx| view.send_remote(RemoteCommand::PairAnother, cx)),
                ),
            );
        }
        let status_label = if enabled {
            "Phone control is on"
        } else {
            "Phone control is off"
        };
        let mut card = settings_section("remote-control-section", "Use Sovra from your phone",
            "Continue chats while this computer is awake and Sovra is open. Disconnect removes the pairing. To reconnect, scan a new code.", cx)
            .child(
                caption(status_label, cx)
                    .id("remote-control-status")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(status_label),
            );
        if let Some(ticket) = &self.remote_control.invitation {
            let label = if ticket.computer_name.is_empty() {
                "This code uses the default computer name.".to_owned()
            } else {
                format!("Name in this code · {}", ticket.computer_name)
            };
            card = card.child(
                caption(label.clone(), cx)
                    .id("remote-control-code-name")
                    .test_support()
                    .role(gpui_kit::Role::Note)
                    .aria_label(label),
            );
        }
        card = card.child(actions);
        for phone in &self.remote_control.phones {
            let id = phone.device;
            let connected = self.remote_control.connected_phone == Some(id);
            card = card.child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        div()
                            .id(gpui_kit::SharedString::from(format!(
                                "remote-control-phone-{}",
                                id.to_hex()
                            )))
                            .test_support()
                            .role(gpui_kit::Role::Note)
                            .aria_label(format!(
                                "{} · {}",
                                phone.name,
                                if connected { "Connected" } else { "Paired" }
                            ))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .sovra_text(TextRole::Body, cx)
                            .child(format!(
                                "{} · {}",
                                phone.name,
                                if connected { "Connected" } else { "Paired" }
                            )),
                    )
                    .child(
                        design::button(
                            gpui_kit::SharedString::from(format!(
                                "remote-control-disconnect-{}",
                                id.to_hex()
                            )),
                            "Disconnect",
                            cx,
                        )
                        .accessibility_label(format!("Disconnect {}", phone.name))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.send_remote(RemoteCommand::Forget { device: id }, cx);
                        })),
                    ),
            );
        }
        if self.remote_control.invitation.is_some() {
            card = card.child(caption(
                "Control from other phones pauses while this pairing code is available.",
                cx,
            ));
            card = card.child(caption("Scan this code in the Sovra phone app. It expires after five minutes and can be used once.", cx));
            if !self.remote_control.qr.is_empty() {
                card = card.child(crate::connections_view::scan_code(
                    "remote-control-qr",
                    self.remote_control.qr.clone(),
                    cx,
                ));
            }
            card = card.child(
                design::button("remote-control-copy", "Copy pairing link", cx).on_click(
                    cx.listener(|view, _, _, cx| {
                        if is_remote_input(cx) {
                            view.remote_control.error =
                                Some("Copy the pairing link directly on your computer.".into());
                            cx.notify();
                            return;
                        }
                        if let Some(ticket) = &view.remote_control.invitation
                            && let Ok(link) = ticket.encode()
                        {
                            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(link));
                        }
                    }),
                ),
            );
        } else if enabled && self.remote_control.phones.is_empty() {
            card = card.child(caption("Create a new code to pair your phone.", cx));
        }
        card.children(self.remote_control.error.as_ref().map(|error| {
            caption(error.clone(), cx)
                .id("remote-control-error")
                .test_support()
                .role(gpui_kit::Role::Alert)
                .aria_label(error.clone())
                .text_color(cx.theme().danger)
        }))
    }
}

pub(crate) fn failure(code: ErrorCode, message: &str) -> RemoteFailure {
    RemoteFailure {
        code,
        message: message.into(),
        detail: None,
    }
}

/// The refusal for a request that needs the window while the window is closed. It
/// keeps the `Disabled` code every phone knows and adds the flag newer ones read, so
/// they can tell "the window is closed" from "access was revoked".
pub(crate) fn window_closed() -> RemoteFailure {
    RemoteFailure {
        code: ErrorCode::Disabled,
        message: sovra_core::remote_control::WINDOW_CLOSED_WORDS.into(),
        detail: Some(sovra_core::remote_control::ErrorDetail::WINDOW_CLOSED),
    }
}

/// Snapshot and focus are compared on the UI thread immediately before mutation.
/// Endpoint/session-specific target prefixes prevent reusing targets after reconnect.
/// A phone away from home reaches this computer through a shared public relay that
/// throttles each connection, and it asks what is on screen every couple of seconds.
/// The native target ID is the control's whole path through the window (hundreds of
/// bytes, two thirds of a snapshot), so the phone gets a short stand-in instead: 16 hex
/// digits derived from that path. It is as opaque to the phone as the path was, and it
/// names the same control for as long as the path does.
fn short_target(target: &str) -> String {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    target.hash(&mut hash);
    format!("{:016x}", hash.finish())
}

/// The native target a phone's short one stands for in this snapshot. Two controls
/// sharing a stand-in is refused rather than guessed.
fn native_target(snapshot: &serde_json::Value, short: &str) -> Option<String> {
    let mut matches = snapshot["elements"]
        .as_array()?
        .iter()
        .filter_map(|element| element["target"].as_str())
        .filter(|target| short_target(target) == short);
    let found = matches.next()?;
    matches.next().is_none().then(|| found.to_owned())
}

/// What the phone is sent: short targets, and no keys whose value is `null` (a control
/// that does not expose a state simply lacks the key, which phones read the same way).
fn slim(snapshot: &mut serde_json::Value) {
    let Some(elements) = snapshot["elements"].as_array_mut() else {
        return;
    };
    for element in elements {
        let Some(fields) = element.as_object_mut() else {
            continue;
        };
        fields.retain(|_, value| !value.is_null());
        if let Some(target) = fields.get_mut("target")
            && let Some(native) = target.as_str()
        {
            *target = short_target(native).into();
        }
    }
}

pub(crate) fn execute(
    request: UiRequest,
    prefix: &str,
    revision: Option<&str>,
    shell: Option<gpui_kit::Entity<Shell>>,
    viewport: gpui_kit::Bounds<gpui_kit::Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Result<crate::development_view::Output, RemoteFailure> {
    use crate::development_view::{Output, execute as native};
    use gpui_kit::test::TestQueryExt as _;
    // Never expose or drive the window from a phone while Sovra is locked or signed out.
    if let Some(shell) = &shell {
        let state = &shell.read(cx).state;
        let auth_blocked = !matches!(
            state.auth.phase,
            sovra_core::auth::AuthPhase::Unknown | sovra_core::auth::AuthPhase::SignedIn(_)
        );
        if state.route != sovra_core::ScreenRoute::MainWorkspace
            || state.vault.locked
            || auth_blocked
        {
            return Err(failure(
                ErrorCode::Disabled,
                "Sovra is locked or signed out on your computer. Unlock and sign in locally first.",
            ));
        }
    }
    // Session descriptions from other apps may be private. Keep those and
    // approval details out of general window control.
    let keep_private = |window: &Window| {
        let private = window.elements().iter().any(|element| {
            element.path().iter().any(|id| {
                matches!(id, gpui_kit::ElementId::Name(name)
                    if name.starts_with("code-private-"))
            })
        });
        if private {
            return Err(failure(
                ErrorCode::InvalidRequest,
                "Leave the private session, terminal or approval view on the computer before using this window from your phone.",
            ));
        }
        Ok(())
    };
    keep_private(window)?;
    let looked = native(UiRequest::Inspect {}, prefix, viewport, window, cx);
    // Looking drew the window again: a view opened since the last frame is there now.
    keep_private(window)?;
    let Output::Data(mut snapshot) =
        looked.map_err(|error| failure(ErrorCode::InvalidRequest, &error))?
    else {
        return Err(failure(
            ErrorCode::InvalidRequest,
            "Could not inspect this window.",
        ));
    };
    let composer_visible = snapshot["elements"].as_array().is_some_and(|elements| {
        elements
            .iter()
            .any(|e| e["composer_action"] == "send" && e["visible"] == true)
    });
    if let Some(shell) = &shell {
        let state = &shell.read(cx).state;
        snapshot["chat_session"] = state.session_id.clone().into();
        if composer_visible
            && state.showing_chat()
            && let Some(project) = state.chat_project().filter(|p| p.is_active())
        {
            snapshot["chat_project"] = project.id.clone().into();
            snapshot["chat_project_name"] = project.name.clone().into();
        }
    }
    // Include the active chat so identical-looking composers cannot share a revision.
    let current = sovra_core::remote_control::observation_revision(
        &snapshot,
        &format!("{:?}", window.focused(cx)),
    );
    let observed = revision == Some(current.as_str());
    let stale = || {
        failure(
            ErrorCode::StaleObservation,
            "The window changed. Inspect again before acting.",
        )
    };
    let request = match request {
        UiRequest::Inspect {} => {
            slim(&mut snapshot);
            if let Some(shell) = shell {
                let shell = shell.read(cx);
                let state = &shell.state;
                snapshot["active_tab"] = state.active_tab.label().into();
                snapshot["active_tab_title"] = state.active_tab.label_in(&state.language).into();
                snapshot["nav_tabs"] = shell.nav_tabs_snapshot(cx);
                // A plugin can retain an unfinished draft while another page is open.
                if state.route == sovra_core::ScreenRoute::MainWorkspace
                    && state.active_tab == NavTab::Plugins
                    && let Some((plugin_id, _)) = &shell.plugins.workspace
                {
                    snapshot["active_workspace_plugin"] = plugin_id.as_str().into();
                }
                let chat = state.session_id.clone();
                let code = state.code.active_session().map(|s| s.id.clone());
                if state.showing_chat() && (state.active_tab == NavTab::Chat || composer_visible) {
                    snapshot["photo_input"] = true.into();
                    if let Some(elements) = snapshot["elements"].as_array_mut() {
                        let mut activity =
                            sovra_core::remote_control::activity::ActivityBudget::default();
                        // A long reply is drawn in parts, and only its first part says
                        // it is the message. Once that part has scrolled away, the first
                        // part still on screen stands for the whole reply, so the phone
                        // keeps showing it.
                        let mut said: std::collections::HashSet<u64> = elements
                            .iter()
                            .filter(|element| element["visible"] == true)
                            .filter_map(|element| element["chat_message_index"].as_u64())
                            .collect();
                        for element in &mut *elements {
                            let Some(index) = element["chat_segment_index"].as_u64() else {
                                continue;
                            };
                            if let Some(fields) = element.as_object_mut() {
                                fields.remove("chat_segment_index");
                            }
                            let message = usize::try_from(index)
                                .ok()
                                .and_then(|index| state.messages.get(index));
                            let Some(message) = message else {
                                continue;
                            };
                            if element["visible"] != true || !said.insert(index) {
                                continue;
                            }
                            element["chat_message_index"] = index.into();
                            element["role"] = "Article".into();
                            element["label"] = sovra_core::development::LabelBudget::default()
                                .bound(
                                    Some("Article"),
                                    &sovra_core::hide_memory_citation_tokens(&message.text),
                                )
                                .into();
                        }
                        for element in &mut *elements {
                            let Some(message) = element["chat_message_index"]
                                .as_u64()
                                .and_then(|i| usize::try_from(i).ok())
                                .and_then(|i| state.messages.get(i))
                            else {
                                continue;
                            };
                            element["message_id"] = message.id.clone().into();
                            if !message.attachments.is_empty() {
                                element["attachments"] =
                                    sovra_core::remote_control::data::attachment_refs(
                                        &message.attachments,
                                    )
                                    .into();
                            }
                            let media_items =
                                sovra_core::remote_control::data::media_items_for_phone(message);
                            if !media_items.is_empty() {
                                element["media_items"] = media_items.into();
                            }
                            let cards = activity.cards(message);
                            if !cards.is_empty() {
                                element["activity_cards"] = cards.into();
                            }
                            let places = activity.places(message);
                            if !places.is_empty() {
                                element["places"] = places.into();
                            }
                            if let Some(speaker) = &message.speaker {
                                element["speaker"] = serde_json::json!({
                                    "name": speaker.name,
                                    "role": speaker.role,
                                });
                            }
                        }
                        // Keep live activity available when its message scrolls away.
                        let dock = state.messages.iter().rev()
                            .take_while(|message| message.role != sovra_core::MessageRole::User)
                            .find(|message| message.widgets.iter().any(|widget| {
                                matches!(widget, sovra_core::AgUiWidget::TeamActivity(team) if !team.finished)
                                    || matches!(widget, sovra_core::AgUiWidget::ResearchBoard(board) if !board.finished)
                            }));
                        if state.is_generating
                            && let Some(message) = dock
                            && !elements.iter().any(|element| {
                                element["visible"] == true
                                    && element["message_id"].as_str() == Some(message.id.as_str())
                            })
                        {
                            let cards = activity.cards(message);
                            if !cards.is_empty() {
                                snapshot["live_team"] = serde_json::json!({
                                    "message_id": message.id,
                                    "activity_cards": cards,
                                });
                            }
                        }
                    }
                    if let Some(setup) = &state.file_setup {
                        snapshot["attachment_notice"] = setup.message.clone().into();
                    }
                    if let Some(draft) = state.file_drafts.get(&chat) {
                        use sovra_core::files::AttachmentState;
                        if let Some(message) = draft.files.iter().find_map(|file| match file {
                            AttachmentState::Preparing { .. } => Some("Getting attachments ready…"),
                            AttachmentState::Failed { message, .. } => Some(message.as_str()),
                            AttachmentState::Ready(_) => None,
                        }) {
                            snapshot["attachment_notice"] = message.into();
                        }
                    }
                }
                snapshot["code_session"] = code.into();
            }
            snapshot["revision"] = current.into();
            // `view` names everything the phone is sent, words and positions included,
            // where `revision` only has to guard a press. A phone that sends back the
            // view it holds, in the place a press carries its revision, is told in a
            // few bytes that nothing moved instead of being sent the same window again.
            let mut seen = std::collections::hash_map::DefaultHasher::new();
            snapshot.to_string().hash(&mut seen);
            let view = format!("{:016x}", seen.finish());
            if revision == Some(view.as_str()) {
                return Ok(Output::Data(
                    serde_json::json!({"unchanged": true, "view": view}),
                ));
            }
            snapshot["view"] = view.into();
            return Ok(Output::Data(snapshot));
        }
        UiRequest::AttachPhoto { .. }
        | UiRequest::OpenProjectChat { .. }
        | UiRequest::SendChat { .. }
        | UiRequest::SendCode { .. }
        | UiRequest::Click { .. }
        | UiRequest::Type { .. }
        | UiRequest::Key { .. }
        | UiRequest::Scroll { .. }
            if !observed =>
        {
            return Err(stale());
        }
        UiRequest::OpenProjectChat { project, chat } => {
            let shell = shell.ok_or_else(stale)?;
            return with_remote_input(cx, |cx| {
                let chat_session = shell
                    .update(cx, |shell, cx| {
                        shell.open_phone_project_chat(&project, chat.as_deref(), window, cx)
                    })
                    .map_err(|message| failure(ErrorCode::InvalidRequest, message))?;
                Ok(Output::Data(
                    serde_json::json!({ "chat_session": chat_session, "project": project }),
                ))
            });
        }
        UiRequest::SendChat {
            chat,
            text,
            expect_attachments,
        } => {
            let shell = shell.ok_or_else(stale)?;
            // Navigating to Chat from Projects restores the regular chat.
            // Never switch away from a project to send a message on its behalf.
            let state = &shell.read(cx).state;
            if state.chat_project().is_some()
                && (chat.is_none() || snapshot.get("chat_project").is_none())
            {
                return Err(failure(
                    ErrorCode::InvalidRequest,
                    "Open the original project chat before sending this message.",
                ));
            }
            return execute_send_chat(
                &shell,
                chat.as_deref(),
                &text,
                expect_attachments,
                window,
                cx,
            );
        }
        UiRequest::SendCode { session, text } => {
            let shell = shell.ok_or_else(stale)?;
            return execute_send_code(&shell, session.as_deref(), text, window, cx);
        }
        UiRequest::AttachPhoto { chat, jpeg } => {
            let shell = shell.ok_or_else(stale)?;
            if !composer_visible
                || shell.read(cx).state.session_id != chat
                || !shell.read(cx).state.showing_chat()
            {
                return Err(failure(
                    ErrorCode::InvalidRequest,
                    "Open the original chat before adding this photo.",
                ));
            }
            shell
                .update(cx, |shell, cx| shell.add_phone_photo(&chat, jpeg, cx))
                .map_err(|message| failure(ErrorCode::InvalidRequest, message))?;
            return Ok(Output::Data(serde_json::json!({"attached": true})));
        }
        UiRequest::Drag { .. } => {
            return Err(failure(
                ErrorCode::InvalidRequest,
                "Dragging is not available from a phone.",
            ));
        }
        UiRequest::Screenshot {} | UiRequest::Type { .. } | UiRequest::Key { .. } => request,
        UiRequest::Click { target } => UiRequest::Click {
            target: native_target(&snapshot, &target).ok_or_else(stale)?,
        },
        UiRequest::Scroll { target, lines } => UiRequest::Scroll {
            target: native_target(&snapshot, &target).ok_or_else(stale)?,
            lines,
        },
    };
    with_remote_input(cx, |cx| {
        native(request, prefix, viewport, window, cx)
            .map_err(|error| failure(ErrorCode::OutcomeUnknown, &error))
    })
}

fn check_phone_input(cx: &App) -> Result<(), RemoteFailure> {
    match cx.global::<RemoteInput>() {
        RemoteInput::Declined(message) => Err(failure(ErrorCode::InvalidRequest, message)),
        RemoteInput::Phone | RemoteInput::Local => Ok(()),
    }
}

fn with_remote_input<T>(
    cx: &mut App,
    action: impl FnOnce(&mut App) -> Result<T, RemoteFailure>,
) -> Result<T, RemoteFailure> {
    set_remote_input(true, cx);
    let result = action(cx);
    // Keep the phone attribution until GPUI flushes events such as PressEnter.
    cx.defer(|cx| set_remote_input(false, cx));
    check_phone_input(cx)?;
    result
}

/// What a phone hears of a message it sent, when there is more to say than that it was
/// taken.
///
/// A phone app puts the words back into its own message box when the answer has a
/// `notice`, and the person sends them again. So nothing that was taken may come as one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PhoneHears {
    /// It was taken: what it waits for, or what Sovra is doing about it.
    Told(String),
    /// Nothing was taken or started, and why.
    NotTaken(String),
}

impl PhoneHears {
    /// Says it in the answer to the phone. The only place where either field is written.
    fn say_in(hears: Option<Self>, answer: &mut serde_json::Value) {
        match hears {
            None => {}
            Some(Self::Told(words)) => answer["told"] = words.into(),
            Some(Self::NotTaken(words)) => answer["notice"] = words.into(),
        }
    }
}

pub(crate) fn execute_send_chat(
    shell: &gpui_kit::Entity<Shell>,
    chat: Option<&str>,
    text: &str,
    expect_attachments: bool,
    window: &mut Window,
    cx: &mut App,
) -> Result<crate::development_view::Output, RemoteFailure> {
    use sovra_core::files::AttachmentState;

    with_remote_input(cx, |cx| {
        {
            let view = shell.read(cx);
            let state = &view.state;
            if let Some(expected) = chat
                && state.session_id != expected
            {
                return Err(failure(
                    ErrorCode::InvalidRequest,
                    "Open the original chat before sending this message.",
                ));
            }
            // Inspect omits the contents of text inputs. Never silently replace
            // words the person hasn't sent, even just after a chat switch. What a
            // press on a phone put there is nobody's, until somebody touches it.
            let live = view.composer_input.read(cx).value();
            let draft = view.pending_composer_text.as_deref().unwrap_or(&live);
            if draft != text && !view.nobody_typed_the_draft(cx) {
                return Err(failure(
                    ErrorCode::InvalidRequest,
                    "Send or clear the draft in Chat on your computer first.",
                ));
            }
            let staged = state
                .file_drafts
                .get(&state.session_id)
                .filter(|draft| !draft.files.is_empty());
            if !expect_attachments && staged.is_some() {
                return Err(failure(
                    ErrorCode::InvalidRequest,
                    "Review or remove the attachments in this chat before sending.",
                ));
            }
            if expect_attachments {
                if !state.showing_chat() || chat.is_none() {
                    return Err(failure(
                        ErrorCode::InvalidRequest,
                        "Open the original chat before sending attachments.",
                    ));
                }
                if let Some(setup) = &state.file_setup {
                    return Err(failure(ErrorCode::InvalidRequest, &setup.message));
                }
                if state.is_generating {
                    return Err(failure(
                        ErrorCode::Busy,
                        "Wait for the current reply before sending attachments.",
                    ));
                }
                let Some(draft) = staged else {
                    return Err(failure(
                        ErrorCode::InvalidRequest,
                        "No attachments are staged in this chat.",
                    ));
                };
                if let Some(message) = draft.files.iter().find_map(|file| match file {
                    AttachmentState::Preparing { .. } => {
                        Some("Attachments are still getting ready.")
                    }
                    AttachmentState::Failed { message, .. } => Some(message.as_str()),
                    AttachmentState::Ready(_) => None,
                }) {
                    return Err(failure(ErrorCode::InvalidRequest, message));
                }
                if draft.ready().is_none() {
                    return Err(failure(
                        ErrorCode::InvalidRequest,
                        "Attachments are not ready to send.",
                    ));
                }
            }
        }
        if !shell.read(cx).state.showing_chat() {
            shell.update(cx, |shell, cx| {
                shell.navigate_to_tab(NavTab::Chat, window, cx);
            });
            check_phone_input(cx)?;
        }
        let (chat_session, hears) =
            shell.update(cx, |shell, cx| shell.submit_phone_chat(text, window, cx));
        let mut value = serde_json::json!({
            "delivered": true,
            "chat_session": chat_session,
        });
        PhoneHears::say_in(hears, &mut value);
        Ok(crate::development_view::Output::Data(value))
    })
}

fn execute_send_code(
    shell: &gpui_kit::Entity<Shell>,
    session: Option<&str>,
    text: String,
    window: &mut Window,
    cx: &mut App,
) -> Result<crate::development_view::Output, RemoteFailure> {
    with_remote_input(cx, |cx| {
        let view = shell.read(cx);
        let Some(active) = view.state.code.active_session() else {
            return Err(failure(
                ErrorCode::InvalidRequest,
                "Open a coding session before sending a message.",
            ));
        };
        if let Some(expected) = session
            && expected != active.id
        {
            return Err(failure(
                ErrorCode::InvalidRequest,
                "Open the original coding session before sending this message.",
            ));
        }
        if view
            .code_view
            .read(cx)
            .would_replace_draft(active, &text, cx)
        {
            return Err(failure(
                ErrorCode::InvalidRequest,
                "Send or clear the draft in Code on your computer first.",
            ));
        }
        let code_session = active.id.clone();
        if view
            .state
            .code
            .attached
            .get(&code_session)
            .is_some_and(|items| !items.is_empty())
        {
            return Err(failure(
                ErrorCode::InvalidRequest,
                "Review or remove the attachments in Code on your computer before sending.",
            ));
        }
        if shell.read(cx).state.active_tab != NavTab::Code {
            shell.update(cx, |shell, cx| {
                shell.navigate_to_tab(NavTab::Code, window, cx);
            });
            check_phone_input(cx)?;
        }
        let code_view = shell.read(cx).code_view.clone();
        let not_taken = code_view.update(cx, |code, cx| {
            code.submit_phone_code(&code_session, text, window, cx)
        });
        let mut value = serde_json::json!({
            "delivered": true,
            "code_session": code_session,
        });
        PhoneHears::say_in(not_taken.map(PhoneHears::NotTaken), &mut value);
        Ok(crate::development_view::Output::Data(value))
    })
}
