//! `@path` mentions in a Code request, after `OpenCode`'s file attachments: each
//! mentioned file goes to the model after the request as `Attached file: <name>`
//! and its text, and a folder as `Attached directory: <path>` and its entries.
//! `@path#L10-20` sends only those lines (`OpenCode`'s composer selection).

/// Most mentions one request attaches.
pub const MAX_MENTIONS: usize = 10;
/// Most text all of one request's attachments add.
pub const MAX_ATTACHED_BYTES: usize = 256 * 1024;

/// One `@path` in a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mention {
    pub path: String,
    /// 1-based, inclusive.
    pub lines: Option<(usize, usize)>,
}

/// The `@path` words of a request, in order and without repeats. An `@` inside a
/// word (an e-mail address) is not a mention; trailing punctuation is dropped.
pub fn mentions(prompt: &str) -> Vec<Mention> {
    let mut found: Vec<Mention> = Vec::new();
    for word in prompt.split_whitespace() {
        let Some(rest) = word.strip_prefix('@') else {
            continue;
        };
        let rest = rest.trim_end_matches(|c: char| ",.;:!?)]}'\"".contains(c));
        let (path, lines) = match rest.split_once("#L") {
            Some((path, range)) => (path, parse_range(range)),
            None => (rest, None),
        };
        if path.is_empty() || path.starts_with('@') {
            continue;
        }
        let mention = Mention {
            path: path.to_owned(),
            lines,
        };
        if !found.contains(&mention) {
            found.push(mention);
        }
        if found.len() == MAX_MENTIONS {
            break;
        }
    }
    found
}

/// The `@word` being typed at the end of the box (without the `@`), for the
/// mention menu: nothing once a space follows it.
pub fn typing_mention(text: &str) -> Option<&str> {
    if text.ends_with(char::is_whitespace) {
        return None;
    }
    let word = text.rsplit(char::is_whitespace).next()?;
    word.strip_prefix('@')
        .filter(|query| !query.is_empty() && !query.starts_with('@'))
}

/// The box's text with the `@word` being typed replaced by `@path `.
pub fn complete_mention(text: &str, path: &str) -> String {
    let keep = text.len() - text.rsplit(char::is_whitespace).next().map_or(0, str::len);
    format!("{}@{path} ", &text[..keep])
}

/// `10-20`, `10`, or `10-` (to the end).
fn parse_range(range: &str) -> Option<(usize, usize)> {
    let range = range.trim_end_matches(|c: char| !c.is_ascii_digit() && c != '-');
    let (start, end) = match range.split_once('-') {
        Some((start, "")) => (start.parse().ok()?, usize::MAX),
        Some((start, end)) => (
            start.trim_start_matches('L').parse().ok()?,
            end.trim_start_matches('L').parse().ok()?,
        ),
        None => {
            let line = range.parse().ok()?;
            (line, line)
        }
    };
    (start >= 1 && end >= start).then_some((start, end))
}

/// The lines `start..=end` of `text`, as `OpenCode` slices a selection.
pub fn slice_lines(text: &str, (start, end): (usize, usize)) -> String {
    text.split('\n')
        .skip(start - 1)
        .take(end.saturating_sub(start).saturating_add(1))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `@agent` naming one of the project's subagents: the helper is told to hand
/// the request to it, in `OpenCode`'s words for an agent mention.
pub fn agent_block(id: &str) -> String {
    format!(
        "Use the above message and context to generate a prompt and call the subagent tool with agent: {id}"
    )
}

/// A file's attachment, word for word as `OpenCode` sends it.
pub fn file_block(name: &str, text: &str) -> String {
    format!("Attached file: {name}\n\n{text}")
}

/// A folder's attachment: its entries, folders first with a trailing `/`.
pub fn directory_block(path: &str, entries: &[(String, bool)]) -> String {
    let mut listed: Vec<String> = entries
        .iter()
        .map(|(name, folder)| {
            if *folder {
                format!("{name}/")
            } else {
                name.clone()
            }
        })
        .collect();
    listed.sort_by(|a, b| b.ends_with('/').cmp(&a.ends_with('/')).then(a.cmp(b)));
    format!("Attached directory: {path}\n\n{}", listed.join("\n"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_agent_mention_hands_the_request_over() {
        assert_eq!(
            agent_block("docs"),
            "Use the above message and context to generate a prompt and call the subagent tool with agent: docs"
        );
    }

    use super::*;

    fn mention(path: &str, lines: Option<(usize, usize)>) -> Mention {
        Mention {
            path: path.into(),
            lines,
        }
    }

    #[test]
    fn mentions_are_words_that_start_with_an_at() {
        assert_eq!(
            mentions("Look at @src/lib.rs, and @README.md. Mail me@example.com about @src/lib.rs"),
            [mention("src/lib.rs", None), mention("README.md", None)]
        );
        assert_eq!(mentions("an @ alone or @@double"), []);
    }

    #[test]
    fn line_ranges_follow_a_hash_l() {
        assert_eq!(
            mentions("@a.rs#L10-20 @b.rs#L5 @c.rs#L7- @d.rs#L9-3"),
            [
                mention("a.rs", Some((10, 20))),
                mention("b.rs", Some((5, 5))),
                mention("c.rs", Some((7, usize::MAX))),
                mention("d.rs", None),
            ]
        );
        assert_eq!(slice_lines("a\nb\nc\nd", (2, 3)), "b\nc");
        assert_eq!(slice_lines("a\nb", (2, usize::MAX)), "b");
    }

    #[test]
    fn the_word_being_typed_drives_the_menu() {
        assert_eq!(typing_mention("look at @src/li"), Some("src/li"));
        assert_eq!(typing_mention("look at @src/lib.rs "), None);
        assert_eq!(typing_mention("mail me@x"), None);
        assert_eq!(typing_mention("@"), None);
        assert_eq!(
            complete_mention("look at @src/li", "src/lib.rs"),
            "look at @src/lib.rs "
        );
        assert_eq!(complete_mention("@ma", "src/main.rs"), "@src/main.rs ");
    }

    #[test]
    fn blocks_read_like_opencode() {
        assert_eq!(
            file_block("lib.rs", "fn a() {}"),
            "Attached file: lib.rs\n\nfn a() {}"
        );
        assert_eq!(
            directory_block(
                "/p/src",
                &[
                    ("main.rs".into(), false),
                    ("ui".into(), true),
                    ("a.rs".into(), false)
                ]
            ),
            "Attached directory: /p/src\n\nui/\na.rs\nmain.rs"
        );
    }

    #[test]
    fn a_request_attaches_a_bounded_number_of_mentions() {
        let many = (0..20).fold(String::new(), |mut many, n| {
            use std::fmt::Write as _;
            write!(many, "@f{n}.rs ").expect("writing to String cannot fail");
            many
        });
        assert_eq!(mentions(&many).len(), MAX_MENTIONS);
    }
}
