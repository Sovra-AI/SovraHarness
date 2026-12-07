//! The shape of a model, read from its `config.json`.
//!
//! The file comes from the internet, so it is treated as untrusted text even
//! though its hash is pinned: bounded before it is parsed, every number checked
//! against a ceiling before anything is multiplied or allocated, and a file that
//! asks for its own code is refused.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::TuneError;

/// Largest `config.json` read.
pub const MAX_CONFIG_BYTES: usize = 256 * 1024;

/// Which design a model follows. The built-in engine runs the ones it has code
/// for; a computer pool runs whatever its own tools support.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelFamily {
    /// Llama-style: `SmolLM2`, `TinyLlama`, Llama 3.2 and others.
    Llama,
    /// Qwen2 and Qwen2.5: the same layout with offsets on query, key and value.
    Qwen2,
    /// Any other design, by the name its config gives.
    Other(String),
}

impl ModelFamily {
    fn from_model_type(model_type: &str) -> Self {
        match model_type {
            "llama" => Self::Llama,
            "qwen2" => Self::Qwen2,
            other => Self::Other(other.chars().take(40).collect()),
        }
    }

    /// The name the model's own config uses.
    pub fn model_type(&self) -> &str {
        match self {
            Self::Llama => "llama",
            Self::Qwen2 => "qwen2",
            Self::Other(name) => name,
        }
    }
}

/// The numbers that fix a decoder's layout.
///
/// Field names follow the model's own `config.json`, so the description handed
/// to a computer pool reads the same as the file it was taken from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecoderShape {
    pub family: ModelFamily,
    pub vocab_size: u32,
    pub hidden_size: u32,
    pub intermediate_size: u32,
    pub num_hidden_layers: u32,
    pub num_attention_heads: u32,
    pub num_key_value_heads: u32,
    /// Width of one attention head.
    pub head_dim: u32,
    /// The most tokens the model can read at once.
    pub max_position_embeddings: u32,
    /// The rotary position base, in thousandths, so shapes compare exactly.
    pub rope_theta_milli: u64,
    /// Added inside every norm, in billionths.
    pub rms_norm_eps_nano: u32,
    /// The output layer reuses the token embedding.
    pub tie_word_embeddings: bool,
    /// Query, key and value layers carry an offset as well as a weight.
    pub attention_bias: bool,
    /// Why the built-in engine cannot run this model, in plain words. `None`
    /// means it can.
    pub builtin_obstacle: Option<String>,
}

impl DecoderShape {
    pub const MAX_VOCAB: u32 = 400_000;
    pub const MAX_HIDDEN: u32 = 16_384;
    pub const MAX_INTERMEDIATE: u32 = 131_072;
    pub const MAX_LAYERS: u32 = 128;
    pub const MAX_HEADS: u32 = 256;
    pub const MAX_POSITIONS: u32 = 4_194_304;

    /// Whether the built-in engine has code for this exact layout.
    pub fn builtin(&self) -> bool {
        self.builtin_obstacle.is_none()
    }

    /// How many values the whole model holds, worked out from the shape. Used to
    /// cross-check what the hub says, and when the hub says nothing.
    pub fn parameters(&self) -> u64 {
        let hidden = u64::from(self.hidden_size);
        let wide = u64::from(self.intermediate_size);
        let key_value = u64::from(self.num_key_value_heads) * u64::from(self.head_dim);
        let query = u64::from(self.num_attention_heads) * u64::from(self.head_dim);
        let bias = if self.attention_bias {
            query + 2 * key_value
        } else {
            0
        };
        // A Llama-style model with the switch on also carries an offset on the
        // layer that joins the heads back together; Qwen2 does not.
        let joined_bias = if self.attention_bias && self.family == ModelFamily::Llama {
            hidden
        } else {
            0
        };
        let attention =
            hidden * query + 2 * hidden * key_value + query * hidden + bias + joined_bias;
        let feed_forward = 3 * hidden * wide;
        let norms = 2 * hidden;
        let layer = attention + feed_forward + norms;
        let embedding = u64::from(self.vocab_size) * hidden;
        let output = if self.tie_word_embeddings {
            0
        } else {
            embedding
        };
        embedding + u64::from(self.num_hidden_layers) * layer + hidden + output
    }

    /// Checks a shape that was read back from a saved choice or sent by another
    /// computer: the same ceilings a freshly parsed config must pass.
    pub fn validate(&self) -> Result<(), TuneError> {
        let ok = (2..=Self::MAX_VOCAB).contains(&self.vocab_size)
            && (8..=Self::MAX_HIDDEN).contains(&self.hidden_size)
            && (8..=Self::MAX_INTERMEDIATE).contains(&self.intermediate_size)
            && (1..=Self::MAX_LAYERS).contains(&self.num_hidden_layers)
            && (1..=Self::MAX_HEADS).contains(&self.num_attention_heads)
            && (1..=self.num_attention_heads).contains(&self.num_key_value_heads)
            && self
                .num_attention_heads
                .is_multiple_of(self.num_key_value_heads)
            && (2..=Self::MAX_HIDDEN).contains(&self.head_dim)
            && self.head_dim.is_multiple_of(2)
            && (1..=Self::MAX_POSITIONS).contains(&self.max_position_embeddings)
            && self.rope_theta_milli > 0
            && self.rms_norm_eps_nano > 0
            && self
                .builtin_obstacle
                .as_ref()
                .is_none_or(|text| text.chars().count() <= 200);
        if ok {
            Ok(())
        } else {
            Err(TuneError::UnreadableModel)
        }
    }
}

