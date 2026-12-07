//! A decoder-only chat model (Llama and Qwen2 layouts) in candle tensors, with
//! the optional add-on beside every linear layer.
//!
//! One implementation serves learning and talking, so what is taught is exactly
//! what answers. Learning uses operations that can be differentiated; talking
//! uses candle's fused ones and a key/value cache.

use std::path::Path;

use candle_core::{CpuStorage, CustomOp2, D, DType, Device, Layout, Shape, Tensor, Var};
use sovra_core::training::tune::{
    AddonFile, AddonPlan, DecoderShape, ModelFamily, TargetModule, TuneError, frozen_a,
};

use crate::{read_failed, step_failed};

/// Positions the rotary tables are made for. Lessons and conversations are far
/// shorter.
const MAX_POSITIONS: usize = 4096;

/// `x·Wᵀ` for a weight that never learns, with a backward pass that works out
/// only `x`'s gradient.
///
/// candle's own product always works out both sides' gradients. For a frozen
/// model that doubles the work of learning and keeps a weight-sized gradient for
/// every layer, none of which is used. Here the product is worked out without a
/// graph and passed through this operation, whose backward pass is `grad·W`.
struct FrozenProduct {
    /// `[outputs, inputs]`.
    weight: Tensor,
}

impl CustomOp2 for FrozenProduct {
    fn name(&self) -> &'static str {
        "frozen-product"
    }

    fn cpu_fwd(
        &self,
        _input: &CpuStorage,
        _input_layout: &Layout,
        product: &CpuStorage,
        layout: &Layout,
    ) -> candle_core::Result<(CpuStorage, Shape)> {
        // The product is a fresh matrix result: contiguous from its start.
        let count = layout.shape().elem_count();
        let values = product.as_slice::<f32>()?;
        if !layout.is_contiguous() || values.len() < layout.start_offset() + count {
            candle_core::bail!("frozen-product expects a fresh f32 product");
        }
        let start = layout.start_offset();
        Ok((
            CpuStorage::F32(values[start..start + count].to_vec()),
            layout.shape().clone(),
        ))
    }

    fn bwd(
        &self,
        _input: &Tensor,
        _product: &Tensor,
        _result: &Tensor,
        grad: &Tensor,
    ) -> candle_core::Result<(Option<Tensor>, Option<Tensor>)> {
        Ok((Some(grad.matmul(&self.weight)?), None))
    }
}

/// Multiply-adds in one go of the dot product, so the compiler keeps eight
/// running sums in one vector register.
const LANES: usize = 8;

fn dot(row: &[f32], x: &[f32]) -> f32 {
    let mut sums = [0f32; LANES];
    let (rows, row_tail) = row.as_chunks::<LANES>();
    let (xs, x_tail) = x.as_chunks::<LANES>();
    for (row, x) in rows.iter().zip(xs) {
        for ((sum, a), b) in sums.iter_mut().zip(row).zip(x) {
            *sum += a * b;
        }
    }
    let tail: f32 = row_tail.iter().zip(x_tail).map(|(a, b)| a * b).sum();
    sums.iter().sum::<f32>() + tail
}

/// `x·Wᵀ` for a single row `x`, the shape of every step of a reply, with the
/// outputs shared out between threads. The matrix library handles one row on
/// one thread, which made replies several times slower than the memory allows.
fn row_product(x: &Tensor, weight: &Tensor) -> candle_core::Result<Tensor> {
    use rayon::prelude::*;
    let (outputs, inputs) = weight.dims2()?;
    let x = x.flatten_all()?.to_vec1::<f32>()?;
    if x.len() != inputs {
        candle_core::bail!("row product: {} inputs for a {inputs}-wide layer", x.len());
    }
    let (storage, layout) = weight.storage_and_layout();
    let candle_core::Storage::Cpu(cpu) = &*storage else {
        candle_core::bail!("row product runs on the processor");
    };
    let all = cpu.as_slice::<f32>()?;
    let start = layout.start_offset();
    if !layout.is_contiguous() || all.len() < start + outputs * inputs {
        candle_core::bail!("row product expects a whole f32 weight");
    }
    let weights = &all[start..start + outputs * inputs];
    let mut y = vec![0f32; outputs];
    y.par_chunks_mut(64).enumerate().for_each(|(chunk, ys)| {
        for (offset, y) in ys.iter_mut().enumerate() {
            let row = (chunk * 64 + offset) * inputs;
            *y = dot(&weights[row..row + inputs], &x);
        }
    });
    drop(storage);
    Tensor::from_vec(y, (1, outputs), &Device::Cpu)
}

