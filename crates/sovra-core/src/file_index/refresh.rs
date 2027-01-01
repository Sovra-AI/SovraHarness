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
/// Reading a file again costs the whole file, however little of it changed: its text is
/// decoded, cut into passages, analysed and saved as a new version.
const REST_PER_MIB_MS: u64 = 60 * 1_000;

/// How long a file of this size is left alone after it was read, when nobody asks for
/// it. Without a rest one 8 MB log that gained a line every few seconds kept a third of a
/// processor core busy. Nothing for a file so small that a folder's own pause is longer.
pub fn reading_rest_ms(bytes: u64) -> Option<u64> {
    let rest = bytes.saturating_mul(REST_PER_MIB_MS) / (1024 * 1024);
    (rest > COOLDOWN_MS).then_some(rest.min(LONGEST_RECONCILE_MS))
}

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

    /// The scan that just finished left a file alone that may be read after `wait`. It may
    /// not change again by then, so nothing else would bring the folder back in time.
    pub fn look_again(&mut self, now: u64, wait: u64) {
        self.reconcile_at = self.reconcile_at.min(now.saturating_add(wait));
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
    #[test]
    fn large_files_rest_in_proportion_to_their_size() {
        const MIB: u64 = 1024 * 1024;
        const MINUTE: u64 = 60_000;
        for (bytes, rest) in [
            (0, None),
            (200 * 1024, None),
            // The folder rests this long after any change.
            (MIB / 2, None),
            (MIB, Some(MINUTE)),
            (8 * MIB, Some(8 * MINUTE)),
            (500 * MIB, Some(120 * MINUTE)),
            (u64::MAX, Some(120 * MINUTE)),
        ] {
            assert_eq!(reading_rest_ms(bytes), rest, "{bytes}");
        }
    }

    #[test]
    fn a_file_left_for_later_brings_the_folder_back_when_its_rest_is_over() {
        const MINUTE: u64 = 60_000;
        let mut schedule = RefreshSchedule::new(0, true);
        schedule.started(0);
        schedule.finished(200, 200);
        schedule.look_again(200, 4 * MINUTE);
        assert!(!schedule.due(200 + 4 * MINUTE - 1));
        assert!(schedule.due(200 + 4 * MINUTE));
        // That look plans the next one, which nothing brings forward.
        schedule.started(5 * MINUTE);
        schedule.finished(5 * MINUTE, 200);
        assert!(!schedule.due(20 * MINUTE - 1));
        assert!(schedule.due(20 * MINUTE));
        // A regular check that comes sooner is not put off.
        schedule.look_again(5 * MINUTE, 60 * MINUTE);
        assert!(schedule.due(20 * MINUTE));
    }
}
