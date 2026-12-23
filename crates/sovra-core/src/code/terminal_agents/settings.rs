//! Opt-in registration of a synchronous permission hook in a provider's own
//! JSON file. The runtime handles paths, locking, permissions and atomic writes.

use super::Provider;
use serde_json::{Value, json};

const MARKER: &str = "--terminal-agent-hook";
const INVALID: &str =
    "The helper’s settings couldn’t be read safely. Check the file and try again.";
const CONFLICT: &str =
    "There’s already a different Sovra hook. Check the helper’s hooks before continuing.";
const LIMIT: usize = 1024 * 1024;

// A normal JSON object parse silently replaces duplicate keys. Counting the
// separators outside strings before and after parsing also catches escaped
// spellings of duplicate keys, including those in an unrelated nested setting.
pub(super) fn unique_json(bytes: &[u8]) -> Option<Value> {
    fn keys(value: &Value) -> usize {
        match value {
            Value::Object(map) => map.len() + map.values().map(keys).sum::<usize>(),
            Value::Array(array) => array.iter().map(keys).sum(),
            _ => 0,
        }
    }
    let value = serde_json::from_slice(bytes).ok()?;
    let mut source = bytes.iter();
    let mut quoted = false;
    let mut count = 0;
    while let Some(ch) = source.next() {
        match ch {
            b'"' => quoted = !quoted,
            b'\\' => {
                source.next();
            }
            b':' if !quoted => count += 1,
            _ => {}
        }
    }
    (count == keys(&value)).then_some(value)
}

fn registration(provider: Provider, command: &str) -> Result<(&'static str, Value), String> {
    if command.len() > 8192 || !command.contains(MARKER) || command.chars().any(char::is_control) {
        return Err("Check where Sovra is installed and try again.".to_owned());
    }
    let hook = json!({"type":"command","command":command,"timeout":120});
    match provider {
        Provider::Claude | Provider::Codex => Ok(("hooks", json!({"hooks":[hook]}))),
        // Unlike PermissionRequest, this hook runs on every matching tool.
        // Keep non-command calls, such as ordinary reads, in Antigravity.
        Provider::Antigravity => Ok((
            "sovra",
            json!({
                "PreToolUse":[{"matcher":"^run_command$", "hooks":[hook]}]
            }),
        )),
        Provider::Grok | Provider::Gemini | Provider::OpenCode => {
            Err("Answer this helper’s requests in its terminal.".to_owned())
        }
    }
}

fn markers(value: &Value) -> usize {
    match value {
        Value::Object(map) => map.values().map(markers).sum(),
        Value::Array(array) => array.iter().map(markers).sum(),
        Value::String(text) => usize::from(text.contains(MARKER)),
        _ => 0,
    }
}

/// Checks the exact command and configuration, including timeout and scope.
/// A configured hook may still require the person's trust in the CLI.
pub fn enabled(provider: Provider, original: &[u8], command: &str) -> bool {
    matches!(update(provider, original, command, true), Ok(None))
}

