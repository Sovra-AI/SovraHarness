//! What a Code session's model calls used and cost, after `OpenCode`'s session
//! usage: tokens in and out (cache reads and writes, reasoning), the price from the
//! model catalogue when it has one, and how full the model's context is.

use serde::{Deserialize, Serialize};

use crate::models::ModelInfo;

/// Tokens used by one or more model calls.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Prompt tokens, including those read from the cache.
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// Thinking tokens, when the service reports them apart.
    pub reasoning: u64,
}

impl Usage {
    pub fn add(&mut self, other: Self) {
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
        self.reasoning += other.reasoning;
    }

    pub fn total(&self) -> u64 {
        self.input + self.output
    }

    /// The price in billionths of a dollar, for keeping exact totals.
    pub fn cost_nanos(&self, model: &ModelInfo) -> Option<u64> {
        let dollars = self.cost(model)?;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a non-negative, finite cost rounded to whole billionths"
        )]
        let nanos = (dollars * 1e9).round() as u64;
        Some(nanos)
    }

    /// The price of these tokens in dollars, from the catalogue's per-token prices.
    /// `None` when the catalogue has no prompt and completion prices.
    pub fn cost(&self, model: &ModelInfo) -> Option<f64> {
        let input = model.token_price("prompt")?;
        let output = model.token_price("completion")?;
        let read = model.token_price("input_cache_read").unwrap_or(input);
        let write = model.token_price("input_cache_write").unwrap_or(input);
        let fresh = self
            .input
            .saturating_sub(self.cache_read)
            .saturating_sub(self.cache_write);
        #[expect(
            clippy::cast_precision_loss,
            reason = "token counts are far below 2^52; a cost needs no more precision"
        )]
        let cost = fresh as f64 * input
            + self.cache_read as f64 * read
            + self.cache_write as f64 * write
            + self.output as f64 * output;
        Some(cost)
    }
}

/// A session's usage so far, kept with its conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionUsage {
    pub total: Usage,
    /// Billionths of a dollar, when every turn had a price.
    pub cost: Option<u64>,
    /// What the latest model call sent, which is how full the context is.
    pub context_used: u64,
    pub context_window: Option<u64>,
}

impl SessionUsage {
    /// Adds a finished turn: its tokens, its cost and its last call's prompt size.
    pub fn add_turn(&mut self, turn: &TurnUsage) {
        let first = self.total == Usage::default();
        self.total.add(turn.usage);
        self.cost = match (first, self.cost, turn.cost) {
            (true, _, cost) => cost,
            (false, Some(sum), Some(cost)) => Some(sum.saturating_add(cost)),
            (false, _, _) => None,
        };
        if turn.context_used > 0 {
            self.context_used = turn.context_used;
        }
        if turn.context_window.is_some() {
            self.context_window = turn.context_window;
        }
    }

    /// How full the context is, 0-100, when the window is known.
    pub fn context_percent(&self) -> Option<u8> {
        let window = self.context_window.filter(|window| *window > 0)?;
        let percent = (self.context_used.saturating_mul(100) / window).min(100);
        u8::try_from(percent).ok()
    }

    /// The status line: `12.3k tokens · $0.04 · 18% of context`.
    pub fn summary(&self) -> Option<String> {
        if self.total == Usage::default() {
            return None;
        }
        let mut parts = vec![format!("{} tokens", short_count(self.total.total()))];
        if let Some(cost) = self.cost {
            parts.push(dollars(cost));
        }
        if let Some(percent) = self.context_percent() {
            parts.push(format!("{percent}% of context"));
        }
        Some(parts.join(" · "))
    }

