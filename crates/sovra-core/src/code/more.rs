//! The words and order of the Code page's **More** panel.
//!
//! The panel is grouped so a beginner meets only the everyday choices: how the
//! helper works, then saving work, with everything else behind **Advanced** and
//! putting the agent away last. A paired phone rebuilds the same panel from the
//! names here (`docs/remote-control.md`, "Code on a phone"), so they are shared by
//! the desktop view and its tests rather than typed twice.

use super::PermissionMode;

/// One part of More, top to bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoreSection {
    /// Who does the coding, its model, how much it thinks and how much it asks.
    HowItWorks,
    /// Checkpoints and trying something on the side: git in plain words.
    Saving,
    /// Everything a beginner never needs; closed until opened.
    Advanced,
    /// Putting the agent away, apart from the rest.
    Archive,
}

impl MoreSection {
    /// The order the panel shows its parts in.
    pub const ORDER: [Self; 4] = [
        Self::HowItWorks,
        Self::Saving,
        Self::Advanced,
        Self::Archive,
    ];

    /// The heading a person reads (and a phone finds the part by).
    pub fn title(self) -> &'static str {
        match self {
            Self::HowItWorks => "How it works",
            Self::Saving => "Saving your work",
            Self::Advanced => "Advanced",
            Self::Archive => "Put this session away",
        }
    }

    /// The stable element id of the part's heading.
    pub fn id(self) -> &'static str {
        match self {
            Self::HowItWorks => "code-more-how",
            Self::Saving => "code-more-saving-work",
            Self::Advanced => "code-more-advanced",
            Self::Archive => "code-more-archive",
        }
    }
}

/// The everyday setting a beginner is most likely to change after the model.
pub const SETTING_ASKS: &str = "How much it asks";
/// `OpenCode`'s agent (Build, Plan, …), under Advanced.
pub const SETTING_STYLE: &str = "Helper style";
/// Said under the helper style so the word is not a mystery.
pub const STYLE_HINT: &str = "A ready-made way of working the helper offers, such as Build (makes changes) or Plan (only plans).";
/// Opens Advanced; named the same open or closed, with its state reported apart.
pub const ADVANCED_BUTTON: &str = "Advanced";
/// Under the Advanced button while it is closed, so nothing seems missing.
pub const ADVANCED_HINT: &str =
    "Helper style, language, instructions, show thinking, copy draft and branches.";
/// Commits every change, in plain words.
pub const SAVE_CHECKPOINT: &str = "Save a checkpoint…";
/// Starts a branch here, in the same folder.
pub const TRY_SEPARATELY: &str = "Try an idea on a new branch…";
/// What the try form says before it starts.
pub const TRY_HINT: &str = "This folder switches to the new branch for everyone working in it. To keep changes in another folder, give a new session its own copy.";
/// The way back from a try, beside the saving section's other buttons.
pub const GO_BACK_FROM_TRY: &str = "Go back to the saved work";

/// While a try is open: what is happening and that nothing saved changed.
pub fn trying(name: &str) -> String {
    format!("Trying “{name}” in this folder. Everyone using this folder sees the changes.")
}
/// Archives the agent.
pub const ARCHIVE: &str = "Archive this session";
/// What archiving does, beside the button.
pub const ARCHIVE_HINT: &str = "It leaves the list of sessions. Its conversation and its work are kept, and it stays under Archived.";

/// What the Model picker calls the chat's own model: `Same as chat (Garden writer)`,
/// or `Same as chat` before a chat model is chosen.
pub fn same_as_chat(chat_model: Option<&str>) -> String {
    match chat_model.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => format!("Same as chat ({name})"),
        None => "Same as chat".to_owned(),
    }
}

/// One line on whether the project's work is saved: `All saved`, or how many files
/// changed since the last checkpoint. `truncated` means git listed only the first.
pub fn saved_summary(changed: usize, truncated: bool) -> String {
    match (changed, truncated) {
        (0, _) => "All saved".to_owned(),
        (n, true) => format!("More than {n} files changed since the last save"),
        (1, false) => "1 file changed since the last save".to_owned(),
        (n, false) => format!("{n} files changed since the last save"),
    }
}