/// Return None on a no-op. A different copy of Sovra may be in use. Never
/// replace its registration or remove a group that somebody has edited.
///
/// # Errors
/// Refuse unsupported providers, ambiguous JSON and conflicting registrations.
pub fn update(
    provider: Provider,
    original: &[u8],
    command: &str,
    enable: bool,
) -> Result<Option<Vec<u8>>, String> {
    let (key, registration) = registration(provider, command)?;
    if original.len() > LIMIT {
        return Err(INVALID.to_owned());
    }
    let mut settings = if original.is_empty() {
        json!({})
    } else {
        unique_json(original).ok_or(INVALID)?
    };
    let count = markers(&settings);
    let root = settings.as_object_mut().ok_or(INVALID)?;
    let antigravity = provider == Provider::Antigravity;
    let mut position = None;
    if let Some(existing) = root.get(key) {
        if antigravity {
            if existing != &registration {
                return Err(CONFLICT.to_owned());
            }
            position = Some(0);
        } else if let Some(groups) = existing
            .as_object()
            .ok_or(INVALID)?
            .get("PermissionRequest")
        {
            for (idx, group) in groups.as_array().ok_or(INVALID)?.iter().enumerate() {
                if !group.get("hooks").is_some_and(Value::is_array) {
                    return Err(INVALID.to_owned());
                }
                if group == &registration {
                    position = Some(idx);
                }
            }
        }
    }
    if count != usize::from(position.is_some()) {
        return Err(CONFLICT.to_owned());
    }
    if enable == position.is_some() {
        return Ok(None);
    }
    if antigravity {
        if enable {
            root.insert(key.to_owned(), registration);
        } else {
            root.remove(key);
        }
    } else {
        let hooks = root
            .entry(key)
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or(INVALID)?;
        let groups = hooks
            .entry("PermissionRequest")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or(INVALID)?;
        if let Some(idx) = position {
            groups.remove(idx);
            if groups.is_empty() {
                hooks.remove("PermissionRequest");
            }
            if hooks.is_empty() {
                root.remove(key);
            }
        } else {
            groups.push(registration);
        }
    }
    let mut output = serde_json::to_vec_pretty(&settings).map_err(|_| INVALID)?;
    output.push(b'\n');
    if output.len() > LIMIT {
        return Err(INVALID.to_owned());
    }
    Ok(Some(output))
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMAND: &str = "'/apps/Sovra Dev' --terminal-agent-hook codex '/tmp/sock'";

    #[test]
    fn toggling_a_hook_never_doubles_it_or_removes_neighbouring_handlers() {
        for provider in [Provider::Codex, Provider::Claude, Provider::Antigravity] {
            let other = json!({
                "description":"team: \"commands\"",
                "hooks":{
                    "PermissionRequest":[{"matcher":"Read","hooks":[{"type":"command","command":"elsewhere"}]}],
                    "SessionStart":[{"hooks":[{"type":"command","command":"hello"}]}]
                }
            });
            let original = serde_json::to_vec(&other).unwrap();
            assert!(!enabled(provider, &original, COMMAND));
            assert_eq!(update(provider, &original, COMMAND, false), Ok(None));
            let added = update(provider, &original, COMMAND, true).unwrap().unwrap();
            assert!(enabled(provider, &added, COMMAND));
            assert_eq!(update(provider, &added, COMMAND, true), Ok(None));
            let undo = update(provider, &added, COMMAND, false).unwrap().unwrap();
            assert_eq!(unique_json(&undo), Some(other));
            assert_eq!(update(provider, &undo, COMMAND, false), Ok(None));
        }
    }

    #[test]
    fn first_install_is_synchronous_and_only_targets_the_supported_event() {
        for provider in [Provider::Codex, Provider::Claude, Provider::Antigravity] {
            let added = update(provider, b"", COMMAND, true).unwrap().unwrap();
            let parsed = unique_json(&added).unwrap();
            let event = if provider == Provider::Antigravity {
                assert_eq!(parsed["sovra"]["PreToolUse"][0]["matcher"], "^run_command$");
                &parsed["sovra"]["PreToolUse"]
            } else {
                &parsed["hooks"]["PermissionRequest"]
            };
            assert_eq!(
                event[0]["hooks"],
                json!([{"type":"command","command":COMMAND,"timeout":120}])
            );
            let removed = update(provider, &added, COMMAND, false).unwrap().unwrap();
            assert_eq!(unique_json(&removed), Some(json!({})));
        }
    }

    #[test]
    fn a_different_build_or_an_edited_registration_stays_intact() {
        let provider = Provider::Claude;
        let original = update(provider, b"", COMMAND, true).unwrap().unwrap();
        let other = COMMAND.replace("Sovra Dev", "Sovra");
        let mut changed = unique_json(&original).unwrap();
        changed["hooks"]["PermissionRequest"][0]["matcher"] = json!("Bash");
        let edited = serde_json::to_vec(&changed).unwrap();
        for (data, command) in [(&original, other.as_str()), (&edited, COMMAND)] {
            assert!(!enabled(provider, data, command));
            for enable in [true, false] {
                assert!(update(provider, data, command, enable).is_err());
            }
        }
    }

    #[test]
    fn refuse_invalid_or_ambiguous_settings() {
        for original in [
            "{",
            "null",
            r#"{"hooks":null}"#,
            r#"{"hooks":{"PermissionRequest":{}}}"#,
            r#"{"hooks":{"PermissionRequest":[null]}}"#,
            r#"{"a":[{"b":true,"\u0062":false}]}"#,
            r#"{"hooks":{},"hooks":{}}"#,
        ] {
            assert!(update(Provider::Codex, original.as_bytes(), COMMAND, true).is_err());
        }
        assert!(update(Provider::Antigravity, br#"{"sovra":{}}"#, COMMAND, true).is_err());
        for provider in [Provider::OpenCode, Provider::Grok, Provider::Gemini] {
            assert!(update(provider, b"", COMMAND, true).is_err());
        }
    }
}
