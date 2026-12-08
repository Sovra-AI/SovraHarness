//! Turning outside text (emails, documents) into something safe and short for a model.

/// Cuts `text` to at most `max_chars` characters on a word boundary, saying so.
pub fn clip_text(text: &str, max_chars: usize) -> String {
    let text = text.trim();
    // One pass: where the allowance ends, and the last gap between words before it.
    // Both are counted in characters; a byte position is up to four times larger for
    // writing such as Chinese, and would let an early line break pass as a late one.
    let mut last_gap = None;
    let mut end = None;
    for (count, (byte, c)) in text.char_indices().enumerate() {
        if count == max_chars {
            end = Some(byte);
            break;
        }
        if c.is_whitespace() {
            last_gap = Some((count, byte));
        }
    }
    let Some(end) = end else {
        return text.to_owned();
    };
    let cut = last_gap
        .filter(|(count, _)| *count > max_chars / 2)
        .map_or(&text[..end], |(_, byte)| &text[..byte]);
    format!("{} … [cut short]", cut.trim_end())
}

/// Readable text from an HTML email: tags dropped, blocks become line breaks,
/// scripts and styles removed, common entities decoded, blank runs collapsed.
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        out.push_str(&decode_entities(&rest[..start]));
        let after = &rest[start + 1..];
        let starts_tag = after
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '/' || c == '!');
        let end = after.find('>').filter(|_| starts_tag);
        let Some(end) = end else {
            // A lone "<" (as in "a < b") is text, not the start of a tag.
            out.push('<');
            rest = after;
            continue;
        };
        let tag = after[..end].trim().to_ascii_lowercase();
        let name: String = tag
            .trim_start_matches('/')
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect();
        rest = &after[end + 1..];
        if !tag.starts_with('/') && matches!(name.as_str(), "script" | "style" | "head") {
            rest = find_closing_tag(rest, &name)
                .and_then(|at| rest[at..].find('>').map(|gt| &rest[at + gt + 1..]))
                .unwrap_or("");
            continue;
        }
        if matches!(
            name.as_str(),
            "br" | "p" | "div" | "tr" | "li" | "h1" | "h2" | "h3" | "h4" | "table" | "blockquote"
        ) {
            out.push('\n');
        }
    }
    out.push_str(&decode_entities(rest));
    collapse_blank_lines(&out)
}

/// Where `</name` starts in `text`, whatever its letter case. Looks at the
/// bytes in place: lowercasing a copy of the rest of the email for every
/// style or script block copied a long newsletter many times over.
fn find_closing_tag(text: &str, name: &str) -> Option<usize> {
    let (bytes, name) = (text.as_bytes(), name.as_bytes());
    let mut from = 0;
    while let Some(found) = text.get(from..)?.find("</") {
        let at = from + found;
        let rest = &bytes[at + 2..];
        if rest.len() >= name.len() && rest[..name.len()].eq_ignore_ascii_case(name) {
            return Some(at);
        }
        from = at + 2;
    }
    None
}

/// Named character codes mail programs write, sorted by name for the lookup. An empty
/// replacement is an invisible joiner or soft hyphen, which only splits words.
const ENTITIES: &[(&str, &str)] = &[
    ("amp", "&"),
    ("apos", "'"),
    ("bull", "•"),
    ("cent", "¢"),
    ("copy", "©"),
    ("deg", "°"),
    ("emsp", " "),
    ("ensp", " "),
    ("euro", "€"),
    ("gt", ">"),
    ("hellip", "…"),
    ("laquo", "«"),
    ("ldquo", "“"),
    ("lrm", ""),
    ("lsquo", "‘"),
    ("lt", "<"),
    ("mdash", "—"),
    ("middot", "·"),
    ("nbsp", " "),
    ("ndash", "–"),
    ("pound", "£"),
    ("quot", "\""),
    ("raquo", "»"),
    ("rdquo", "”"),
    ("reg", "®"),
    ("rlm", ""),
    ("rsquo", "’"),
    ("sect", "§"),
    ("shy", ""),
    ("thinsp", " "),
    ("times", "×"),
    ("trade", "™"),
    ("yen", "¥"),
    ("zwj", ""),
    ("zwnj", ""),
];

/// The longest code worth looking for between `&` and `;` ("&thinsp;", "&#x10FFFF;").
const MAX_ENTITY_CHARS: usize = 10;