/// A mode in a few words, after its name in the How much it asks picker and the
/// list above the message box.
pub fn mode_hint(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Manual => "asks before every change",
        PermissionMode::AcceptEdits => "edits freely, asks before commands",
        PermissionMode::Plan => "reads and plans, changes nothing",
        PermissionMode::Auto => "runs every step without asking",
        PermissionMode::Bypass => "nothing asks, inside the sandbox",
    }
}

/// A branch name from the words a person gave a try: `New colours!` becomes
/// `new-colours`. Git refuses spaces and most punctuation; `None` when nothing usable
/// is left.
pub fn try_branch_name(words: &str) -> Option<String> {
    let mut name = String::new();
    for c in words.trim().chars() {
        if c.is_alphanumeric() || matches!(c, '-' | '_' | '/' | '.') {
            name.extend(c.to_lowercase());
        } else if !name.ends_with('-') {
            name.push('-');
        }
    }
    let name = name
        .split('/')
        .map(|part| part.trim_matches(|c| c == '-' || c == '.'))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("/");
    let name = name.replace("..", ".");
    (!name.is_empty()).then_some(name)
}

/// A short, stable value for a mode in a picker or a button id.
pub fn mode_slug(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Manual => "manual",
        PermissionMode::AcceptEdits => "edits",
        PermissionMode::Plan => "plan",
        PermissionMode::Auto => "auto",
        PermissionMode::Bypass => "bypass",
    }
}

/// A mode back from its slug.
pub fn mode_from_slug(slug: &str) -> Option<PermissionMode> {
    PermissionMode::ALL
        .into_iter()
        .find(|mode| mode_slug(*mode) == slug)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_run_everyday_first_and_archive_last() {
        let titles: Vec<_> = MoreSection::ORDER.iter().map(|s| s.title()).collect();
        assert_eq!(
            titles,
            [
                "How it works",
                "Saving your work",
                "Advanced",
                "Put this session away"
            ]
        );
        let mut ids: Vec<_> = MoreSection::ORDER.iter().map(|s| s.id()).collect();
        ids.dedup();
        assert_eq!(ids.len(), MoreSection::ORDER.len(), "ids are distinct");
    }

    #[test]
    fn the_chat_model_is_named_when_known() {
        assert_eq!(
            same_as_chat(Some("Garden writer")),
            "Same as chat (Garden writer)"
        );
        assert_eq!(same_as_chat(Some("  ")), "Same as chat");
        assert_eq!(same_as_chat(None), "Same as chat");
    }

    #[test]
    fn saving_says_all_saved_or_how_many_files_changed() {
        assert_eq!(saved_summary(0, false), "All saved");
        assert_eq!(saved_summary(0, true), "All saved");
        assert_eq!(
            saved_summary(1, false),
            "1 file changed since the last save"
        );
        assert_eq!(
            saved_summary(3, false),
            "3 files changed since the last save"
        );
        assert_eq!(
            saved_summary(500, true),
            "More than 500 files changed since the last save"
        );
    }

    #[test]
    fn every_mode_round_trips_through_its_slug_and_has_a_hint() {
        for mode in PermissionMode::ALL {
            assert_eq!(mode_from_slug(mode_slug(mode)), Some(mode));
            assert_ne!(mode_hint(mode), "");
        }
        assert_eq!(mode_from_slug("nope"), None);
    }

    #[test]
    fn a_try_gets_a_branch_name_git_accepts() {
        assert_eq!(
            try_branch_name("New colours!").as_deref(),
            Some("new-colours")
        );
        assert_eq!(
            try_branch_name("  feat/side  ").as_deref(),
            Some("feat/side")
        );
        assert_eq!(try_branch_name("a..b / -x-").as_deref(), Some("a.b/x"));
        assert_eq!(try_branch_name(" ?! ").as_deref(), None);
        assert_eq!(try_branch_name("").as_deref(), None);
    }

    #[test]
    fn plain_words_name_no_git_terms() {
        for words in [
            SAVE_CHECKPOINT,
            TRY_SEPARATELY,
            TRY_HINT,
            GO_BACK_FROM_TRY,
            ARCHIVE,
            ARCHIVE_HINT,
            ADVANCED_HINT,
        ] {
            for jargon in ["commit", "worktree", "stage", "repository"] {
                assert!(!words.to_lowercase().contains(jargon), "{words}");
            }
        }
    }
}
