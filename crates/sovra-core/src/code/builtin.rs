//! The Code tab's built-in slash commands, after `OpenCode`'s own (`/init`, `/review`,
//! `/undo`, `/redo`, `/compact`, `/new`, `/rename`, `/models`, `/agents`, `/fork`,
//! `/copy`, `/export`, `/import`, `/help`). A project command file with the same name wins, as it does upstream.
//! `/init` and `/review` send `OpenCode`'s prompt templates
//! (`packages/core/src/plugin/command/*.txt`); the rest are workspace actions.

use std::fmt::Write as _;

use super::turns::{CallState, CodeEntry, CodeTranscript};

const INIT: &str = include_str!("prompts/init.txt");
const REVIEW: &str = include_str!("prompts/review.txt");

/// What a built-in command asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Builtin {
    /// Write or improve `AGENTS.md`; the text is the person's focus.
    Init(String),
    /// Review changes: nothing (uncommitted), a commit, a branch or a pull request.
    Review(String),
    Undo,
    /// Brings back what the last "Go back" took away.
    Redo,
    Compact,
    New,
    /// Opens the list of coding sessions in this project.
    Sessions,
    /// A new name, or `None` to open the name field.
    Rename(Option<String>),
    Models,
    Agents,
    /// Copies the conversation into a new session of the same project.
    Fork,
    Copy,
    /// Markdown, or a JSON file `/import` can open again (`/export json`).
    Export {
        json: bool,
    },
    /// Opens a conversation file saved with `/export json`, as a new session.
    Import(String),
    Help,
    /// `/build-ui`: a screen made from this description, built in a chat beside it.
    BuildUi(String),
    /// `/usage`: the session's tokens, cost and context use.
    Usage,
}

/// Every built-in command and its line in the `/` menu, in menu order.
pub const BUILTINS: &[(&str, &str)] = &[
    (
        "init",
        "Write or improve AGENTS.md so the helper knows this project",
    ),
    (
        "review",
        "Review your changes · a commit, a branch or a PR number",
    ),
    (
        "build-ui",
        "Describe a screen you want · Sovra builds it in a new chat",
    ),
    ("undo", "Put back the files the last request changed"),
    ("redo", "Bring back what the last Go back took away"),
    ("compact", "Summarise the conversation to make room"),
    ("new", "Start a new project"),
    (
        "sessions",
        "Open the list of coding sessions in this project",
    ),
    ("rename", "Rename this session"),
    ("models", "Choose the model"),
    ("agents", "Choose the agent the helper works as"),
    ("fork", "Copy this conversation into a new session"),
    ("copy", "Copy the conversation"),
    (
        "export",
        "Save the conversation in the project · add json for a file /import opens",
    ),
    (
        "import",
        "Open a conversation saved with /export json · type its file name",
    ),
    (
        "usage",
        "Show the tokens, cost and context this session used",
    ),
    ("help", "Show every command"),
];

/// The built-in command `prompt` names, if any.
pub fn parse(prompt: &str) -> Option<Builtin> {
    let rest = prompt.trim_start().strip_prefix('/')?;
    let (name, arguments) = rest
        .split_once(char::is_whitespace)
        .map_or((rest, ""), |(name, arguments)| (name, arguments.trim()));
    let arguments = arguments.to_owned();
    Some(match name {
        "init" => Builtin::Init(arguments),
        "review" => Builtin::Review(arguments),
        "undo" => Builtin::Undo,
        "redo" => Builtin::Redo,
        "compact" | "summarize" => Builtin::Compact,
        "new" | "clear" => Builtin::New,
        "sessions" | "resume" | "continue" => Builtin::Sessions,
        "rename" => Builtin::Rename((!arguments.is_empty()).then_some(arguments)),
        "models" => Builtin::Models,
        "agents" => Builtin::Agents,
        "fork" => Builtin::Fork,
        "copy" => Builtin::Copy,
        "export" => Builtin::Export {
            json: arguments.eq_ignore_ascii_case("json"),
        },
        "import" => Builtin::Import(arguments),
        "build-ui" | "build-screen" => Builtin::BuildUi(arguments),
        "usage" => Builtin::Usage,
        "help" => Builtin::Help,
        _ => return None,
    })
}