/// Decodes HTML character codes in one pass: the common named ones and every numeric
/// one (`&#8217;`, `&#x2019;`). Each code is decoded once, so `&amp;lt;` becomes the
/// text `&lt;`. Anything unknown or impossible is kept as written.
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let code = after
            .char_indices()
            .take(MAX_ENTITY_CHARS + 1)
            .find(|(_, c)| *c == ';')
            .map(|(end, _)| &after[..end]);
        if let Some((code, decoded)) = code.and_then(|code| decoded(code).map(|text| (code, text)))
        {
            decoded.push_to(&mut out);
            rest = &after[code.len() + 1..];
        } else {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// What one character code stands for.
enum Decoded {
    Text(&'static str),
    Char(char),
}

impl Decoded {
    fn push_to(&self, out: &mut String) {
        match self {
            Self::Text(text) => out.push_str(text),
            Self::Char(c) => out.push(*c),
        }
    }
}

/// The meaning of the text between `&` and `;`, when it is a code this module knows.
fn decoded(code: &str) -> Option<Decoded> {
    let Some(number) = code.strip_prefix('#') else {
        return ENTITIES
            .binary_search_by(|(name, _)| name.cmp(&code))
            .ok()
            .map(|at| Decoded::Text(ENTITIES[at].1));
    };
    let value = match number.strip_prefix(['x', 'X']) {
        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
        None => number.parse::<u32>().ok()?,
    };
    match value {
        // A non-breaking space reads as a space.
        0xA0 => Some(Decoded::Text(" ")),
        // Soft hyphen, zero-width space and joiners, byte-order mark: invisible.
        0xAD | 0x200B..=0x200D | 0xFEFF => Some(Decoded::Text("")),
        _ => char::from_u32(value)
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
            .map(Decoded::Char),
    }
}

fn collapse_blank_lines(text: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() && lines.last().is_none_or(String::is_empty) {
            continue;
        }
        lines.push(line);
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pins 4.17: the closing tag is found in any letter case, past other
    /// closing tags and non-English text, and an unclosed block hides the rest.
    #[test]
    fn style_and_script_blocks_are_dropped_whatever_the_case_of_the_closing_tag() {
        assert_eq!(
            html_to_text("Héllo<STYLE>p{}</b></sTyLe >wörld<script>x</SCRIPT>!"),
            "Héllowörld!"
        );
        assert_eq!(html_to_text("a<style>é</styl>b"), "a");
        assert_eq!(find_closing_tag("é</P></Style>", "style"), Some(6));
        assert_eq!(find_closing_tag("</sty", "style"), None);
        let newsletter = "<style>a{}</STYLE>word ".repeat(2_000);
        assert_eq!(html_to_text(&newsletter).matches("word").count(), 2_000);
    }

    #[test]
    fn entity_names_are_sorted_for_the_lookup() {
        assert!(ENTITIES.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert!(
            ENTITIES
                .iter()
                .all(|(name, _)| name.chars().count() <= MAX_ENTITY_CHARS)
        );
    }

    #[test]
    fn numbered_and_named_character_codes_become_the_characters() {
        assert_eq!(
            html_to_text("We&#8217;ll meet at 5&nbsp;pm &ndash; don&rsquo;t be late"),
            "We’ll meet at 5 pm – don’t be late"
        );
        assert_eq!(
            html_to_text("&#x2019;&#X201C;hi&#x201d; &euro;5 &pound;3 &#160;&copy;"),
            "’“hi” €5 £3 ©"
        );
        // Invisible joiners only split words for a search.
        assert_eq!(
            html_to_text("to&zwnj;get&#8203;her&#8204;&#8205;"),
            "together"
        );
        assert_eq!(
            html_to_text("&lt;b&gt; &quot;a&quot; &#39;b&apos; &amp;"),
            "<b> \"a\" 'b' &"
        );
    }

    #[test]
    fn a_code_is_decoded_once_and_unknown_ones_are_kept() {
        assert_eq!(html_to_text("&amp;lt;"), "&lt;");
        assert_eq!(html_to_text("&amp;#8217;"), "&#8217;");
        for kept in [
            "&#0;",
            "&#xD800;",
            "&#x110000;",
            "&#;",
            "&#x;",
            "&unknown;",
            "Fish & chips; peas",
            "a && b",
            "&",
            "&#99999999999;",
            "&#7;",
        ] {
            assert_eq!(html_to_text(kept), kept, "{kept}");
        }
    }

    #[test]
    fn clipping_counts_characters_not_bytes() {
        // An early line break in writing that takes three bytes a character must not
        // pass for a break in the second half of the allowance.
        let text = format!("{}\n{}", "汉".repeat(700), "字".repeat(5_000));
        let clipped = clip_text(&text, 4_000);
        assert!(clipped.ends_with(" … [cut short]"));
        assert!(
            clipped.chars().count() >= 3_900,
            "{}",
            clipped.chars().count()
        );
        assert!(clipped.chars().count() <= 4_000 + " … [cut short]".chars().count());
    }

    #[test]
    fn clipping_breaks_on_a_late_word_gap_and_leaves_short_text_alone() {
        assert_eq!(clip_text("  short text  ", 20), "short text");
        assert_eq!(clip_text("exactly ten", 11), "exactly ten");
        assert_eq!(
            clip_text("one two three four five", 14),
            "one two three … [cut short]"
        );
        // A gap in the first half is ignored: the cut is at the allowance.
        assert_eq!(
            clip_text("a bcdefghijklmnop", 10),
            "a bcdefghi … [cut short]"
        );
        assert_eq!(clip_text("abc", 0), " … [cut short]");
    }
}
