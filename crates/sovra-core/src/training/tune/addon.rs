//! The small add-on that teaching trains, instead of the whole model.
//!
//! A model's own numbers are never changed. Beside each chosen layer sits a
//! low-rank pair (`LoRA`): the layer's output gains `scale · B · A · x`, where
//! `A` is `[rank, inputs]` and `B` is `[outputs, rank]`.
//!
//! **Only `B` is trained.** `A` is fixed and derived from a seed, the same on
//! every computer. The change to the layer is then linear in `B`, so averaging
//! several computers' add-ons later acts on the real change to the model, where
//! averaging two trained factors separately would not (FFA-LoRA, Sun et al.
//! 2024; `FedEx-LoRA`, ACL 2025). Freezing `A` costs some accuracy for the same
//! rank, which the chosen rank allows for, and it needs no gradient for `A`.
//!
//! `B` starts at zero, so an untrained add-on leaves the model exactly as it was.
//!
//! The add-on file is what "Your taught models" keeps: a short header naming the
//! model it belongs to, then the values of every `B`. It is a few megabytes,
//! never the model itself.

use serde::{Deserialize, Serialize};

use super::{DecoderShape, ModelKey, TuneError};
use crate::group::ContentHash;
use crate::training::SourceSummary;

/// Most values an add-on may hold.
pub const MAX_ADDON_PARAMETERS: u64 = 16_777_216;
/// Largest header in an add-on file.
/// Longest card an add-on file may carry; a listing reads no more than this
/// plus the 16 bytes before it.
pub const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAGIC: &[u8; 8] = b"SOVRATUN";
const FORMAT: u32 = 1;

/// One kind of layer inside a decoder block that an add-on can sit beside. The
/// names are the ones model files and other tools use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetModule {
    QProj,
    KProj,
    VProj,
    OProj,
    GateProj,
    UpProj,
    DownProj,
}

impl TargetModule {
    /// Every kind, in the fixed order add-on values are laid out in.
    pub const ALL: [Self; 7] = [
        Self::QProj,
        Self::KProj,
        Self::VProj,
        Self::OProj,
        Self::GateProj,
        Self::UpProj,
        Self::DownProj,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::QProj => "q_proj",
            Self::KProj => "k_proj",
            Self::VProj => "v_proj",
            Self::OProj => "o_proj",
            Self::GateProj => "gate_proj",
            Self::UpProj => "up_proj",
            Self::DownProj => "down_proj",
        }
    }

    /// `(inputs, outputs)` of this layer in a model of `shape`.
    pub fn dims(self, shape: &DecoderShape) -> (usize, usize) {
        let hidden = shape.hidden_size as usize;
        let wide = shape.intermediate_size as usize;
        let query = (shape.num_attention_heads * shape.head_dim) as usize;
        let key_value = (shape.num_key_value_heads * shape.head_dim) as usize;
        match self {
            Self::QProj => (hidden, query),
            Self::KProj | Self::VProj => (hidden, key_value),
            Self::OProj => (query, hidden),
            Self::GateProj | Self::UpProj => (hidden, wide),
            Self::DownProj => (wide, hidden),
        }
    }

    fn index(self) -> u64 {
        match self {
            Self::QProj => 0,
            Self::KProj => 1,
            Self::VProj => 2,
            Self::OProj => 3,
            Self::GateProj => 4,
            Self::UpProj => 5,
            Self::DownProj => 6,
        }
    }
}

/// The add-on's size. Every layer of every block gets one: the placement that
/// measured best (Raschka; Unsloth's guide).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddonPlan {
    /// Width of each low-rank pair.
    pub rank: u16,
    /// The pair's output is scaled by `alpha / rank`.
    pub alpha: u16,
    /// Fixes every `A`. The same seed gives the same values on every computer.
    pub seed: u64,
}

/// One trained `B` matrix inside the flat add-on vector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AddonBlock {
    pub layer: u32,
    pub module: TargetModule,
    /// Where this `B` starts in the flat vector.
    pub offset: usize,
    /// The adapted layer's input width: columns of `A`.
    pub inputs: usize,
    /// The adapted layer's output width: rows of `B`.
    pub outputs: usize,
    pub rank: usize,
}

impl AddonBlock {
    /// Values in this block's `B`, stored row-major as `[outputs, rank]`.
    pub const fn len(&self) -> usize {
        self.outputs * self.rank
    }

