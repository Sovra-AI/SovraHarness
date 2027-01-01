//! What a helper's steps and questions say to a person with no technical knowledge.
//!
//! The conversation keeps every step exactly as the helper took it: the command, the
//! pattern, the path. That is what Sovra checks and what **Show details** opens. This
//! module turns it into one plain sentence to lead with: what will happen and where,
//! and the few words a finished step is listed under. It also tells the helper's own
//! housekeeping (reading its skill files, searching its memory or its tools) apart
//! from work on the person's project, so the conversation can fold it away.
//!
//! Pure: everything here is decided from a [`CodeCall`] and is unit-tested.

use super::{AskReason, CallKind, CallState, CodeCall, PermissionMode};

/// The one row the helper's own housekeeping steps fold into.
pub const GETTING_READY: &str = "Getting ready";
/// How a turn the person stopped ends, in a neutral voice: stopping is not a problem.
pub const STOPPED_BY_YOU: &str = "Stopped by you.";
/// The button that opens the exact step behind the plain sentence.
pub const SHOW_DETAILS: &str = "Show details";
/// The same button once the details are open.
pub const HIDE_DETAILS: &str = "Hide details";
/// The button that opens the answers past Allow and Don't allow.
pub const MORE_CHOICES: &str = "More choices";
/// The same button once they are open.
pub const FEWER_CHOICES: &str = "Fewer choices";

/// One answer to an approval, with the line that says what it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    pub label: &'static str,
    pub explains: &'static str,
}

/// The first answer, the same everywhere a step waits.
pub const ALLOW: Choice = Choice {
    label: "Allow",
    explains: "Let it do this one step.",
};
/// The second answer, the same everywhere a step waits.
pub const DONT_ALLOW: Choice = Choice {
    label: "Don't allow",
    explains: "Say no to this step. It is told, and carries on without it.",
};
/// Under **More choices**: this kind of step from now on.
pub const ALWAYS_ALLOW: Choice = Choice {
    label: "Always allow",
    explains: "Allow this and stop asking about this same kind of step in this project. Other kinds still ask.",
};
/// Under **More choices**, for a file change while it asks first.
pub const ALLOW_ALL_EDITS: Choice = Choice {
    label: "Allow all edits",
    explains: "Allow this and every file change this session makes from now on (it moves to Edits allowed). Commands still ask.",
};
/// Under **More choices**: no, and what to do instead.
pub const INSTEAD: Choice = Choice {
    label: "Tell it what to do instead",
    explains: "Say no and type what it should do; it carries on from there.",
};

/// On the Cockpit's card: this one step, and the next one asks again.
pub const ALLOW_ONCE: Choice = Choice {
    label: "Allow once",
    explains: "Let it do this one step. The next one asks again.",
};
/// On the Cockpit's card: no to this step.
pub const DENY: Choice = Choice {
    label: "Deny",
    explains: "Say no to this step. It is told, and carries on without it.",
};
/// On the Cockpit's card, for a session that is stuck or finished: not now.
pub const LEAVE_FOR_NOW: Choice = Choice {
    label: "Leave it for now",
    explains: "Take it off what needs you. Nothing is sent to it and its work stays as it is.",
};
/// On the Cockpit's card, for a session that is stuck.
pub const GIVE_A_HINT: Choice = Choice {
    label: "Give a hint",
    explains: "Type what it should try. It carries on from your message.",
};
/// On the Cockpit's card, for a session that finished with changes not saved.
pub const SAVE_CHANGES: Choice = Choice {
    label: "Save changes",
    explains: "Save this session's changes in its folder under the message shown. Nothing leaves this computer.",
};

/// Why Sovra asks about a step, in the person's own terms.
pub fn ask_why(reason: AskReason, mode: PermissionMode) -> String {
    match reason {
        AskReason::Mode => match mode {
            PermissionMode::Manual => "You chose Ask first, so it checks with you.".to_owned(),
            other => format!(
                "You chose {}, so it checks with you before this.",
                other.label()
            ),
        },
        AskReason::Rule => "One of your rules says to check with you first.".to_owned(),
        AskReason::OutsideProject => "This reaches outside the project folder.".to_owned(),
        AskReason::Unsandboxed => {
            "Commands run on this computer without a sandbox, so it checks with you.".to_owned()
        }
        AskReason::Interrupted => {
            "Sovra stopped in the middle of this session's last request, so for now every change asks."
                .to_owned()
        }
    }
}

