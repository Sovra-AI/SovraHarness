//! Coalesce notification bursts and bound rescan frequency without trusting an
//! OS event stream to be complete. Times are monotonic milliseconds supplied by runtime.

const QUIET_MS: u64 = 1_500;
const MAX_DELAY_MS: u64 = 10_000;
const COOLDOWN_MS: u64 = 30_000;
const RECONCILE_MS: u64 = 15 * 60 * 1_000;
/// A folder that takes long to look through is looked through less often: after a
/// change it rests four times as long as the scan took, and ten times between checks
/// that nothing asked for. The first scan reads everything and takes far longer than the
/// later ones, so both have an end.
const COOLDOWN_SCANS: u64 = 4;
const LONGEST_COOLDOWN_MS: u64 = RECONCILE_MS;
const RECONCILE_SCANS: u64 = 10;
const LONGEST_RECONCILE_MS: u64 = 2 * 60 * 60 * 1_000;

#[derive(Debug, Clone)]
pub struct RefreshSchedule {
    first_change: Option<u64>,
    last_change: Option<u64>,
    last_scan: Option<u64>,
    cooldown: u64,
    reconcile_at: u64,
}

impl RefreshSchedule {
    pub fn new(now: u64, reconcile_on_start: bool) -> Self {
        Self {
            first_change: None,
            last_change: None,
            last_scan: None,
            cooldown: COOLDOWN_MS,
            reconcile_at: if reconcile_on_start {
                now
            } else {
                now.saturating_add(RECONCILE_MS)
            },
        }
    }

    pub fn changed(&mut self, now: u64) {
        self.first_change.get_or_insert(now);
        self.last_change = Some(now);
    }

    pub fn due(&self, now: u64) -> bool {
        if self
            .last_scan
            .is_some_and(|last| now.saturating_sub(last) < self.cooldown)
        {
            return false;
        }
        now >= self.reconcile_at
            || self
                .first_change
                .zip(self.last_change)
                .is_some_and(|(first, last)| {
                    now.saturating_sub(last) >= QUIET_MS
                        || now.saturating_sub(first) >= MAX_DELAY_MS
                })
    }

    /// Consume pending work when a scan starts, so notifications arriving during
    /// it remain pending for a subsequent scan.
    pub fn started(&mut self, now: u64) {
        self.first_change = None;
        self.last_change = None;
        self.last_scan = Some(now);
        self.reconcile_at = now.saturating_add(RECONCILE_MS);
    }

    /// Plan the next scan by how long this one took. Changes noticed since it started
    /// remain pending.
    pub fn finished(&mut self, now: u64, took: u64) {
        self.last_scan = Some(now);
        self.cooldown = took
            .saturating_mul(COOLDOWN_SCANS)
            .clamp(COOLDOWN_MS, LONGEST_COOLDOWN_MS);
        let pause = took
            .saturating_mul(RECONCILE_SCANS)
            .clamp(RECONCILE_MS, LONGEST_RECONCILE_MS);
        self.reconcile_at = now.saturating_add(pause);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bursts_wait_for_quiet_but_continuous_changes_and_dropped_events_cannot_starve() {
        let mut schedule = RefreshSchedule::new(0, false);
        schedule.changed(100);
        schedule.changed(1_000);
        assert!(!schedule.due(2_499));
        assert!(schedule.due(2_500));
        schedule.started(2_500);
        schedule.changed(3_000);
        assert!(!schedule.due(32_499));
        assert!(schedule.due(32_500));
        schedule.started(32_500);
        for now in 100_000..110_000 {
            schedule.changed(now);
        }
        assert!(!schedule.due(109_999));
        assert!(schedule.due(110_000));
        schedule.started(110_000);
        assert!(!schedule.due(110_001));
        assert!(schedule.due(110_000 + RECONCILE_MS));
        assert!(RefreshSchedule::new(42, true).due(42));
    }

    #[test]
    fn folders_that_take_long_to_look_through_rest_longer() {
        const MINUTE: u64 = 60_000;
        for (took, after_a_change, unasked) in [
            (200, COOLDOWN_MS, 15 * MINUTE),
            (7_500, COOLDOWN_MS, 15 * MINUTE),
            (MINUTE, 4 * MINUTE, 15 * MINUTE),
            (3 * MINUTE, 12 * MINUTE, 30 * MINUTE),
            (180 * MINUTE, 15 * MINUTE, 120 * MINUTE),
        ] {
            let mut schedule = RefreshSchedule::new(0, true);
            schedule.started(0);
            schedule.changed(took / 2);
            schedule.finished(took, took);
            assert!(!schedule.due(took + after_a_change - 1), "{took}");
            assert!(schedule.due(took + after_a_change), "{took}");
            schedule.started(took);
            schedule.finished(took, took);
            assert!(!schedule.due(took + unasked - 1), "{took}");
            assert!(schedule.due(took + unasked), "{took}");
        }
    }
}
