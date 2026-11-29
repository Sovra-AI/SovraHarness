//! Slash commands defined as Markdown files (`.opencode/commands/<name>.md`), as
//! `OpenCode` reads them: a small frontmatter, then a template with `$ARGUMENTS`,
//! `$1`…`$N` and `` !`command` `` blocks. Parsing and expansion are pure; the runtime
//! finds the files and runs the shell blocks.

use serde::{Deserialize, Serialize};

/// A command file is a prompt, not a document.
pub const MAX_COMMAND_FILE_BYTES: usize = 64 * 1024;
/// Shell blocks per command; each runs before the prompt is sent.
pub const MAX_SHELL_BLOCKS: usize = 16;
/// A command's name is its file path under `commands/`, so `team/review` is allowed.
pub const MAX_COMMAND_NAME_CHARS: usize = 80;

/// One command as the composer lists it under `/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlashCommand {
    /// `review`, or `team/review` for a nested file.
    pub name: String,
    pub description: String,
    /// The helper to run it with, when the file names one.
    pub agent: Option<String>,
    /// `provider/model#variant`, when the file names one.
    pub model: Option<String>,
    /// Run as a background helper instead of in this conversation.
    pub subagent: bool,
    pub template: String,
    /// Where it came from, for the list and for "project overrides global".
    pub source: SlashCommandSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlashCommandSource {
    Project,
    Global,
}

/// A command file's name from its path under the commands folder: `review.md` →
/// `review`, `team/review.md` → `team/review`. `None` for names the composer can't show.
pub fn command_name(relative_path: &str) -> Option<String> {
    let path = relative_path.replace('\\', "/");
    let name = path.strip_suffix(".md")?;
    let ok = !name.is_empty()
        && name.chars().count() <= MAX_COMMAND_NAME_CHARS
        && name
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.'))
        && name
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_' | '/' | '.'));
    ok.then(|| name.to_owned())
}

/// Reads one command file. The frontmatter is optional and holds only plain
/// `key: value` lines; anything else is the template.
pub fn parse_command(
    name: &str,
    text: &str,
    source: SlashCommandSource,
) -> Result<SlashCommand, String> {
    if text.len() > MAX_COMMAND_FILE_BYTES {
        return Err(format!("/{name} is larger than 64 KiB."));
    }
    let (front, body) = split_frontmatter(text);
    let mut command = SlashCommand {
        name: name.to_owned(),
        description: String::new(),
        agent: None,
        model: None,
        subagent: false,
        template: body.trim().to_owned(),
        source,
    };
    for line in front.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = unquote(value.trim());
        match key.trim() {
            "description" => value.clone_into(&mut command.description),
            "agent" => command.agent = Some(value.to_owned()).filter(|v| !v.is_empty()),
            "model" => command.model = Some(value.to_owned()).filter(|v| !v.is_empty()),
            // `subtask` is OpenCode's older name.
            "subagent" | "subtask" => command.subagent = value == "true",
            _ => {}
        }
    }
    if command.template.is_empty() {
        return Err(format!("/{name} has no prompt text after its frontmatter."));
    }
    if shell_blocks(&command.template).len() > MAX_SHELL_BLOCKS {
        return Err(format!(
            "/{name} has more than {MAX_SHELL_BLOCKS} shell blocks."
        ));
    }
    Ok(command)
}

/// `(frontmatter, body)`; the frontmatter is empty when the file has none.
fn split_frontmatter(text: &str) -> (&str, &str) {
    let rest = text
        .strip_prefix("---")
        .map(|rest| rest.trim_start_matches(['\r', ' ']));
    let Some(rest) = rest.and_then(|rest| rest.strip_prefix('\n')) else {
        return ("", text);
    };
    // An empty frontmatter: the closing fence is the very next line.
    if let Some(after) = rest.strip_prefix("---")
        && (after.is_empty() || after.starts_with('\n') || after.starts_with("\r\n"))
    {
        return ("", after.trim_start_matches(['\r', '\n']));
    }
    for (index, _) in rest.match_indices("\n---") {
        let after = &rest[index + 4..];
        if after.is_empty() || after.starts_with('\n') || after.starts_with("\r\n") {
            return (&rest[..index], after.trim_start_matches(['\r', '\n']));
        }
    }
    ("", text)
}

fn unquote(value: &str) -> &str {
    let quoted = (value.starts_with('"') && value.ends_with('"') && value.len() >= 2)
        || (value.starts_with('\'') && value.ends_with('\'') && value.len() >= 2);
    if quoted {
        &value[1..value.len() - 1]
    } else {
        value
    }
}

/// The `` !`command` `` blocks in a template, in order, without the markers.
pub fn shell_blocks(template: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut rest = template;
    while let Some(start) = rest.find("!`") {
        let after = &rest[start + 2..];
        let Some(end) = after.find('`') else {
            break;
        };
        blocks.push(after[..end].to_owned());
        rest = &after[end + 1..];
    }
    blocks
}

