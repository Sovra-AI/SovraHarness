//! Model inspection and side-by-side comparison. Unknown metadata is explicit.

use gpui_kit::component::{
    Disableable as _, Sizable as _, button::ButtonVariants as _, h_flex, v_flex,
};
use gpui_kit::{
    ClipboardItem, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::models::{ModelCommand, ModelInfo, ProviderKind};

use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::models_view::{ModelsView, caption, compact_count, pill, token_price};

impl ModelsView {
    pub(crate) fn render_model_details(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let mut panel = v_flex()
            .id("model-details")
            .role(gpui_kit::Role::ScrollView)
            .aria_label("Model details")
            .test_support()
            .flex_1()
            .h_full()
            .min_h_0()
            .overflow_y_scroll()
            .p(t.space.medium)
            .gap(t.space.small)
            .sovra_surface(Surface::Subtle, cx)
            .child(
                design::button("model-details-close", "Back to all models", cx)
                    .ghost()
                    .small()
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.selected = None;
                        cx.notify();
                    })),
            );
        let Some(key) = self.selected.as_ref() else {
            return panel;
        };
        let Some(model) = self.state.model(key) else {
            return panel.child(caption(
                "This model isn't available any more. Press Refresh and pick another one.",
                cx,
            ));
        };
        let connection = self
            .state
            .connections
            .iter()
            .find(|c| c.id == key.connection_id);
        let model_id = model.id.clone();
        let favorite_key = key.clone();
        let activate_key = key.clone();
        let compare_key = key.clone();
        let favorite = self.state.preferences.favorites.contains(key);
        let active = self.choosing_purpose.map_or_else(
            || self.state.preferences.active.as_ref() == Some(key),
            |purpose| self.state.preferences.purposes.get(&purpose) == Some(key),
        );
        let missing_key = connection.is_some_and(|c| !c.is_ready());
        let action_label = if !model.can_chat() {
            "Can't be used in chat"
        } else if missing_key {
            "Add your key to use this"
        } else if self.choosing_purpose.is_some() {
            "Use for these files"
        } else if active {
            "Currently in use"
        } else {
            "Use this model"
        };
        let status_summary = if let Some(reason) = model.chat_unavailable_reason() {
            reason
        } else if missing_key {
            "Ready to connect — add your API key to use this model."
        } else if self.choosing_purpose.is_some() {
            "This choice will be saved for this kind of file. Your everyday chat AI stays the same."
        } else if active {
            "✓ Active now — your Personal AI is currently using this model for new conversations."
        } else {
            "Ready to use — click \"Use this model\" below to make this your active Personal AI."
        };
        let status_pill = if active {
            "✓ Active Model"
        } else if missing_key {
            "Needs API Key"
        } else {
            "Available"
        };
        let description = if model.description.is_empty() {
            "No description available.".into()
        } else {
            model.description.clone()
        };
        let edit_connection = connection.cloned();
        panel = panel
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.compact)
                    .child(
                        caption(model.author.clone(), cx)
                            .id("model-details-author")
                            .test_support()
                            .aria_label(model.author.clone()),
                    )
                    .child(
                        pill(status_pill, cx)
                            .id("model-details-status-pill")
                            .test_support()
                            .aria_label(status_pill),
                    ),
            )
            .child(
                div()
                    .id("model-details-name")
                    .test_support()
                    .role(gpui_kit::Role::Heading)
                    .aria_label(model.name.clone())
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child(model.name.clone()),
            )
            .child(
                caption(model.id.clone(), cx)
                    .id("model-details-id")
                    .test_support()
                    .aria_label(model.id.clone()),
            )
            .child(
                caption(status_summary, cx)
                    .id("model-details-summary")
                    .test_support()
                    .aria_label(status_summary),
            )
            .child(h_flex().flex_wrap().gap(t.space.compact)
                .child(design::button("model-copy-id", "Copy name", cx).small().on_click(move |_,_,cx| cx.write_to_clipboard(ClipboardItem::new_string(model_id.clone()))))
                .child(design::button("model-detail-favorite", if favorite { "★ Favorited" } else { "☆ Favorite" }, cx).small()
                    .on_click(cx.listener(move |view,_,_,cx| view.send(ModelCommand::SetFavorite { key:favorite_key.clone(),favorite:!favorite },cx))))
                .child(design::button("model-compare-add", "Compare", cx).small().disabled(self.compare.len() >= 3 && !self.compare.contains(key))
                    .on_click(cx.listener(move |view,_,_,cx| {
                        if !view.compare.contains(&compare_key) && view.compare.len() < 3 { view.compare.push(compare_key.clone()); }
                        view.compare_open = true; cx.notify();
                    }))))
            .child(h_flex().flex_wrap().gap(t.space.compact)
                .child(design::primary_button("model-activate",action_label,cx).disabled(!model.can_chat() || (active && !missing_key && self.choosing_purpose.is_none()))
                    .on_click(cx.listener(move |view,_,window,cx| {
                        if missing_key { if let Some(conn) = edit_connection.clone() { view.open_model_key(conn, Some(activate_key.clone()),window,cx); } }
                        else { view.choose_model(&activate_key,cx); }
                    })))
                .children((active && !missing_key && model.can_chat()).then(|| {
                    design::primary_button("model-details-go-chat", "Go to Chat →", cx)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(crate::models_view::GoToChat)))
                })))
            .child(caption(model.chat_unavailable_reason().unwrap_or("Your next message will use this model. Replies already in progress finish with the old one."),cx))
            .child(section("model-details-section-what", "What it does", cx))
            .child(
                div()
                    .id("model-details-description")
                    .test_support()
                    .aria_label(description.clone())
                    .sovra_text(TextRole::Body, cx)
                    .child(description),
            )
            .child(section("model-details-section-glance", "At a glance", cx))
            .child(labelled_detail_line("model-details-context", "Memory (how much text it keeps in mind, in tokens)", compact_count(model.context_length), cx))
            .child(labelled_detail_line("model-details-output", "Longest reply (tokens)", compact_count(model.max_output_tokens), cx))
            .child(labelled_detail_line("model-details-inputs", "Understands", list_or_unknown(&model.input_modalities), cx))
            .child(labelled_detail_line("model-details-outputs", "Creates", list_or_unknown(&model.output_modalities), cx));
        if connection.is_some_and(|c| c.kind == ProviderKind::Ollama)
            && let Some(hw) = self.state.hardware.as_ref()
        {
            let fit = sovra_core::models::installed_model_fit(model, hw);
            if fit != sovra_core::models::HardwareFit::Unknown {
                panel = panel.child(labelled_detail_line(
                    "model-details-pc-fit",
                    "Runs on this PC",
                    fit.label(),
                    cx,
                ));
            }
        }
        if model.output_modalities.is_empty() {
            panel = panel.child(caption("This service doesn't say what the model can do. It will be checked when you send a message.",cx));
        }
        panel = panel.child(section("model-details-section-price", "Price", cx));
        if model.pricing.is_empty() {
            let text = "No price given. Models on your own computer are free to run; online services may charge.";
            panel = panel.child(
                caption(text, cx)
                    .id("model-details-no-price")
                    .test_support()
                    .aria_label(text),
            );
        } else {
            for (price_index, (field, value)) in model.pricing.iter().enumerate() {
                let (label, formatted) = match field.as_str() {
                    "prompt" => (
                        "Reading your messages, per million tokens".into(),
                        token_price(model, field),
                    ),
                    "completion" => (
                        "Writing replies, per million tokens".into(),
                        token_price(model, field),
                    ),
                    "input_cache_read" => (
                        "Re-reading earlier messages, per million tokens".into(),
                        token_price(model, field),
                    ),
                    "input_cache_write" => (
                        "Remembering earlier messages, per million tokens".into(),
                        token_price(model, field),
                    ),
                    "request" => ("Per request".into(), format!("${value}")),
                    "image" => ("Per image".into(), format!("${value}")),
                    _ => (
                        format!("Provider rate: {field}"),
                        format!("{value} (provider units)"),
                    ),
                };
                panel = panel.child(labelled_detail_line(
                    ("model-details-price", price_index),
                    label,
                    formatted,
                    cx,
                ));
            }
            panel = panel.child(caption("Prices in US dollars, as listed by the service. A million tokens is roughly 750,000 words.",cx));
        }
        panel = panel
            .child(section(
                "model-details-section-tech",
                "Technical details",
                cx,
            ))
            .child(
                h_flex().flex_wrap().gap(t.space.compact).children(
                    model
                        .supported_parameters
                        .iter()
                        .enumerate()
                        .map(|(param_index, p)| {
                            pill(p.clone(), cx)
                                .id(("model-details-param", param_index))
                                .test_support()
                                .aria_label(p.clone())
                        }),
                ),
            );
        if model.supported_parameters.is_empty() {
            panel = panel.child(caption("No technical details listed.", cx));
        }
        for (meta_index, (label, value)) in [
            ("Knows about events up to", model.knowledge_cutoff.clone()),
            ("Available until", model.expiration_date.clone()),
            ("Tokenizer", model.tokenizer.clone()),
            ("Family", model.family.clone()),
            ("Parameters", model.parameter_size.clone()),
            ("Quantization", model.quantization.clone()),
            ("Modified", model.modified_at.clone()),
            (
                "Download size",
                model.size_bytes.map(|bytes| {
                    format!(
                        "{}.{:02} GB",
                        bytes / 1_000_000_000,
                        (bytes % 1_000_000_000) / 10_000_000
                    )
                }),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            if let Some(value) = value {
                panel = panel.child(labelled_detail_line(
                    ("model-details-meta", meta_index),
                    label,
                    value,
                    cx,
                ));
            }
        }
        if let Some(connection) = connection {
            let service_line = format!("{} · {}", connection.name, connection.kind.label());
            panel = panel
                .child(section("model-details-section-service", "Service", cx))
                .child(
                    caption(service_line.clone(), cx)
                        .id("model-details-service")
                        .test_support()
                        .aria_label(service_line),
                )
                .child(
                    caption(connection.base_url.clone(), cx)
                        .id("model-details-service-url")
                        .test_support()
                        .aria_label(connection.base_url.clone()),
                );
            if let Some(catalog) = self.state.catalogs.get(&connection.id) {
                panel = panel.child(caption(
                    format!(
                        "{} · {}",
                        catalog_age(catalog.snapshot.fetched_at),
                        if catalog.cached {
                            "press Refresh to check it's still available"
                        } else {
                            "up to date"
                        }
                    ),
                    cx,
                ));
            }
            if connection.kind == ProviderKind::OpenRouter {
                let url = format!("https://openrouter.ai/{}", model.id);
                panel = panel.child(
                    design::button("model-open-provider", "Learn more on openrouter.ai", cx)
                        .ghost()
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                );
            }
        }
        if model.manual {
            let key = key.clone();
            panel = panel.child(
                design::button("manual-model-remove", "Remove this model", cx)
                    .ghost()
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.send(ModelCommand::RemoveManualModel { key: key.clone() }, cx);
                        view.selected = None;
                    })),
            );
        }
        panel
    }

    pub(crate) fn render_comparison(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = design::tokens(cx);
        let mut content = v_flex()
            .id("models-comparison")
            .flex_1()
            .min_h_0()
            .gap(t.space.small)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child(format!("Compare models · {}/3", self.compare.len())),
                    )
                    .child(
                        design::button("models-comparison-close", "Back to all models", cx)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.compare_open = false;
                                view.selected = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(caption(
                "Add up to three models with the Compare button on each model.",
                cx,
            ));
        let mut cards = h_flex()
            .id("models-comparison-scroll")
            .role(gpui_kit::Role::ScrollView)
            .aria_label("Model comparison")
            .test_support()
            .flex_1()
            .min_h_0()
            .overflow_x_scroll()
            .gap(t.space.small)
            .items_start();
        for (index, key) in self.compare.iter().enumerate() {
            let Some(model) = self.state.model(key) else {
                continue;
            };
            let key = key.clone();
            cards = cards.child(
                v_flex()
                    .id(("comparison-card", index))
                    .test_support()
                    .w(t.layout.detail_width)
                    .h_full()
                    .overflow_y_scroll()
                    .flex_shrink_0()
                    .p(t.space.medium)
                    .gap(t.space.small)
                    .sovra_surface(Surface::Subtle, cx)
                    .child(
                        div()
                            .id(("comparison-name", index))
                            .test_support()
                            .role(gpui_kit::Role::Heading)
                            .aria_label(model.name.clone())
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child(model.name.clone()),
                    )
                    .child(
                        caption(model.id.clone(), cx)
                            .id(("comparison-id", index))
                            .test_support()
                            .aria_label(model.id.clone()),
                    )
                    .children(comparison_fields(model).into_iter().enumerate().map(
                        |(field_index, (label, value))| {
                            labelled_detail_line(
                                ("comparison-field", index * 16 + field_index),
                                label,
                                value,
                                cx,
                            )
                        },
                    ))
                    .child(
                        design::button(("comparison-remove", index), "Remove from comparison", cx)
                            .accessibility_label(format!("Remove {} from comparison", model.name))
                            .ghost()
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.compare.retain(|k| k != &key);
                                cx.notify();
                            })),
                    ),
            );
        }
        content = content.child(cards);
        content
    }
}

