//! How much a Code session may do without asking.

use serde::{Deserialize, Serialize};

/// A Code session's baseline for permission checks. Rules refine it, and deny rules
/// apply in every mode. Ordered as the mode menu and the cycle shortcut show them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum PermissionMode {
    /// Asks before every edit and every command that isn't read-only.
    #[default]
    Manual,
    /// Applies edits inside the project without asking; changing commands still ask.
    AcceptEdits,
    /// Explores and proposes a plan. Edits are refused until the plan is approved.
    Plan,
    /// Runs every step without asking. Only deny rules and a short catastrophic list
    /// (wiping home, the disk root or a system folder; passwords and keys; formatting
    /// a disk) are refused ([`super::catastrophe`]).
    Auto,
    /// Never asks except for ask and deny rules. Only offered while the sandbox is active.
    Bypass,
}

impl PermissionMode {
    /// How much an agent may do without asking, least first. Used to notice one agent
    /// handing work to another that asks less.
    pub fn freedom(self) -> u8 {
        match self {
            Self::Plan => 0,
            Self::Manual => 1,
            Self::AcceptEdits => 2,
            Self::Auto => 3,
            Self::Bypass => 4,
        }
    }

    pub const ALL: [Self; 5] = [
        Self::Manual,
        Self::AcceptEdits,
        Self::Plan,
        Self::Auto,
        Self::Bypass,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Manual => "Ask first",
            Self::AcceptEdits => "Edits allowed",
            Self::Plan => "Plan only",
            Self::Auto => "Auto",
            Self::Bypass => "No asking",
        }
    }

    /// Whether the mode may be chosen. Bypass without a sandbox would let commands
    /// touch the whole computer unasked.
    pub fn available(self, sandboxed: bool) -> bool {
        self != Self::Bypass || sandboxed
    }

    /// The mode a saved session actually runs in. A session saved in Bypass reopens
    /// in Manual when the sandbox is no longer active.
    #[must_use]
    pub fn effective(self, sandboxed: bool) -> Self {
        if self.available(sandboxed) {
            self
        } else {
            Self::Manual
        }
    }

    /// The next mode for the cycle shortcut, skipping modes that aren't available.
    #[must_use]
    pub fn next(self, sandboxed: bool) -> Self {
        let start = Self::ALL.iter().position(|mode| *mode == self).unwrap_or(0);
        (1..=Self::ALL.len())
            .map(|step| Self::ALL[(start + step) % Self::ALL.len()])
            .find(|mode| mode.available(sandboxed))
            .unwrap_or(Self::Manual)
    }
}

#[cfg(test)]
mod tests {
    use super::PermissionMode;

    #[test]
    fn bypass_is_only_available_with_a_sandbox() {
        assert!(!PermissionMode::Bypass.available(false));
        assert!(PermissionMode::Bypass.available(true));
        for mode in [
            PermissionMode::Manual,
            PermissionMode::AcceptEdits,
            PermissionMode::Plan,
            PermissionMode::Auto,
        ] {
            assert!(mode.available(false), "{mode:?}");
        }
    }

    #[test]
    fn next_cycles_and_skips_bypass_without_a_sandbox() {
        assert_eq!(
            PermissionMode::Manual.next(false),
            PermissionMode::AcceptEdits
        );
        assert_eq!(
            PermissionMode::AcceptEdits.next(false),
            PermissionMode::Plan
        );
        assert_eq!(PermissionMode::Plan.next(false), PermissionMode::Auto);
        assert_eq!(PermissionMode::Auto.next(false), PermissionMode::Manual);
        assert_eq!(PermissionMode::Auto.next(true), PermissionMode::Bypass);
        assert_eq!(PermissionMode::Bypass.next(true), PermissionMode::Manual);
    }

    #[test]
    fn a_saved_bypass_session_reopens_in_manual_without_a_sandbox() {
        assert_eq!(
            PermissionMode::Bypass.effective(false),
            PermissionMode::Manual
        );
        assert_eq!(
            PermissionMode::Bypass.effective(true),
            PermissionMode::Bypass
        );
        assert_eq!(PermissionMode::Plan.effective(false), PermissionMode::Plan);
    }

    #[test]
    fn labels_match_the_mode_menu() {
        let labels: Vec<_> = PermissionMode::ALL
            .iter()
            .map(|mode| mode.label())
            .collect();
        assert_eq!(
            labels,
            [
                "Ask first",
                "Edits allowed",
                "Plan only",
                "Auto",
                "No asking"
            ]
        );
    }
}