/// `OpenCode`'s `/init` request for the project at `folder`.
pub fn init_prompt(folder: &str, focus: &str) -> String {
    append(&INIT.replace("${path}", folder), focus)
}

/// `OpenCode`'s `/review` request.
pub fn review_prompt(target: &str) -> String {
    append(REVIEW, target)
}

/// Fills `$ARGUMENTS`, or adds the text after the template when it has none.
fn append(template: &str, input: &str) -> String {
    let value = input.trim();
    if template.contains("$ARGUMENTS") {
        return template.replace("$ARGUMENTS", value);
    }
    [template, value]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The `/help` text: every command with its line.
pub fn help_text() -> String {
    let mut text = String::from("Commands:");
    for (name, about) in BUILTINS {
        let _ = write!(text, "\n/{name} · {about}");
    }
    text.push_str("\n/goal · Keep working toward a goal");
    text
}

/// The conversation as Markdown, as `/copy` and `/export` hand it out: your
/// messages, the helper's replies, one line per step and how each turn ended.
/// Thinking is left out.
pub fn transcript_markdown(title: &str, transcript: &CodeTranscript) -> String {
    let mut out = format!("# {title}\n");
    for entry in &transcript.entries {
        match entry {
            CodeEntry::Prompt(text) => {
                out.push_str("\n## You\n\n");
                out.push_str(text.trim());
                out.push('\n');
            }
            CodeEntry::Reply { text, .. } if !text.trim().is_empty() => {
                out.push_str("\n## Helper\n\n");
                out.push_str(text.trim());
                out.push('\n');
            }
            CodeEntry::Reply { .. } => {}
            CodeEntry::Call(call) => {
                let _ = write!(
                    out,
                    "\n- {} · {}\n",
                    call.summary.trim(),
                    state_word(call.state)
                );
            }
            CodeEntry::Notice { text, .. } => {
                let _ = write!(out, "\n_{}_\n", text.trim());
            }
        }
    }
    out
}

fn state_word(state: CallState) -> &'static str {
    match state {
        CallState::Asking => "waiting for you",
        CallState::Running => "running",
        CallState::Background => "running in the background",
        CallState::Done => "done",
        CallState::Declined => "declined",
        CallState::Refused => "blocked",
        CallState::Failed => "didn't work",
    }
}

/// What `/export json` writes and `/import` reads: the conversation as shown and,
/// opaque to this crate, the model's own history so the helper can carry on.
pub const SESSION_FILE_FORMAT: &str = "sovra-code-session";

/// `garden-site-conversation.json` for "Garden site".
pub fn export_json_file_name(title: &str) -> String {
    let markdown = export_file_name(title);
    format!("{}.json", markdown.trim_end_matches(".md"))
}