/// Fills a template: `$ARGUMENTS` is the whole argument string; `$1`…`$N` are words
/// (quotes group words), and the highest-numbered placeholder takes the rest of the
/// line. Without any placeholder, the arguments follow the template after a blank
/// line. `outputs` replace the shell blocks in order; a missing output leaves the
/// block's command text. `@path` is left as typed.
pub fn expand(template: &str, arguments: &str, outputs: &[String]) -> String {
    let mut text = String::with_capacity(template.len() + arguments.len());
    let mut rest = template;
    let mut block = 0;
    while let Some(start) = rest.find("!`") {
        let after = &rest[start + 2..];
        let Some(end) = after.find('`') else {
            break;
        };
        text.push_str(&rest[..start]);
        match outputs.get(block) {
            Some(output) => text.push_str(output),
            None => text.push_str(&after[..end]),
        }
        block += 1;
        rest = &after[end + 1..];
    }
    text.push_str(rest);
    let arguments = arguments.trim();
    let highest = placeholders(&text).into_iter().max();
    let has_all = text.contains("$ARGUMENTS");
    if highest.is_none() && !has_all {
        return if arguments.is_empty() {
            text
        } else {
            format!("{text}\n\n{arguments}")
        };
    }
    let words = split_words(arguments);
    if let Some(highest) = highest {
        for n in (1..=highest).rev() {
            let value = if n == highest {
                // The rest of the words, quotes removed, single-spaced.
                words
                    .get(n - 1..)
                    .map(|rest| {
                        rest.iter()
                            .map(|(word, _)| word.as_str())
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .unwrap_or_default()
            } else {
                words
                    .get(n - 1)
                    .map(|(word, _)| word.clone())
                    .unwrap_or_default()
            };
            text = text.replace(&format!("${n}"), &value);
        }
    }
    text.replace("$ARGUMENTS", arguments)
}

/// The `$N` numbers in a template.
fn placeholders(text: &str) -> Vec<usize> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('$') {
        let digits: String = rest[start + 1..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        if let Ok(n) = digits.parse::<usize>()
            && n > 0
        {
            found.push(n);
        }
        rest = &rest[start + 1..];
    }
    found
}

/// Words separated by spaces with the byte offset each starts at; a quoted run
/// (`"a b"` or `'a b'`) is one word.
fn split_words(arguments: &str) -> Vec<(String, usize)> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut start = None;
    let mut quote: Option<char> = None;
    for (offset, ch) in arguments.char_indices() {
        match (quote, ch) {
            (Some(open), close) if open == close => quote = None,
            (Some(_), other) => current.push(other),
            (None, '"' | '\'') => {
                start.get_or_insert(offset);
                quote = Some(ch);
            }
            (None, ch) if ch.is_whitespace() => {
                if let Some(begin) = start.take() {
                    words.push((std::mem::take(&mut current), begin));
                }
            }
            (None, other) => {
                start.get_or_insert(offset);
                current.push(other);
            }
        }
    }
    if let Some(begin) = start {
        words.push((current, begin));
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_come_from_paths_and_reject_hidden_or_odd_ones() {
        assert_eq!(command_name("review.md").as_deref(), Some("review"));
        assert_eq!(
            command_name("team\\review.md").as_deref(),
            Some("team/review")
        );
        for bad in [
            "review.txt",
            ".hidden.md",
            "a/.b.md",
            "",
            "sp ace.md",
            "a//b.md",
        ] {
            assert_eq!(command_name(bad), None, "{bad}");
        }
    }

    #[test]
    fn frontmatter_is_optional_and_only_known_keys_count() {
        let text = "---\ndescription: \"Review a change\"\nagent: reviewer\nmodel: anthropic/claude#high\nsubtask: true\nextra: ignored\n---\n\nReview $ARGUMENTS carefully.\n";
        let command = parse_command("review", text, SlashCommandSource::Project).unwrap();
        assert_eq!(command.description, "Review a change");
        assert_eq!(command.agent.as_deref(), Some("reviewer"));
        assert_eq!(command.model.as_deref(), Some("anthropic/claude#high"));
        assert!(command.subagent);
        assert_eq!(command.template, "Review $ARGUMENTS carefully.");

        let plain = parse_command("hi", "Just say hi.\n", SlashCommandSource::Global).unwrap();
        assert_eq!(plain.template, "Just say hi.");
        assert_eq!(plain.description, "");
        assert!(
            parse_command(
                "empty",
                "---\ndescription: x\n---\n",
                SlashCommandSource::Project
            )
            .is_err()
        );
        let dashes = parse_command(
            "d",
            "---\n---\n--- not a fence\nbody",
            SlashCommandSource::Project,
        )
        .unwrap();
        assert_eq!(dashes.template, "--- not a fence\nbody");
    }

    #[test]
    fn placeholders_take_words_and_the_highest_takes_the_rest() {
        assert_eq!(
            expand("Compare $1 with $2", "a b c d", &[]),
            "Compare a with b c d"
        );
        assert_eq!(
            expand("Open $1 then $2", "\"my file.rs\" 'second one' third", &[]),
            "Open my file.rs then second one third"
        );
        assert_eq!(expand("Only $2", "x", &[]), "Only ");
        assert_eq!(
            expand("All: $ARGUMENTS; first: $1", " fix  bugs ", &[]),
            "All: fix  bugs; first: fix bugs"
        );
        assert_eq!(
            expand("No placeholder", "extra words", &[]),
            "No placeholder\n\nextra words"
        );
        assert_eq!(expand("No placeholder", "   ", &[]), "No placeholder");
        assert_eq!(
            expand("Keep @src/lib.rs and $notanumber", "", &[]),
            "Keep @src/lib.rs and $notanumber"
        );
    }

    #[test]
    fn shell_blocks_are_listed_and_replaced_in_order() {
        let template = "Status:\n!`git status --short`\nLog: !`git log -1`\nEnd";
        assert_eq!(shell_blocks(template), ["git status --short", "git log -1"]);
        assert_eq!(
            expand(template, "", &["M a.rs".into()]),
            "Status:\nM a.rs\nLog: git log -1\nEnd",
            "a missing output leaves the command text"
        );
        assert_eq!(shell_blocks("unterminated !`git"), Vec::<String>::new());
        let many: String = (0..=MAX_SHELL_BLOCKS).map(|_| "!`ls` ").collect();
        assert!(parse_command("m", &many, SlashCommandSource::Project).is_err());
    }
}
