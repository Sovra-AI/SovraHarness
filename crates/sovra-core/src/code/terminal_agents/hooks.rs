//! One synchronous terminal permission check. No decision means the provider's
//! own checks and prompt still apply. A reply never changes saved permissions.

use super::{Provider, settings::unique_json};
use crate::{code::visible::hides_something, remote_control::folders::is_folder_path};
use serde_json::Value;
use std::fmt;

/// Read at most one extra byte so the caller can reject a truncated event.
pub const MAX_INPUT: usize = 65_536;
const MAX_DETAIL: usize = 8_192;

/// Request identity is local to the live hook process. Session IDs alone cannot
/// distinguish two concurrent requests and are never decision tokens.
#[derive(Clone, PartialEq, Eq)]
pub struct Request {
    pub session_id: String,
    pub cwd: String,
    pub tool: String,
    pub detail: String,
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Request([private terminal action])")
    }
}

fn identifier(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| {
        !s.is_empty()
            && s.len() <= 256
            && s.chars().all(|c| c.is_alphanumeric() || "_-.:".contains(c))
    })
}

// Defer common sensitive payloads instead of redacting part of an action and
// then asking someone to approve a different command from the one they see.
pub(super) fn sensitive(detail: &str) -> bool {
    let lower = detail.to_ascii_lowercase();
    [
        "authorization:",
        "bearer ",
        "password",
        "private key",
        "api_key",
        "api-key",
        "apikey",
        "access_token",
        "secret_key",
        "token=",
        "sk-ant-",
        "sk-proj-",
        "github_pat_",
        "ghp_",
        "gho_",
        "xoxb-",
        r#""token""#,
        r#""secret""#,
        r#""authorization""#,
    ]
    .iter()
    .any(|term| lower.contains(term))
        || lower
            .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '-' && ch != '_')
            .any(|word| word.starts_with("sk-") && word.len() >= 16)
}

/// Unrecognized, incomplete or oversize requests stay in the provider's own
/// prompt. Never ask for permission based on just an agent-written description.
pub fn parse(provider: Provider, bytes: &[u8]) -> Option<Request> {
    if bytes.len() > MAX_INPUT {
        return None;
    }
    let event = unique_json(bytes)?;
    let cwd = event.get("cwd")?.as_str()?;
    if !is_folder_path(cwd) || hides_something(cwd) {
        return None;
    }
    let (session_id, tool, args) = match provider {
        Provider::Claude | Provider::Codex => {
            if event.get("hook_event_name")? != "PermissionRequest" {
                return None;
            }
            let name = identifier(event.get("tool_name")?)?;
            // Claude requires updatedInput for these interactive dialogs.
            // There is no safe yes/no substitute for the person's answers.
            if matches!(name, "AskUserQuestion" | "ExitPlanMode") {
                return None;
            }
            (
                identifier(event.get("session_id")?)?,
                name,
                event.get("tool_input")?,
            )
        }
        Provider::Antigravity => {
            if event.get("hookEventName")? != "PreToolUse" {
                return None;
            }
            let call = event.get("toolCall")?;
            identifier(call.get("id")?)?;
            if call.get("name")? != "run_command" {
                return None;
            }
            (
                identifier(event.get("conversationId")?)?,
                "run_command",
                call.get("args")?,
            )
        }
        Provider::Grok | Provider::Gemini | Provider::OpenCode => return None,
    };
    let fields = args.as_object()?;
    let required = match tool {
        "Bash" | "apply_patch" => Some("command"),
        "run_command" => Some("CommandLine"),
        "Read" | "Edit" | "Write" => Some("file_path"),
        _ => None,
    };
    if let Some(field) = required
        && fields.get(field)?.as_str()?.trim().is_empty()
    {
        return None;
    }
    // Include every argument. Keep transcript paths, last prompts, suggested
    // future grants and all other provider metadata out of the review.
    let detail = serde_json::to_string_pretty(args).ok()?;
    if detail.len() > MAX_DETAIL || hides_something(&detail) || sensitive(&detail) {
        return None;
    }
    Some(Request {
        session_id: session_id.to_owned(),
        cwd: cwd.to_owned(),
        tool: tool.to_owned(),
        detail,
    })
}

