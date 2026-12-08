//! One teaching run: lessons read in a fixed order, a few at a time, each batch
//! changing the add-on's `B` once with Adam.
//!
//! The base model is never changed and needs no gradient of its own, so the
//! only numbers kept per trained value are `B` and Adam's two running averages.
//! A lesson is read one at a time and the gradients are summed over the batch,
//! so memory stays at one lesson's worth however large the batch.

use std::sync::Arc;

use candle_core::{DType, Device, Tensor, Var};
use serde::{Deserialize, Serialize};
use sovra_core::training::tune::{
    AddonPlan, Lessons, ModelKey, StepReport, TuneError, TuneSession, TuneSettings, lesson_order,
};

use crate::{
    model::{Addon, Mode, Model},
    step_failed,
    tokens::{Encoded, Tokens},
};

const MAGIC: &[u8; 8] = b"SOVRATCK";
const FORMAT: u32 = 1;
const MAX_HEADER_BYTES: usize = 16 * 1024;
const BETA1: f64 = 0.9;
const BETA2: f64 = 0.999;
const EPSILON: f64 = 1e-8;
/// Gradients longer than this are scaled down to it, so one odd batch cannot
/// throw the add-on off.
const CLIP: f64 = 1.0;

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Header {
    model: ModelKey,
    settings: TuneSettings,
    steps_done: u32,
    total_steps: u32,
    values: u64,
}

pub(crate) struct Session {
    key: ModelKey,
    model: Arc<Model>,
    settings: TuneSettings,
    learn: Vec<Encoded>,
    check: Vec<Encoded>,
    a: Vec<Tensor>,
    b: Vec<Var>,
    first: Vec<Tensor>,
    second: Vec<Tensor>,
    steps_done: u32,
    total_steps: u32,
    /// Lessons read so far in the step being worked on, their summed gradients
    /// and summed loss.
    read: u32,
    sums: Option<Vec<Tensor>>,
    loss_sum: f64,
    /// The order of the current pass over the lessons.
    order: (u32, Vec<usize>),
    pool: rayon::ThreadPool,
}

fn zeros_like(plan: &AddonPlan, model: &Model) -> candle_core::Result<Vec<Tensor>> {
    plan.blocks(&model.shape)
        .iter()
        .map(|block| Tensor::zeros((block.outputs, block.rank), DType::F32, &Device::Cpu))
        .collect()
}

fn encode_all(
    tokens: &Tokens,
    system: &str,
    lessons: &[sovra_core::training::tune::Lesson],
    limit: usize,
) -> Result<Vec<Encoded>, TuneError> {
    let mut out = Vec::with_capacity(lessons.len());
    for lesson in lessons {
        if let Some(encoded) = tokens.lesson(system, lesson, limit)? {
            out.push(encoded);
        }
    }
    Ok(out)
}

fn flat(tensors: &[Tensor]) -> Result<Vec<f32>, TuneError> {
    let mut out = Vec::new();
    for tensor in tensors {
        out.extend(
            tensor
                .flatten_all()
                .and_then(|t| t.to_vec1::<f32>())
                .map_err(step_failed)?,
        );
    }
    Ok(out)
}

fn milli(loss: f64) -> u32 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a finite, non-negative loss in thousandths, clamped to u32"
    )]
    let value = (loss * 1000.0).round().clamp(0.0, f64::from(u32::MAX)) as u32;
    value
}

impl Session {
    pub(crate) fn new(
        key: ModelKey,
        model: Arc<Model>,
        tokens: &Tokens,
        settings: &TuneSettings,
        lessons: &Lessons,
        checkpoint: Option<&[u8]>,
    ) -> Result<Self, TuneError> {
        settings.validate()?;
        settings.addon.validate(&model.shape)?;
        let system = key.info().system_prompt;
        let limit = settings.sequence_tokens as usize;
        let learn = encode_all(tokens, system, &lessons.learn, limit)?;
        if learn.is_empty() {
            return Err(TuneError::Source(
                "There is not enough text to learn from. Use a longer text.".into(),
            ));
        }
        let check = encode_all(tokens, system, &lessons.check, limit)?;
        let plan = settings.addon;
        let a = Addon::fixed(&plan, &model.shape).map_err(step_failed)?;
        let total_steps = settings.total_steps(learn.len());
        let pool = crate::thread_pool(usize::from(settings.threads))?;
        let mut session = Self {
            key,
            settings: *settings,
            b: Vec::new(),
            first: zeros_like(&plan, &model).map_err(step_failed)?,
            second: zeros_like(&plan, &model).map_err(step_failed)?,
            model,
            learn,
            check,
            a,
            steps_done: 0,
            total_steps,
            read: 0,
            sums: None,
            loss_sum: 0.0,
            order: (u32::MAX, Vec::new()),
            pool,
        };
        let start = zeros_like(&plan, &session.model).map_err(step_failed)?;
        session.b = start
            .iter()
            .map(Var::from_tensor)
            .collect::<candle_core::Result<_>>()
            .map_err(step_failed)?;
        if let Some(checkpoint) = checkpoint {
            session.restore(checkpoint)?;
        }
        Ok(session)
    }

