//! Where a coding program stands when its own terminal interface is the session
//! ([`super::Surface::Terminal`]): starting, working, waiting for the person, or ended.
//!
//! Such a program tells Sovra nothing over a protocol. What every terminal program
//! gives is enough to say whether it wants the person: when it last drew something,
//! whether it rang the bell, the title it set, and that it ended. The rules that
//! turn those into a state live here, so the runtime only collects the signals and
//! the attention board ([`super::board`]) reads the same state as for any agent.
//!
//! Pure. The clock is passed in, as milliseconds on whatever scale the collector
//! uses for [`Signals`].

/// Where the program in a terminal session stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalState {
    /// It was started and has drawn nothing yet.
    Starting,
    /// It drew something a moment ago.
    Working,
    /// It has been quiet long enough that it is most likely waiting for the person.
    /// `rang` when it also rang the bell since the person last typed: then it asked.
    Waiting { rang: bool },
    /// The program ended; `ok` when it ended without an error.
    Ended { ok: bool },
}

impl TerminalState {
    /// The state in a few plain words, for where the program has given no line of
    /// its own.
    pub fn words(self) -> &'static str {
        match self {
            Self::Starting => "Starting…",
            Self::Working => "Working…",
            Self::Waiting { rang: true } => "Asked for you",
            Self::Waiting { rang: false } => "Waiting for you",
            Self::Ended { ok: true } => "Finished",
            Self::Ended { ok: false } => "Ended with a problem",
        }
    }

    /// Whether the program is still there to be typed into.
    pub fn runs(self) -> bool {
        match self {
            Self::Starting | Self::Working | Self::Waiting { .. } => true,
            Self::Ended { .. } => false,
        }
    }
}

/// What a terminal reports about the program running in it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Signals {
    /// When the program was started. No rule reads it yet; it is here so one
    /// collector hands over everything a later rule needs (a program that never
    /// draws anything).
    pub started_ms: u64,
    /// When it last drew anything; `None` before its first output.
    pub last_output_ms: Option<u64>,
    /// Bells it has rung since it started.
    pub bells: u32,
    /// How many of those had rung when the person last typed into it.
    pub bells_answered: u32,
    /// `Some` once the program ended: whether it ended without an error.
    pub ended: Option<bool>,
}

/// How long without output counts as waiting. A program that works redraws a
/// spinner or a timer several times a second; one that waits draws nothing.
pub const QUIET_MS: u64 = 2_000;

/// Said instead of typing a message into a program that rang for the person: Enter
/// could take the answer it has highlighted, such as "Yes".
pub const ANSWER_IT_FIRST: &str = "This program is waiting for your answer in its own screen. Answer it there, then send your message.";

/// The longest line [`working_on`] gives, in characters.
pub const MAX_WORKING_ON: usize = 80;

/// The state `signals` add up to at `now_ms`.
pub fn fold(signals: &Signals, now_ms: u64) -> TerminalState {
    if let Some(ok) = signals.ended {
        return TerminalState::Ended { ok };
    }
    let Some(last_output) = signals.last_output_ms else {
        return TerminalState::Starting;
    };
    match now_ms.checked_sub(last_output) {
        Some(quiet) if quiet >= QUIET_MS => TerminalState::Waiting {
            rang: signals.bells > signals.bells_answered,
        },
        // `None` is a clock that went backwards: output "in the future" is recent.
        Some(_) | None => TerminalState::Working,
    }
}

