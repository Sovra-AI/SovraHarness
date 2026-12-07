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
    prompt_with(&|text| tokens.encode(text), system, turns)
}

/// [`prompt`] over any way of turning text into pieces.
///
/// Each message is measured once and the longest run of latest messages that
/// fits is found by adding those up, so a long chat costs one pass over it.
/// (Encoding the whole remaining chat again for every message left out took a
/// pass per message.) The run found is then encoded and checked for real, and
/// moved a message either way if the sum was a little out, so the answer is the
/// same as trying every start in turn.
fn prompt_with(
    encode: &dyn Fn(&str) -> Result<Vec<u32>, TuneError>,
    system: &str,
    turns: &[ChatTurn],
) -> Result<Vec<u32>, TuneError> {
    let room = (MAX_CONTEXT_TOKENS - MAX_REPLY_TOKENS) as usize;
    let from = |start: usize| encode(&conversation(system, &turns[start..]));
    let last = turns.len().saturating_sub(1);
    // What the layout costs with no messages, and each message on top of it.
    let frame = from(turns.len())?.len();
    let mut start = turns.len();
    let mut used = frame;
    while start > 0 {
        let turn = encode(&conversation(
            system,
            std::slice::from_ref(&turns[start - 1]),
        ))?
        .len()
        .saturating_sub(frame);
        if used + turn > room {
            break;
        }
        used += turn;
        start -= 1;
    }
    let mut start = start.min(last);
    let mut ids = from(start)?;
    if ids.len() <= room {
        // Earlier messages are added back while they still fit.
        while start > 0 {
            let more = from(start - 1)?;
            if more.len() > room {
                break;
            }
            ids = more;
            start -= 1;
        }
        return Ok(ids);
    }
    while start < last {
        start += 1;
        ids = from(start)?;
        if ids.len() <= room {
            return Ok(ids);
        }
    }
    // Even the latest message alone is too long: keep its end.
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

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use sovra_core::training::tune::Speaker;

    use super::*;

    /// One piece per byte: lengths add up exactly, like a real tokenizer's do
    /// across the chat markers.
    fn bytes(text: &str) -> Vec<u32> {
        text.bytes().map(u32::from).collect()
    }

    /// Every start tried in turn, as the prompt was first written.
    fn one_by_one(
        encode: &dyn Fn(&str) -> Result<Vec<u32>, TuneError>,
        system: &str,
        turns: &[ChatTurn],
    ) -> Vec<u32> {
        let room = (MAX_CONTEXT_TOKENS - MAX_REPLY_TOKENS) as usize;
        for start in 0..turns.len().max(1) {
            let ids = encode(&conversation(system, &turns[start.min(turns.len())..])).expect("ids");
            if ids.len() <= room {
                return ids;
            }
        }
        let ids = encode(&conversation(
            system,
            turns.last().map(std::slice::from_ref).unwrap_or_default(),
        ))
        .expect("ids");
        ids[ids.len().saturating_sub(room)..].to_vec()
    }

    fn chat(turns: usize, words: usize) -> Vec<ChatTurn> {
        (0..turns)
            .map(|index| ChatTurn {
                speaker: if index % 2 == 0 {
                    Speaker::Person
                } else {
                    Speaker::Model
                },
                text: format!("{index} {}", "word ".repeat(1 + (index * 7) % words)),
            })
            .collect()
    }

    #[test]
    fn a_long_chat_is_trimmed_in_one_pass_to_the_same_prompt() {
        let room = (MAX_CONTEXT_TOKENS - MAX_REPLY_TOKENS) as usize;
        for (turns, words) in [(0, 1), (1, 1), (3, 4), (40, 30), (300, 40)] {
            let turns = chat(turns, words);
            let calls = Cell::new(0usize);
            let counting = |text: &str| {
                calls.set(calls.get() + 1);
                Ok(bytes(text))
            };
            let ids = prompt_with(&counting, "Be kind.", &turns).expect("prompt");
            assert_eq!(
                ids,
                one_by_one(&|text| Ok(bytes(text)), "Be kind.", &turns),
                "{} turns",
                turns.len()
            );
            assert!(ids.len() <= room);
            assert!(
                calls.get() <= turns.len() + 4,
                "{} passes for {} messages",
                calls.get(),
                turns.len()
            );
        }
        // One message longer than the whole window keeps its end.
        let long = vec![ChatTurn {
            speaker: Speaker::Person,
            text: "long ".repeat(room),
        }];
        let ids = prompt_with(&|text| Ok(bytes(text)), "Be kind.", &long).expect("prompt");
        assert_eq!(ids.len(), room);
        assert_eq!(ids, one_by_one(&|text| Ok(bytes(text)), "Be kind.", &long));
    }

    #[test]
    fn a_tokenizer_whose_lengths_do_not_add_up_still_gets_the_same_prompt() {
        // Pieces that join across messages (every third byte is dropped), so
        // the sum of the parts is not the length of the whole.
        let lossy = |text: &str| -> Result<Vec<u32>, TuneError> {
            Ok(text
                .bytes()
                .enumerate()
                .filter(|(index, _)| index % 3 != 0)
                .map(|(_, byte)| u32::from(byte))
                .collect())
        };
        for turns in [5, 60, 200] {
            let turns = chat(turns, 50);
            assert_eq!(
                prompt_with(&lossy, "Be kind.", &turns).expect("prompt"),
                one_by_one(&lossy, "Be kind.", &turns)
            );
        }
    }
}
