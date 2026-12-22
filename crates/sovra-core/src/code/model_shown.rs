//! Which AI model an agent runs on, in the words a person knows it by.
//!
//! The Agents page names who does each agent's work. "Sovra" or "Claude" alone does
//! not say which model answers, and two agents on different models look the same.
//! Sovra's own helper reports the model each request really runs on
//! ([`super::CodeEvent::ModelInUse`]); another helper names its model among its own
//! choices. When neither is known nothing is said: a wrong name is worse than none.

use serde::{Deserialize, Serialize};

use super::engine::EngineOption;
use crate::models::{ModelInfo, ModelKey, ModelsState};

/// What Sovra's own helper's last request ran on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RanOn {
    /// The chat model chosen in Models.
    ChatModel,
    /// A model of its own: the agent's, the project's or a command's.
    Model(ModelKey),
}

impl RanOn {
    /// What a request runs on when it resolved to `model`; `None` is the chat model.
    pub fn from_request(model: Option<&ModelKey>) -> Self {
        model.map_or(Self::ChatModel, |key| Self::Model(key.clone()))
    }
}

/// The model's name as a person reads it: a catalog name without its maker's
/// prefix (`Anthropic: Claude Haiku 5.5` is `Claude Haiku 5.5`), else words made
/// from its id (`x-ai/grok-4` is `Grok 4`).
pub fn friendly_model_name(name: &str, id: &str) -> String {
    let name = name.trim();
    if !name.is_empty() && name != id.trim() {
        let shown = name.split_once(": ").map_or(name, |(_, rest)| rest).trim();
        if !shown.is_empty() {
            return shown.to_owned();
        }
    }
    let last = id.trim().rsplit('/').next().unwrap_or_default();
    last.split(['-', '_', ':', ' '])
        .filter(|word| !word.is_empty())
        .map(|word| match word.to_ascii_lowercase().as_str() {
            "gpt" | "glm" | "oss" => word.to_ascii_uppercase(),
            _ => {
                let mut chars = word.chars();
                chars.next().map_or_else(String::new, |first| {
                    first.to_uppercase().chain(chars).collect()
                })
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The name of the model `key` names, from what the person's connections list.
pub fn key_words(key: &ModelKey, models: &ModelsState) -> Option<String> {
    let listed = models
        .connections
        .iter()
        .filter(|connection| connection.id == key.connection_id)
        .flat_map(|connection| {
            let catalog = models
                .catalogs
                .get(&connection.id)
                .map(|catalog| catalog.snapshot.models.as_slice())
                .unwrap_or_default();
            connection.manual_models.iter().chain(catalog)
        })
        .find(|model| model.id == key.model_id);
    let name = friendly_model_name(
        listed.map_or("", |model| model.name.as_str()),
        &key.model_id,
    );
    (!name.is_empty()).then_some(name)
}

/// What `on` is called; `None` for the chat model while none is chosen.
pub fn ran_on_words(on: &RanOn, models: &ModelsState) -> Option<String> {
    match on {
        RanOn::Model(key) => key_words(key, models),
        RanOn::ChatModel => models
            .preferences
            .active
            .as_ref()
            .and_then(|key| key_words(key, models)),
    }
}

/// The model another helper says it uses: its own choice called "model", in its
/// own words. A choice it has not told Sovra about yet is not guessed.
pub fn engine_model(options: &[EngineOption]) -> Option<&str> {
    options
        .iter()
        .find(|option| {
            option.id.eq_ignore_ascii_case("model") || option.name.eq_ignore_ascii_case("model")
        })
        .map(EngineOption::current_name)
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

/// Who does the work and on what, for a chip or a line: `Sovra · Claude Haiku 5.5`.
pub fn helper_on(helper: &str, model: Option<&str>) -> String {
    match model {
        Some(model) => format!("{helper} · {model}"),
        None => helper.to_owned(),
    }
}

/// The same for a screen reader: `Sovra, using Claude Haiku 5.5`.
pub fn helper_on_spoken(helper: &str, model: Option<&str>) -> String {
    match model {
        Some(model) => format!("{helper}, using {model}"),
        None => helper.to_owned(),
    }
}

/// What a project's settings choose is said, so a person never wonders why the
/// helper uses a model nobody picked in Sovra.
pub const SET_BY_PROJECT: &str = "set by this project's settings";

/// What Sovra's own helper uses, in words, for the chip under the message box, the
/// More picker and its held note. `chosen` is the agent's own choice; without one
/// it follows the project's settings when they name a model (what it last `runs_on`
/// says), else the chat model, named: `Same as chat (Claude Haiku 5.5)`.
pub fn code_model_words(
    chosen: Option<&ModelKey>,
    runs_on: Option<&RanOn>,
    models: &ModelsState,
) -> String {
    if let Some(key) = chosen {
        return key_words(key, models).unwrap_or_else(|| key.model_id.clone());
    }
    match runs_on {
        Some(RanOn::Model(key)) => format!(
            "{} · {SET_BY_PROJECT}",
            key_words(key, models).unwrap_or_else(|| key.model_id.clone())
        ),
        Some(RanOn::ChatModel) | None => {
            super::more::same_as_chat(ran_on_words(&RanOn::ChatModel, models).as_deref())
        }
    }
}

/// Roughly what a model costs, from what its catalog lists: enough to tell a
/// cheap model from a dear one without knowing what a token is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CostHint {
    Free,
    Low,
    Medium,
    High,
}

impl CostHint {
    /// From the catalog's prices; `None` when it lists none.
    pub fn of(model: &ModelInfo) -> Option<Self> {
        if model.is_free() {
            return Some(Self::Free);
        }
        // An ordinary coding step: a few thousand words read, a few hundred written.
        let cost = model.typical_message_cost()?;
        Some(if cost < 0.005 {
            Self::Low
        } else if cost < 0.03 {
            Self::Medium
        } else {
            Self::High
        })
    }

    /// What a list shows: `Free`, `$`, `$$` or `$$$`.
    pub fn marks(self) -> &'static str {
        match self {
            Self::Free => "Free",
            Self::Low => "$",
            Self::Medium => "$$",
            Self::High => "$$$",
        }
    }

    /// The same, said: dollar signs mean nothing read aloud.
    pub fn spoken(self) -> &'static str {
        match self {
            Self::Free => "Free",
            Self::Low => "Low cost",
            Self::Medium => "Medium cost",
            Self::High => "High cost",
        }
    }
}

/// The quieter line under a model's name in a list: its price, where it comes
/// from and, when its catalog does not say it can, that it may not work on files.
/// `$$ · Through OpenRouter`.
pub fn choice_detail(connection: &str, tools: bool, cost: Option<CostHint>) -> String {
    let mut parts = Vec::new();
    if let Some(cost) = cost {
        parts.push(cost.marks().to_owned());
    }
    let connection = connection.trim();
    if !connection.is_empty() {
        parts.push(format!("Through {connection}"));
    }
    if !tools {
        parts.push("May not be able to work on files".to_owned());
    }
    parts.join(" · ")
}

/// [`choice_detail`] read aloud: `Medium cost, through OpenRouter`.
pub fn choice_detail_spoken(connection: &str, tools: bool, cost: Option<CostHint>) -> String {
    let mut parts = Vec::new();
    if let Some(cost) = cost {
        parts.push(cost.spoken().to_owned());
    }
    let connection = connection.trim();
    if !connection.is_empty() {
        parts.push(format!("through {connection}"));
    }
    if !tools {
        parts.push("may not be able to work on files".to_owned());
    }
    let text = parts.join(", ");
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code::engine::EngineChoice;
    use crate::models::{ModelConnection, ModelInfo, ProviderKind};

    fn key(connection: &str, model: &str) -> ModelKey {
        ModelKey {
            connection_id: connection.into(),
            model_id: model.into(),
        }
    }

    fn models_with(id: &str, name: &str) -> ModelsState {
        let mut models = ModelsState::default();
        let mut connection = ModelConnection::new("or", ProviderKind::OpenRouter);
        connection.manual_models.push(ModelInfo {
            id: id.into(),
            name: name.into(),
            ..ModelInfo::default()
        });
        models.connections.push(connection);
        models
    }

    #[test]
    fn a_catalog_name_loses_its_makers_prefix() {
        assert_eq!(
            friendly_model_name("Anthropic: Claude Haiku 5.5", "anthropic/claude-haiku-5.5"),
            "Claude Haiku 5.5"
        );
        assert_eq!(
            friendly_model_name("Gemini 3 Flash", "google/gemini-3-flash"),
            "Gemini 3 Flash"
        );
    }

    #[test]
    fn without_a_name_the_id_is_made_readable() {
        assert_eq!(friendly_model_name("", "x-ai/grok-4"), "Grok 4");
        assert_eq!(friendly_model_name("", "openai/gpt-5-codex"), "GPT 5 Codex");
        assert_eq!(friendly_model_name("qwen3:8b", "qwen3:8b"), "Qwen3 8b");
        assert_eq!(friendly_model_name("  ", ""), "");
    }

    #[test]
    fn a_listed_model_is_named_by_its_catalog_name() {
        let models = models_with("anthropic/claude-haiku-5.5", "Anthropic: Claude Haiku 5.5");
        let on = RanOn::Model(key("or", "anthropic/claude-haiku-5.5"));
        assert_eq!(
            ran_on_words(&on, &models).as_deref(),
            Some("Claude Haiku 5.5")
        );
        // One the catalog has not listed yet is still named from its id.
        let unlisted = RanOn::Model(key("or", "google/gemini-3-flash"));
        assert_eq!(
            ran_on_words(&unlisted, &models).as_deref(),
            Some("Gemini 3 Flash")
        );
    }

    #[test]
    fn the_chat_model_is_named_only_when_one_is_chosen() {
        let mut models = models_with("x-ai/grok-4", "xAI: Grok 4");
        assert_eq!(ran_on_words(&RanOn::ChatModel, &models), None);
        models.preferences.active = Some(key("or", "x-ai/grok-4"));
        assert_eq!(
            ran_on_words(&RanOn::ChatModel, &models).as_deref(),
            Some("Grok 4")
        );
        assert_eq!(
            RanOn::from_request(None),
            RanOn::ChatModel,
            "a request with no model of its own runs on the chat model"
        );
    }

    #[test]
    fn another_helper_names_its_model_only_when_it_says() {
        let option = |id: &str, name: &str| EngineOption {
            id: id.into(),
            name: name.into(),
            current: "fast".into(),
            choices: vec![EngineChoice {
                value: "fast".into(),
                name: "Grok 4 Fast".into(),
                description: String::new(),
            }],
        };
        assert_eq!(
            engine_model(&[option("effort", "Effort"), option("model", "Model")]),
            Some("Grok 4 Fast")
        );
        // Its first choice is not taken to be its model.
        assert_eq!(engine_model(&[option("effort", "Effort")]), None);
        assert_eq!(engine_model(&[]), None);
    }

    #[test]
    fn sovras_model_is_always_named() {
        let mut models = models_with("anthropic/claude-haiku-5.5", "Anthropic: Claude Haiku 5.5");
        let haiku = key("or", "anthropic/claude-haiku-5.5");
        assert_eq!(
            code_model_words(Some(&haiku), None, &models),
            "Claude Haiku 5.5"
        );
        assert_eq!(code_model_words(None, None, &models), "Same as chat");
        models.preferences.active = Some(haiku);
        assert_eq!(
            code_model_words(None, Some(&RanOn::ChatModel), &models),
            "Same as chat (Claude Haiku 5.5)"
        );
        let gemini = key("or", "~google/gemini-flash-latest");
        assert_eq!(
            code_model_words(None, Some(&RanOn::Model(gemini.clone())), &models),
            "Gemini Flash Latest · set by this project's settings"
        );
        assert_eq!(
            code_model_words(Some(&gemini), None, &models),
            "Gemini Flash Latest"
        );
    }

    #[test]
    fn prices_become_a_simple_hint() {
        let priced = |prompt: &str, completion: &str| ModelInfo {
            pricing: [
                ("prompt".to_owned(), prompt.to_owned()),
                ("completion".to_owned(), completion.to_owned()),
            ]
            .into(),
            ..ModelInfo::default()
        };
        assert_eq!(CostHint::of(&ModelInfo::default()), None);
        assert_eq!(CostHint::of(&priced("0", "0")), Some(CostHint::Free));
        // Haiku-like, Sonnet-like and an old Opus-like price.
        assert_eq!(
            CostHint::of(&priced("0.000001", "0.000005")),
            Some(CostHint::Low)
        );
        assert_eq!(
            CostHint::of(&priced("0.000003", "0.000015")),
            Some(CostHint::Medium)
        );
        assert_eq!(
            CostHint::of(&priced("0.000015", "0.000075")),
            Some(CostHint::High)
        );
        assert_eq!(
            choice_detail("OpenRouter", true, Some(CostHint::Medium)),
            "$$ · Through OpenRouter"
        );
        assert_eq!(
            choice_detail_spoken("OpenRouter", false, Some(CostHint::Low)),
            "Low cost, through OpenRouter, may not be able to work on files"
        );
        assert_eq!(choice_detail("", true, None), "");
    }

    #[test]
    fn who_and_what_read_as_one_line_and_aloud() {
        assert_eq!(
            helper_on("Sovra", Some("Claude Haiku 5.5")),
            "Sovra · Claude Haiku 5.5"
        );
        assert_eq!(helper_on("Codex", None), "Codex");
        assert_eq!(
            helper_on_spoken("Grok", Some("Grok 4")),
            "Grok, using Grok 4"
        );
    }
}