/// `x·Wᵀ` with `W` frozen. Learning gets the cheap backward pass above; a
/// single row while talking gets the threaded product.
pub(crate) fn product(x: &Tensor, weight: &Tensor, mode: Mode) -> candle_core::Result<Tensor> {
    if mode == Mode::Talk
        && x.dims().first() == Some(&1)
        && x.rank() == 2
        && weight.dtype() == DType::F32
        && weight.is_contiguous()
    {
        return row_product(x, weight);
    }
    if mode == Mode::Learn && x.track_op() {
        let plain = x.detach().matmul(&weight.t()?)?;
        x.apply_op2(
            &plain,
            FrozenProduct {
                weight: weight.clone(),
            },
        )
    } else {
        x.matmul(&weight.t()?)
    }
}

pub(crate) struct Linear {
    /// `[outputs, inputs]`, as the file stores it.
    weight: Tensor,
    bias: Option<Tensor>,
}

impl Linear {
    fn forward(&self, x: &Tensor, mode: Mode) -> candle_core::Result<Tensor> {
        let y = product(x, &self.weight, mode)?;
        match &self.bias {
            Some(bias) => y.broadcast_add(bias),
            None => Ok(y),
        }
    }
}

pub(crate) struct Layer {
    input_norm: Tensor,
    post_norm: Tensor,
    /// In [`TargetModule::ALL`] order.
    linears: [Linear; 7],
}

/// The frozen model, as loaded from its files.
pub(crate) struct Model {
    pub(crate) shape: DecoderShape,
    embed: Tensor,
    /// The output layer; the same tensor as `embed` when the model ties them.
    head: Tensor,
    layers: Vec<Layer>,
    norm: Tensor,
    cos: Tensor,
    sin: Tensor,
    eps: f64,
}

/// One add-on's tensors: the fixed `A` and the learned `B` of every block, in
/// [`AddonPlan::blocks`] order.
pub(crate) struct Addon {
    pub(crate) scale: f64,
    pub(crate) a: Vec<Tensor>,
    pub(crate) b: Vec<Tensor>,
}

impl Addon {
    /// The fixed halves for `plan`, and `B` as given (zero for a new add-on).
    pub(crate) fn fixed(
        plan: &AddonPlan,
        shape: &DecoderShape,
    ) -> candle_core::Result<Vec<Tensor>> {
        plan.blocks(shape)
            .iter()
            .map(|block| {
                Tensor::from_vec(
                    frozen_a(plan, block),
                    (block.rank, block.inputs),
                    &Device::Cpu,
                )
            })
            .collect()
    }

    /// An add-on read from its file.
    pub(crate) fn from_file(file: &AddonFile, shape: &DecoderShape) -> Result<Self, TuneError> {
        let plan = file.card.plan;
        let a = Self::fixed(&plan, shape).map_err(read_failed)?;
        let b = plan
            .blocks(shape)
            .iter()
            .map(|block| {
                Tensor::from_slice(
                    &file.values[block.range()],
                    (block.outputs, block.rank),
                    &Device::Cpu,
                )
            })
            .collect::<candle_core::Result<Vec<_>>>()
            .map_err(read_failed)?;
        Ok(Self {
            scale: f64::from(plan.scale()),
            a,
            b,
        })
    }

    /// The learned halves as trainable variables.
    pub(crate) fn from_vars(plan: &AddonPlan, a: Vec<Tensor>, vars: &[Var]) -> Self {
        Self {
            scale: f64::from(plan.scale()),
            a,
            b: vars.iter().map(|var| var.as_tensor().clone()).collect(),
        }
    }
}

/// Keys and values of every position read so far, per layer, so each new piece
/// of a reply reads only itself.
#[derive(Default)]
pub(crate) struct Cache {
    layers: Vec<Option<(Tensor, Tensor)>>,
    pub(crate) len: usize,
}