    fn restore(&mut self, file: &[u8]) -> Result<(), TuneError> {
        let bad = || TuneError::InvalidCheckpoint;
        if file.get(..8) != Some(MAGIC.as_slice()) || file.get(8..12) != Some(&FORMAT.to_le_bytes())
        {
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
        let header: Header = serde_json::from_slice(file.get(16..16 + header_len).ok_or_else(bad)?)
            .map_err(|_| bad())?;
        let count = self.settings.addon.parameters(&self.model.shape);
        if header.model != self.key
            || header.settings != self.settings
            || header.values != count
            || header.total_steps != self.total_steps
            || header.steps_done > header.total_steps
        {
            return Err(bad());
        }
        let count = usize::try_from(count).map_err(|_| bad())?;
        let body = &file[16 + header_len..];
        if body.len() != count * 4 * 3 {
            return Err(bad());
        }
        let numbers: Vec<f32> = body
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
            .collect();
        if numbers.iter().any(|value| !value.is_finite()) {
            return Err(bad());
        }
        let blocks = self.settings.addon.blocks(&self.model.shape);
        let part = |index: usize, block: &sovra_core::training::tune::AddonBlock| {
            let start = index * count + block.offset;
            Tensor::from_slice(
                &numbers[start..start + block.len()],
                (block.outputs, block.rank),
                &Device::Cpu,
            )
        };
        for (position, block) in blocks.iter().enumerate() {
            self.b[position]
                .set(&part(0, block).map_err(|_| bad())?)
                .map_err(|_| bad())?;
            self.first[position] = part(1, block).map_err(|_| bad())?;
            self.second[position] = part(2, block).map_err(|_| bad())?;
        }
        self.steps_done = header.steps_done;
        Ok(())
    }

    fn lesson_at(&mut self, read: u64) -> usize {
        let count = self.learn.len() as u64;
        let pass = u32::try_from(read / count).unwrap_or(u32::MAX);
        if self.order.0 != pass {
            self.order = (
                pass,
                lesson_order(self.learn.len(), pass, self.settings.seed),
            );
        }
        self.order.1[usize::try_from(read % count).unwrap_or(0)]
    }

    /// Reads one lesson and adds its gradient to the step's sums.
    fn read_one(&mut self) -> Result<(f64, u64), TuneError> {
        let read =
            u64::from(self.steps_done) * u64::from(self.settings.batch) + u64::from(self.read);
        let index = self.lesson_at(read);
        let lesson = &self.learn[index];
        let addon = Addon::from_vars(&self.settings.addon, self.a.clone(), &self.b);
        let model = &self.model;
        let b = &self.b;
        let (loss, grads) = self
            .pool
            .install(|| -> Result<(f64, Vec<Tensor>), TuneError> {
                let loss = model.loss(
                    &lesson.tokens,
                    &lesson.positions,
                    &lesson.targets,
                    Some(&addon),
                    Mode::Learn,
                )?;
                let value = f64::from(loss.to_scalar::<f32>().map_err(step_failed)?);
                let store = loss.backward().map_err(step_failed)?;
                let grads = b
                    .iter()
                    .map(|var| {
                        store
                            .get(var.as_tensor())
                            .cloned()
                            .map_or_else(|| var.as_tensor().zeros_like(), Ok)
                    })
                    .collect::<candle_core::Result<Vec<_>>>()
                    .map_err(step_failed)?;
                Ok((value, grads))
            })?;
        if !loss.is_finite() {
            return Err(TuneError::Step);
        }
        let tokens = lesson.targets.len() as u64;
        self.sums = Some(match self.sums.take() {
            None => grads,
            Some(sums) => sums
                .iter()
                .zip(&grads)
                .map(|(sum, grad)| sum.add(grad))
                .collect::<candle_core::Result<_>>()
                .map_err(step_failed)?,
        });
        Ok((loss, tokens))
    }

    /// Adam on `B`, with the summed gradients averaged and clipped.
    fn apply(&mut self) -> Result<(), TuneError> {
        let Some(sums) = self.sums.take() else {
            return Ok(());
        };
        let batch = f64::from(self.read.max(1));
        let mut squares = 0.0;
        for sum in &sums {
            squares += f64::from(
                sum.sqr()
                    .and_then(|t| t.sum_all())
                    .and_then(|t| t.to_scalar::<f32>())
                    .map_err(step_failed)?,
            );
        }
        let norm = squares.sqrt() / batch;
        let shrink = if norm > CLIP { CLIP / norm } else { 1.0 };
        let step = f64::from(self.steps_done + 1);
        let rate = self
            .settings
            .learning_rate_at(self.steps_done, self.total_steps);
        let correct1 = 1.0 - BETA1.powf(step);
        let correct2 = 1.0 - BETA2.powf(step);
        for (index, sum) in sums.iter().enumerate() {
            let update = (|| -> candle_core::Result<Tensor> {
                let grad = sum.affine(shrink / batch, 0.0)?;
                let first = self.first[index]
                    .affine(BETA1, 0.0)?
                    .add(&grad.affine(1.0 - BETA1, 0.0)?)?;
                let second = self.second[index]
                    .affine(BETA2, 0.0)?
                    .add(&grad.sqr()?.affine(1.0 - BETA2, 0.0)?)?;
                let change = first
                    .affine(1.0 / correct1, 0.0)?
                    .div(
                        &second
                            .affine(1.0 / correct2, 0.0)?
                            .sqrt()?
                            .affine(1.0, EPSILON)?,
                    )?
                    .affine(rate, 0.0)?;
                let next = self.b[index].as_tensor().detach().sub(&change)?;
                self.b[index].set(&next)?;
                self.first[index] = first;
                self.second[index] = second;
                Ok(next)
            })();
            update.map_err(step_failed)?;
        }
        Ok(())
    }
}

impl TuneSession for Session {
    fn total_steps(&self) -> u32 {
        self.total_steps
    }

