//! Usable Code model choices, ranked from known tool support and saved favorites.

use std::collections::BTreeMap;

use crate::ai_tiers::ThinkingLevel;
use crate::models::{ModelConnection, ModelKey, ModelsState, ProviderKind};

/// A project selects a configured connection by its exact id, or an unambiguous
/// provider name. Never silently fall back to another model or connection.
pub fn configured_model_key(
    reference: &str,
    connections: &[ModelConnection],
) -> Result<ModelKey, String> {
    let (provider, model) = reference
        .trim()
        .split_once('/')
        .ok_or("The configured Code model must be provider/model or connection-id/model.")?;
    // The variant sets how much the model thinks (see `variant_thinking`).
    let model = match model.split_once('#') {
        Some((model, variant)) => {
            variant_level(variant)?;
            model
        }
        None => model,
    };
    let connection = if let Some(exact) = connections
        .iter()
        .find(|connection| connection.id == provider)
    {
        exact
    } else {
        let kind = match provider {
            "openrouter" => ProviderKind::OpenRouter,
            "ollama" => ProviderKind::Ollama,
            "anthropic" => ProviderKind::Anthropic,
            "openai" | "openai-compatible" => ProviderKind::OpenAiCompatible,
            _ => return Err("The configured Code model names an unknown connection. Add that connection in Models or use its saved connection id.".into()),
        };
        let mut matches = connections
            .iter()
            .filter(|connection| connection.kind == kind);
        let first = matches
            .next()
            .ok_or("The configured Code model needs a connection in Models.")?;
        if matches.next().is_some() {
            return Err("The configured Code model matches several connections. Use a saved connection id to choose one.".into());
        }
        first
    };
    let key = ModelKey {
        connection_id: connection.id.clone(),
        model_id: model.to_owned(),
    };
    if !valid_model_key(&key) {
        return Err("The configured Code model identity is invalid.".into());
    }
    Ok(key)
}

/// The thinking level a `provider/model#variant` reference asks for; `None`
/// without a variant. `OpenCode`'s variants are the provider's reasoning efforts,
/// which Sovra offers per project as its thinking levels.
pub fn variant_thinking(reference: &str) -> Result<Option<ThinkingLevel>, String> {
    match reference.trim().split_once('#') {
        Some((_, variant)) => variant_level(variant).map(Some),
        None => Ok(None),
    }
}

