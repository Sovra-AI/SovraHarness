//! Usable Code model choices, ranked from known tool support and saved favorites.

use std::collections::BTreeMap;

use crate::models::{ModelKey, ModelsState};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeModelChoice {
    pub key: ModelKey,
    pub name: String,
    pub connection: String,
    pub tools: bool,
    pub favorite: bool,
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
                    name: if model.name.is_empty() {
                        model.id.clone()
                    } else {
                        model.name.clone()
                    },
                    connection: connection.name.clone(),
                    tools: model.supports("tools"),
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
            ["C favorite tools", "B tools", "A unknown"]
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
