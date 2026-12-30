//! State-aware model setup and a focused home for the current chat choice.

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, button::ButtonVariants as _,
    h_flex, input::Input, v_flex,
};
use gpui_kit::{
    App, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _,
};
use sovra_core::models::{ModelCommand, ModelInfo, ModelKey, RecommendedModelCard, SetupStage};

use crate::ai_tiers_view::{heading, said};
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::models_view::{GoToChat, ModelsView, StartSystemTour, caption, pill};

/// How many other models "Change model" lists before "Show more".
pub(crate) const CHANGE_PAGE: usize = 30;

/// One chat model a person can switch to, with the everyday facts beside its name.
#[derive(Clone)]
pub(crate) struct ListedChatModel {
    pub(crate) key: ModelKey,
    pub(crate) name: String,
    pub(crate) choice_label: String,
    pub(crate) search_text: String,
    price: String,
    good_for: String,
}

fn model_fact(
    id: impl Into<gpui_kit::ElementId>,
    text: String,
    muted: bool,
    cx: &App,
) -> impl IntoElement {
    let color = if muted {
        design::tokens(cx).text_secondary
    } else {
        cx.theme().foreground
    };
    div()
        .id(id)
        .test_support()
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .aria_label(text.clone())
        .sovra_text(TextRole::Body, cx)
        .text_color(color)
        .child(text)
}

/// The words on the card are the only things a person can search: name, price,
/// and the plain sentence. A hidden id is not one of those words.
fn change_query_matches(model: &ListedChatModel, query: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    let query = query.to_lowercase();
    model.name.to_lowercase().contains(&query)
        || model.price.to_lowercase().contains(&query)
        || model.good_for.to_lowercase().contains(&query)
}

fn choice_name(id: impl Into<gpui_kit::ElementId>, name: String, cx: &App) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .aria_label(name.clone())
        .sovra_text(TextRole::Body, cx)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().foreground)
        .child(name)
}