fn variant_level(variant: &str) -> Result<ThinkingLevel, String> {
    Ok(match variant.trim().to_ascii_lowercase().as_str() {
        "none" | "off" | "disabled" => ThinkingLevel::Off,
        "minimal" | "low" => ThinkingLevel::Low,
        "medium" | "default" => ThinkingLevel::Medium,
        "high" => ThinkingLevel::High,
        "max" | "xhigh" | "maximum" => ThinkingLevel::Max,
        _ => {
            return Err(format!(
                "The model variant {variant:?} isn't one Sovra knows. Use none, low, medium, high or max."
            ));
        }
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeModelChoice {
    pub key: ModelKey,
    pub name: String,
    pub connection: String,
    pub tools: bool,
    /// Whether the catalog says the model can reason at all; the chip says
    /// "No thinking" for one that cannot, whatever level the project chose.
    pub thinks: bool,
    pub favorite: bool,
    /// Roughly what it costs, when its catalog lists prices.
    pub cost: Option<super::CostHint>,
}

/// Unknown tool metadata is shown honestly; known non-chat models are excluded.
pub fn code_model_choices(models: &ModelsState) -> Vec<CodeModelChoice> {
    let mut choices = BTreeMap::new();
    for connection in models.connections.iter().filter(|c| c.is_ready()) {
        let catalog = models
            .catalogs
            .get(&connection.id)
            .map(|c| c.snapshot.models.as_slice())
            .unwrap_or_default();
        for model in connection
            .manual_models
            .iter()
            .chain(catalog)
            .filter(|m| m.can_chat())
        {
            let key = model.key(&connection.id);
            if !valid_model_key(&key) {
                continue;
            }
            choices.insert(
                key.clone(),
                CodeModelChoice {
                    favorite: models.preferences.favorites.contains(&key),
                    key,
                    // The name a person knows it by, never its id.
                    name: super::friendly_model_name(&model.name, &model.id),
                    cost: super::CostHint::of(model),
                    connection: connection.name.clone(),
                    tools: model.supports("tools"),
                    thinks: model.supports("reasoning") || model.supports("include_reasoning"),
                },
            );
        }
    }
    let mut choices: Vec<_> = choices.into_values().collect();
    choices.sort_by(|a, b| {
        b.tools
            .cmp(&a.tools)
            .then(b.favorite.cmp(&a.favorite))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then(a.key.cmp(&b.key))
    });
    choices
}

/// Model identities are metadata, never paths or credentials.
pub fn valid_model_key(key: &ModelKey) -> bool {
    [&key.connection_id, &key.model_id].into_iter().all(|part| {
        !part.trim().is_empty() && part.len() <= 4096 && !part.chars().any(char::is_control)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ModelConnection, ModelInfo, ProviderKind};

    fn model(id: &str, tools: bool) -> ModelInfo {
        ModelInfo {
            id: id.into(),
            name: id.into(),
            supported_parameters: if tools {
                vec!["tools".into()]
            } else {
                Vec::new()
            },
            ..ModelInfo::default()
        }
    }

    #[test]
    fn configured_models_resolve_exact_connections_and_unambiguous_providers() {
        let local = ModelConnection::new("local-1", ProviderKind::Ollama);
        let other = ModelConnection::new("local-2", ProviderKind::Ollama);
        assert_eq!(
            configured_model_key("ollama/org/model:latest", std::slice::from_ref(&local)).unwrap(),
            ModelKey {
                connection_id: "local-1".into(),
                model_id: "org/model:latest".into()
            }
        );
        assert!(configured_model_key("ollama/model", &[local.clone(), other.clone()]).is_err());
        assert_eq!(
            configured_model_key("local-2/model", &[local, other])
                .unwrap()
                .connection_id,
            "local-2"
        );
        for reference in [
            "model",
            "/model",
            "ollama/",
            "unknown/model",
            "ollama/model#turbo",
            "ollama/bad\0model",
        ] {
            assert!(
                configured_model_key(
                    reference,
                    &[ModelConnection::new("ollama", ProviderKind::Ollama)]
                )
                .is_err(),
                "{reference}"
            );
        }
    }

    #[test]
    fn a_variant_picks_the_thinking_level_and_keeps_the_model() {
        use crate::ai_tiers::ThinkingLevel;
        let connections = [ModelConnection::new("ollama", ProviderKind::Ollama)];
        assert_eq!(
            configured_model_key("ollama/model#high", &connections)
                .unwrap()
                .model_id,
            "model"
        );
        assert_eq!(variant_thinking("a/b#high"), Ok(Some(ThinkingLevel::High)));
        assert_eq!(variant_thinking("a/b#none"), Ok(Some(ThinkingLevel::Off)));
        assert_eq!(variant_thinking("a/b#xhigh"), Ok(Some(ThinkingLevel::Max)));
        assert_eq!(variant_thinking("a/b"), Ok(None));
        assert!(variant_thinking("a/b#turbo").is_err());
    }

    #[test]
    fn code_choices_prefer_tools_then_favorites_and_skip_unusable_models() {
        let mut local = ModelConnection::new("local", ProviderKind::Ollama);
        let mut image = model("Image", true);
        image.output_modalities = vec!["image".into()];
        local.manual_models = vec![
            model("A unknown", false),
            model("B tools", true),
            model("C favorite tools", true),
            image,
        ];
        let mut needs_key = ModelConnection::new("cloud", ProviderKind::OpenRouter);
        needs_key.manual_models.push(model("Needs a key", true));
        let mut state = ModelsState {
            connections: vec![local, needs_key],
            ..ModelsState::default()
        };
        state.preferences.favorites.insert(ModelKey {
            connection_id: "local".into(),
            model_id: "C favorite tools".into(),
        });
        let choices = code_model_choices(&state);
        assert_eq!(
            choices.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            // Named as a person reads them, not by their ids.
            ["C Favorite Tools", "B Tools", "A Unknown"]
        );
        assert!(!choices[2].tools);
    }

    #[test]
    fn model_keys_are_bounded_and_cannot_contain_control_characters() {
        for id in [
            String::new(),
            " \t".into(),
            "bad\0id".into(),
            "x".repeat(4097),
        ] {
            assert!(!valid_model_key(&ModelKey {
                connection_id: "local".into(),
                model_id: id
            }));
        }
        assert!(valid_model_key(&ModelKey {
            connection_id: "local".into(),
            model_id: "org/model:latest".into()
        }));
    }
}
