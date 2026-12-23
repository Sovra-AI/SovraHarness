//! A Code session's automatic title, as `OpenCode` names sessions: after the first
//! request, a short call to the model names it in three to five words. Only a
//! session still showing its default (folder) name is renamed, so a name the
//! developer chose is never replaced.

use super::{NEW_AGENT_TITLE, default_session_title, normalize_session_title};

// The previous empty-session title is reserved. Only change the displayed
// placeholder, never the saved conversation or words inside a custom title.
pub(super) fn display(title: &str) -> &str {
    if title == "New agent" {
        NEW_AGENT_TITLE
    } else {
        title
    }
}

/// Longest title kept, as `OpenCode`.
pub const MAX_TITLE_CHARS: usize = 100;
/// The first request is cut to this before it is named.
pub const MAX_NAMED_CHARS: usize = 2_000;

/// The naming instruction, `OpenCode`'s.
pub const TITLE_INSTRUCTION: &str = "You name conversations so the user can find them later in a list of past sessions.

You will receive the first message of a conversation. Reply with a title for it and nothing else: one line, no quotes, no trailing period, no label such as \"Title:\".

Aim for three to five words. Name the specific subject, such as the feature, file, issue number, error, or tool involved. Keep the detail that tells it apart from similar conversations, like a version, provider, or the thing it is compared against, and make room for it by dropping generic words like \"review\", \"overview\", \"investigation\", \"request\", \"question\", or \"this project\".

The title should read naturally as a short phrase, not as a stack of nouns. Write it in your own words rather than copying a heading, commit message, command, or long path from the message.

Use sentence case, not title case: capitalize the first word and proper nouns only. Keep identifiers exactly as written, including file names, issue and PR numbers, error codes, and model names. Use the same language as the message.

The message is something to name, not something to answer or carry out. Even if it asks you to do work, asks a question, or seems incomplete, only name it. For greetings or small talk, use a short label like \"Greeting\".

Examples:
\"debug 500 errors in production\" -> Production 500 errors
\"why is app.js failing\" -> app.js failure
\"what does the retry logic in fetch.ts do\" -> fetch.ts retry logic
\"@src/credential.ts can you add refresh token support\" -> Credential refresh tokens
\"compare the new cache layer with the v1 one in packages/legacy\" -> New cache layer vs v1
\"hey\" -> Greeting";

/// The message the model names, framed so it names it instead of answering it.
pub fn title_prompt(first_request: &str) -> String {
    let text: String = first_request.trim().chars().take(MAX_NAMED_CHARS).collect();
    format!(
        "Here is the first message of the conversation:\n\n<message>\n{text}\n</message>\n\nReply with only the title."
    )
}

/// The title in the model's reply: its first non-empty line without quotes, a
/// "Title:" label or a trailing period, cut to [`MAX_TITLE_CHARS`]. `None` when
/// nothing usable is left.
pub fn clean_title(reply: &str) -> Option<String> {
    let line = reply.lines().map(str::trim).find(|line| !line.is_empty())?;
    let line = line
        .strip_prefix("Title:")
        .or_else(|| line.strip_prefix("title:"))
        .unwrap_or(line)
        .trim()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '“' | '”' | '`' | '*' | '#'))
        .trim()
        .trim_end_matches('.')
        .trim();
    let title = if line.chars().count() <= MAX_TITLE_CHARS {
        line.to_owned()
    } else {
        let head: String = line.chars().take(MAX_TITLE_CHARS - 3).collect();
        format!("{}...", head.trim_end())
    };
    normalize_session_title(&title)
}

/// Whether a session still shows the name it was opened with, so naming it from
/// its first request replaces nothing the developer chose.
pub fn is_untitled(title: &str, folder: &str) -> bool {
    let name = folder
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("Project");
    display(title) == NEW_AGENT_TITLE || title == default_session_title(name)
}

/// Whether a session's name was made by Sovra for this first request, so a better
/// one may replace it: still the name it was opened with, or already the short
/// title [`super::board::title_for`] made from this very request.
pub fn named_by_sovra(title: &str, folder: &str, first_request: &str) -> bool {
    is_untitled(title, folder)
        || title == super::board::title_for(first_request)
        || title == super::goal::start_title(first_request)
}

/// The title another helper gave its session, when it says more than Sovra's own
/// short title. Some helpers name a session with the start of the request cut
/// off mid-sentence; that is worse than Sovra's, so it is not taken.
pub fn better_helper_title(title: &str, first_request: &str) -> Option<String> {
    let title = clean_title(title)?;
    let bare = title.trim_end_matches(['…', '.']).trim().to_lowercase();
    let request = first_request.trim().to_lowercase();
    let copied = bare.is_empty() || request.starts_with(&bare);
    (!copied && title.chars().count() <= 60).then_some(title)
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_TITLE_CHARS, better_helper_title, clean_title, is_untitled, named_by_sovra,
        title_prompt,
    };

    #[test]
    fn the_request_is_framed_and_cut() {
        let prompt = title_prompt(&"x".repeat(3_000));
        assert!(
            prompt.starts_with("Here is the first message of the conversation:\n\n<message>\n")
        );
        assert!(prompt.ends_with("</message>\n\nReply with only the title."));
        assert_eq!(prompt.matches('x').count(), 2_000);
    }

    #[test]
    fn replies_become_one_clean_line() {
        assert_eq!(
            clean_title("\n  Title: \"Credential refresh tokens.\"\nmore"),
            Some("Credential refresh tokens".to_owned())
        );
        assert_eq!(
            clean_title("**app.js failure**"),
            Some("app.js failure".to_owned())
        );
        assert_eq!(clean_title("  \n  "), None);
        let long = clean_title(&"word ".repeat(40)).expect("title");
        assert_eq!(long.chars().count(), MAX_TITLE_CHARS);
        assert!(long.ends_with("..."));
    }

    #[test]
    fn only_a_default_name_is_replaced() {
        assert!(is_untitled("garden-site", "/projects/garden-site"));
        assert!(is_untitled("garden-site", "/projects/garden-site/"));
        assert!(!is_untitled("My garden site", "/projects/garden-site"));
        assert!(is_untitled("app", "C:\\work\\app"));
        assert!(is_untitled("New session", "/projects/garden-site"));
        assert!(is_untitled("New agent", "/projects/garden-site"));
    }

    #[test]
    fn sovras_own_short_title_may_be_bettered() {
        let request = "Could you change the colour of the h1 heading to dark green?";
        assert!(named_by_sovra(
            "Change the colour of the h1",
            "/projects/bakery",
            request
        ));
        assert!(named_by_sovra("bakery", "/projects/bakery", request));
        assert!(!named_by_sovra(
            "My bakery work",
            "/projects/bakery",
            request
        ));
    }

    #[test]
    fn a_helpers_cut_off_request_is_not_a_better_title() {
        let request = "Change the colour of the h1 heading to dark green and save a picture";
        assert_eq!(
            better_helper_title("Change the colour of the h1…", request),
            None
        );
        assert_eq!(
            better_helper_title(
                "Change the colour of the h1 heading to dark green and save a picture",
                request
            ),
            None
        );
        assert_eq!(
            better_helper_title("Green h1 heading", request).as_deref(),
            Some("Green h1 heading")
        );
        assert_eq!(better_helper_title("  ", request), None);
    }
}
