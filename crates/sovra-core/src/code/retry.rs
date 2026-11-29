//! When the Code helper retries a failed model call, kept to `OpenCode`'s schedule
//! (`model-retry.ts`). General failures wait 2 s, then double, capped at 10 s per gap,
//! for at most 10 retries; a provider's retry-after is honoured up to 15 minutes. A
//! machine with no network path to the provider (the name didn't resolve, no route)
//! retries on its own budget, gaps capped at 30 s, for up to an hour after the first
//! such failure. Timed-out attempts already waited minutes, so only three are retried.
//! Jitter is passed in, so the schedule itself is deterministic and testable.

/// Most retries of ordinary failures.
pub const MAX_RETRIES: u32 = 10;
/// Most retries of timed-out attempts.
pub const MAX_TIMEOUT_RETRIES: u32 = 3;
const FIRST_GAP_MS: u64 = 2_000;
const GAP_CAP_MS: u64 = 10_000;
const UNREACHABLE_GAP_CAP_MS: u64 = 30_000;
const UNREACHABLE_WINDOW_MS: u64 = 60 * 60 * 1_000;
const RETRY_AFTER_MAX_MS: u64 = 15 * 60 * 1_000;

/// What went wrong with one model call, as far as retrying cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// The provider asked to slow down, optionally saying how long to wait.
    RateLimit { retry_after_ms: Option<u64> },
    /// The provider failed on its side (5xx, overloaded), optionally with a wait.
    ProviderInternal { retry_after_ms: Option<u64> },
    /// The attempt timed out.
    Timeout,
    /// This machine has no network path to the provider.
    Unreachable,
    /// Anything else the provider says can be retried (a dropped stream).
    Retryable,
    /// Not worth retrying: bad key, bad request, unknown model, quota used up.
    Fatal,
}

impl Failure {
    fn retry_after_ms(self) -> Option<u64> {
        match self {
            Self::RateLimit { retry_after_ms } | Self::ProviderInternal { retry_after_ms } => {
                retry_after_ms.map(|ms| ms.min(RETRY_AFTER_MAX_MS))
            }
            Self::Timeout | Self::Unreachable | Self::Retryable | Self::Fatal => None,
        }
    }
}

/// The decision to try again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Retry {
    /// The attempt about to start (the first call is attempt 1).
    pub attempt: u32,
    pub delay_ms: u64,
}

/// One call's retry state, from its first failure to success or giving up.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RetryPolicy {
    retries: u32,
    timeouts: u32,
    /// Gaps used on the unreachable budget, and when it started.
    unreachable: u32,
    unreachable_since_ms: Option<u64>,
}

impl RetryPolicy {
    /// Whether and when to try again after `failure` at `now_ms`. `jitter` is a factor
    /// in 0.8–1.2, as `OpenCode`'s jittered schedules use.
    pub fn next(&mut self, failure: Failure, now_ms: u64, jitter: f64) -> Option<Retry> {
        let jitter = jitter.clamp(0.8, 1.2);
        let delay_ms = match failure {
            Failure::Fatal => return None,
            Failure::Unreachable => {
                let since = *self.unreachable_since_ms.get_or_insert(now_ms);
                if now_ms.saturating_sub(since) > UNREACHABLE_WINDOW_MS {
                    return None;
                }
                let gap = gap(self.unreachable, UNREACHABLE_GAP_CAP_MS);
                self.unreachable += 1;
                // Jitter can push a capped gap up by a fifth, so cap again after it.
                scale(gap, jitter).min(UNREACHABLE_GAP_CAP_MS)
            }
            Failure::Timeout
            | Failure::RateLimit { .. }
            | Failure::ProviderInternal { .. }
            | Failure::Retryable => {
                if self.retries >= MAX_RETRIES {
                    return None;
                }
                if failure == Failure::Timeout {
                    self.timeouts += 1;
                    if self.timeouts > MAX_TIMEOUT_RETRIES {
                        return None;
                    }
                }
                let base = scale(gap(self.retries, GAP_CAP_MS), jitter);
                self.retries += 1;
                failure.retry_after_ms().map_or(base, |wait| base.max(wait))
            }
        };
        Some(Retry {
            attempt: self.retries + self.unreachable + 1,
            delay_ms,
        })
    }
}