fn rotary_tables(shape: &DecoderShape) -> candle_core::Result<(Tensor, Tensor)> {
    let half = (shape.head_dim / 2) as usize;
    #[expect(
        clippy::cast_precision_loss,
        reason = "thousandths of a rotary base up to a trillion stay well inside f64"
    )]
    let theta = shape.rope_theta_milli as f64 / 1000.0;
    let positions = (shape.max_position_embeddings as usize).min(MAX_POSITIONS);
    let mut cos = Vec::with_capacity(positions * half);
    let mut sin = Vec::with_capacity(positions * half);
    for position in 0..positions {
        for index in 0..half {
            #[expect(
                clippy::cast_precision_loss,
                reason = "positions and widths are small whole numbers"
            )]
            let angle = position as f64 / theta.powf(2.0 * index as f64 / (2 * half) as f64);
            #[expect(
                clippy::cast_possible_truncation,
                reason = "the tables are f32 like the model"
            )]
            {
                cos.push(angle.cos() as f32);
                sin.push(angle.sin() as f32);
            }
        }
    }
    Ok((
        Tensor::from_vec(cos, (positions, half), &Device::Cpu)?,
        Tensor::from_vec(sin, (positions, half), &Device::Cpu)?,
    ))
}

/// Reads a model's weights from its `model.safetensors`, checking every tensor's
/// size against the shape and turning the numbers into f32.
pub(crate) fn load(shape: DecoderShape, weights: &Path) -> Result<Model, TuneError> {
    let bytes = std::fs::read(weights).map_err(read_failed)?;
    let file = safetensors::SafeTensors::deserialize(&bytes).map_err(read_failed)?;
    let hidden = shape.hidden_size as usize;
    let fetch = |name: &str, dims: &[usize]| -> Result<Tensor, TuneError> {
        use candle_core::safetensors::Load as _;
        let view = file.tensor(name).map_err(read_failed)?;
        if view.shape() != dims {
            tracing::warn!(name, ?dims, found = ?view.shape(), "a model tensor has the wrong size");
            return Err(TuneError::UnreadableModel);
        }
        view.load(&Device::Cpu)
            .and_then(|tensor| tensor.to_dtype(DType::F32))
            .map_err(read_failed)
    };
    let vocab = shape.vocab_size as usize;
    let embed = fetch("model.embed_tokens.weight", &[vocab, hidden])?;
    let head = if file.names().contains(&"lm_head.weight") && !shape.tie_word_embeddings {
        fetch("lm_head.weight", &[vocab, hidden])?
    } else if shape.tie_word_embeddings {
        embed.clone()
    } else {
        return Err(TuneError::UnreadableModel);
    };
    let bias = shape.attention_bias || shape.family == ModelFamily::Qwen2;
    let mut layers = Vec::with_capacity(shape.num_hidden_layers as usize);
    for index in 0..shape.num_hidden_layers {
        let prefix = format!("model.layers.{index}");
        let linear = |module: TargetModule| -> Result<Linear, TuneError> {
            let (inputs, outputs) = module.dims(&shape);
            let place = match module {
                TargetModule::QProj
                | TargetModule::KProj
                | TargetModule::VProj
                | TargetModule::OProj => "self_attn",
                TargetModule::GateProj | TargetModule::UpProj | TargetModule::DownProj => "mlp",
            };
            let name = format!("{prefix}.{place}.{}", module.name());
            let has_bias = bias
                && matches!(
                    module,
                    TargetModule::QProj | TargetModule::KProj | TargetModule::VProj
                );
            Ok(Linear {
                weight: fetch(&format!("{name}.weight"), &[outputs, inputs])?,
                bias: if has_bias {
                    Some(fetch(&format!("{name}.bias"), &[outputs])?)
                } else {
                    None
                },
            })
        };
        layers.push(Layer {
            input_norm: fetch(&format!("{prefix}.input_layernorm.weight"), &[hidden])?,
            post_norm: fetch(
                &format!("{prefix}.post_attention_layernorm.weight"),
                &[hidden],
            )?,
            linears: [
                linear(TargetModule::QProj)?,
                linear(TargetModule::KProj)?,
                linear(TargetModule::VProj)?,
                linear(TargetModule::OProj)?,
                linear(TargetModule::GateProj)?,
                linear(TargetModule::UpProj)?,
                linear(TargetModule::DownProj)?,
            ],
        });
    }
    let norm = fetch("model.norm.weight", &[hidden])?;
    let (cos, sin) = rotary_tables(&shape).map_err(read_failed)?;
    let eps = f64::from(shape.rms_norm_eps_nano) / 1e9;
    Ok(Model {
        shape,
        embed,
        head,
        layers,
        norm,
        cos,
        sin,
        eps,
    })
}

