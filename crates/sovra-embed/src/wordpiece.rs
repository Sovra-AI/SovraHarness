//! BERT `WordPiece` tokenisation, matching Hugging Face `BertNormalizer` (clean text,
//! CJK spacing, accent stripping, lowercase) + `BertPreTokenizer` + `WordPiece` for
//! uncased vocabularies. Unknown words are dropped, as `Model2Vec` drops `[UNK]`.

use std::collections::HashMap;

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

const CONTINUATION: &str = "##";
const MAX_WORD_CHARS: usize = 100;

#[derive(Debug)]
pub(crate) struct WordPiece {
    ids: HashMap<&'static str, u32>,
}

impl WordPiece {
    /// Builds the lookup from a newline-separated vocabulary in id order.
    pub(crate) fn new(vocab: &'static str) -> Self {
        Self {
            ids: vocab.lines().zip(0_u32..).collect(),
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.ids.len()
    }

    /// Token ids for `text`, stopping after `max_tokens`.
    pub(crate) fn encode(&self, text: &str, max_tokens: usize) -> Vec<u32> {
        let normalised = normalise(text);
        let mut ids = Vec::new();
        let mut piece = String::new();
        let mut chars = Vec::new();
        let mut word_ids = Vec::new();
        for word in pre_tokenise(&normalised) {
            if ids.len() >= max_tokens {
                break;
            }
            self.push_word(word, &mut ids, &mut piece, &mut chars, &mut word_ids);
        }
        ids.truncate(max_tokens);
        ids
    }

    fn push_word(
        &self,
        word: &str,
        ids: &mut Vec<u32>,
        piece: &mut String,
        chars: &mut Vec<(usize, char)>,
        word_ids: &mut Vec<u32>,
    ) {
        chars.clear();
        chars.extend(word.char_indices());
        if chars.len() > MAX_WORD_CHARS {
            return;
        }
        word_ids.clear();
        let mut start = 0;
        while start < chars.len() {
            let byte_start = chars[start].0;
            let found = (start + 1..=chars.len()).rev().find_map(|end| {
                let byte_end = chars.get(end).map_or(word.len(), |(at, _)| *at);
                piece.clear();
                if start > 0 {
                    piece.push_str(CONTINUATION);
                }
                piece.push_str(&word[byte_start..byte_end]);
                self.ids.get(piece.as_str()).map(|id| (*id, end))
            });
            let Some((id, end)) = found else {
                return;
            };
            word_ids.push(id);
            start = end;
        }
        ids.extend_from_slice(word_ids);
    }
}

/// `BertNormalizer` with `clean_text`, `handle_chinese_chars`, accent stripping and
/// lowercasing.
fn normalise(text: &str) -> String {
    let mut cleaned = String::with_capacity(text.len());
    for c in text.chars() {
        if c == '\0' || c == '\u{fffd}' || (c.is_control() && !c.is_whitespace()) {
            continue;
        }
        if c.is_whitespace() {
            cleaned.push(' ');
        } else if is_cjk(c) {
            cleaned.push(' ');
            cleaned.push(c);
            cleaned.push(' ');
        } else {
            cleaned.push(c);
        }
    }
    cleaned
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// `BertPreTokenizer`: split on whitespace, isolate each punctuation character.
fn pre_tokenise(text: &str) -> impl Iterator<Item = &str> {
    text.split_whitespace().flat_map(|chunk| {
        let mut parts = Vec::new();
        let mut word_start = 0;
        for (at, c) in chunk.char_indices() {
            if is_punctuation(c) {
                if word_start < at {
                    parts.push(&chunk[word_start..at]);
                }
                parts.push(&chunk[at..at + c.len_utf8()]);
                word_start = at + c.len_utf8();
            }
        }
        if word_start < chunk.len() {
            parts.push(&chunk[word_start..]);
        }
        parts
    })
}

/// ASCII symbols count as punctuation (as in BERT); elsewhere, anything that is not
/// a letter, digit or mark approximates Unicode's `P*` categories.
fn is_punctuation(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_punctuation();
    }
    matches!(
        c,
        '\u{2000}'..='\u{206f}' | '\u{3000}'..='\u{303f}' | '\u{ff00}'..='\u{ff0f}'
            | '\u{00a1}' | '\u{00a7}' | '\u{00ab}' | '\u{00b6}' | '\u{00b7}' | '\u{00bb}'
            | '\u{00bf}'
    )
}

fn is_cjk(c: char) -> bool {
    matches!(
        c,
        '\u{4e00}'..='\u{9fff}'
            | '\u{3400}'..='\u{4dbf}'
            | '\u{20000}'..='\u{2a6df}'
            | '\u{2a700}'..='\u{2b73f}'
            | '\u{2b740}'..='\u{2b81f}'
            | '\u{2b820}'..='\u{2ceaf}'
            | '\u{f900}'..='\u{faff}'
            | '\u{2f800}'..='\u{2fa1f}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const VOCAB: &str = "[PAD]\n[UNK]\ni\nmoved\nto\nporto\n.\nun\n##believ\n##ably\ncafe\n-\n";

    #[test]
    fn splits_punctuation_and_continues_subwords() {
        let wordpiece = WordPiece::new(VOCAB);
        assert_eq!(wordpiece.len(), 12);
        assert_eq!(
            wordpiece.encode("I moved to Porto.", 64),
            vec![2, 3, 4, 5, 6]
        );
        assert_eq!(wordpiece.encode("unbelievably", 64), vec![7, 8, 9]);
    }

    #[test]
    fn strips_accents_drops_unknown_words_and_truncates() {
        let wordpiece = WordPiece::new(VOCAB);
        assert_eq!(wordpiece.encode("CAFÉ zebra-café", 64), vec![10, 11, 10]);
        assert_eq!(wordpiece.encode("i moved to porto", 2), vec![2, 3]);
        assert_eq!(wordpiece.encode("", 64), Vec::<u32>::new());
    }

    #[test]
    fn normalises_control_whitespace_and_cjk() {
        assert_eq!(normalise("A\tB\u{0}C\u{fffd}"), "a bc");
        assert_eq!(normalise("中文"), " 中  文 ");
        let parts: Vec<&str> = pre_tokenise("hi, there!— ok").collect();
        assert_eq!(parts, ["hi", ",", "there", "!", "—", "ok"]);
    }
}