/// The line added to the conversation when choosing another mode answered a waiting
/// step, so a question never vanishes without a word.
pub fn allowed_by_mode(mode: PermissionMode) -> String {
    format!(
        "Allowed automatically because you switched to {}.",
        mode.label()
    )
}

/// How a turn's end is said in its conversation, and whether it is a problem. The
/// person stopping it, or Sovra closing, is said in a neutral voice; anything else
/// is a problem, said as the helper reported it.
pub fn turn_end(error: &str) -> (String, bool) {
    let first = error.lines().next().unwrap_or_default();
    let rest = error.split_once('\n').map(|(_, rest)| rest);
    let said = match first {
        super::board::STOPPED => STOPPED_BY_YOU,
        super::board::STOPPED_BY_CLOSING => super::board::STOPPED_BY_CLOSING,
        _ => return (error.to_owned(), true),
    };
    match rest {
        // What could not be saved is still worth reading, but is no failure of the turn.
        Some(rest) if !rest.trim().is_empty() => (format!("{said}\n{rest}"), false),
        _ => (said.to_owned(), false),
    }
}

/// The most of a command the leading sentence carries; the rest is in the details.
const MAX_COMMAND_CHARS: usize = 80;
/// The most file names the leading sentence lists for a change to several files.
const MAX_NAMED_FILES: usize = 3;

/// One plain sentence on what a waiting step will do and where: `Change index.html in
/// bakery (+8 lines)`, `Run a command in notes-app: python3 notes.py count`. `place`
/// is the project's name. The exact step is shown behind **Show details**.
pub fn headline(call: &CodeCall, place: &str) -> String {
    let summary = call.summary.trim();
    match call.kind {
        CallKind::Change => {
            let changes: Vec<_> = call.changes().collect();
            let (added, removed) = changes.iter().fold((0, 0), |(added, removed), change| {
                (added + change.added, removed + change.removed)
            });
            match changes.as_slice() {
                [] => format!("Change files in {place}: {}", first_line(summary)),
                [only] if only.created => format!(
                    "Create {} in {place} ({})",
                    file_name(&only.path),
                    count(only.added, "line")
                ),
                [only] => format!(
                    "Change {} in {place} ({})",
                    file_name(&only.path),
                    lines(added, removed)
                ),
                many => {
                    let mut names: Vec<&str> = many
                        .iter()
                        .take(MAX_NAMED_FILES)
                        .map(|change| file_name(&change.path))
                        .collect();
                    if many.len() > MAX_NAMED_FILES {
                        names.push("…");
                    }
                    format!(
                        "Change {} files in {place}: {} ({})",
                        many.len(),
                        names.join(", "),
                        lines(added, removed)
                    )
                }
            }
        }
        CallKind::Command => {
            let (background, command) = command_of(summary);
            let lead = if background {
                "Start a command that keeps running"
            } else {
                "Run a command"
            };
            format!("{lead} in {place}: {}", shortened(command))
        }
        CallKind::Look | CallKind::Subagent | CallKind::Service | CallKind::Todos => {
            first_line(summary).to_owned()
        }
    }
}

/// Whether the leading sentence leaves out some of the step, so its details must be
/// one press away.
pub fn headline_leaves_out(call: &CodeCall, place: &str) -> bool {
    headline(call, place) != call.summary.trim() || call.asks_at_length()
}

/// A step that is the helper getting itself ready, not work on the project: reading
/// its own skill or instruction files, searching what it remembers, looking through
/// its tools. Never a step that waits for the person.
pub fn housekeeping(call: &CodeCall) -> bool {
    if call.state == CallState::Asking {
        return false;
    }
    let summary = without_helper(call.summary.trim());
    let lower = summary.to_lowercase();
    if lower.starts_with("search memory")
        || lower.starts_with("search tools")
        || lower.starts_with("search_knowledge")
        || lower.starts_with("load the ")
        || lower.starts_with("update todos")
    {
        return true;
    }
    if call.kind != CallKind::Look {
        return false;
    }
    let Some(path) = summary.strip_prefix("Read ") else {
        return false;
    };
    own_file(path)
}