/// One line saying what the program works on: the title it gave its window when it
/// set one, else the first line of what it was asked. At most [`MAX_WORKING_ON`]
/// characters, ending in `…` when it was cut.
pub fn working_on(title: &str, request: &str) -> String {
    let line = [title, request]
        .into_iter()
        .find_map(|text| text.lines().map(str::trim).find(|line| !line.is_empty()))
        .unwrap_or_default();
    if line.chars().count() <= MAX_WORKING_ON {
        return line.to_owned();
    }
    let cut: String = line.chars().take(MAX_WORKING_ON - 1).collect();
    format!("{}…", cut.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signals(last_output_ms: Option<u64>) -> Signals {
        Signals {
            started_ms: 1_000,
            last_output_ms,
            ..Signals::default()
        }
    }

    #[test]
    fn a_program_that_has_drawn_nothing_is_starting() {
        assert_eq!(fold(&signals(None), 1_000), TerminalState::Starting);
        // However long it takes, and whatever it rang meanwhile.
        let rang = Signals {
            bells: 1,
            ..signals(None)
        };
        assert_eq!(fold(&rang, 60_000), TerminalState::Starting);
    }

    #[test]
    fn output_a_moment_ago_is_working() {
        let drew = signals(Some(5_000));
        assert_eq!(fold(&drew, 5_000), TerminalState::Working);
        assert_eq!(fold(&drew, 5_000 + QUIET_MS - 1), TerminalState::Working);
        // A bell while it still draws does not make it wait.
        let rang = Signals { bells: 2, ..drew };
        assert_eq!(fold(&rang, 5_100), TerminalState::Working);
    }

    #[test]
    fn quiet_for_long_enough_is_waiting() {
        let drew = signals(Some(5_000));
        assert_eq!(
            fold(&drew, 5_000 + QUIET_MS),
            TerminalState::Waiting { rang: false }
        );
        assert_eq!(
            fold(&drew, u64::MAX),
            TerminalState::Waiting { rang: false }
        );
    }

    #[test]
    fn a_bell_since_the_person_last_typed_says_it_rang() {
        let rang = Signals {
            bells: 3,
            bells_answered: 2,
            ..signals(Some(5_000))
        };
        assert_eq!(fold(&rang, 9_000), TerminalState::Waiting { rang: true });
        let answered = Signals {
            bells_answered: 3,
            ..rang
        };
        assert_eq!(
            fold(&answered, 9_000),
            TerminalState::Waiting { rang: false }
        );
        // A count that was reset never reads as a bell.
        let reset = Signals {
            bells: 0,
            bells_answered: 3,
            ..rang
        };
        assert_eq!(fold(&reset, 9_000), TerminalState::Waiting { rang: false });
    }

    #[test]
    fn an_exit_wins_over_everything() {
        for (last_output_ms, now) in [(None, 1_000), (Some(5_000), 5_001), (Some(5_000), 9_000)] {
            for ok in [true, false] {
                let ended = Signals {
                    bells: 4,
                    ended: Some(ok),
                    ..signals(last_output_ms)
                };
                assert_eq!(fold(&ended, now), TerminalState::Ended { ok });
            }
        }
    }

    #[test]
    fn a_clock_that_went_backwards_counts_as_working() {
        let drew = Signals {
            bells: 1,
            ..signals(Some(5_000))
        };
        assert_eq!(fold(&drew, 4_999), TerminalState::Working);
        assert_eq!(fold(&drew, 0), TerminalState::Working);
    }

    #[test]
    fn the_programs_title_says_what_it_works_on() {
        assert_eq!(
            working_on("  ✳ Fix the login test  ", "fix it"),
            "✳ Fix the login test"
        );
    }

    #[test]
    fn without_a_title_the_first_line_of_the_request_does() {
        assert_eq!(
            working_on("", "\n\n  Fix the login test \nand run it"),
            "Fix the login test"
        );
        assert_eq!(working_on(" \t", "fix it"), "fix it");
        assert_eq!(working_on("", ""), "");
        assert_eq!(working_on(" ", " \n "), "");
    }

    #[test]
    fn a_long_line_is_cut_to_eighty_characters() {
        let exact = "a".repeat(MAX_WORKING_ON);
        assert_eq!(working_on(&exact, ""), exact);
        let long = "a".repeat(MAX_WORKING_ON + 1);
        let cut = working_on(&long, "");
        assert_eq!(cut.chars().count(), MAX_WORKING_ON);
        assert_eq!(cut, format!("{}…", "a".repeat(MAX_WORKING_ON - 1)));
        assert_eq!(working_on("", &long), cut);
    }

    #[test]
    fn text_of_several_bytes_a_character_is_cut_between_characters() {
        let exact = "é".repeat(MAX_WORKING_ON);
        assert_eq!(working_on(&exact, ""), exact);
        let long = "日本語🙂".repeat(30);
        let cut = working_on("", &long);
        assert_eq!(cut.chars().count(), MAX_WORKING_ON);
        assert!(cut.ends_with('…'));
        assert!(long.starts_with(cut.trim_end_matches('…')));
    }
}