fn whole(config: &Value, key: &str) -> Option<u32> {
    config
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
}

fn flag(config: &Value, key: &str, default: bool) -> bool {
    config.get(key).and_then(Value::as_bool).unwrap_or(default)
}

/// Reads a model's `config.json`.
///
/// Refuses a file that is too large or not JSON, and any model that names its
/// own Python code (`auto_map`): running a stranger's code is never part of
/// using a model. A design the built-in engine has no code for is still read,
/// with [`DecoderShape::builtin_obstacle`] saying why it cannot be used.
pub fn read_config(json: &[u8]) -> Result<DecoderShape, TuneError> {
    if json.len() > MAX_CONFIG_BYTES {
        return Err(TuneError::UnreadableModel);
    }
    let config: Value = serde_json::from_slice(json).map_err(|_| TuneError::UnreadableModel)?;
    if !config.is_object() {
        return Err(TuneError::UnreadableModel);
    }
    if config.get("auto_map").is_some_and(|map| !map.is_null()) {
        return Err(TuneError::UnreadableModel);
    }
    let model_type = config
        .get("model_type")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .ok_or(TuneError::UnreadableModel)?;
    let family = ModelFamily::from_model_type(model_type);

    let need = |key: &str| whole(&config, key).ok_or(TuneError::UnreadableModel);
    let hidden_size = need("hidden_size")?;
    let num_attention_heads = need("num_attention_heads")?;
    if num_attention_heads == 0 {
        return Err(TuneError::UnreadableModel);
    }
    let head_dim = whole(&config, "head_dim").unwrap_or(hidden_size / num_attention_heads);
    let rope_theta = config
        .get("rope_theta")
        .and_then(Value::as_f64)
        .unwrap_or(10_000.0);
    let norm_eps = config
        .get("rms_norm_eps")
        .and_then(Value::as_f64)
        .unwrap_or(1e-6);
    // `contains` is false for NaN, so the ranges also refuse it.
    let readable = (1.0..=1e12).contains(&rope_theta) && (1e-9..=1.0).contains(&norm_eps);
    if !readable {
        return Err(TuneError::UnreadableModel);
    }
    // Bounded just above, so both conversions are exact enough and cannot wrap.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "both values were range-checked on the line above"
    )]
    let (rope_theta_milli, rms_norm_eps_nano) = (
        (rope_theta * 1000.0).round() as u64,
        (norm_eps * 1e9).round() as u32,
    );

    let mut obstacle = None;
    let mut cannot = |why: &str| {
        obstacle.get_or_insert_with(|| why.to_owned());
    };
    if matches!(family, ModelFamily::Other(_)) {
        cannot("It is a kind of model the built-in engine does not have.");
    }
    let act = config
        .get("hidden_act")
        .and_then(Value::as_str)
        .unwrap_or("silu");
    if !matches!(act, "silu" | "swish") {
        cannot("It uses a kind of layer the built-in engine does not have.");
    }
    if config.get("rope_scaling").is_some_and(|v| !v.is_null()) {
        cannot("It stretches its position signal in a way the built-in engine does not have.");
    }
    if head_dim.checked_mul(num_attention_heads) != Some(hidden_size) {
        cannot("Its attention heads are an unusual width for the built-in engine.");
    }
    if flag(&config, "mlp_bias", false) {
        cannot("Its inner layers carry offsets the built-in engine does not have.");
    }
    if config
        .get("sliding_window")
        .is_some_and(|v| !v.is_null() && flag(&config, "use_sliding_window", false))
    {
        cannot("It reads through a sliding window the built-in engine does not have.");
    }

    let attention_bias = match family {
        // Qwen2 always carries these offsets and its config has no switch for them.
        ModelFamily::Qwen2 => true,
        ModelFamily::Llama | ModelFamily::Other(_) => flag(&config, "attention_bias", false),
    };
    let shape = DecoderShape {
        family,
        vocab_size: need("vocab_size")?,
        hidden_size,
        intermediate_size: need("intermediate_size")?,
        num_hidden_layers: need("num_hidden_layers")?,
        num_attention_heads,
        num_key_value_heads: whole(&config, "num_key_value_heads").unwrap_or(num_attention_heads),
        head_dim,
        max_position_embeddings: need("max_position_embeddings")?,
        rope_theta_milli,
        rms_norm_eps_nano,
        // Both families' own default is a separate output layer; the engine
        // checks this against the weight file, which has the last word.
        tie_word_embeddings: flag(&config, "tie_word_embeddings", false),
        attention_bias,
        builtin_obstacle: obstacle,
    };
    shape.validate()?;
    Ok(shape)
}