/// How a forward pass is run.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Every operation can be differentiated, so the add-on can learn.
    Learn,
    /// Fused operations, no gradient.
    Talk,
}

impl Model {
    fn norm(&self, x: &Tensor, weight: &Tensor, mode: Mode) -> candle_core::Result<Tensor> {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "norm epsilons are tiny and f32 is the model's own precision"
        )]
        let eps = self.eps as f32;
        match mode {
            Mode::Learn => candle_nn::ops::rms_norm_slow(x, weight, eps),
            Mode::Talk => candle_nn::ops::rms_norm(x, weight, eps),
        }
    }

    /// One linear layer with its add-on beside it: `x·Wᵀ + scale·(x·Aᵀ)·Bᵀ`.
    fn linear(
        layer: &Layer,
        module: usize,
        block: usize,
        addon: Option<&Addon>,
        x: &Tensor,
        mode: Mode,
    ) -> candle_core::Result<Tensor> {
        let y = layer.linears[module].forward(x, mode)?;
        match addon {
            Some(addon) => {
                let low = product(x, &addon.a[block], mode)?;
                let extra = low.matmul(&addon.b[block].t()?)?;
                y.add(&extra.affine(addon.scale, 0.0)?)
            }
            None => Ok(y),
        }
    }

    /// Hidden states after the last norm for `tokens`, which follow `cache.len`
    /// positions already read. `[tokens, hidden]`.
    #[expect(
        clippy::many_single_char_names,
        reason = "x, h, q, k and v are the names attention is written with everywhere"
    )]
    pub(crate) fn hidden(
        &self,
        tokens: &[u32],
        addon: Option<&Addon>,
        mut cache: Option<&mut Cache>,
        mode: Mode,
    ) -> candle_core::Result<Tensor> {
        let count = tokens.len();
        let offset = cache.as_ref().map_or(0, |cache| cache.len);
        if count == 0 || offset + count > self.cos.dim(0)? {
            candle_core::bail!("the text is longer than the model's reading window");
        }
        let shape = &self.shape;
        let heads = shape.num_attention_heads as usize;
        let kv_heads = shape.num_key_value_heads as usize;
        let head_dim = shape.head_dim as usize;
        let repeat = heads / kv_heads;
        let ids = Tensor::from_slice(tokens, count, &Device::Cpu)?;
        let mut x = self.embed.index_select(&ids, 0)?;
        let cos = self.cos.narrow(0, offset, count)?;
        let sin = self.sin.narrow(0, offset, count)?;
        let mask = if count > 1 {
            let total = offset + count;
            let values: Vec<f32> = (0..count)
                .flat_map(|row| {
                    (0..total).map(move |column| {
                        if column > offset + row {
                            f32::NEG_INFINITY
                        } else {
                            0.0
                        }
                    })
                })
                .collect();
            Some(Tensor::from_vec(values, (count, total), &Device::Cpu)?)
        } else {
            None
        };
        if let Some(cache) = cache.as_mut()
            && cache.layers.len() != self.layers.len()
        {
            cache.layers = (0..self.layers.len()).map(|_| None).collect();
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "head widths are small whole numbers"
        )]
        let scale = 1.0 / (head_dim as f64).sqrt();
        for (index, layer) in self.layers.iter().enumerate() {
            let block = index * TargetModule::ALL.len();
            let h = self.norm(&x, &layer.input_norm, mode)?;
            let q = Self::linear(layer, 0, block, addon, &h, mode)?;
            let k = Self::linear(layer, 1, block + 1, addon, &h, mode)?;
            let v = Self::linear(layer, 2, block + 2, addon, &h, mode)?;
            // [heads, tokens, head_dim], with a leading 1 for the rotary op.
            let split = |t: Tensor, n: usize| -> candle_core::Result<Tensor> {
                t.reshape((count, n, head_dim))?
                    .transpose(0, 1)?
                    .contiguous()?
                    .unsqueeze(0)
            };
            let (q, k, v) = (split(q, heads)?, split(k, kv_heads)?, split(v, kv_heads)?);
            let (q, k) = match mode {
                Mode::Learn => (
                    candle_nn::rotary_emb::rope_slow(&q, &cos, &sin)?,
                    candle_nn::rotary_emb::rope_slow(&k, &cos, &sin)?,
                ),
                Mode::Talk => (
                    candle_nn::rotary_emb::rope(&q, &cos, &sin)?,
                    candle_nn::rotary_emb::rope(&k, &cos, &sin)?,
                ),
            };
            let (q, mut k, mut v) = (q.squeeze(0)?, k.squeeze(0)?, v.squeeze(0)?);
            if let Some(cache) = cache.as_mut() {
                if let Some((past_k, past_v)) = &cache.layers[index] {
                    k = Tensor::cat(&[past_k, &k], 1)?;
                    v = Tensor::cat(&[past_v, &v], 1)?;
                }
                cache.layers[index] = Some((k.clone(), v.clone()));
            }
            let total = k.dim(1)?;
            // Grouped attention: each key/value head serves `repeat` query heads.
            let widen = |t: &Tensor| -> candle_core::Result<Tensor> {
                if repeat == 1 {
                    Ok(t.clone())
                } else {
                    t.unsqueeze(1)?
                        .expand((kv_heads, repeat, total, head_dim))?
                        .reshape((heads, total, head_dim))
                }
            };
            let (k, v) = (widen(&k)?, widen(&v)?);
            let mut scores = q.matmul(&k.t()?)?.affine(scale, 0.0)?;
            if let Some(mask) = &mask {
                scores = scores.broadcast_add(mask)?;
            }
            let weights = match mode {
                Mode::Learn => candle_nn::ops::softmax(&scores, D::Minus1)?,
                Mode::Talk => candle_nn::ops::softmax_last_dim(&scores)?,
            };
            let attended = weights
                .matmul(&v)?
                .transpose(0, 1)?
                .contiguous()?
                .reshape((count, heads * head_dim))?;
            x = x.add(&Self::linear(layer, 3, block + 3, addon, &attended, mode)?)?;
            let h = self.norm(&x, &layer.post_norm, mode)?;
            let gate = Self::linear(layer, 4, block + 4, addon, &h, mode)?.silu()?;
            let up = Self::linear(layer, 5, block + 5, addon, &h, mode)?;
            x = x.add(&Self::linear(
                layer,
                6,
                block + 6,
                addon,
                &gate.mul(&up)?,
                mode,
            )?)?;
        }
        if let Some(cache) = cache {
            cache.len = offset + count;
        }
        self.norm(&x, &self.norm, mode)
    }

    /// Scores for the next piece after each row of `hidden`. `[rows, vocab]`.
    pub(crate) fn logits(&self, hidden: &Tensor, mode: Mode) -> candle_core::Result<Tensor> {
        product(hidden, &self.head, mode)
    }

    /// Mean cross entropy of predicting `targets[i]` from position `positions[i]`
    /// of `tokens`. Only those positions reach the output layer, which is most of
    /// the memory a lesson needs on a large vocabulary.
    pub(crate) fn loss(
        &self,
        tokens: &[u32],
        positions: &[u32],
        targets: &[u32],
        addon: Option<&Addon>,
        mode: Mode,
    ) -> Result<Tensor, TuneError> {
        let hidden = self
            .hidden(tokens, addon, None, mode)
            .map_err(step_failed)?;
        let rows =
            Tensor::from_slice(positions, positions.len(), &Device::Cpu).map_err(step_failed)?;
        let picked = hidden.index_select(&rows, 0).map_err(step_failed)?;
        let logits = self.logits(&picked, mode).map_err(step_failed)?;
        let targets =
            Tensor::from_slice(targets, targets.len(), &Device::Cpu).map_err(step_failed)?;
        candle_nn::loss::cross_entropy(&logits, &targets).map_err(step_failed)
    }
}
