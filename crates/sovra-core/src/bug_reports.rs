//! The allowlisted crash details Sovra can share in a public issue.

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

pub const REPOSITORY: &str = "Sovra-AI/SovraHarness";
pub const BUG_FORM: &str = "https://github.com/Sovra-AI/SovraHarness/issues/new?template=bug.yml";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashReport {
    version: String,
    platform: String,
    source: Option<String>,
    line: u32,
}

impl CrashReport {
    pub fn new(version: &str, os: &str, arch: &str, file: &str, line: u32) -> Self {
        let version = if safe_identifier(version, 48) {
            version
        } else {
            "unknown"
        };
        let platform = match (os, arch) {
            ("linux", "x86_64") => "Linux (x86_64)",
            ("linux", "aarch64") => "Linux (ARM64)",
            ("macos", "x86_64") => "macOS (Intel)",
            ("macos", "aarch64") => "macOS (Apple silicon)",
            ("windows", "x86_64") => "Windows (x86_64)",
            ("windows", "aarch64") => "Windows (ARM64)",
            _ => "Other platform",
        };
        Self {
            version: version.to_owned(),
            platform: platform.to_owned(),
            source: source_path(file),
            line,
        }
    }

    /// Check persisted data before letting it form a public issue.
    pub fn validated(self) -> Option<Self> {
        (safe_identifier(&self.version, 48)
            && matches!(
                self.platform.as_str(),
                "Linux (x86_64)"
                    | "Linux (ARM64)"
                    | "macOS (Intel)"
                    | "macOS (Apple silicon)"
                    | "Windows (x86_64)"
                    | "Windows (ARM64)"
                    | "Other platform"
            )
            && self
                .source
                .as_ref()
                .is_none_or(|path| source_path(path).as_ref() == Some(path) && self.line > 0))
        .then_some(self)
    }

    /// Unidentified failures need a person's description before they can be grouped.
    pub fn fingerprint(&self) -> Option<String> {
        let source = self.source.as_ref()?;
        let key = format!("{}:{source}:{}", self.version, self.line);
        let digest = Sha256::digest(key);
        Some(format!(
            "SovraCrash{:016x}",
            u64::from_be_bytes(digest[..8].try_into().ok()?)
        ))
    }

    pub fn details(&self) -> String {
        let location = self.source.as_ref().map_or_else(
            || "Unavailable".to_owned(),
            |source| format!("{source}:{}", self.line),
        );
        format!("Sovra {} · {} · {location}", self.version, self.platform)
    }

    pub fn issue_body(&self) -> String {
        format!(
            "Sovra detected an internal error.\n\nBuild and crash location: `{}`\n",
            self.details()
        )
    }

    pub fn draft_url(&self) -> String {
        let (title, signature) = self.fingerprint().map_or_else(
            || ("Sovra stopped unexpectedly".to_owned(), String::new()),
            |key| (format!("Sovra internal error [{key}]"), key),
        );
        let mut url = url::Url::parse("https://github.com/Sovra-AI/SovraHarness/issues/new")
            .expect("Sovra's fixed GitHub issue URL is valid");
        let body = format!(
            "{}\n### What were you doing?\n\n<!-- Please describe what happened and how to reproduce it. -->\n",
            self.issue_body()
        );
        url.query_pairs_mut()
            .append_pair("title", &title)
            .append_pair("body", &body);
        if !signature.is_empty() {
            url.query_pairs_mut().append_pair("labels", "bug");
        }
        url.into()
    }
}

fn safe_identifier(value: &str, limit: usize) -> bool {
    !value.is_empty()
        && value.len() <= limit
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_' | b'+'))
}

fn source_path(file: &str) -> Option<String> {
    if file.len() > 160 {
        return None;
    }
    let normalized = file.replace('\\', "/");
    let (project, module) = normalized
        .strip_prefix("crates/sovra-")?
        .split_once("/src/")?;
    (safe_identifier(project, 40)
        && std::path::Path::new(module)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("rs"))
        && module
            .split('/')
            .all(|part| part != "." && part != ".." && safe_identifier(part, 80)))
    .then_some(normalized)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BugReportBanner {
    #[default]
    Hidden,
    Review,
    Sending,
    Posted,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BugReportState {
    pub available: bool,
    pub automatic: bool,
    pub banner: BugReportBanner,
    pub pending: Option<CrashReport>,
    pub issue: Option<u64>,
    pub notice: Option<&'static str>,
}

impl BugReportState {
    pub fn issue_url(&self) -> Option<String> {
        self.issue
            .map(|number| format!("https://github.com/{REPOSITORY}/issues/{number}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_relative_sovra_source_locations() {
        let linux = CrashReport::new(
            "0.32.0",
            "linux",
            "x86_64",
            "crates/sovra-ui/src/shell.rs",
            42,
        );
        let windows = CrashReport::new(
            "0.32.0",
            "windows",
            "aarch64",
            r"crates\sovra-ui\src\shell.rs",
            42,
        );
        assert_eq!(linux.fingerprint(), windows.fingerprint());
        assert!(linux.draft_url().contains("SovraCrash"));
        for file in [
            "/home/private/crates/sovra-ui/src/shell.rs",
            "crates/sovra-ui/src/../secret.rs",
            "crates/sovra-ui/src/`@somebody`.rs",
            "registry/dependency/src/lib.rs",
        ] {
            let report = CrashReport::new("0.32.0", "linux", "x86_64", file, 42);
            assert!(report.fingerprint().is_none());
            assert!(!report.issue_body().contains(file));
        }
    }

    #[test]
    fn rejects_tampered_disk_data() {
        let mut report = CrashReport::new(
            "0.32.0",
            "linux",
            "x86_64",
            "crates/sovra-ui/src/shell.rs",
            42,
        );
        report.platform = "private system information".into();
        assert!(report.validated().is_none());
    }
}