    pub const fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub const fn range(&self) -> std::ops::Range<usize> {
        self.offset..self.offset + self.len()
    }
}

impl AddonPlan {
    pub const RANK: (u16, u16) = (1, 64);
    /// Rank 16 with alpha twice the rank: the common recommendation, one step
    /// above what a two-factor add-on would use, because only `B` learns.
    pub const RECOMMENDED: Self = Self {
        rank: 16,
        alpha: 32,
        seed: 42,
    };

    /// The scale applied to `B · A · x`.
    pub fn scale(&self) -> f32 {
        f32::from(self.alpha) / f32::from(self.rank)
    }

    /// Trained values for a model of `shape`: `rank × outputs` for every adapted
    /// layer.
    pub fn parameters(&self, shape: &DecoderShape) -> u64 {
        let per_layer: u64 = TargetModule::ALL
            .iter()
            .map(|module| module.dims(shape).1 as u64)
            .sum();
        u64::from(self.rank) * per_layer * u64::from(shape.num_hidden_layers)
    }

    pub fn validate(&self, shape: &DecoderShape) -> Result<(), TuneError> {
        let parameters = self.parameters(shape);
        if (Self::RANK.0..=Self::RANK.1).contains(&self.rank)
            && (1..=4 * Self::RANK.1).contains(&self.alpha)
            && (1..=MAX_ADDON_PARAMETERS).contains(&parameters)
        {
            Ok(())
        } else {
            Err(TuneError::UnreadableModel)
        }
    }

    /// Every trained `B`, in order, with no gaps: block by block, and inside a
    /// block in [`TargetModule::ALL`] order. This is the single definition of the
    /// flat add-on vector; the engine and the saved file both follow it.
    pub fn blocks(&self, shape: &DecoderShape) -> Vec<AddonBlock> {
        let rank = usize::from(self.rank);
        let mut blocks = Vec::new();
        let mut offset = 0;
        for layer in 0..shape.num_hidden_layers {
            for module in TargetModule::ALL {
                let (inputs, outputs) = module.dims(shape);
                let block = AddonBlock {
                    layer,
                    module,
                    offset,
                    inputs,
                    outputs,
                    rank,
                };
                offset += block.len();
                blocks.push(block);
            }
        }
        blocks
    }
}

/// The fixed `A` of one block: `[rank, inputs]`, row-major.
///
/// Values are uniform in `±1/√inputs`, drawn from a counter-based generator
/// keyed by the plan's seed, the block and the position, in plain integer
/// arithmetic until the last step. Every computer therefore gets bit-identical
/// values whatever its processor or operating system.
pub fn frozen_a(plan: &AddonPlan, block: &AddonBlock) -> Vec<f32> {
    let count = block.rank * block.inputs;
    // Inputs are at most `MAX_INTERMEDIATE`, far inside f32's exact integers.
    #[expect(
        clippy::cast_precision_loss,
        reason = "layer widths are small whole numbers"
    )]
    let bound = 1.0 / (block.inputs.max(1) as f32).sqrt();
    let stream = plan
        .seed
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add((u64::from(block.layer) << 8) | block.module.index());
    (0..count as u64)
        .map(|index| {
            let bits = mix(stream ^ mix(index));
            // The top 24 bits make a fraction in [0, 1) that f32 holds exactly.
            #[expect(
                clippy::cast_precision_loss,
                reason = "a 24-bit integer is exact in f32"
            )]
            let unit = (bits >> 40) as f32 / 16_777_216.0;
            (2.0 * unit - 1.0) * bound
        })
        .collect()
}

/// `SplitMix64`'s finaliser: a fixed, well-studied bit mixer.
const fn mix(value: u64) -> u64 {
    let mut z = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// What a taught model is, as its card on the page shows it. Saved inside the
/// add-on file, so the file alone says everything about itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TunedCard {
    pub name: String,
    pub base: ModelKey,
    /// The exact revision of the model it was taught on.
    pub base_revision: String,
    pub plan: AddonPlan,
    pub steps: u32,
    pub total_steps: u32,
    /// How surprised the model was by text it never learned from, before and
    /// after, in thousandths. `None` when the text was too short to keep some
    /// back.
    pub check_before_milli: Option<u32>,
    pub check_after_milli: Option<u32>,
    pub source: SourceSummary,
    pub made_unix_ms: u64,
}