impl ModelsView {
    pub(crate) fn open_selected_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prepare_selected_connection(window, cx) {
            self.setup_flow = true;
            cx.emit(crate::models_view::OpenConnections {
                kind: self.open_kind,
                keep_editor: true,
            });
        } else {
            self.open_model_home(cx);
        }
    }

    /// Opens the editor for the AI that is already chosen, without leaving the view.
    pub(crate) fn prepare_selected_connection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(connection) = self
            .state
            .preferences
            .active
            .as_ref()
            .and_then(|key| {
                self.state
                    .connections
                    .iter()
                    .find(|connection| connection.id == key.connection_id)
            })
            .cloned()
        else {
            return false;
        };
        let kind = match connection.kind {
            sovra_core::models::ProviderKind::OpenRouter => sovra_core::CatalogueKind::OnlineAi,
            sovra_core::models::ProviderKind::Ollama => sovra_core::CatalogueKind::LocalAi,
            sovra_core::models::ProviderKind::OpenAiCompatible
            | sovra_core::models::ProviderKind::Anthropic => {
                sovra_core::CatalogueKind::CompatibleService
            }
        };
        self.connections_page = true;
        self.settings_open = false;
        self.home_open = false;
        self.open_kind = Some(kind);
        if kind == sovra_core::CatalogueKind::LocalAi && connection.is_ready() {
            self.connection_form = None;
            self.form_subscriptions.clear();
            cx.notify();
            return true;
        }
        self.open_model_key(connection, None, window, cx);
        true
    }

    fn provider_keys(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        use sovra_core::models::{Authentication, CONNECTION_PRESETS};
        let mut row = h_flex()
            .id("models-provider-keys")
            .test_support()
            .flex_wrap()
            .gap(design::tokens(cx).space.small);
        for connection in self
            .state
            .connections
            .iter()
            .filter(|c| c.authentication != Authentication::None)
        {
            let connection = connection.clone();
            let label = format!("{} API key", connection.name);
            row = row.child(
                design::button(format!("models-key-{}", connection.id), label, cx).on_click(
                    cx.listener(move |view, _, window, cx| {
                        view.open_model_key(connection.clone(), None, window, cx);
                    }),
                ),
            );
        }
        for preset in CONNECTION_PRESETS.iter().filter(|preset| {
            preset.authentication != Authentication::None
                && !self.state.connections.iter().any(|c| {
                    c.kind == preset.kind
                        && c.authentication != Authentication::None
                        && c.base_url.trim_end_matches('/') == preset.url.trim_end_matches('/')
                })
        }) {
            row = row.child(
                design::button(
                    format!("models-key-preset-{}", preset.name),
                    format!("{} API key", preset.name),
                    cx,
                )
                .disabled(!self.state.loaded)
                .on_click(cx.listener(move |view, _, window, cx| {
                    let mut connection = view.new_connection(preset.kind);
                    connection.name = preset.name.into();
                    connection.base_url = preset.url.into();
                    connection.authentication = preset.authentication;
                    connection.streaming = preset.streaming;
                    connection.token_limit_field = preset.token_limit_field;
                    view.open_model_key(connection, None, window, cx);
                })),
            );
        }
        row
    }

    pub(crate) fn open_model_home(&mut self, cx: &mut Context<Self>) {
        self.home_open = true;
        self.choosing_purpose = None;
        self.settings_open = false;
        self.connections_page = false;
        self.open_kind = None;
        self.connections_open = false;
        self.connection_form = None;
        self.manual_form = None;
        self.form_subscriptions.clear();
        self.selected = None;
        self.compare_open = false;
        // The home opens from its top, where **Your chat AI** is, also when it was
        // left scrolled down.
        self.home_scroll.set_offset(gpui_kit::Point::default());
        cx.notify();
    }

    /// Chat models on connections that can be used now, ordered by name. Built
    /// when the services or their model lists change, and shared until then.
    pub(crate) fn switchable_chat_models(&self) -> std::rc::Rc<Vec<ListedChatModel>> {
        let revision = self.catalog_revision();
        let mut cache = self.listed_chat.borrow_mut();
        if let Some((at, models)) = cache.as_ref()
            && *at == revision
        {
            return models.clone();
        }
        #[cfg(test)]
        self.chat_list_builds.set(self.chat_list_builds.get() + 1);
        let models = std::rc::Rc::new(self.build_switchable_chat_models());
        *cache = Some((revision, models.clone()));
        models
    }

    /// The suggestion cards, built when the services or their model lists change.
    fn recommended_cards(&self) -> std::rc::Rc<Vec<RecommendedModelCard>> {
        let revision = self.catalog_revision();
        let mut cache = self.recommended.borrow_mut();
        if let Some((at, cards)) = cache.as_ref()
            && *at == revision
        {
            return cards.clone();
        }
        let cards = std::rc::Rc::new(self.state.recommended_model_cards());
        *cache = Some((revision, cards.clone()));
        cards
    }

    fn build_switchable_chat_models(&self) -> Vec<ListedChatModel> {
        let mut choices = Vec::new();
        for connection in self
            .state
            .connections
            .iter()
            .filter(|connection| connection.is_ready())
        {
            if let Some(catalog) = self.state.catalogs.get(&connection.id) {
                choices.extend(
                    catalog
                        .snapshot
                        .models
                        .iter()
                        .filter(|info| info.can_chat())
                        .map(|info| (connection, info)),
                );
            }
        }
        // Disambiguate before filtering so a choice keeps its name as the query changes.
        let labels = sovra_core::code::readout::distinct_choice_names(
            &choices
                .iter()
                .map(|(connection, info)| (info.name.as_str(), connection.name.as_str()))
                .collect::<Vec<_>>(),
        );
        let mut models: Vec<_> = choices
            .into_iter()
            .zip(labels)
            .map(|((connection, info), choice_label)| ListedChatModel {
                key: info.key(&connection.id),
                name: info.name.clone(),
                search_text: format!(
                    "{} {} {}",
                    choice_label,
                    connection.name,
                    connection.kind.label()
                )
                .to_lowercase(),
                choice_label,
                price: info.plain_price(),
                good_for: info.plain_good_for(),
            })
            .collect();
        models.sort_by(|left, right| {
            (&left.name, &left.key.connection_id, &left.key.model_id).cmp(&(
                &right.name,
                &right.key.connection_id,
                &right.key.model_id,
            ))
        });
        models
    }

    pub(crate) fn choose_model(&mut self, key: &ModelKey, cx: &mut Context<Self>) {
        self.state.error = None;
        self.pending_activation = Some(key.clone());
        let command = self.choosing_purpose.map_or_else(
            || ModelCommand::Activate { key: key.clone() },
            |purpose| ModelCommand::AssignPurpose {
                purpose,
                key: Some(key.clone()),
            },
        );
        self.send(command, cx);
        if self.state.error.is_some() {
            self.pending_activation = None;
        }
    }

    fn render_setup_stepper(connected: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let (step1, step2) = if connected {
            ("✓ 1 · Connected", "● 2 · Pick your AI")
        } else {
            ("● 1 · Connect an AI service", "2 · Pick your AI")
        };
        h_flex()
            .id("models-setup-stepper")
            .test_support()
            .flex_wrap()
            .items_center()
            .gap(t.space.compact)
            .child(pill(step1, cx))
            .child(caption("→", cx))
            .child(pill(step2, cx))
            .child(caption("→ then you're chatting", cx))
    }

    fn render_recommendation_card(
        &self,
        index: usize,
        rec: &RecommendedModelCard,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let is_active = self.state.preferences.active.as_ref() == Some(&rec.key);
        let is_activating = self.pending_activation.as_ref() == Some(&rec.key);
        let price_text = self
            .state
            .model(&rec.key)
            .map_or_else(|| "Price not listed".to_owned(), ModelInfo::plain_price);
        let key = rec.key.clone();
        let button_label = if is_active {
            "Active"
        } else if is_activating {
            "Choosing…"
        } else {
            "Use this model"
        };
        // During setup the cards are the main action; afterwards they are suggestions.
        let button = if self.state.has_active_llm() {
            design::button(("models-home-rec-btn", index), button_label, cx)
        } else {
            design::primary_button(("models-home-rec-btn", index), button_label, cx)
        };

        let badge = rec.kind.badge();
        let summary = rec.kind.summary();
        let padding = if narrow {
            t.space.small
        } else {
            t.space.medium
        };
        v_flex()
            .id(("models-home-rec", index))
            .test_support()
            .w_full()
            .p(padding)
            .gap(t.space.small)
            .sovra_surface(
                if is_active {
                    Surface::NavActive
                } else {
                    Surface::Matte
                },
                cx,
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .justify_between()
                    .items_center()
                    .gap(t.space.compact)
                    .child(
                        h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(t.space.compact)
                            .child(
                                pill(badge, cx)
                                    .id(("models-home-rec-badge", index))
                                    .test_support()
                                    .aria_label(badge),
                            )
                            .child(
                                div()
                                    .id(("models-home-rec-name", index))
                                    .test_support()
                                    .aria_label(rec.name.clone())
                                    .sovra_text(TextRole::Body, cx)
                                    .child(rec.name.clone()),
                            ),
                    )
                    .child(
                        button
                            .small()
                            .disabled(is_active || self.pending_activation.is_some())
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.choose_model(&key, cx);
                            })),
                    ),
            )
            .child(
                caption(summary, cx)
                    .id(("models-home-rec-summary", index))
                    .test_support()
                    .aria_label(summary),
            )
            .child(
                div()
                    .id(("models-home-rec-price", index))
                    .test_support()
                    .aria_label(price_text.clone())
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(cx.theme().foreground)
                    .child(price_text),
            )
            .child(model_fact(
                ("models-home-rec-good-for", index),
                self.state.model(&rec.key).map_or_else(
                    || "What it is good for is not listed.".to_owned(),
                    ModelInfo::plain_good_for,
                ),
                true,
                cx,
            ))
    }

    pub(crate) fn render_model_home(
        &self,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let spacing = if narrow {
            t.space.small
        } else {
            t.space.medium
        };
        // In a narrow pane the header's three actions take the extra-small size, so
        // they do not push the next setup step below the visible page.
        let compact = |button: gpui_kit::component::button::Button| {
            if narrow {
                button.xsmall()
            } else {
                button.small()
            }
        };
        let stage = self.state.setup_stage();
        let any_connected = matches!(
            stage,
            SetupStage::NeedsModelSelection { .. } | SetupStage::Ready { .. }
        );
        let active = match &stage {
            SetupStage::Ready { active } => Some(active),
            _ => None,
        };
        // Only the "pick a model" step shows suggestions.
        let recommendations = if matches!(stage, SetupStage::NeedsModelSelection { .. }) {
            self.recommended_cards()
        } else {
            std::rc::Rc::new(Vec::new())
        };

        let mut content = v_flex()
            .id("models-home-column")
            .test_support()
            .w_full()
            .min_w_0()
            .max_w(t.layout.reading_width)
            .mx_auto()
            .gap(spacing)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .justify_between()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        design::page_header(
                            "Models",
                            "Choose the AI that answers your messages.",
                            cx,
                        )
                        .flex_1()
                        .min_w_0(),
                    )
                    .child(
                        h_flex()
                            .min_w_0()
                            .max_w_full()
                            .flex_wrap()
                            .justify_end()
                            .gap(t.space.compact)
                            // Once taken (or skipped), the tour lives only in Settings.
                            .when(
                                self.state.loaded && !self.state.preferences.onboarding_completed,
                                |row| {
                                    row.child(
                                        compact(design::button(
                                            "models-start-tour",
                                            "Take a tour",
                                            cx,
                                        ))
                                        .ghost()
                                        .on_click(
                                            cx.listener(|_, _, _, cx| cx.emit(StartSystemTour)),
                                        ),
                                    )
                                },
                            )
                            .child(
                                compact(design::button("models-api-keys", "API keys", cx))
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.connections_open = !view.connections_open;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                compact(design::button(
                                    "models-browse-all",
                                    "Browse all models",
                                    cx,
                                ))
                                .on_click(
                                    cx.listener(|view, _, _, cx| view.open_model_catalog(cx)),
                                ),
                            ),
                    ),
            )
            .children(
                (!narrow && active.is_none())
                    .then(|| Self::render_setup_stepper(any_connected, cx)),
            );

        if self.connections_open {
            content = content.child(self.provider_keys(cx));
        }
        if let Some(error) = &self.state.error {
            content = content.child(caption(error.clone(), cx).text_color(cx.theme().danger));
        }

        let mut next = v_flex()
            .w_full()
            .p(spacing)
            .gap(if narrow { t.space.snug } else { t.space.small })
            .sovra_surface(Surface::Subtle, cx);
        if !self.state.loaded {
            next = next.child(
                div()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child("Checking your saved setup…"),
            );
        } else if let Some(key) = active {
            let shown = self.state.model(key);
            let name = shown.map_or_else(|| key.model_id.clone(), |model| model.name.clone());
            let active_price =
                shown.map_or_else(|| "Price not listed".to_owned(), ModelInfo::plain_price);
            let active_good_for = shown.map_or_else(
                || "What it is good for is not listed.".to_owned(),
                ModelInfo::plain_good_for,
            );
            let choices = self.switchable_chat_models();
            let other_models = choices.iter().any(|choice| choice.key != *key);
            // The list is only searched while "Change model" is open, and comes a
            // page at a time: a big service lists hundreds of models.
            let on_page = self.change_shown.max(CHANGE_PAGE);
            let (alternatives, found) = if self.changing_active {
                let query = self.change_search.read(cx).value().to_string();
                let mut matching = choices
                    .iter()
                    .filter(|choice| choice.key != *key)
                    .filter(|choice| change_query_matches(choice, &query));
                let shown: Vec<ListedChatModel> =
                    matching.by_ref().take(on_page).cloned().collect();
                let found = shown.len() + matching.count();
                (shown, found)
            } else {
                (Vec::new(), 0)
            };
            let more = (found > on_page).then(|| {
                design::button(
                    "models-home-change-more",
                    format!("Show {} more", (found - on_page).min(CHANGE_PAGE)),
                    cx,
                )
                .small()
                .accessibility_label("Show more models")
                .on_click(cx.listener(|view, _, _, cx| {
                    view.change_shown = view.change_shown.max(CHANGE_PAGE) + CHANGE_PAGE;
                    cx.notify();
                }))
            });
            next = next.child(
                v_flex()
                    .id("models-home-active")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.small)
                    .child(said(
                        "models-home-active-status",
                        "Ready to answer in Chat",
                        cx,
                    ))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_ellipsis()
                            .id("models-home-active-name")
                            .test_support()
                            .aria_label(name.clone())
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child(name),
                    )
                    .child(model_fact(
                        "models-home-active-price",
                        active_price,
                        false,
                        cx,
                    ))
                    .child(model_fact(
                        "models-home-active-good-for",
                        active_good_for,
                        true,
                        cx,
                    ))
                    .child(caption(
                        "Used for new messages. Changing models starts a fresh AI conversation.",
                        cx,
                    ))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .flex_wrap()
                            .gap(t.space.small)
                            .child(
                                design::primary_button("models-home-chat", "Go to chat", cx)
                                    .on_click(cx.listener(|_, _, _, cx| cx.emit(GoToChat))),
                            )
                            .child(
                                design::button("models-home-change", if self.changing_active { "Cancel change" } else { "Change model" }, cx)
                                    .small()
                                    .accessibility_label("Change the selected AI")
                                    .toggled(self.changing_active)
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.changing_active = !view.changing_active;
                                        view.change_shown = CHANGE_PAGE;
                                        if view.changing_active {
                                            view.change_search.update(cx, |input, cx| {
                                                input.set_value(String::new(), window, cx);
                                            });
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
                    .children(self.changing_active.then(|| {
                        let listed = if other_models {
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap(t.space.small)
                                .child(
                                    Input::new(&self.change_search)
                                        .id("models-home-change-search")
                                        .aria_label("Search models")
                                        .cleanable(true)
                                        .w_full(),
                                )
                                .child(caption(
                                    "Estimated cost for a typical message. Your actual cost depends on how much you send and receive.",
                                    cx,
                                ))
                                .children(alternatives.is_empty().then(|| {
                                    caption(
                                        "Nothing matches that. Try a name, a price, or what it is good for.",
                                        cx,
                                    )
                                }))
                                .children(alternatives.into_iter().enumerate().map(
                                    |(index, listed)| {
                                        let ListedChatModel {
                                            key: choice,
                                            name,
                                            price,
                                            good_for,
                                            ..
                                        } = listed;
                                        let accessible =
                                            format!("Use {name}. {price}. {good_for}");
                                        v_flex()
                                            .w_full()
                                            .min_w_0()
                                            .p(t.space.small)
                                            .gap(t.space.compact)
                                            .sovra_surface(Surface::Matte, cx)
                                            .child(choice_name(
                                                ("models-home-change-name", index),
                                                name,
                                                cx,
                                            ))
                                            .child(model_fact(
                                                ("models-home-change-price", index),
                                                price,
                                                false,
                                                cx,
                                            ))
                                            .child(model_fact(
                                                ("models-home-change-good-for", index),
                                                good_for,
                                                true,
                                                cx,
                                            ))
                                            .child(
                                                design::button(
                                                    ("models-home-change-choice", index),
                                                    if self.pending_activation.as_ref() == Some(&choice) { "Choosing…" } else { "Use this model" },
                                                    cx,
                                                )
                                                .accessibility_label(accessible)
                                                .disabled(self.pending_activation.is_some())
                                                .w_full()
                                                .on_click(cx.listener(move |view, _, _, cx| {
                                                    view.choose_model(&choice, cx);
                                                })),
                                            )
                                    },
                                ))
                                .children(more)
                        } else {
                            v_flex().child(caption("No other models are listed yet.", cx))
                        };
                        listed.id("models-home-change-choices").test_support()
                    })),
            );
        } else if let SetupStage::NeedsModelKey {
            model_id,
            connection_name,
            ..
        } = &stage
        {
            let name = self
                .state
                .preferences
                .active
                .as_ref()
                .and_then(|key| self.state.model(key))
                .map_or_else(|| model_id.clone(), |model| model.name.clone());
            next = next
                .child(
                    div()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child(format!("Add your {connection_name} key")),
                )
                .child(caption(
                    format!(
                        "You chose {name}. Paste your {connection_name} key once and you'll go straight to the chat."
                    ),
                    cx,
                ))
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(
                            design::primary_button(
                                "models-home-add-key",
                                format!("Add {connection_name} key"),
                                cx,
                            )
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.open_selected_connection(window, cx);
                                view.setup_flow = true;
                            })),
                        )
                        .child(
                            design::button("models-home-pick-other", "Choose another model", cx)
                                .ghost()
                                .on_click(cx.listener(|view, _, _, cx| view.open_model_catalog(cx))),
                        ),
                );
        } else if let SetupStage::NeedsModelSelection {
            connected_service,
            key_preview,
        } = &stage
        {
            let key_summary = key_preview.as_ref().map_or_else(
                || format!("✓ {connected_service} is connected"),
                |preview| format!("✓ {connected_service} is connected ({preview})"),
            );
            next = next
                .child(
                    h_flex()
                        .id("models-home-step1-done")
                        .test_support()
                        .flex_wrap()
                        .justify_between()
                        .items_center()
                        .gap(t.space.compact)
                        .child(
                            div()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(cx.theme().success)
                                .child(key_summary),
                        )
                        .child(
                            design::button("models-home-change-key", "Change key", cx)
                                .small()
                                .ghost()
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.home_open = false;
                                    view.settings_open = true;
                                    cx.notify();
                                })),
                        ),
                )
                .children(self.state.active_problem.as_ref().map(|problem| {
                    caption(
                        format!("The AI you chose before can't answer right now: {problem}"),
                        cx,
                    )
                    .text_color(cx.theme().warning)
                }))
                .child(caption("STEP 2 OF 2", cx))
                .child(
                    div()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child("Pick a chat model"),
                )
                .child(caption(
                    "Any of these can chat with you. Press “Use this model” to start chatting; you can switch anytime here in Models.",
                    cx,
                ));
            if recommendations.is_empty() {
                let loading = self.state.catalogs.values().any(|c| c.loading);
                next = next.child(caption(
                    if loading {
                        "Loading the list of AIs…"
                    } else {
                        "No suggestions yet. Every model in the full list can chat, so you can pick from there, or check again."
                    },
                    cx,
                ));
            } else {
                next = next.children(
                    recommendations
                        .iter()
                        .enumerate()
                        .map(|(idx, rec)| self.render_recommendation_card(idx, rec, narrow, cx)),
                );
            }
            next = next.child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::button("models-home-choose", "See all chat models", cx)
                            .on_click(cx.listener(|view, _, _, cx| view.open_model_catalog(cx))),
                    )
                    .children(recommendations.is_empty().then(|| {
                        design::button("models-home-refresh", "Check again", cx)
                            .ghost()
                            .on_click(cx.listener(|view, _, _, cx| view.refresh_visible(cx)))
                    })),
            );
        } else {
            next = next
                .child(caption("STEP 1 OF 2 · CONNECT AN AI SERVICE", cx))
                .child(
                    div()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child("Connect your AI account"),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(
                            design::primary_button(
                                "models-home-connect",
                                "Add OpenRouter key",
                                cx,
                            )
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.setup_flow = true;
                                view.open_catalogue_kind(
                                    sovra_core::CatalogueKind::OnlineAi,
                                    window,
                                    cx,
                                );
                                // The shell moves to Connections after this click.
                                // The editor is already open, so it must stay.
                                cx.emit(crate::models_view::OpenConnections {
                                    kind: Some(sovra_core::CatalogueKind::OnlineAi),
                                    keep_editor: true,
                                });
                            })),
                        )
                        .child(
                            design::button(
                                "models-home-open-openrouter",
                                "Get an API key ↗",
                                cx,
                            )
                            .on_click(|_, _, cx| cx.open_url("https://openrouter.ai/keys")),
                        ),
                )
                .child(
                    div()
                        .sovra_text(TextRole::Body, cx)
                        .child("OpenRouter supplies the AI answers. Create an account and copy its connection key, then paste the key here. Some models are free; others charge for use."),
                )
                .child(caption(
                    "Create a key on OpenRouter, then choose Connect OpenRouter to add it here.",
                    cx,
                ));
        }

        // The simple part comes first: one AI and what to do with it, or the next
        // setup step.
        content = content.child(
            v_flex()
                .id("models-chat-ai")
                .test_support()
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .child(heading("models-chat-ai-title", "Your chat AI", cx))
                .child(next),
        );
        // How long it thinks and an AI per difficulty belong with a chat AI that
        // answers. During setup they wait below the steps that get one.
        let tiers = self
            .ai_tiers
            .as_ref()
            .and_then(gpui_kit::WeakEntity::upgrade);
        if active.is_some() {
            content = content.children(tiers.clone());
        }
        // Per-file AIs only matter once chat works; during setup they are a distraction.
        content = content.children(active.is_some().then(|| {
            v_flex()
                .w_full()
                .gap(t.space.compact)
                .child(
                    design::button(
                        "models-file-options",
                        if self.file_models_open {
                            "Hide file settings"
                        } else {
                            "Models for files (optional)"
                        },
                        cx,
                    )
                    .ghost()
                    .toggled(self.file_models_open)
                    .icon(if self.file_models_open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .justify_start()
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.file_models_open = !view.file_models_open;
                        cx.notify();
                    })),
                )
                .child(caption(
                    "Choose a different model for pictures, audio or documents when you need one.",
                    cx,
                ))
        }));
        content = content.children((active.is_some() && self.file_models_open).then(|| {
            v_flex()
                .w_full()
                .gap(t.space.small)
                .child(
                    div()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child("An AI for each kind of file"),
                )
                .child(caption(
                    "Choose once. Sovra will use the right AI when you add a file in chat.",
                    cx,
                ))
                .children(
                    sovra_core::files::ModelPurpose::ALL
                        .into_iter()
                        .enumerate()
                        .map(|(index, purpose)| {
                            let key = self.state.preferences.purposes.get(&purpose);
                            let name = key.map_or_else(
                                || {
                                    if self.state.preferences.file_model(purpose).is_some_and(
                                        |key| {
                                            self.state.model(key).is_some_and(|model| {
                                                self.state.connections.iter().any(|c| {
                                                    c.id == key.connection_id
                                                        && purpose.accepts(model, c.kind)
                                                })
                                            })
                                        },
                                    ) {
                                        "Uses your chat AI".to_owned()
                                    } else {
                                        "Choose when you need it".to_owned()
                                    }
                                },
                                |key| {
                                    self.state.model(key).map_or_else(
                                        || key.model_id.clone(),
                                        |model| model.name.clone(),
                                    )
                                },
                            );
                            h_flex()
                                .id(("model-purpose-card", index))
                                .test_support()
                                .w_full()
                                .flex_wrap()
                                .justify_between()
                                .items_center()
                                .gap(t.space.small)
                                .p(t.space.medium)
                                .sovra_surface(Surface::Subtle, cx)
                                .child(
                                    v_flex()
                                        .min_w_0()
                                        .gap(t.space.compact)
                                        .child(
                                            div()
                                                .id(("model-purpose-label", index))
                                                .test_support()
                                                .aria_label(purpose.label())
                                                .sovra_text(TextRole::Body, cx)
                                                .child(purpose.label()),
                                        )
                                        .child(
                                            caption(name.clone(), cx)
                                                .id(("model-purpose-model", index))
                                                .test_support()
                                                .aria_label(name),
                                        ),
                                )
                                .child(
                                    design::button(
                                        ("model-purpose", index),
                                        if key.is_some() { "Change" } else { "Choose AI" },
                                        cx,
                                    )
                                    .accessibility_label(format!(
                                        "Choose AI to {}",
                                        purpose.label().to_lowercase()
                                    ))
                                    .on_click(cx.listener(
                                        move |view, _, window, cx| {
                                            view.open_for_purpose(purpose, window, cx);
                                        },
                                    )),
                                )
                        }),
                )
        }));
        if matches!(stage, SetupStage::NeedsConnection) {
            content = content.child(
                v_flex()
                    .gap(t.space.small)
                    .child(
                        div()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child("Prefer local offline AI or another server?"),
                    )
                    .child(caption(
                        "Run free private models on your computer with Ollama, or connect any OpenAI-compatible server URL.",
                        cx,
                    ))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap(t.space.small)
                            .child(
                                design::button("models-home-local", "Use Ollama", cx)
                                    .ghost()
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.open_catalogue_kind(
                                            sovra_core::CatalogueKind::LocalAi,
                                            window,
                                            cx,
                                        );
                                        cx.emit(crate::models_view::OpenConnections {
                                            kind: Some(sovra_core::CatalogueKind::LocalAi),
                                            keep_editor: true,
                                        });
                                    })),
                            )
                            .child(
                                design::button(
                                    "models-home-other",
                                    "Connect a server",
                                    cx,
                                )
                                .ghost()
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.open_catalogue_kind(
                                        sovra_core::CatalogueKind::CompatibleService,
                                        window,
                                        cx,
                                    );
                                    cx.emit(crate::models_view::OpenConnections {
                                        kind: Some(sovra_core::CatalogueKind::CompatibleService),
                                        keep_editor: true,
                                    });
                                })),
                            ),
                    ),
            );
        }
        if active.is_none() {
            content = content.children(tiers);
        }
        content = content.child(
            v_flex()
                .id("models-browse-section")
                .test_support()
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .child(heading("models-browse-title", "Browse all models", cx))
                .child(said(
                    "models-browse-note",
                    "Every model from the services you connected, with its price and what it is good for. Compare them, or choose a different one.",
                    cx,
                ))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(
                            design::button("models-open-catalog", "Open the full list", cx)
                                .accessibility_label("Open the full list of models")
                                .on_click(cx.listener(|view, _, _, cx| view.open_model_catalog(cx))),
                        )
                        .children(
                            self.state
                                .connections
                                .iter()
                                .any(|c| c.kind == sovra_core::models::ProviderKind::Ollama)
                                .then(|| {
                                    design::button(
                                        "models-home-download-local",
                                        "Download a local model",
                                        cx,
                                    )
                                    .accessibility_label(
                                        "Browse and download Ollama models that fit this computer",
                                    )
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.open_ollama_setup(window, cx);
                                    }))
                                }),
                        ),
                ),
        );

        v_flex()
            .id("models-setup-home")
            // A phone reads a page that names its scroller whole, and scrolls this
            // to reach what is below the window's edge.
            .role(gpui_kit::Role::ScrollView)
            .aria_label("Models")
            .test_support()
            .size_full()
            .min_w_0()
            .min_h_0()
            // Keep the first setup action in view below the chat AI heading.
            .p(if narrow { t.space.small } else { t.space.large })
            .overflow_y_scroll()
            .track_scroll(&self.home_scroll)
            .child(content)
    }
}
