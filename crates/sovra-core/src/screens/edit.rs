//! Small text edits to a screen, and tidying of a whole HTML document into the
//! three parts a screen has.

use serde::Deserialize;

use super::ScreenSpec;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScreenPart {
    Html,
    Css,
    Script,
}

/// Replace one exact piece of text.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ScreenEdit {
    pub part: ScreenPart,
    pub find: String,
    pub replace: String,
}

impl ScreenSpec {
    /// Applies all edits or none. Messages are for the AI that sent them.
    pub fn edited(&self, edits: &[ScreenEdit]) -> Result<Self, String> {
        let mut next = self.clone();
        for edit in edits {
            let (name, text) = match edit.part {
                ScreenPart::Html => ("html", &mut next.html),
                ScreenPart::Css => ("css", &mut next.css),
                ScreenPart::Script => ("script", &mut next.script),
            };
            if edit.find.is_empty() {
                // Nothing to find means "add at the end", which is how models use it.
                text.push('\n');
                text.push_str(&edit.replace);
                continue;
            }
            match text.matches(edit.find.as_str()).count() {
                1 => *text = text.replacen(edit.find.as_str(), &edit.replace, 1),
                0 => {
                    return Err(format!(
                        "The {name} does not contain this text, so nothing was changed: {}. Call read_screen and copy it exactly.",
                        short(&edit.find)
                    ));
                }
                many => {
                    return Err(format!(
                        "The {name} contains this text {many} times, so nothing was changed: {}. Include more of the lines around it.",
                        short(&edit.find)
                    ));
                }
            }
        }
        Ok(next)
    }
}

fn short(text: &str) -> String {
    let start: String = text.chars().take(80).collect();
    format!("`{start}`")
}

/// Separates `<style>` and `<script>` blocks from the markup, and drops the
/// document wrapper the host adds itself. A script from another address is dropped:
/// it could never load.
pub(super) fn split_document(html: &str) -> (String, Vec<String>, Vec<String>) {
    let (html, styles) = take_blocks(html, "style");
    let (html, scripts) = take_blocks(&html, "script");
    let lower = html.to_ascii_lowercase();
    let body = match lower.find("<body") {
        Some(open) => {
            let start = lower[open..]
                .find('>')
                .map_or(html.len(), |end| open + end + 1);
            let end = lower.rfind("</body").unwrap_or(html.len());
            html.get(start..end.max(start)).unwrap_or_default()
        }
        None => &html,
    };
    (body.trim().to_owned(), styles, scripts)
}

fn take_blocks(html: &str, tag: &str) -> (String, Vec<String>) {
    let lower = html.to_ascii_lowercase();
    let (open_tag, close_tag) = (format!("<{tag}"), format!("</{tag}"));
    let (mut rest, mut blocks, mut at) = (String::new(), Vec::new(), 0);
    while let Some(open) = lower[at..].find(&open_tag).map(|found| found + at) {
        // `<styled-thing>` is not `<style>`.
        let after = lower.as_bytes().get(open + open_tag.len());
        if after.is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'-') {
            rest.push_str(&html[at..open + open_tag.len()]);
            at = open + open_tag.len();
            continue;
        }
        let Some(start) = lower[open..].find('>').map(|end| open + end + 1) else {
            break;
        };
        let end = lower[start..]
            .find(&close_tag)
            .map_or(html.len(), |found| start + found);
        let text = html[start..end].trim();
        if !text.is_empty() {
            blocks.push(text.to_owned());
        }
        rest.push_str(&html[at..open]);
        at = lower[end..]
            .find('>')
            .map_or(html.len(), |close| end + close + 1);
    }
    rest.push_str(&html[at..]);
    (rest, blocks)
}

/// The first `onclick=`-style attribute inside a tag, if any.
pub(super) fn inline_handler(html: &str) -> Option<String> {
    let mut in_tag = false;
    let mut quote = None;
    let bytes = html.as_bytes();
    for (index, &byte) in bytes.iter().enumerate() {
        match (in_tag, quote) {
            (false, _) => {
                in_tag = byte == b'<' && bytes.get(index + 1).is_some_and(u8::is_ascii_alphabetic);
            }
            (true, Some(open)) => {
                if byte == open {
                    quote = None;
                }
            }
            (true, None) => match byte {
                b'>' => in_tag = false,
                b'"' | b'\'' => quote = Some(byte),
                _ if byte.is_ascii_whitespace() => {
                    let name: String = html[index + 1..]
                        .chars()
                        .take_while(char::is_ascii_alphabetic)
                        .collect();
                    let next = html[index + 1 + name.len()..].trim_start();
                    if name.len() > 2
                        && name.to_ascii_lowercase().starts_with("on")
                        && next.starts_with('=')
                    {
                        return Some(name);
                    }
                }
                _ => {}
            },
        }
    }
    None
}