/// `garden-site-conversation.md` for "Garden site"; letters and digits only, so the
/// name is safe in any project folder.
pub fn export_file_name(title: &str) -> String {
    let mut slug = String::new();
    for c in title.chars() {
        if c.is_alphanumeric() {
            slug.extend(c.to_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
        if slug.chars().count() >= 60 {
            break;
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        "conversation.md".to_owned()
    } else {
        format!("{slug}-conversation.md")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code::turns::{CallKind, CodeCall};

    #[test]
    fn names_and_arguments_are_parsed() {
        assert_eq!(parse("/init"), Some(Builtin::Init(String::new())));
        assert_eq!(
            parse("  /review  main "),
            Some(Builtin::Review("main".into()))
        );
        assert_eq!(parse("/rename"), Some(Builtin::Rename(None)));
        assert_eq!(
            parse("/rename Garden site"),
            Some(Builtin::Rename(Some("Garden site".into())))
        );
        assert_eq!(parse("/clear"), Some(Builtin::New));
        assert_eq!(parse("/sessions"), Some(Builtin::Sessions));
        assert_eq!(parse("/resume"), Some(Builtin::Sessions));
        assert_eq!(parse("/continue"), Some(Builtin::Sessions));
        assert_eq!(parse("/redo"), Some(Builtin::Redo));
        assert_eq!(parse("/fork"), Some(Builtin::Fork));
        assert_eq!(parse("/export"), Some(Builtin::Export { json: false }));
        assert_eq!(parse("/export JSON"), Some(Builtin::Export { json: true }));
        assert_eq!(
            parse("/import notes/old.json"),
            Some(Builtin::Import("notes/old.json".into()))
        );
        assert_eq!(parse("/summarize"), Some(Builtin::Compact));
        assert_eq!(parse("/goal ship it"), None, "goals have their own parser");
        assert_eq!(
            parse("/build-ui a board of my cases"),
            Some(Builtin::BuildUi("a board of my cases".into()))
        );
        assert_eq!(parse("/deploy"), None);
        assert_eq!(parse("fix /init"), None);
    }

    #[test]
    fn every_builtin_in_the_menu_parses() {
        for (name, about) in BUILTINS {
            assert!(parse(&format!("/{name}")).is_some(), "/{name}");
            assert_ne!(*about, "");
        }
        assert!(help_text().contains("/review"));
    }

    #[test]
    fn templates_take_the_arguments_like_upstream() {
        let review = review_prompt("abc123");
        assert!(review.contains("Input: abc123"));
        assert!(!review.contains("$ARGUMENTS"));
        let init = init_prompt("/work/garden", "focus on tests");
        assert!(init.contains("focus on tests"));
        assert!(init.contains("at `/work/garden`"));
        assert!(!init.contains("${path}"));
        assert_eq!(append("Do it.", " now "), "Do it.\n\nnow");
        assert_eq!(append("Do it.", ""), "Do it.");
    }

    #[test]
    fn the_conversation_reads_as_markdown() {
        let transcript = CodeTranscript {
            entries: vec![
                CodeEntry::Prompt("Add a test".into()),
                CodeEntry::Reply {
                    text: "Adding it.".into(),
                    thinking: "secret plan".into(),
                },
                CodeEntry::Call(CodeCall {
                    request: None,
                    more_changes: Vec::new(),
                    call_id: "c".into(),
                    kind: CallKind::Command,
                    summary: "Run the tests: cargo test".into(),
                    state: CallState::Done,
                    note: None,
                    output: String::new(),
                    change: None,
                }),
                CodeEntry::Reply {
                    text: "  ".into(),
                    thinking: String::new(),
                },
                CodeEntry::Notice {
                    text: "Stopped.".into(),
                    error: true,
                },
            ],
            ..CodeTranscript::default()
        };
        let text = transcript_markdown("Garden site", &transcript);
        assert_eq!(
            text,
            "# Garden site\n\n## You\n\nAdd a test\n\n## Helper\n\nAdding it.\n\n- Run the tests: cargo test · done\n\n_Stopped._\n"
        );
        assert!(!text.contains("secret"), "thinking is left out");
    }

    #[test]
    fn export_names_are_safe_slugs() {
        assert_eq!(
            export_file_name("Garden site"),
            "garden-site-conversation.md"
        );
        assert_eq!(
            export_file_name("../../etc: passwd!"),
            "etc-passwd-conversation.md"
        );
        assert_eq!(export_file_name("   "), "conversation.md");
        assert_eq!(
            export_json_file_name("Garden site"),
            "garden-site-conversation.json"
        );
        assert!(export_file_name(&"a".repeat(500)).len() < 80);
    }
}