impl TunedCard {
    pub fn validate(&self) -> Result<(), TuneError> {
        let name_ok = super::check_tune_name(&self.name).is_ok();
        let revision_ok = self.base_revision == self.base.info().revision;
        let steps_ok = self.steps <= self.total_steps;
        let file_ok = self
            .source
            .file_name
            .as_ref()
            .is_none_or(|name| name.chars().count() <= crate::training::MAX_FILE_NAME_CHARS);
        if name_ok && revision_ok && steps_ok && file_ok {
            Ok(())
        } else {
            Err(TuneError::UnreadableModel)
        }
    }
}

/// A taught model as a file: its card and the values of every `B`.
#[derive(Debug, Clone, PartialEq)]
pub struct AddonFile {
    pub card: TunedCard,
    pub values: Vec<f32>,
}

/// A taught model is named by the hash of its file.
pub type TunedId = ContentHash;

/// Writes an add-on file.
///
/// | Bytes | Field |
/// |---|---|
/// | 0..8 | `SOVRATUN` |
/// | 8..12 | format version (1), little-endian |
/// | 12..16 | header length `h`, little-endian |
/// | 16..16+h | the card as JSON |
/// | then | every `B` value as a little-endian `f32`, in [`AddonPlan::blocks`] order |
pub fn encode_addon(card: &TunedCard, values: &[f32]) -> Result<Vec<u8>, TuneError> {
    card.validate()?;
    if values.iter().any(|value| !value.is_finite()) {
        return Err(TuneError::UnreadableModel);
    }
    let header = serde_json::to_vec(card).map_err(|_| TuneError::UnreadableModel)?;
    if header.len() > MAX_HEADER_BYTES {
        return Err(TuneError::UnreadableModel);
    }
    let header_len = u32::try_from(header.len()).map_err(|_| TuneError::UnreadableModel)?;
    let mut file = Vec::with_capacity(16 + header.len() + values.len() * 4);
    file.extend_from_slice(MAGIC);
    file.extend_from_slice(&FORMAT.to_le_bytes());
    file.extend_from_slice(&header_len.to_le_bytes());
    file.extend_from_slice(&header);
    for value in values {
        file.extend_from_slice(&value.to_le_bytes());
    }
    Ok(file)
}

/// Reads an add-on file completely and checks it against the shape of the model
/// it names. Anything that does not add up is refused.
pub fn decode_addon(file: &[u8], shape: &DecoderShape) -> Result<AddonFile, TuneError> {
    let bad = || TuneError::UnreadableModel;
    let word = |at: usize| -> Result<u32, TuneError> {
        let bytes: [u8; 4] = file
            .get(at..at + 4)
            .and_then(|slice| slice.try_into().ok())
            .ok_or_else(bad)?;
        Ok(u32::from_le_bytes(bytes))
    };
    if file.get(..8) != Some(MAGIC.as_slice()) || word(8)? != FORMAT {
        return Err(bad());
    }
    let header_len = word(12)? as usize;
    if header_len > MAX_HEADER_BYTES {
        return Err(bad());
    }
    let header = file.get(16..16 + header_len).ok_or_else(bad)?;
    let card: TunedCard = serde_json::from_slice(header).map_err(|_| bad())?;
    card.validate()?;
    card.plan.validate(shape)?;
    let count = usize::try_from(card.plan.parameters(shape)).map_err(|_| bad())?;
    let body = &file[16 + header_len..];
    if body.len() != count * 4 {
        return Err(bad());
    }
    let values: Vec<f32> = body
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect();
    if values.iter().any(|value| !value.is_finite()) {
        return Err(bad());
    }
    Ok(AddonFile { card, values })
}

/// Reads only the card of an add-on file, for listing it without its values.
pub fn addon_card(file: &[u8]) -> Result<TunedCard, TuneError> {
    let bad = || TuneError::UnreadableModel;
    if file.get(..8) != Some(MAGIC.as_slice()) || file.get(8..12) != Some(&FORMAT.to_le_bytes()) {
        return Err(bad());
    }
    let length: [u8; 4] = file
        .get(12..16)
        .and_then(|slice| slice.try_into().ok())
        .ok_or_else(bad)?;
    let header_len = u32::from_le_bytes(length) as usize;
    if header_len > MAX_HEADER_BYTES {
        return Err(bad());
    }
    let header = file.get(16..16 + header_len).ok_or_else(bad)?;
    let card: TunedCard = serde_json::from_slice(header).map_err(|_| bad())?;
    card.validate()?;
    Ok(card)
}