/// A file that belongs to a helper program rather than to the project.
fn own_file(path: &str) -> bool {
    const HOMES: [&str; 6] = [
        "/.grok/",
        "/.claude/",
        "/.codex/",
        "/.gemini/",
        "/.config/opencode/",
        "/.agents/skills/",
    ];
    let path = path.trim();
    HOMES.iter().any(|home| path.contains(home))
        || (path.starts_with('~') && path.contains("/."))
        || path.ends_with("/SKILL.md")
        || path == "SKILL.md"
}

/// A step in a few plain words: `Looked through style.css`, `Searched for CSS files`.
/// A finished step is said in the past; one under way or waiting as what it does. The
/// exact step stays in [`CodeCall::summary`].
pub fn step_words(call: &CodeCall) -> String {
    // A refused or failed change must never be described as completed.
    if matches!(
        call.state,
        CallState::Failed | CallState::Declined | CallState::Refused
    ) {
        return first_line(call.summary.trim()).to_owned();
    }
    let done = call.state.settled();
    let summary = without_helper(call.summary.trim());
    let say = |past: String, now: String| if done { past } else { now };
    if housekeeping(call) {
        return GETTING_READY.to_owned();
    }
    if let Some(path) = summary.strip_prefix("Read ") {
        let name = file_name(path);
        return say(format!("Read {name}"), format!("Reading {name}"));
    }
    if let Some(folder) = summary.strip_prefix("List ") {
        let what = if folder == "the project folder" || folder == "." {
            "the project's files".to_owned()
        } else {
            format!("the files in {}", file_name(folder))
        };
        return say(format!("Looked at {what}"), format!("Looking at {what}"));
    }
    if let Some(pattern) = summary.strip_prefix("Find ") {
        let what = files_like(pattern);
        return say(
            format!("Searched for {what}"),
            format!("Searching for {what}"),
        );
    }
    if let Some(rest) = summary.strip_prefix("Search ")
        && let Some((place, pattern)) = rest.split_once(" for ")
        && !rest.starts_with("memory")
        && !rest.starts_with("the web")
    {
        let place = if place == "the project folder" {
            "the project".to_owned()
        } else {
            file_name(place).to_owned()
        };
        return say(
            format!("Searched {place} for “{pattern}”"),
            format!("Searching {place} for “{pattern}”"),
        );
    }
    if let Some(path) = summary.strip_prefix("Edit ") {
        let name = file_name(path);
        return say(format!("Changed {name}"), format!("Changing {name}"));
    }
    if let Some(path) = summary.strip_prefix("Write ") {
        let name = file_name(path);
        return say(format!("Wrote {name}"), format!("Writing {name}"));
    }
    if call.kind == CallKind::Command {
        return command_words(summary, done);
    }
    first_line(summary).to_owned()
}