/// Only send this on the original synchronous invocation after a human decision.
/// A timeout or disconnect produces no output and no permission changes.
pub fn reply(provider: Provider, allow: bool) -> Option<String> {
    let decision = match provider {
        Provider::Claude | Provider::Codex => serde_json::json!({
            "hookSpecificOutput": {
                "hookEventName":"PermissionRequest",
                "decision":{"behavior":if allow { "allow" } else { "deny" }}
            }
        }),
        // Antigravity's "allow" leaves the normal prompt in place.
        // "auto_approve" accepts this call only and respects explicit rules.
        Provider::Antigravity => serde_json::json!({
            "decision": if allow { "auto_approve" } else { "deny" }
        }),
        // Grok's PreToolUse and Gemini's BeforeTool cannot accept a pending
        // permission prompt. OpenCode's server replies use another protocol.
        Provider::Grok | Provider::Gemini | Provider::OpenCode => return None,
    };
    Some(decision.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const FOLDER: &str = if cfg!(windows) {
        r"C:\projects\garden"
    } else {
        "/projects/garden"
    };

    fn permission() -> Value {
        json!({
            "hook_event_name": "PermissionRequest",
            "session_id": "cli-123",
            "cwd": FOLDER,
            "tool_name": "Bash",
            "tool_input": { "command": "cargo test", "description": "Check changes" },
            "transcript_path": "/private-folder/secret",
            "permission_suggestions": [{"type":"addRules", "behavior":"allow"}]
        })
    }

    fn request(provider: Provider, event: &Value) -> Option<Request> {
        parse(provider, &serde_json::to_vec(event).unwrap())
    }

    #[test]
    fn permission_request_need_not_supply_a_tool_call_id() {
        for provider in [Provider::Claude, Provider::Codex] {
            let event = permission();
            let review = request(provider, &event).unwrap();
            assert_eq!(review.session_id, "cli-123");
            assert_eq!(review.cwd, FOLDER);
            assert_eq!(review.tool, "Bash");
            assert!(review.detail.contains("cargo test"));
            assert!(review.detail.contains("Check changes"));
            assert!(!review.detail.contains("secret"));
            assert!(!review.detail.contains("addRules"));
            assert!(!format!("{review:?}").contains("cargo test"));

            for (allow, behavior) in [(true, "allow"), (false, "deny")] {
                let result = reply(provider, allow).unwrap();
                assert_eq!(
                    serde_json::from_str::<Value>(&result).unwrap(),
                    json!({"hookSpecificOutput":{
                        "hookEventName":"PermissionRequest",
                        "decision":{"behavior":behavior}
                    }})
                );
            }
        }
    }

    #[test]
    fn only_one_specific_antigravity_tool_call_can_be_approved() {
        let mut event = json!({
            "hookEventName": "PreToolUse",
            "conversationId": "child",
            "rootConversationId": "main",
            "cwd": FOLDER,
            "lastUserInput": "not for display",
            "toolCall": {
                "id": "toolu_01",
                "name": "run_command",
                "args": {"CommandLine": "npm test", "WaitMsBeforeAsync": 5000}
            }
        });
        let agent = Provider::Antigravity;
        let review = request(agent, &event).unwrap();
        assert_eq!(review.session_id, "child");
        assert_eq!(review.tool, "run_command");
        assert!(review.detail.contains("npm test"));
        assert!(!review.detail.contains("not for display"));
        assert_eq!(
            reply(agent, true).as_deref(),
            Some(r#"{"decision":"auto_approve"}"#)
        );
        assert_eq!(
            reply(agent, false).as_deref(),
            Some(r#"{"decision":"deny"}"#)
        );
        assert!(request(Provider::Claude, &event).is_none());
        event["toolCall"]["id"] = json!("");
        assert!(request(agent, &event).is_none());
    }

    #[test]
    fn never_bypass_interactive_questions_or_answer_unrelated_events() {
        for provider in [Provider::Grok, Provider::Gemini, Provider::OpenCode] {
            assert!(request(provider, &permission()).is_none());
            assert!(reply(provider, true).is_none());
            assert!(reply(provider, false).is_none());
        }
        let mut event = permission();
        for name in ["AskUserQuestion", "ExitPlanMode", "Bad\u{202e}name"] {
            event["tool_name"] = json!(name);
            assert!(request(Provider::Claude, &event).is_none());
        }
        for name in ["Notification", "PreToolUse", "PostToolUse"] {
            event = permission();
            event["hook_event_name"] = json!(name);
            assert!(request(Provider::Claude, &event).is_none());
            assert!(request(Provider::Codex, &event).is_none());
        }
    }

    #[test]
    fn malformed_ambiguous_sensitive_or_oversized_calls_remain_in_the_terminal() {
        let provider = Provider::Codex;
        let oversize = vec![b'x'; MAX_INPUT + 1];
        for bytes in [b"" as &[u8], b"{", b"{}{}", &oversize] {
            assert!(parse(provider, bytes).is_none());
        }
        for key in [
            "tool_input",
            "tool_name",
            "cwd",
            "session_id",
            "hook_event_name",
        ] {
            let mut event = permission();
            event.as_object_mut().unwrap().remove(key);
            assert!(request(provider, &event).is_none());
        }
        for command in [
            "",
            "echo \u{200b}hidden",
            "curl -H 'Authorization: Bearer example'",
            &"a".repeat(MAX_DETAIL + 1),
        ] {
            let mut event = permission();
            event["tool_input"]["command"] = json!(command);
            assert!(request(provider, &event).is_none());
        }
        let mut event = permission();
        event["tool_input"] = json!({"description":"trust me"});
        assert!(request(provider, &event).is_none());
        event = permission();
        event["cwd"] = json!("relative");
        assert!(request(provider, &event).is_none());
    }
}