    fn steps_done(&self) -> u32 {
        self.steps_done
    }

    fn advance(&mut self) -> Result<StepReport, TuneError> {
        if self.steps_done >= self.total_steps {
            return Ok(StepReport {
                loss_milli: None,
                tokens: 0,
            });
        }
        let (loss, tokens) = self.read_one()?;
        self.loss_sum += loss;
        self.read += 1;
        if self.read < self.settings.batch {
            return Ok(StepReport {
                loss_milli: None,
                tokens,
            });
        }
        let mean = self.loss_sum / f64::from(self.read);
        self.apply()?;
        self.steps_done += 1;
        self.read = 0;
        self.loss_sum = 0.0;
        Ok(StepReport {
            loss_milli: Some(milli(mean)),
            tokens,
        })
    }

    fn check(&mut self) -> Result<Option<u32>, TuneError> {
        if self.check.is_empty() {
            return Ok(None);
        }
        let detached: Vec<Tensor> = self.b.iter().map(|var| var.as_tensor().detach()).collect();
        let addon = Addon {
            scale: f64::from(self.settings.addon.scale()),
            a: self.a.clone(),
            b: detached,
        };
        let model = &self.model;
        let check = &self.check;
        let total = self.pool.install(|| -> Result<f64, TuneError> {
            let mut total = 0.0;
            for lesson in check {
                let loss = model.loss(
                    &lesson.tokens,
                    &lesson.positions,
                    &lesson.targets,
                    Some(&addon),
                    Mode::Talk,
                )?;
                total += f64::from(loss.to_scalar::<f32>().map_err(step_failed)?);
            }
            Ok(total)
        })?;
        #[expect(
            clippy::cast_precision_loss,
            reason = "at most a few dozen kept-back lessons"
        )]
        let mean = total / check.len() as f64;
        Ok(mean.is_finite().then(|| milli(mean)))
    }

    fn checkpoint(&self) -> Result<Vec<u8>, TuneError> {
        let header = Header {
            model: self.key,
            settings: self.settings,
            steps_done: self.steps_done,
            total_steps: self.total_steps,
            values: self.settings.addon.parameters(&self.model.shape),
        };
        let header = serde_json::to_vec(&header).map_err(step_failed)?;
        let header_len = u32::try_from(header.len()).map_err(step_failed)?;
        let b: Vec<Tensor> = self.b.iter().map(|var| var.as_tensor().clone()).collect();
        let mut file = Vec::new();
        file.extend_from_slice(MAGIC);
        file.extend_from_slice(&FORMAT.to_le_bytes());
        file.extend_from_slice(&header_len.to_le_bytes());
        file.extend_from_slice(&header);
        for part in [flat(&b)?, flat(&self.first)?, flat(&self.second)?] {
            for value in part {
                file.extend_from_slice(&value.to_le_bytes());
            }
        }
        Ok(file)
    }

    fn values(&self) -> Result<Vec<f32>, TuneError> {
        let b: Vec<Tensor> = self.b.iter().map(|var| var.as_tensor().clone()).collect();
        flat(&b)
    }
}
