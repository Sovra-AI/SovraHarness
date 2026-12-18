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
            let (find, replace) = (unescaped(&edit.find), unescaped(&edit.replace));
            if find.is_empty() {
                // Nothing to find means "add at the end", which is how models use it.
                text.push('\n');
                text.push_str(&replace);
                continue;
            }
            match text.matches(find.as_str()).count() {
                1 => *text = text.replacen(find.as_str(), &replace, 1),
                0 => {
                    return Err(format!(
                        "The {name} does not contain this text, so nothing was changed: {}. Call read_screen and copy it exactly.",
                        short(&find)
                    ));
                }
                many => {
                    return Err(format!(
                        "The {name} contains this text {many} times, so nothing was changed: {}. Include more of the lines around it.",
                        short(&find)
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

/// Undoes a second layer of escaping. Small models sometimes write `\"` for every
/// quote, which breaks the whole screen. When not one plain quote is left, no text in
/// it can have been opened by one, so dropping the backslashes cannot change working
/// code. Line breaks are restored only when none came through.
pub(super) fn unescaped(text: &str) -> String {
    let plain_quote = text
        .match_indices('"')
        .any(|(at, _)| !text[..at].ends_with('\\'));
    if plain_quote || !text.contains("\\\"") {
        return text.to_owned();
    }
    let text = text.replace("\\\"", "\"");
    if text.contains('\n') {
        text
    } else {
        text.replace("\\n", "\n").replace("\\t", "\t")
    }
}

/// Where `name(` is called as a browser function: not `my_name(`, `thing.name(` or a
/// function the screen wrote itself.
fn calls(script: &str, name: &str) -> bool {
    let call = format!("{name}(");
    !script.contains(&format!("function {call}"))
        && !script.contains(&format!("const {name} "))
        && script.match_indices(&call).any(|(at, _)| {
            let before = script[..at].trim_end_matches("window.");
            !before.ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.'))
        })
}

/// Mistakes that would leave a button doing nothing, with no error to show for it.
pub(super) fn silent_failure(script: &str, sources: &[super::ScreenSource]) -> Option<String> {
    if calls(script, "confirm") {
        return Some("`confirm()` never opens in a screen, so the code behind it would not run. Remove it: Sovra itself asks the person before anything is changed in a service. For the person's own entries, use a second button press.".into());
    }
    if calls(script, "prompt") {
        return Some(
            "`prompt()` never opens in a screen. Put an input on the screen instead.".into(),
        );
    }
    if let Some(problem) = invented_helper(script) {
        return Some(problem);
    }
    let names = || {
        let known: Vec<_> = sources.iter().map(|source| source.name.as_str()).collect();
        if known.is_empty() {
            "It has none: add it to `data`.".to_owned()
        } else {
            format!("It has: {}.", known.join(", "))
        }
    };
    script.split("sovra.data(").skip(1).find_map(|rest| {
        let rest = rest.trim_start();
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let name = rest[1..].split(quote).next()?;
        (!sources.iter().any(|source| source.name == name)).then(|| {
            format!(
                "The script asks for sovra.data({quote}{name}{quote}), but the screen has no data with that name. {}",
                names()
            )
        })
    })
}

/// What the kit really has. A model that calls `ui.input` or `sovra.confirm` gets a
/// button that fails when pressed, so the name is sent back while the screen is made.
const UI_PIECES: &[&str] = &[
    "h",
    "show",
    "load",
    "entries",
    "refresh",
    "start",
    "icon",
    "header",
    "section",
    "hero",
    "list",
    "timeline",
    "progress",
    "field",
    "search",
    "tabs",
    "toast",
    "chart",
    "when",
    "rows",
    "table",
    "stat",
    "card",
    "badge",
    "empty",
    "button",
    "bars",
    "line",
    "board",
    "date",
    "number",
    "money",
    "daysUntil",
    "title",
];
const SOVRA_CALLS: &[&str] = &["data", "recall", "remember", "ask", "openLink", "version"];

fn invented_helper(script: &str) -> Option<String> {
    [("ui", UI_PIECES), ("sovra", SOVRA_CALLS)]
        .iter()
        .find_map(|(object, known)| {
            let prefix = format!("{object}.");
            script.match_indices(&prefix).find_map(|(at, _)| {
                // `myui.x` or `data.sovra.x` are the screen's own names.
                let before = script[..at].chars().next_back();
                if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '$' || c == '.') {
                    return None;
                }
                let name: String = script[at + prefix.len()..]
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
                    .collect();
                (!name.is_empty() && !known.contains(&name.as_str())).then(|| {
                    format!(
                        "`{object}.{name}` does not exist, so whatever uses it would fail. Use only: {}.",
                        known.iter().map(|known| format!("{object}.{known}")).collect::<Vec<_>>().join(", ")
                    )
                })
            })
        })
}

/// A sealed page may not reload itself, so the call models reach for after a change
/// would do nothing and leave old records on show. `ui.refresh` does what they meant.
pub(super) fn without_reload(script: &str) -> String {
    [
        "window.location.reload(",
        "document.location.reload(",
        "self.location.reload(",
        "location.reload(",
    ]
    .iter()
    .fold(script.to_owned(), |text, call| {
        text.replace(call, "ui.refresh(")
    })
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
    // A quote left over from how the model wrapped its text would show on the page.
    let body = body.trim();
    let body = body
        .strip_suffix(['"', '\'', '`'])
        .filter(|rest| rest.trim_end().ends_with('>'))
        .unwrap_or(body);
    (body.trim().to_owned(), styles, scripts)
}

/// Addresses in `<script src>`, `<link rel="stylesheet">` and `@import`, in order.
pub(super) fn linked(html: &str, css: &str) -> Vec<String> {
    let lower = html.to_ascii_lowercase();
    let mut found: Vec<(usize, String)> = Vec::new();
    for (tag, name) in [("<script", "src"), ("<link", "href")] {
        for (at, _) in lower.match_indices(tag) {
            let end = lower[at..].find('>').map_or(html.len(), |end| at + end);
            let (text, small) = (&html[at..end], &lower[at..end]);
            if tag == "<link" && !small.contains("stylesheet") {
                continue;
            }
            let Some(value) = small.find(&format!("{name}=")).map(|s| s + name.len() + 1) else {
                continue;
            };
            let value = text[value..].trim_start_matches(['"', '\'']);
            let value = value
                .split(|c: char| c == '"' || c == '\'' || c.is_whitespace())
                .next()
                .unwrap_or_default();
            found.push((at, value.to_owned()));
        }
    }
    found.sort_by_key(|(at, _)| *at);
    let imports = [html, css].into_iter().flat_map(|text| {
        text.split("@import").skip(1).filter_map(|rest| {
            let rule = rest.split([';', '\n']).next()?;
            let start = rule.find("https://")?;
            rule[start..]
                .split(['"', '\'', ')'])
                .next()
                .map(str::to_owned)
        })
    });
    let mut addresses: Vec<String> = Vec::new();
    for address in found.into_iter().map(|(_, address)| address).chain(imports) {
        if address.starts_with("https://") && !addresses.contains(&address) {
            addresses.push(address);
        }
    }
    addresses
}

/// `<link>` tags and `@import` rules for what [`linked`] already collected.
pub(super) fn without_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (lower, mut at) = (text.to_ascii_lowercase(), 0);
    while let Some((start, close)) = ["<link", "@import"]
        .iter()
        .zip(['>', ';'])
        .filter_map(|(open, close)| lower[at..].find(open).map(|found| (found + at, close)))
        .min()
    {
        out.push_str(&text[at..start]);
        // An import's address may hold a semicolon inside its quotes.
        let from = lower[start..]
            .find("')")
            .or_else(|| lower[start..].find("\")"))
            .filter(|_| close == ';')
            .map_or(start, |quoted| start + quoted);
        at = lower[from..]
            .find(close)
            .map_or(text.len(), |end| from + end + 1);
    }
    out.push_str(&text[at..]);
    out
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

#[cfg(test)]
mod kit_names {
    #[test]
    fn the_list_of_pieces_matches_what_the_kit_exports() {
        let kit = include_str!("kit/kit.js");
        let exported = kit
            .split("return Object.freeze({")
            .nth(1)
            .and_then(|rest| rest.split("})").next())
            .expect("the kit ends with its exports");
        let mut names: Vec<&str> = exported.split(',').map(str::trim).collect();
        let mut known = super::UI_PIECES.to_vec();
        names.sort_unstable();
        known.sort_unstable();
        assert_eq!(names, known);
    }
}
