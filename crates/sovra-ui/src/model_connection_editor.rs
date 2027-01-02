//! Connection and manual-model forms. Credentials stay masked and leave the UI
//! only through the model command protocol.

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::ButtonVariants as _,
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    searchable_list::SearchableVec,
    select::SelectEvent,
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
    div,
};
use sovra_core::models::{
    Authentication, CredentialChange, ModelCommand, ModelConnection, ModelError, ModelInfo,
    ModelSecret, ProviderKind, TokenLimitField,
};

use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::models_view::{
    Choice, ModelsView, Selector, caption, choices, named_select_control, selector,
};
use sovra_core::code::readout::setting_label;

pub(crate) struct ConnectionForm {
    pub(crate) original: ModelConnection,
    pub(crate) key_entry: bool,
    pub(crate) use_after_save: Option<sovra_core::models::ModelKey>,
    name: Entity<InputState>,
    url: Entity<InputState>,
    pub(crate) key: Entity<InputState>,
    key_header: Entity<InputState>,
    timeout: Entity<InputState>,
    organization: Entity<InputState>,
    project: Entity<InputState>,
    protocol: Entity<Selector>,
    authentication: Entity<Selector>,
    clear_key: bool,
    more_options: bool,
    /// The service type last chosen in the picker, to tell a real change from
    /// confirming the one already selected.
    kind: ProviderKind,
}

impl ConnectionForm {
    /// Whether closing the form would lose a key the person typed.
    pub(crate) fn has_typing(&self, cx: &App) -> bool {
        !self.key.read(cx).value().trim().is_empty()
    }
}

impl ManualModelForm {
    /// Whether closing the form would lose a model the person described.
    pub(crate) fn has_typing(&self, cx: &App) -> bool {
        !self.id.read(cx).value().trim().is_empty() || !self.name.read(cx).value().trim().is_empty()
    }
}

pub(crate) struct ManualModelForm {
    connection_id: String,
    id: Entity<InputState>,
    name: Entity<InputState>,
    context: Entity<InputState>,
    tools: bool,
    inputs: std::collections::BTreeSet<String>,
}

fn input(
    value: &str,
    placeholder: &str,
    secret: bool,
    window: &mut Window,
    cx: &mut Context<ModelsView>,
) -> Entity<InputState> {
    cx.new(|cx| {
        let mut input = InputState::new(window, cx)
            .placeholder(placeholder.to_owned())
            .masked(secret);
        input.set_value(value.to_owned(), window, cx);
        input
    })
}

pub(crate) fn field(
    id: &'static str,
    label: &'static str,
    state: &Entity<InputState>,
    hint: &'static str,
    cx: &App,
) -> gpui_kit::Div {
    let t = design::tokens(cx);
    v_flex()
        .w_full()
        .gap(t.space.compact)
        .child(caption(label, cx))
        .child(Input::new(state).id(id).aria_label(label).w_full())
        .child(caption(hint, cx))
}

fn protocol_value(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::OpenRouter => "router",
        ProviderKind::Ollama => "ollama",
        ProviderKind::OpenAiCompatible => "compatible",
        ProviderKind::Anthropic => "anthropic",
    }
}
fn read_protocol(value: &str) -> ProviderKind {
    match value {
        "router" => ProviderKind::OpenRouter,
        "ollama" => ProviderKind::Ollama,
        "anthropic" => ProviderKind::Anthropic,
        _ => ProviderKind::OpenAiCompatible,
    }
}
fn auth_value(auth: Authentication) -> &'static str {
    match auth {
        Authentication::None => "none",
        Authentication::Bearer => "bearer",
        Authentication::ApiKey => "api-key",
    }
}

impl ConnectionForm {
    fn read(&self, cx: &App) -> Result<(ModelConnection, CredentialChange), ModelError> {
        let mut connection = self.original.clone();
        connection.name = self.name.read(cx).value().to_string();
        connection.base_url = self.url.read(cx).value().to_string();
        connection.kind = read_protocol(
            self.protocol
                .read(cx)
                .selected_value()
                .map_or("compatible", String::as_str),
        );
        connection.authentication = match self
            .authentication
            .read(cx)
            .selected_value()
            .map_or("none", String::as_str)
        {
            "bearer" => Authentication::Bearer,
            "api-key" => Authentication::ApiKey,
            _ => Authentication::None,
        };
        connection.timeout_seconds = self
            .timeout
            .read(cx)
            .value()
            .trim()
            .parse()
            .map_err(|_| ModelError("Enter a timeout in seconds, between 5 and 600.".into()))?;
        self.organization
            .read(cx)
            .value()
            .trim()
            .clone_into(&mut connection.organization);
        self.project
            .read(cx)
            .value()
            .trim()
            .clone_into(&mut connection.project);
        self.key_header
            .read(cx)
            .value()
            .trim()
            .clone_into(&mut connection.api_key_header);
        let key = self.key.read(cx).value().trim().to_owned();
        let change = if !key.is_empty() {
            CredentialChange::Replace(ModelSecret(key))
        } else if self.clear_key {
            CredentialChange::Remove
        } else {
            CredentialChange::Keep
        };
        Ok((connection, change))
    }
}

