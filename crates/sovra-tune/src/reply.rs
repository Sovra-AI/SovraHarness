//! Writing a reply one piece at a time.
//!
//! Each piece is drawn from the model's most likely candidates only (the
//! smallest set holding nine tenths of the chance), a little cooled, with pieces
//! already used made a little less likely so the reply does not go round in
//! circles. A fixed seed makes the same conversation give the same reply, which
//! is what lets the taught and untaught model be compared fairly.

use sovra_core::training::tune::{
    ChatTurn, MAX_CONTEXT_TOKENS, MAX_REPLY_TOKENS, TuneError, clean_reply, conversation,
};

use crate::{
    model::{Addon, Cache, Mode, Model},
    step_failed,
    tokens::Tokens,
};

const TEMPERATURE: f32 = 0.7;
const TOP_P: f32 = 0.9;
const REPEAT_PENALTY: f32 = 1.1;
/// The latest pieces the repeat penalty looks at.
const REPEAT_WINDOW: usize = 64;
/// Pieces written between two reports of the reply so far.
const REPORT_EVERY: usize = 4;

/// `SplitMix64`: a small, fixed generator, so a seed always draws the same.
struct Draw(u64);

impl Draw {
    fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        #[expect(
            clippy::cast_precision_loss,
            reason = "a 24-bit integer is exact in f32"
        )]
        let unit = (z >> 40) as f32 / 16_777_216.0;
        unit
    }
}

/// Picks the next piece from the model's scores.
fn pick(scores: &mut [f32], recent: &[u32], draw: &mut Draw) -> u32 {
    for &token in recent {
        if let Some(score) = scores.get_mut(token as usize) {
            *score = if *score > 0.0 {
                *score / REPEAT_PENALTY
            } else {
                *score * REPEAT_PENALTY
            };
        }
    }
    let top = scores.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut chances: Vec<(u32, f32)> = scores
        .iter()
        .enumerate()
        .map(|(index, score)| {
            (
                u32::try_from(index).unwrap_or(u32::MAX),
                ((score - top) / TEMPERATURE).exp(),
            )
        })
        .filter(|(_, chance)| *chance > 1e-6)
        .collect();
    chances.sort_by(|a, b| b.1.total_cmp(&a.1));
    let total: f32 = chances.iter().map(|(_, chance)| chance).sum();
    let mut kept = 0.0;
    let mut cut = chances.len();
    for (index, (_, chance)) in chances.iter().enumerate() {
        kept += chance / total;
        if kept >= TOP_P {
            cut = index + 1;
            break;
        }
    }
    chances.truncate(cut.max(1));
    let total: f32 = chances.iter().map(|(_, chance)| chance).sum();
    let mut target = draw.unit() * total;
    for (token, chance) in &chances {
        target -= chance;
        if target <= 0.0 {
            return *token;
        }
    }
    chances.first().map_or(0, |(token, _)| *token)
}

/// The conversation as pieces of text, leaving out the oldest messages until
/// it fits the reading window with room for the reply.
fn prompt(tokens: &Tokens, system: &str, turns: &[ChatTurn]) -> Result<Vec<u32>, TuneError> {
    let room = (MAX_CONTEXT_TOKENS - MAX_REPLY_TOKENS) as usize;
    for start in 0..turns.len().max(1) {
        let ids = tokens.encode(&conversation(system, &turns[start.min(turns.len())..]))?;
        if ids.len() <= room {
            return Ok(ids);
        }
    }
    // Even the latest message alone is too long: keep its end.
    let ids = tokens.encode(&conversation(
        system,
        turns.last().map(std::slice::from_ref).unwrap_or_default(),
    ))?;
    Ok(ids[ids.len().saturating_sub(room)..].to_vec())
}

pub(crate) fn reply(
    model: &Model,
    tokens: &Tokens,
    addon: Option<&Addon>,
    system: &str,
    turns: &[ChatTurn],
    seed: u64,
    on_text: &mut (dyn FnMut(&str) -> bool + Send),
) -> Result<String, TuneError> {
    let ids = prompt(tokens, system, turns)?;
    let mut cache = Cache::default();
    let mut draw = Draw(seed);
    let mut written: Vec<u32> = Vec::new();
    let mut next = ids;
    let mut recent: Vec<u32> = next.iter().rev().take(REPEAT_WINDOW).copied().collect();
    while written.len() < MAX_REPLY_TOKENS as usize {
        let hidden = model
            .hidden(&next, addon, Some(&mut cache), Mode::Talk)
            .map_err(step_failed)?;
        let last = hidden
            .narrow(0, next.len() - 1, 1)
            .and_then(|row| model.logits(&row, Mode::Talk))
            .and_then(|logits| logits.flatten_all())
            .and_then(|logits| logits.to_vec1::<f32>())
            .map_err(step_failed)?;
        let mut scores = last;
        let token = pick(&mut scores, &recent, &mut draw);
        if tokens.stops.contains(&token) {
            break;
        }
        written.push(token);
        recent.push(token);
        if recent.len() > REPEAT_WINDOW {
            recent.remove(0);
        }
        next = vec![token];
        if written.len().is_multiple_of(REPORT_EVERY)
            && !on_text(&clean_reply(&tokens.decode(&written)))
        {
            break;
        }
    }
    let text = clean_reply(&tokens.decode(&written));
    on_text(&text);
    Ok(text)
}