/// `2 s × 2ⁿ`, capped.
fn gap(step: u32, cap_ms: u64) -> u64 {
    FIRST_GAP_MS
        .saturating_mul(1u64.checked_shl(step).unwrap_or(u64::MAX))
        .min(cap_ms)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "gaps are at most minutes, far inside f64's exact range and u64"
)]
fn scale(ms: u64, factor: f64) -> u64 {
    (ms as f64 * factor).ceil() as u64
}

/// The status line while waiting, as the plan words it ("Attempt 2 – retrying in 4s").
pub fn status_line(retry: Retry) -> String {
    format!(
        "Attempt {} – retrying in {}s",
        retry.attempt,
        retry.delay_ms.div_ceil(1_000)
    )
}

#[cfg(test)]
mod tests {
    use super::{Failure, MAX_RETRIES, Retry, RetryPolicy, status_line};

    fn delays(failure: Failure, count: usize) -> Vec<Option<u64>> {
        let mut policy = RetryPolicy::default();
        (0..count)
            .map(|_| policy.next(failure, 0, 1.0).map(|retry| retry.delay_ms))
            .collect()
    }

    #[test]
    fn ordinary_failures_back_off_to_ten_seconds_for_ten_retries() {
        let got = delays(Failure::Retryable, 12);
        let want: Vec<Option<u64>> = [2_000, 4_000, 8_000]
            .into_iter()
            .chain([10_000; 7])
            .map(Some)
            .chain([None, None])
            .collect();
        assert_eq!(got, want);
        assert_eq!(got.iter().flatten().count(), MAX_RETRIES as usize);
    }

    #[test]
    fn retry_after_is_honoured_up_to_fifteen_minutes() {
        let mut policy = RetryPolicy::default();
        let long = Failure::RateLimit {
            retry_after_ms: Some(60_000),
        };
        assert_eq!(policy.next(long, 0, 1.0).map(|r| r.delay_ms), Some(60_000));
        let hostile = Failure::ProviderInternal {
            retry_after_ms: Some(10 * 60 * 60 * 1_000),
        };
        assert_eq!(
            policy.next(hostile, 0, 1.0).map(|r| r.delay_ms),
            Some(15 * 60 * 1_000)
        );
    }

    #[test]
    fn timeouts_stop_after_three_and_fatal_never_retries() {
        let got = delays(Failure::Timeout, 5);
        assert_eq!(got.iter().flatten().count(), 3);
        assert_eq!(got[3], None);
        assert_eq!(delays(Failure::Fatal, 1), [None]);
    }

    #[test]
    fn an_unreachable_network_retries_for_an_hour_on_its_own_budget() {
        let mut policy = RetryPolicy::default();
        for _ in 0..12 {
            policy.next(Failure::Retryable, 0, 1.0);
        }
        // The general budget is spent, but a dropped network still retries.
        let first = policy.next(Failure::Unreachable, 0, 1.2).expect("retry");
        assert_eq!(first.delay_ms, 2_400);
        let later: Vec<u64> = (0..6)
            .map(|_| {
                policy
                    .next(Failure::Unreachable, 1_000, 1.2)
                    .expect("retry")
                    .delay_ms
            })
            .collect();
        assert_eq!(later, [4_800, 9_600, 19_200, 30_000, 30_000, 30_000]);
        assert_eq!(
            policy.next(Failure::Unreachable, 60 * 60 * 1_000 + 1, 1.0),
            None
        );
    }

    #[test]
    fn attempts_count_from_the_first_call() {
        let mut policy = RetryPolicy::default();
        let retry = policy.next(Failure::Retryable, 0, 1.0).expect("retry");
        assert_eq!(
            retry,
            Retry {
                attempt: 2,
                delay_ms: 2_000
            }
        );
        assert_eq!(status_line(retry), "Attempt 2 – retrying in 2s");
        let next = policy.next(Failure::Retryable, 0, 0.9).expect("retry");
        assert_eq!(status_line(next), "Attempt 3 – retrying in 4s");
    }
}