    /// `/usage`: every count, in plain words.
    pub fn details(&self) -> String {
        let total = self.total;
        let mut lines = vec![
            format!("Sent to the model: {} tokens", group(total.input)),
            format!("Written by the model: {} tokens", group(total.output)),
        ];
        if total.cache_read > 0 || total.cache_write > 0 {
            lines.push(format!(
                "From the cache: {} read, {} written",
                group(total.cache_read),
                group(total.cache_write)
            ));
        }
        if total.reasoning > 0 {
            lines.push(format!("Thinking: {} tokens", group(total.reasoning)));
        }
        lines.push(match self.cost {
            Some(cost) => format!("Cost: {}", dollars(cost)),
            None => "Cost: unknown (the model's price isn't listed)".to_owned(),
        });
        if let (Some(percent), Some(window)) = (self.context_percent(), self.context_window) {
            lines.push(format!(
                "Context: {percent}% full ({} of {} tokens)",
                group(self.context_used),
                group(window)
            ));
        }
        lines.join("\n")
    }
}

/// One turn's usage as the runtime reports it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnUsage {
    pub usage: Usage,
    /// Billionths of a dollar.
    pub cost: Option<u64>,
    pub context_used: u64,
    pub context_window: Option<u64>,
}

fn short_count(count: u64) -> String {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a rounded display of a token count"
    )]
    let value = count as f64;
    if count >= 1_000_000 {
        format!("{:.1}M", value / 1_000_000.0)
    } else if count >= 1_000 {
        format!("{:.1}k", value / 1_000.0)
    } else {
        count.to_string()
    }
}

fn group(count: u64) -> String {
    let digits = count.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn dollars(nanos: u64) -> String {
    #[expect(clippy::cast_precision_loss, reason = "a rounded display of a cost")]
    let cost = nanos as f64 / 1e9;
    if cost > 0.0 && cost < 0.01 {
        "under $0.01".to_owned()
    } else {
        format!("${cost:.2}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn priced() -> ModelInfo {
        ModelInfo {
            pricing: [
                ("prompt".into(), "0.000003".into()),
                ("completion".into(), "0.000015".into()),
                ("input_cache_read".into(), "0.0000003".into()),
            ]
            .into(),
            ..ModelInfo::default()
        }
    }

    #[test]
    fn cost_prices_fresh_cached_and_written_tokens() {
        let usage = Usage {
            input: 10_000,
            output: 1_000,
            cache_read: 8_000,
            ..Usage::default()
        };
        let cost = usage.cost(&priced()).unwrap();
        // 2,000 fresh × 3e-6 + 8,000 cached × 3e-7 + 1,000 out × 1.5e-5
        assert!((cost - (0.006 + 0.0024 + 0.015)).abs() < 1e-9, "{cost}");
        assert_eq!(usage.cost(&ModelInfo::default()), None);
    }

    #[test]
    fn a_session_adds_turns_and_knows_how_full_the_context_is() {
        let mut session = SessionUsage::default();
        assert_eq!(session.summary(), None);
        let turn = TurnUsage {
            usage: Usage {
                input: 12_000,
                output: 300,
                ..Usage::default()
            },
            cost: Some(40_000_000),
            context_used: 36_000,
            context_window: Some(200_000),
        };
        session.add_turn(&turn);
        session.add_turn(&turn);
        assert_eq!(session.total.input, 24_000);
        assert_eq!(session.context_percent(), Some(18));
        assert_eq!(
            session.summary().as_deref(),
            Some("24.6k tokens · $0.08 · 18% of context")
        );
        // A turn without a price makes the total unknown rather than wrong.
        session.add_turn(&TurnUsage { cost: None, ..turn });
        assert_eq!(session.cost, None);
        assert!(
            session
                .details()
                .contains("Sent to the model: 36,000 tokens")
        );
        assert!(session.details().contains("Cost: unknown"));
    }

    #[test]
    fn small_costs_and_large_counts_read_plainly() {
        assert_eq!(dollars(4_000_000), "under $0.01");
        assert_eq!(dollars(1_234_000_000), "$1.23");
        let usage = Usage {
            input: 1_000,
            ..Usage::default()
        };
        assert_eq!(usage.cost_nanos(&priced()), Some(3_000_000));
        assert_eq!(short_count(1_250_000), "1.2M");
        assert_eq!(group(1_234_567), "1,234,567");
    }
}