pub(crate) fn credential_status(connection: &ModelConnection) -> &'static str {
    if connection.has_credential {
        "Key saved on this computer"
    } else if connection.environment_credential {
        "Using a key from this computer's settings"
    } else {
        "No key added yet"
    }
}

pub(crate) fn back_button(cx: &mut Context<ModelsView>) -> gpui_kit::component::button::Button {
    design::button("connection-cancel", "Back", cx).on_click(cx.listener(|view, _, _, cx| {
        view.connection_form = None;
        view.form_subscriptions.clear();
        // The catalogue card stays open until Back returns to the list.
        if view.connections_page {
            view.open_kind = None;
            view.manual_form = None;
        }
        cx.notify();
    }))
}

impl ModelsView {
    pub(crate) fn new_connection(&self, kind: ProviderKind) -> ModelConnection {
        // Bounded in practice: there are finitely many connections, so a free
        // suffix is always found; the lint cannot see that.
        #[allow(
            clippy::maybe_infinite_iter,
            reason = "terminates at first free suffix"
        )]
        let sequence = (1u64..)
            .find(|n| {
                !self
                    .state
                    .connections
                    .iter()
                    .any(|c| c.id == format!("connection-{n}"))
            })
            .expect("connection identifiers are finite");
        ModelConnection::new(&format!("connection-{sequence}"), kind)
    }

    pub(crate) fn open_connection(
        &mut self,
        connection: Option<ModelConnection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let connection = connection.unwrap_or_else(|| {
            let mut c = self.new_connection(ProviderKind::OpenAiCompatible);
            c.name = "My model server".into();
            c
        });
        let protocol = selector(
            choices(&[
                ("router", "OpenRouter"),
                ("ollama", "Ollama"),
                ("compatible", "OpenAI compatible"),
                ("anthropic", "Anthropic Messages"),
            ]),
            window,
            cx,
        );
        protocol.update(cx, |s, cx| {
            s.set_selected_value(&protocol_value(connection.kind).to_owned(), window, cx);
        });
        let authentication = selector(
            choices(&[
                ("none", "No authentication"),
                ("bearer", "Bearer API key"),
                ("api-key", "x-api-key header"),
            ]),
            window,
            cx,
        );
        authentication.update(cx, |s, cx| {
            s.set_selected_value(
                &auth_value(connection.authentication).to_owned(),
                window,
                cx,
            );
        });
        let form = ConnectionForm {
            name: input(&connection.name, "Connection name", false, window, cx),
            url: input(
                &connection.base_url,
                "https://your-server.example/v1",
                false,
                window,
                cx,
            ),
            key: input("", "Enter API key", true, window, cx),
            key_header: input(&connection.api_key_header, "x-api-key", false, window, cx),
            timeout: input(
                &connection.timeout_seconds.to_string(),
                "60",
                false,
                window,
                cx,
            ),
            organization: input(
                &connection.organization,
                "Optional organization ID",
                false,
                window,
                cx,
            ),
            project: input(
                &connection.project,
                "Optional project ID",
                false,
                window,
                cx,
            ),
            protocol: protocol.clone(),
            authentication,
            kind: connection.kind,
            original: connection,
            key_entry: false,
            use_after_save: None,
            clear_key: false,
            more_options: false,
        };
        self.form_subscriptions.clear();
        for state in [
            &form.name,
            &form.url,
            &form.key,
            &form.key_header,
            &form.timeout,
            &form.organization,
            &form.project,
        ] {
            self.form_subscriptions.push(cx.subscribe_in(
                state,
                window,
                |_, _, _: &InputEvent, _, cx| cx.notify(),
            ));
        }
        self.form_subscriptions.push(cx.subscribe_in(
            &protocol,
            window,
            |view, _, event: &SelectEvent<SearchableVec<Choice>>, window, cx| {
                let SelectEvent::Confirm(Some(value)) = event else {
                    return;
                };
                let kind = read_protocol(value);
                if let Some(form) = &mut view.connection_form {
                    let previous = form.kind;
                    if kind == previous {
                        // Confirming the type already chosen changes nothing.
                        return;
                    }
                    form.kind = kind;
                    // A new type brings its usual address, wait time and key mode,
                    // but only over the old type's usual ones: an address or number
                    // the person set, on a saved connection or a new one, stays.
                    let untouched =
                        |typed: &str, usual: &str| typed.trim().is_empty() || typed.trim() == usual;
                    if untouched(form.url.read(cx).value().as_ref(), previous.default_url()) {
                        form.url
                            .update(cx, |s, cx| s.set_value(kind.default_url(), window, cx));
                    }
                    if untouched(
                        form.timeout.read(cx).value().as_ref(),
                        &previous.default_timeout_seconds().to_string(),
                    ) {
                        form.timeout.update(cx, |s, cx| {
                            s.set_value(kind.default_timeout_seconds().to_string(), window, cx);
                        });
                    }
                    let usual_auth =
                        |kind| auth_value(ModelConnection::new("draft", kind).authentication);
                    let auth_untouched = form
                        .authentication
                        .read(cx)
                        .selected_value()
                        .is_none_or(|chosen| chosen == usual_auth(previous));
                    if auth_untouched {
                        form.authentication.update(cx, |s, cx| {
                            s.set_selected_value(&usual_auth(kind).to_owned(), window, cx);
                        });
                    }
                }
                cx.notify();
            },
        ));
        self.connection_form = Some(form);
        self.manual_form = None;
        self.pending_save = None;
        self.state.error = None;
        self.state.notice = None;
        cx.notify();
    }

    pub(crate) fn open_model_key(
        &mut self,
        connection: ModelConnection,
        model: Option<sovra_core::models::ModelKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_connection(Some(connection), window, cx);
        if let Some(form) = &mut self.connection_form {
            form.key_entry = true;
            form.use_after_save = model;
            form.key.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    pub(crate) fn preset(
        &mut self,
        name: &str,
        kind: ProviderKind,
        url: &str,
        auth: Authentication,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(form) = &mut self.connection_form {
            form.kind = kind;
            form.protocol.update(cx, |s, cx| {
                s.set_selected_value(&protocol_value(kind).to_owned(), window, cx);
            });
            form.name
                .update(cx, |s, cx| s.set_value(name.to_owned(), window, cx));
            form.url
                .update(cx, |s, cx| s.set_value(url.to_owned(), window, cx));
            form.timeout.update(cx, |s, cx| {
                s.set_value(kind.default_timeout_seconds().to_string(), window, cx);
            });
            form.authentication.update(cx, |s, cx| {
                s.set_selected_value(&auth_value(auth).to_owned(), window, cx);
            });
        }
        cx.notify();
    }

    pub(crate) fn submit_connection(&mut self, test: bool, cx: &mut Context<Self>) {
        let Some(form) = &self.connection_form else {
            return;
        };
        match form.read(cx) {
            Ok((connection, credential)) => {
                self.state.error = None;
                if test {
                    self.send(
                        ModelCommand::TestConnection {
                            connection,
                            credential,
                        },
                        cx,
                    );
                } else {
                    match &credential {
                        CredentialChange::Replace(secret) => {
                            self.last_saved_previews
                                .insert(connection.id.clone(), secret.masked_preview());
                        }
                        CredentialChange::Remove => {
                            self.last_saved_previews.remove(&connection.id);
                        }
                        CredentialChange::Keep => {}
                    }
                    self.pending_save = Some(connection.id.clone());
                    self.send(
                        ModelCommand::SaveConnection {
                            connection,
                            credential,
                        },
                        cx,
                    );
                }
            }
            Err(error) => {
                self.state.error = Some(error.0);
                cx.notify();
            }
        }
    }

    pub(crate) fn render_connection_form(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let form = self
            .connection_form
            .as_ref()
            .expect("rendered only when open");
        let kind = read_protocol(
            form.protocol
                .read(cx)
                .selected_value()
                .map_or("compatible", String::as_str),
        );
        let hint = match kind {
            ProviderKind::OpenRouter => "Usually https://openrouter.ai/api/v1.",
            ProviderKind::Ollama => {
                "Install Ollama once. Sovra starts its server when you test, refresh, download or use a local model. The address is usually http://localhost:11434."
            }
            ProviderKind::OpenAiCompatible => {
                "Start the server and load a model in that program, then copy its address here (usually ending in /v1). Add its key only if authentication is enabled."
            }
            ProviderKind::Anthropic => "Usually https://api.anthropic.com.",
        };
        let credential_hint = if form.original.has_credential {
            "A key is already saved. Leave this empty to keep it, or paste a new one to replace it."
        } else if form.original.environment_credential {
            "A key from this computer's system settings is being used. Paste one here only to override it."
        } else {
            "A connection key (API key) lets Sovra use this service. Paste the key the service gives you, or leave empty if it does not require one."
        };
        let title = if self
            .state
            .connections
            .iter()
            .any(|c| c.id == form.original.id)
        {
            "Edit connection"
        } else {
            "Connect a service"
        };
        let mut content = if self.connections_page {
            v_flex()
                .id("model-connection-form")
                .aria_label("Connection setup")
                .test_support()
                .w_full()
                .min_w_0()
                .gap(t.space.medium)
                .max_w(t.layout.reading_width)
        } else {
            v_flex()
                .id("model-connection-form")
                .role(gpui_kit::Role::ScrollView)
                .aria_label("Connection setup")
                .test_support()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .gap(t.space.medium)
                .max_w(t.layout.reading_width)
        }
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .child(div().sovra_text(TextRole::SectionTitle, cx).child(title))
                .children((!self.connections_page).then(|| back_button(cx))),
        )
        .child(caption(
            "What are you connecting to? Pick one to fill in the details for you.",
            cx,
        ))
        .child(
            h_flex().flex_wrap().gap(t.space.compact).children(
                sovra_core::models::CONNECTION_PRESETS
                    .iter()
                    .copied()
                    .enumerate()
                    .map(|(index, preset)| {
                        let sovra_core::models::ConnectionPreset {
                            name,
                            kind,
                            url,
                            authentication: auth,
                            streaming,
                            token_limit_field,
                        } = preset;
                        design::button(("connection-preset", index), name, cx)
                            .small()
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.preset(name, kind, url, auth, window, cx);
                                if let Some(form) = &mut view.connection_form {
                                    form.original.streaming = streaming;
                                    form.original.token_limit_field = token_limit_field;
                                }
                            }))
                    }),
            ),
        )
        .child(field(
            "connection-name",
            "Name",
            &form.name,
            "Anything that helps you recognise it, like “Home computer”.",
            cx,
        ))
        .child(field("connection-url", "Address", &form.url, hint, cx))
        .child(field(
            "connection-key",
            "Key (only if the service gave you one)",
            &form.key,
            credential_hint,
            cx,
        ));
        if form.original.has_credential {
            content = content.child(
                Checkbox::new("connection-clear-key")
                    .cursor_pointer()
                    .label("Remove the saved key")
                    .checked(form.clear_key)
                    .on_click(cx.listener(|view, checked, _, cx| {
                        if let Some(form) = &mut view.connection_form {
                            form.clear_key = *checked;
                        }
                        cx.notify();
                    })),
            );
        }
        content = content.child(
            h_flex().child(
                design::button(
                    "connection-more-options",
                    if form.more_options {
                        "Hide technical options"
                    } else {
                        "Show technical options"
                    },
                    cx,
                )
                .ghost()
                .small()
                .on_click(cx.listener(|view, _, _, cx| {
                    if let Some(form) = &mut view.connection_form {
                        form.more_options = !form.more_options;
                    }
                    cx.notify();
                })),
            ),
        );
        if form.more_options {
            let service_type_label = match kind {
                ProviderKind::OpenRouter => "OpenRouter",
                ProviderKind::Ollama => "Ollama",
                ProviderKind::OpenAiCompatible => "OpenAI compatible",
                ProviderKind::Anthropic => "Anthropic Messages",
            };
            let auth_label = match form
                .authentication
                .read(cx)
                .selected_value()
                .map_or("none", String::as_str)
            {
                "bearer" => "Bearer API key",
                "api-key" => "x-api-key header",
                _ => "No authentication",
            };
            content = content
                .child(
                    v_flex()
                        .gap(t.space.compact)
                        .child(caption("Service type", cx))
                        .child(named_select_control(
                            &form.protocol,
                            "Service type",
                            setting_label("Service type", service_type_label).into(),
                            "Choose a type",
                            cx,
                        )),
                )
                .child(
                    v_flex()
                        .gap(t.space.compact)
                        .child(caption("How the key is sent", cx))
                        .child(named_select_control(
                            &form.authentication,
                            "How the key is sent",
                            setting_label("How the key is sent", auth_label).into(),
                            "Choose how the key is sent",
                            cx,
                        )),
                )
                .child(field(
                    "connection-timeout",
                    "Wait time (seconds)",
                    &form.timeout,
                    "How long to wait when the AI goes quiet: 5–600 seconds. A reply that keeps working can take longer. Chat on this computer allows at least 600 seconds for the model to load.",
                    cx,
                ));
            if matches!(kind, ProviderKind::OpenAiCompatible | ProviderKind::Ollama) {
                content = content.child(
                    Checkbox::new("connection-streaming").cursor_pointer()
                        .label("Show the reply as it arrives")
                        .checked(form.original.streaming)
                        .on_click(cx.listener(|view, checked, _, cx| {
                            if let Some(form) = &mut view.connection_form { form.original.streaming = *checked; }
                            cx.notify();
                        }))
                ).child(caption("Turn this off if the server only supports complete replies, such as GPT4All.", cx));
                content = content
                    .child(
                        Checkbox::new("connection-legacy-max-tokens")
                            .cursor_pointer()
                            .label("Use max_tokens for the reply limit")
                            .checked(form.original.token_limit_field == TokenLimitField::MaxTokens)
                            .on_click(cx.listener(|view, checked, _, cx| {
                                if let Some(form) = &mut view.connection_form {
                                    form.original.token_limit_field = if *checked {
                                        TokenLimitField::MaxTokens
                                    } else {
                                        TokenLimitField::MaxCompletionTokens
                                    };
                                }
                                cx.notify();
                            })),
                    )
                    .child(caption(
                        "For servers that reject max_completion_tokens, such as GPT4All.",
                        cx,
                    ));
                content = content.child(field(
                    "connection-key-header",
                    "Key header name",
                    &form.key_header,
                    "Only change this if the service's instructions tell you to. Usually x-api-key.",
                    cx,
                ));
            }
            if matches!(kind, ProviderKind::OpenAiCompatible) {
                content = content
                    .child(field(
                        "connection-organization",
                        "Organization ID",
                        &form.organization,
                        "Only if your service asks for one.",
                        cx,
                    ))
                    .child(field(
                        "connection-project",
                        "Project ID",
                        &form.project,
                        "Only if your service asks for one.",
                        cx,
                    ));
            }
        }
        content
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button("connection-save", "Save", cx)
                            .disabled(self.pending_save.is_some())
                            .on_click(cx.listener(|view, _, _, cx| view.submit_connection(false, cx))),
                    )
                    .child(
                        design::button("connection-test", "Check connection", cx)
                            .disabled(self.state.busy)
                            .on_click(cx.listener(|view, _, _, cx| view.submit_connection(true, cx))),
                    ),
            )
            .child(caption(
                "“Check connection” only makes sure Sovra can reach the service. It doesn't send a message or cost anything.",
                cx,
            ))
    }

    pub(crate) fn render_connections(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        v_flex()
            .id("model-connections")
            .role(gpui_kit::Role::ScrollView)
            .aria_label("Connected AI services")
            .test_support()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(t.space.small)
            .child(Self::connections_header(cx))
            .children(self.connection_cards(cx))
    }

    pub(crate) fn connections_header(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        v_flex()
            .gap(t.space.compact)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(div().sovra_text(TextRole::SectionTitle, cx).child("Connected services"))
                    .child(
                        design::primary_button("connection-add", "Add connection", cx).on_click(
                            cx.listener(|view, _, window, cx| view.open_connection(None, window, cx)),
                        ),
                    ),
            )
            .child(caption(
                "Each connection is a place Sovra can get AI from. Removing one never deletes anything from that service.",
                cx,
            ))
    }

    pub(crate) fn connection_cards(&self, cx: &mut Context<Self>) -> Vec<gpui_kit::AnyElement> {
        let t = design::tokens(cx);
        let mut cards = Vec::new();
        for (index, connection) in self.state.connections.iter().enumerate() {
            let edit = connection.clone();
            let refresh_id = connection.id.clone();
            let remove_id = connection.id.clone();
            let manual_id = connection.id.clone();
            let unchecked = || match &connection.problem {
                // Kept in the list so it can be fixed or removed, never used.
                Some(problem) => {
                    format!("Can't be used as it is · {problem} Choose Edit to fix it, or Remove.")
                }
                None => "Not checked yet".to_owned(),
            };
            let status =
                self.state
                    .catalogs
                    .get(&connection.id)
                    .map_or_else(unchecked, |catalog| {
                        if catalog.loading {
                            "Checking…".to_owned()
                        } else if catalog.error.is_some() {
                            "Can't connect right now · choose Edit to fix it".to_owned()
                        } else {
                            let count = catalog.snapshot.models.len();
                            format!(
                                "{count} AI model{} available{}",
                                if count == 1 { "" } else { "s" },
                                if catalog.cached {
                                    " · last known list"
                                } else {
                                    ""
                                }
                            )
                        }
                    });
            let key_status = if connection.has_credential {
                self.active_key_preview(connection).map_or_else(
                    || "Key saved on this computer".to_owned(),
                    |preview| format!("Key saved on this computer · Active key: {preview}"),
                )
            } else if connection.environment_credential {
                self.active_key_preview(connection).map_or_else(
                    || "Key from this computer's system settings".to_owned(),
                    |preview| format!("Key from system settings · Active key: {preview}"),
                )
            } else {
                "No key".to_owned()
            };
            let mut card = v_flex()
                .id(("connection-card", index))
                .test_support()
                .p(t.space.medium)
                .gap(t.space.small)
                .sovra_surface(Surface::Matte, cx)
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(t.space.small)
                        .justify_between()
                        .child(
                            v_flex()
                                .gap(t.space.compact)
                                .child(
                                    div()
                                        .id(("connection-card-name", index))
                                        .test_support()
                                        .role(gpui_kit::Role::Heading)
                                        .aria_label(connection.name.clone())
                                        .sovra_text(TextRole::SectionTitle, cx)
                                        .child(connection.name.clone()),
                                )
                                .child(
                                    caption(status.clone(), cx)
                                        .id(("connection-card-status", index))
                                        .test_support()
                                        .aria_label(status),
                                )
                                .child(
                                    caption(key_status.clone(), cx)
                                        .id(("connection-card-key-status", index))
                                        .test_support()
                                        .aria_label(key_status),
                                ),
                        )
                        .child(
                            design::button(("connection-edit", index), "Edit", cx)
                                .accessibility_label(format!("Edit {}", connection.name))
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.open_connection(Some(edit.clone()), window, cx);
                                })),
                        ),
                )
                .child(
                    caption(connection.base_url.clone(), cx)
                        .id(("connection-card-url", index))
                        .test_support()
                        .aria_label(connection.base_url.clone()),
                );
            let mut actions = h_flex().flex_wrap().gap(t.space.compact).child(
                design::button(("connection-refresh", index), "Refresh list", cx)
                    .accessibility_label(format!("Refresh {}", connection.name))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.send(
                            ModelCommand::Refresh {
                                connection_id: refresh_id.clone(),
                            },
                            cx,
                        );
                    })),
            );
            if connection.kind != ProviderKind::OpenRouter {
                actions = actions.child(
                    design::button(("manual-model-add", index), "Add a model by name", cx)
                        .accessibility_label(format!("Add a model to {}", connection.name))
                        .ghost()
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.open_manual_model(&manual_id, window, cx);
                        })),
                );
            }
            actions = actions.child(
                design::button(("connection-remove", index), "Remove", cx)
                    .accessibility_label(format!("Remove {}", connection.name))
                    .ghost()
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.delete_confirmation = Some(remove_id.clone());
                        cx.notify();
                    })),
            );
            card = card.child(actions);
            if self.delete_confirmation.as_deref() == Some(&connection.id) {
                let id = connection.id.clone();
                let warning = "Remove this connection and its saved key? Nothing is deleted from the service itself.";
                card = card
                    .child(
                        caption(warning, cx)
                            .id(("connection-confirm-note", index))
                            .test_support()
                            .aria_label(warning)
                            .text_color(cx.theme().warning),
                    )
                    .child(
                        h_flex()
                            .gap(t.space.small)
                            .child(
                                design::button(("connection-confirm-remove", index), "Remove", cx)
                                    .accessibility_label(format!(
                                        "Confirm removing {}",
                                        connection.name
                                    ))
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.send(
                                            ModelCommand::DeleteConnection { id: id.clone() },
                                            cx,
                                        );
                                        view.delete_confirmation = None;
                                    })),
                            )
                            .child(
                                design::button(("connection-cancel-remove", index), "Keep it", cx)
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.delete_confirmation = None;
                                        cx.notify();
                                    })),
                            ),
                    );
            }
            cards.push(card.into_any_element());
        }
        cards
    }

    pub(crate) fn open_manual_model(
        &mut self,
        connection_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.manual_form = Some(ManualModelForm {
            connection_id: connection_id.to_owned(),
            id: input("", "Exact ID from your server", false, window, cx),
            name: input("", "Optional display name", false, window, cx),
            context: input("", "Unknown", false, window, cx),
            tools: false,
            inputs: ["text".into()].into_iter().collect(),
        });
        self.state.error = None;
        cx.notify();
    }

    fn save_manual_model(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.manual_form else {
            return;
        };
        let context = form.context.read(cx).value();
        let context_length = if context.trim().is_empty() {
            None
        } else {
            let Some(context) = context
                .trim()
                .parse::<u64>()
                .ok()
                .filter(|value| *value > 0)
            else {
                self.state.error = Some(
                    "Context length must be a positive number of tokens, or left blank.".into(),
                );
                cx.notify();
                return;
            };
            Some(context)
        };
        let model = ModelInfo {
            id: form.id.read(cx).value().trim().to_owned(), name: form.name.read(cx).value().trim().to_owned(),
            author: "Custom".into(), description: "Manually configured chat model. Capabilities and context are supplied by you; pricing is not reported.".into(),
            context_length, input_modalities:form.inputs.iter().cloned().collect(),output_modalities:vec!["text".into()],
            supported_parameters: if form.tools { vec!["tools".into()] } else { Vec::new() }, manual:true, details_loaded:true,
            ..ModelInfo::default()
        };
        self.pending_save = Some(form.connection_id.clone());
        self.send(
            ModelCommand::AddManualModel {
                connection_id: form.connection_id.clone(),
                model: Box::new(model),
            },
            cx,
        );
    }

    pub(crate) fn render_manual_form(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let form = self.manual_form.as_ref().expect("manual form is open");
        v_flex().id("manual-model-form").role(gpui_kit::Role::ScrollView).aria_label("Add model").test_support().flex_1().min_h_0().overflow_y_scroll().gap(t.space.medium).max_w(t.layout.reading_width)
            .child(div().sovra_text(TextRole::SectionTitle,cx).child("Add a model by name"))
            .child(caption("Use this if a model you know is there doesn't show up in the list. Type its name exactly as the service shows it.",cx))
            .child(field("manual-model-id","Model name on the service",&form.id,"Copy it exactly, for example qwen3:8b.",cx))
            .child(field("manual-model-name","Friendly name",&form.name,"Optional. What Sovra should call it.",cx))
            .child(field("manual-model-context","Memory size (tokens)",&form.context,"Optional. How much text the model can keep in mind at once. Leave empty if you don't know.",cx))
            .child(caption("What can this model read? Select only the inputs your service says it supports.",cx))
            .children([( "image", "Pictures" ), ( "audio", "Audio recordings" ), ( "video", "Videos" )].into_iter().enumerate().map(|(index, (modality, label))| {
                Checkbox::new(("manual-model-input", index)).cursor_pointer().label(label).checked(form.inputs.contains(modality))
                    .on_click(cx.listener(move |view, checked, _, cx| {
                        if let Some(form) = &mut view.manual_form {
                            if *checked { form.inputs.insert(modality.into()); } else { form.inputs.remove(modality); }
                        }
                        cx.notify();
                    }))
            }))
            .child(Checkbox::new("manual-model-tools").cursor_pointer().label("This model can use tools").checked(form.tools)
                .on_click(cx.listener(|view,checked,_,cx| { if let Some(form) = &mut view.manual_form { form.tools = *checked; } cx.notify(); })))
            .child(h_flex().gap(t.space.small)
                .child(design::primary_button("manual-model-save","Add model",cx).disabled(self.pending_save.is_some()).on_click(cx.listener(|view,_,_,cx| view.save_manual_model(cx))))
                .child(design::button("manual-model-cancel","Cancel",cx).on_click(cx.listener(|view,_,_,cx| { view.manual_form = None; cx.notify(); }))))
    }

    pub(crate) fn render_download(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let selected_id = self.download_connection.read(cx).selected_value().cloned();
        let download_label = selected_id
            .as_deref()
            .and_then(|id| {
                self.state
                    .connections
                    .iter()
                    .find(|c| c.id == id)
                    .map(|c| c.name.as_str())
            })
            .unwrap_or("Choose where to download");
        let installed_ids: std::collections::BTreeSet<String> = selected_id
            .as_deref()
            .and_then(|id| self.state.catalogs.get(id))
            .map(|catalog| {
                catalog
                    .snapshot
                    .models
                    .iter()
                    .map(|model| model.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        let has_ollama = selected_id.is_some();
        let query = self.library_search.read(cx).value().to_string();
        let entries = self.state.ollama_library.matching(
            &query,
            self.library_only_fits,
            self.library_chat_only,
            self.state.hardware.as_ref(),
            &installed_ids,
        );
        let mut panel = v_flex()
            .id("ollama-download-panel")
            .test_support()
            .p(t.space.small)
            .gap(t.space.compact)
            .sovra_surface(Surface::Subtle, cx)
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .justify_between()
                    .items_center()
                    .gap(t.space.compact)
                    .child(caption("Download a model to run on this computer", cx))
                    .child(
                        design::button(
                            "ollama-library-refresh",
                            if self.state.ollama_library.loading {
                                "Refreshing…"
                            } else {
                                "Refresh library"
                            },
                            cx,
                        )
                        .ghost()
                        .small()
                        .disabled(self.state.ollama_library.loading)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.send(ModelCommand::RefreshOllamaLibrary, cx);
                        })),
                    ),
            );
        if let Some(hw) = &self.state.hardware {
            let summary = hw.local_model_summary();
            panel = panel.child(
                caption(summary.clone(), cx)
                    .id("ollama-hardware-summary")
                    .test_support()
                    .aria_label(summary),
            );
        }
        if let Some(progress) = &self.state.pull_progress {
            panel = panel.child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .justify_between()
                    .items_center()
                    .gap(t.space.compact)
                    .child(caption(progress.clone(), cx))
                    .child(
                        design::button("ollama-cancel-pull", "Cancel download", cx)
                            .ghost()
                            .small()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.send(ModelCommand::CancelPull, cx);
                            })),
                    ),
            );
        }
        panel = panel.child(
            h_flex()
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .child(
                    Input::new(&self.library_search)
                        .id("ollama-library-search")
                        .aria_label("Search Ollama models to download")
                        .flex_1()
                        .min_w(t.layout.filter_width),
                )
                .child(
                    Checkbox::new("ollama-library-only-fits")
                        .cursor_pointer()
                        .label("Only models that fit this PC")
                        .checked(self.library_only_fits)
                        .on_click(cx.listener(|view, checked, _, cx| {
                            view.library_only_fits = *checked;
                            view.library_shown = 12;
                            cx.notify();
                        })),
                )
                .child(
                    Checkbox::new("ollama-library-chat-only")
                        .cursor_pointer()
                        .label("Chat models only")
                        .checked(self.library_chat_only)
                        .on_click(cx.listener(|view, checked, _, cx| {
                            view.library_chat_only = *checked;
                            view.library_shown = 12;
                            cx.notify();
                        })),
                ),
        );
        if self.state.ollama_library.loading && self.state.ollama_library.models.is_empty() {
            panel = panel.child(caption("Loading Ollama's live model library…", cx));
        } else if let Some(error) = &self.state.ollama_library.error
            && self.state.ollama_library.models.is_empty()
        {
            panel = panel.child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .child(caption(error.clone(), cx).text_color(cx.theme().warning))
                    .child(
                        design::button("ollama-library-retry", "Retry", cx)
                            .small()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.send(ModelCommand::RefreshOllamaLibrary, cx);
                            })),
                    ),
            );
        } else if !self.state.ollama_library.models.is_empty() {
            let total = entries.len();
            let shown = total.min(self.library_shown);
            let scope_note = if self.library_only_fits && self.state.hardware.is_some() {
                "that fit this PC"
            } else {
                "from ollama.com/library"
            };
            let count_text = if total == 0 {
                "No Ollama library models match your search and filters.".to_owned()
            } else {
                format!("Showing {shown} of {total} models {scope_note}")
            };
            panel = panel.child(
                caption(count_text.clone(), cx)
                    .id("ollama-library-count")
                    .test_support()
                    .aria_label(count_text),
            );
            let mut list = v_flex()
                .id("ollama-library-list")
                .role(gpui_kit::Role::ScrollView)
                .aria_label("Downloadable Ollama models")
                .test_support()
                .w_full()
                .max_h(t.layout.notification_panel_max_height)
                .overflow_y_scroll()
                .gap(t.space.compact);
            let pulling = self.state.pull_progress.is_some();
            let mut button_index = 0_usize;
            for (index, entry) in entries.iter().take(shown).enumerate() {
                let mut caps = h_flex().flex_wrap().items_center().gap(t.space.compact);
                caps = caps.child(
                    div()
                        .id(("ollama-library-name", index))
                        .test_support()
                        .aria_label(entry.name.clone())
                        .sovra_text(TextRole::Body, cx)
                        .child(entry.name.clone()),
                );
                for cap in &entry.capabilities {
                    let label = match cap.as_str() {
                        "tools" => "Tools",
                        "thinking" => "Thinks",
                        "vision" => "Vision",
                        "audio" => "Audio",
                        "embedding" => "Embeddings",
                        "decision" => "Decision",
                        other => other,
                    };
                    caps = caps.child(crate::models_view::pill(label, cx));
                }
                let mut variants_row = h_flex().flex_wrap().gap(t.space.compact);
                for variant in &entry.variants {
                    let size_note =
                        variant
                            .estimated_disk_bytes
                            .map_or_else(String::new, |bytes| {
                                if bytes < 1_000_000_000 {
                                    format!("~{} MB", (bytes / 1_000_000).max(1))
                                } else {
                                    format!(
                                        "~{} GB",
                                        bytes.saturating_add(500_000_000) / 1_000_000_000
                                    )
                                }
                            });
                    let label = if variant.installed {
                        format!("✓ {} Installed", variant.size_label)
                    } else if !size_note.is_empty() {
                        format!(
                            "{} ({size_note} · {})",
                            variant.size_label,
                            variant.fit.short_label()
                        )
                    } else {
                        format!("Download {}", variant.size_label)
                    };
                    let target_connection = selected_id.clone();
                    let target_tag = variant.tag.clone();
                    let idx = button_index;
                    button_index += 1;
                    let btn = design::button(("ollama-library-pull", idx), label.clone(), cx)
                        .small()
                        .accessibility_label(if variant.installed {
                            format!("{} is already installed", variant.tag)
                        } else {
                            format!("Download {}", variant.tag)
                        })
                        .disabled(variant.installed || pulling || !has_ollama)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if let Some(connection_id) = target_connection.clone() {
                                view.send(
                                    ModelCommand::PullOllama {
                                        connection_id,
                                        model: target_tag.clone(),
                                    },
                                    cx,
                                );
                            }
                        }));
                    variants_row = variants_row.child(btn);
                }
                let mut card = v_flex()
                    .id(("ollama-library-card", index))
                    .test_support()
                    .w_full()
                    .p(t.space.compact)
                    .gap(t.space.compact)
                    .sovra_surface(Surface::Matte, cx)
                    .child(caps);
                if !entry.description.is_empty() {
                    card = card.child(caption(entry.description.clone(), cx));
                }
                card = card.child(variants_row);
                list = list.child(card);
            }
            if total > shown {
                list = list.child(
                    design::button("ollama-library-show-more", "Show more models", cx)
                        .ghost()
                        .small()
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.library_shown = view.library_shown.saturating_add(12);
                            cx.notify();
                        })),
                );
            }
            panel = panel.child(list);
        }
        panel = panel
            .child(caption("Or type any Ollama model name:", cx))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.compact)
                    .child(
                        named_select_control(
                            &self.download_connection,
                            "Download to",
                            setting_label("Download to", download_label).into(),
                            "Choose where to download",
                            cx,
                        )
                        .w(t.layout.filter_width),
                    )
                    .child(
                        Input::new(&self.download_name)
                            .id("ollama-model-tag")
                            .aria_label("Name of the model to download")
                            .flex_1(),
                    )
                    .child(
                        design::button("ollama-pull", "Download", cx)
                            .disabled(self.state.pull_progress.is_some())
                            .on_click(cx.listener(|view, _, _, cx| {
                                if let Some(connection_id) =
                                    view.download_connection.read(cx).selected_value().cloned()
                                {
                                    let model = view.download_name.read(cx).value().to_string();
                                    view.send(
                                        ModelCommand::PullOllama {
                                            connection_id,
                                            model,
                                        },
                                        cx,
                                    );
                                } else {
                                    view.state.error = Some(
                                        "Set up the AI on this computer from Connections first."
                                            .into(),
                                    );
                                    cx.notify();
                                }
                            })),
                    ),
            )
            .child(caption(
                "Model list updates live from ollama.com/library. Downloads can be several gigabytes and finished models appear below.",
                cx,
            ));
        panel
    }
}
