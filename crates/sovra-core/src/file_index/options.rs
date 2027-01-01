//! Persisted inclusion choices for a granted folder, separate from its access grant.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScanOptions {
    pub include_hidden: bool,
    pub include_generated: bool,
    pub documents: DocumentBudget,
}

/// Per-document working budgets. Streaming source text does not use these limits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentBudget {
    LowerMemory,
    #[default]
    Standard,
    Large,
}

impl DocumentBudget {
    pub const ALL: [Self; 3] = [Self::LowerMemory, Self::Standard, Self::Large];

    pub const fn source_bytes(self) -> u64 {
        match self {
            Self::LowerMemory => 64 * 1024 * 1024,
            Self::Standard => 256 * 1024 * 1024,
            Self::Large => 1024 * 1024 * 1024,
        }
    }

    pub const fn text_bytes(self) -> usize {
        match self {
            Self::LowerMemory => 16 * 1024 * 1024,
            Self::Standard => 64 * 1024 * 1024,
            Self::Large => 256 * 1024 * 1024,
        }
    }

    pub const fn expanded_bytes(self) -> u64 {
        self.source_bytes()
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::LowerMemory => "Smaller documents",
            Self::Standard => "Most documents",
            Self::Large => "Very large documents",
        }
    }

    /// The exact limits, for the small text under the choice.
    pub const fn details(self) -> &'static str {
        match self {
            Self::LowerMemory => {
                "Uses the least memory. Reads documents of up to 64 MB, with up to 16 MB of words in each."
            }
            Self::Standard => {
                "Right for almost everyone. Reads documents of up to 256 MB, with up to 64 MB of words in each."
            }
            Self::Large => {
                "Uses the most memory. Reads documents of up to 1 GB, with up to 256 MB of words in each."
            }
        }
    }
}

impl ScanOptions {
    /// A reason is also usable in scan notices; inclusion is decided in one place
    /// for scanning, notification registration and notification filtering.
    pub fn exclusion_reason(self, name: &str) -> Option<&'static str> {
        let lower = name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "dev-credentials"
                | "credentials"
                | "secrets"
                | "$recycle.bin"
                | "system volume information"
        ) {
            Some("folders for passwords and for the computer itself are never read")
        } else if holds_secrets(&lower) {
            // Not a choice: switching hidden files on must not read sign-in
            // keys into search, the model's context or an embedding service.
            Some("passwords and sign-in keys are never read")
        } else if !self.include_hidden && name.starts_with('.') {
            Some("hidden files and folders are switched off")
        } else if !self.include_generated
            && matches!(
                lower.as_str(),
                "target" | "node_modules" | "vendor" | "dist" | "build" | "__pycache__"
            )
        {
            Some("folders that programs make for themselves are switched off")
        } else {
            None
        }
    }
}

/// Folders and files that exist to hold passwords, tokens or private keys.
/// `lower` is one lower-cased path component. Code's Auto mode asks before these too.
pub(crate) fn holds_secrets(lower: &str) -> bool {
    const NAMES: [&str; 12] = [
        ".ssh",
        ".gnupg",
        ".aws",
        ".kube",
        ".docker",
        ".password-store",
        ".env",
        ".netrc",
        "_netrc",
        ".npmrc",
        ".pypirc",
        ".git-credentials",
    ];
    const KEY_FILES: [&str; 4] = ["id_rsa", "id_ed25519", "id_ecdsa", "id_dsa"];
    const EXTENSIONS: [&str; 5] = ["pem", "key", "p12", "pfx", "kdbx"];
    NAMES.contains(&lower)
        || lower.starts_with(".env.")
        || KEY_FILES.iter().any(|name| lower.starts_with(name))
        || lower
            .rsplit_once('.')
            .is_some_and(|(stem, extension)| !stem.is_empty() && EXTENSIONS.contains(&extension))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn document_budgets_are_explicit_and_old_folder_choices_get_the_standard_budget() {
        let old: ScanOptions =
            serde_json::from_str(r#"{"include_hidden":true,"include_generated":false}"#).unwrap();
        assert_eq!(old.documents, DocumentBudget::Standard);
        for (budget, source, text) in [
            (DocumentBudget::LowerMemory, 64, 16),
            (DocumentBudget::Standard, 256, 64),
            (DocumentBudget::Large, 1024, 256),
        ] {
            assert!(DocumentBudget::ALL.contains(&budget));
            assert_eq!(budget.source_bytes(), source * 1024 * 1024);
            assert_eq!(budget.text_bytes(), text * 1024 * 1024);
            assert_eq!(budget.expanded_bytes(), budget.source_bytes());
            // The choice itself is in plain words; the exact limits follow in the
            // small text, and they are the ones that are kept to.
            assert!(!budget.label().contains(|c: char| c.is_ascii_digit()));
            for limit in [budget.source_bytes(), budget.text_bytes() as u64] {
                let words = crate::file_index::live::size_words(limit);
                assert!(budget.details().contains(&words), "{words}");
            }
            let encoded = serde_json::to_string(&budget).unwrap();
            assert_eq!(
                serde_json::from_str::<DocumentBudget>(&encoded).unwrap(),
                budget
            );
        }
    }
    #[test]
    fn inclusion_choices_are_independent_and_preserve_protected_locations() {
        let default = ScanOptions::default();
        assert!(default.exclusion_reason(".notes").is_some());
        assert!(default.exclusion_reason("TARGET").is_some());
        let hidden = ScanOptions {
            include_hidden: true,
            ..default
        };
        assert_eq!(hidden.exclusion_reason(".notes"), None);
        assert!(hidden.exclusion_reason("target").is_some());
        let all = ScanOptions {
            include_generated: true,
            ..hidden
        };
        assert_eq!(all.exclusion_reason("target"), None);
        assert_eq!(all.exclusion_reason("notes"), None);
        for name in ["dev-credentials", "credentials", "secrets"] {
            assert!(all.exclusion_reason(name).is_some());
        }
        assert_eq!(serde_json::from_str::<ScanOptions>("{}").unwrap(), default);
    }

    /// Regression: with hidden files switched on, sign-in keys and password
    /// files were read like any document; plain key files always were.
    #[test]
    fn passwords_and_keys_are_never_read_whatever_is_switched_on() {
        let all = ScanOptions {
            include_hidden: true,
            include_generated: true,
            ..ScanOptions::default()
        };
        for name in [
            ".ssh",
            ".gnupg",
            ".aws",
            ".kube",
            ".docker",
            ".password-store",
            ".env",
            ".env.local",
            ".ENV.production",
            ".netrc",
            ".npmrc",
            ".pypirc",
            ".git-credentials",
            "id_rsa",
            "id_rsa.pub",
            "id_ed25519",
            "id_ed25519-work",
            "server.pem",
            "Site.KEY",
            "cert.p12",
            "cert.pfx",
            "Passwords.kdbx",
        ] {
            for options in [all, ScanOptions::default()] {
                assert_eq!(
                    options.exclusion_reason(name),
                    Some("passwords and sign-in keys are never read"),
                    "{name}"
                );
            }
        }
        for name in [
            "notes.txt",
            "keys.md",
            "environment.txt",
            ".notes",
            "pem",
            "identity.doc",
        ] {
            assert_eq!(all.exclusion_reason(name), None, "{name}");
        }
    }
}