fn comparison_fields(model: &ModelInfo) -> Vec<(&'static str, String)> {
    vec![
        ("Memory (tokens)", compact_count(model.context_length)),
        (
            "Longest reply (tokens)",
            compact_count(model.max_output_tokens),
        ),
        ("Reading, per million tokens", token_price(model, "prompt")),
        (
            "Writing, per million tokens",
            token_price(model, "completion"),
        ),
        ("Understands", list_or_unknown(&model.input_modalities)),
        ("Creates", list_or_unknown(&model.output_modalities)),
        (
            "Technical details",
            list_or_unknown(&model.supported_parameters),
        ),
        (
            "Quantization",
            model
                .quantization
                .clone()
                .unwrap_or_else(|| "Not reported".into()),
        ),
    ]
}
fn list_or_unknown(values: &[String]) -> String {
    if values.is_empty() {
        "Not reported".into()
    } else {
        values.join(", ")
    }
}
fn section(id: &'static str, label: &'static str, cx: &gpui_kit::App) -> impl IntoElement + use<> {
    div()
        .id(id)
        .test_support()
        .role(gpui_kit::Role::Heading)
        .aria_label(label)
        .sovra_text(TextRole::SectionTitle, cx)
        .mt(design::tokens(cx).space.small)
        .child(label)
}
fn labelled_detail_line(
    id: impl Into<gpui_kit::ElementId>,
    label: impl Into<gpui_kit::SharedString>,
    value: impl Into<gpui_kit::SharedString>,
    cx: &gpui_kit::App,
) -> gpui_kit::Div {
    let label = label.into();
    let value = value.into();
    div().w_full().min_w_0().child(
        v_flex()
            .id(id)
            .test_support()
            .aria_label(format!("{label}: {value}"))
            .gap(design::tokens(cx).space.compact)
            .child(caption(label, cx))
            .child(div().sovra_text(TextRole::Body, cx).child(value)),
    )
}

fn catalog_age(fetched_at: u64) -> String {
    if fetched_at == 0 {
        return "No successful refresh yet".into();
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(fetched_at, |d| d.as_secs());
    let age = now.saturating_sub(fetched_at);
    if age < 60 {
        "Updated just now".into()
    } else if age < 3600 {
        format!("Updated {} minutes ago", age / 60)
    } else if age < 86400 {
        format!("Updated {} hours ago", age / 3600)
    } else {
        format!("Updated {} days ago", age / 86400)
    }
}