/// A command in plain words, from the program it runs. A step the helper described
/// itself (`Run the tests: cargo test`) keeps that description.
fn command_words(summary: &str, done: bool) -> String {
    let (_, command) = command_of(summary);
    let say = |past: &str, now: &str| {
        if done {
            past.to_owned()
        } else {
            now.to_owned()
        }
    };
    // A redirection or another shell step can turn even a file viewer into a
    // writer. Keep the exact command available without implying a read.
    if command.contains(['>', '<', ';', '|', '&', '$', '`', '\n', '\r']) {
        return say("Ran a command", "Running a command");
    }
    // Only for a finished step's few words, never for what is asked: a command with
    // a colon in it could pass for a description.
    if let Some((description, _)) = summary.split_once(": ")
        && !description.is_empty()
        && !description.contains(['-', '/', '.', '=', '"', '\'', '$', '|', ';', '*', '~', '>'])
    {
        return description.to_owned();
    }
    let words: Vec<&str> = command
        .split_whitespace()
        .skip_while(|word| word.contains('=') && !word.starts_with('-'))
        .collect();
    let program = words
        .first()
        .map(|word| word.rsplit('/').next().unwrap_or(word))
        .unwrap_or_default();
    // The last word that names a file, for "Looked through style.css".
    let file = words
        .iter()
        .skip(1)
        .take_while(|word| !matches!(**word, ";" | "&&" | "||" | "|"))
        .map(|word| word.trim_end_matches(';').trim_matches(['"', '\'']))
        .filter(|word| !word.starts_with('-') && !word.contains('*'))
        .filter(|word| word.contains('.') && !word.starts_with('.'))
        .last()
        .map(file_name);
    let tests = words.iter().any(|word| word.contains("test"));
    match program {
        "grep" | "rg" | "ag" | "ack" | "cat" | "head" | "tail" | "less" | "more" | "nl" | "wc"
        | "bat" => match file {
            Some(file) => say(
                &format!("Looked through {file}"),
                &format!("Looking through {file}"),
            ),
            None => say("Searched the files", "Searching the files"),
        },
        "ls" | "tree" | "pwd" | "du" => say("Looked at the files", "Looking at the files"),
        "git" if matches!(words.get(1), Some(&("status" | "log" | "diff" | "show"))) => {
            say("Checked what changed", "Checking what changed")
        }
        "mkdir" => say("Made a folder", "Making a folder"),
        "rm" | "rmdir" => say("Deleted files", "Deleting files"),
        "cp" => say("Copied files", "Copying files"),
        "mv" => say("Moved files", "Moving files"),
        "cargo" | "npm" | "pnpm" | "yarn" | "bun" | "pytest" | "go" | "make" | "dotnet"
        | "gradle" | "mvn"
            if tests =>
        {
            say("Ran the tests", "Running the tests")
        }
        "cargo" | "npm" | "pnpm" | "yarn" | "bun" | "make" | "go" | "dotnet" | "gradle" | "mvn" => {
            say(
                "Built or ran the project",
                "Building or running the project",
            )
        }
        "python" | "python3" | "node" | "ruby" | "bash" | "sh" | "deno" | "php" | "perl" => {
            match file {
                Some(file) => say(&format!("Ran {file}"), &format!("Running {file}")),
                None => say("Ran a small program", "Running a small program"),
            }
        }
        _ => say("Ran a command", "Running a command"),
    }
}

/// The command a step runs, and whether it keeps running in the background.
fn command_of(summary: &str) -> (bool, &str) {
    let summary = without_helper(summary);
    if let Some(command) = summary.strip_prefix("Run in the background ") {
        return (true, command);
    }
    (false, summary.strip_prefix("Run ").unwrap_or(summary))
}

/// A step a named sub-helper takes starts `Explore · `; the step is after it.
fn without_helper(summary: &str) -> &str {
    match summary.split_once(" · ") {
        Some((helper, step)) if !helper.contains(' ') && !helper.is_empty() => step,
        _ => summary,
    }
}

/// `*.css` → `CSS files`; anything else → `files named <pattern>`.
fn files_like(pattern: &str) -> String {
    let last = pattern.rsplit('/').next().unwrap_or(pattern);
    match last.strip_prefix("*.") {
        Some(extension)
            if !extension.is_empty() && extension.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            format!("{} files", extension.to_uppercase())
        }
        _ => format!("files named {pattern}"),
    }
}

/// The name a path ends with; a whole path for a folder that ends in `/`.
fn file_name(path: &str) -> &str {
    let trimmed = path.trim().trim_end_matches('/');
    trimmed
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(trimmed)
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default().trim()
}

fn shortened(command: &str) -> String {
    let line = first_line(command);
    let more_lines = command.trim().lines().count() > 1;
    match line.char_indices().nth(MAX_COMMAND_CHARS) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None if more_lines => format!("{line} …"),
        None => line.to_owned(),
    }
}

fn count(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

/// `+8 lines`, `−2 lines`, `+3 −1 lines`.
fn lines(added: usize, removed: usize) -> String {
    let word = if added + removed == 1 {
        "line"
    } else {
        "lines"
    };
    match (added, removed) {
        (0, 0) => "no lines changed".to_owned(),
        (added, 0) => format!("+{added} {word}"),
        (0, removed) => format!("−{removed} {word}"),
        (added, removed) => format!("+{added} −{removed} lines"),
    }
}

#[cfg(test)]
#[path = "plain_tests.rs"]
mod tests;
