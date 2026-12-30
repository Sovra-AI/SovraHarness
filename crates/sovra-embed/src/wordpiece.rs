//! BERT `WordPiece` tokenisation, matching Hugging Face `BertNormalizer` (clean text,
//! CJK spacing, accent stripping, lowercase) + `BertPreTokenizer` + `WordPiece` for
//! uncased vocabularies. Unknown words are dropped, as `Model2Vec` drops `[UNK]`.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

const CONTINUATION: &str = "##";
const MAX_WORD_CHARS: usize = 100;

/// Lightweight FNV-1a hasher for the static, trusted vocabulary map. Avoids
/// `SipHash` overhead on every token lookup while remaining pure safe Rust.
#[derive(Clone, Copy, Debug, Default)]
struct FnvBuildHasher;

#[derive(Clone, Copy)]
struct FnvHasher(u64);

impl Default for FnvHasher {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl BuildHasher for FnvBuildHasher {
    type Hasher = FnvHasher;

    fn build_hasher(&self) -> Self::Hasher {
        FnvHasher::default()
    }
}

impl Hasher for FnvHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        let mut hash = self.0;
        for &byte in bytes {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        self.0 = hash;
    }
}

/// Reusable working buffers for [`WordPiece::encode_into`].
#[derive(Debug, Default)]
pub(crate) struct WordPieceScratch {
    cleaned: String,
    normalised: String,
    piece: String,
    chars: Vec<(usize, char)>,
    word_ids: Vec<u32>,
}

#[derive(Debug)]
pub(crate) struct WordPiece {
    ids: HashMap<&'static str, u32, FnvBuildHasher>,
}

impl WordPiece {
    /// Builds the lookup from a newline-separated vocabulary in id order.
    pub(crate) fn new(vocab: &'static str) -> Self {
        let approx = vocab
            .bytes()
            .fold(1_usize, |n, b| n + usize::from(b == b'\n'));
        let mut ids = HashMap::with_capacity_and_hasher(approx, FnvBuildHasher);
        for (id, line) in (0_u32..).zip(vocab.lines()) {
            ids.insert(line, id);
        }
        Self { ids }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.ids.len()
    }

    /// Token ids for `text`, stopping after `max_tokens`.
    #[cfg(test)]
    pub(crate) fn encode(&self, text: &str, max_tokens: usize) -> Vec<u32> {
        let mut ids = Vec::new();
        let mut scratch = WordPieceScratch::default();
        self.encode_into(text, max_tokens, &mut ids, &mut scratch);
        ids
    }

    /// Token ids for `text`, written into `ids` using reusable `scratch` buffers,
    /// stopping after `max_tokens`.
    pub(crate) fn encode_into(
        &self,
        text: &str,
        max_tokens: usize,
        ids: &mut Vec<u32>,
        scratch: &mut WordPieceScratch,
    ) {
        ids.clear();
        if max_tokens == 0 || text.is_empty() {
            return;
        }
        normalise_into(text, &mut scratch.cleaned, &mut scratch.normalised);
        for_each_pretoken(&scratch.normalised, |word| {
            if ids.len() >= max_tokens {
                return false;
            }
            self.push_word(
                word,
                ids,
                &mut scratch.piece,
                &mut scratch.chars,
                &mut scratch.word_ids,
            );
            true
        });
        ids.truncate(max_tokens);
    }

    fn push_word(
        &self,
        word: &str,
        ids: &mut Vec<u32>,
        piece: &mut String,
        chars: &mut Vec<(usize, char)>,
        word_ids: &mut Vec<u32>,
    ) {
        if word.len() <= MAX_WORD_CHARS {
            if let Some(&id) = self.ids.get(word) {
                ids.push(id);
                return;
            }
            chars.clear();
            chars.extend(word.char_indices());
        } else {
            chars.clear();
            chars.extend(word.char_indices());
            if chars.len() > MAX_WORD_CHARS {
                return;
            }
            if let Some(&id) = self.ids.get(word) {
                ids.push(id);
                return;
            }
        }
        word_ids.clear();
        let mut start = 0;
        while start < chars.len() {
            let byte_start = chars[start].0;
            // Full word was already checked above, so skip `end == chars.len()` at start == 0.
            let max_end = if start == 0 {
                chars.len().saturating_sub(1)
            } else {
                chars.len()
            };
            if start > 0 {
                piece.clear();
                piece.push_str(CONTINUATION);
            }
            let found = (start + 1..=max_end).rev().find_map(|end| {
                let byte_end = chars.get(end).map_or(word.len(), |(at, _)| *at);
                let candidate = if start > 0 {
                    piece.truncate(CONTINUATION.len());
                    piece.push_str(&word[byte_start..byte_end]);
                    piece.as_str()
                } else {
                    &word[byte_start..byte_end]
                };
                self.ids.get(candidate).map(|id| (*id, end))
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
#[cfg(test)]
fn normalise(text: &str) -> String {
    let mut cleaned = String::new();
    let mut out = String::new();
    normalise_into(text, &mut cleaned, &mut out);
    out
}

fn normalise_into(text: &str, cleaned: &mut String, out: &mut String) {
    out.clear();
    let bytes = text.as_bytes();
    if bytes
        .iter()
        .all(|&b| matches!(b, b' '..=b'~' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c))
    {
        out.reserve(bytes.len());
        for &b in bytes {
            let mapped = if matches!(b, b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
                b' '
            } else {
                b.to_ascii_lowercase()
            };
            out.push(char::from(mapped));
        }
        return;
    }
    cleaned.clear();
    cleaned.reserve(text.len());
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
    out.extend(
        cleaned
            .nfd()
            .filter(|c| !is_combining_mark(*c))
            .flat_map(char::to_lowercase),
    );
}

/// `BertPreTokenizer`: split on whitespace, isolate each punctuation character.
/// Calls `visit` for each token and stops early when `visit` returns `false`.
fn for_each_pretoken<'a>(text: &'a str, mut visit: impl FnMut(&'a str) -> bool) {
    for chunk in text.split_whitespace() {
        let mut word_start = 0;
        for (at, c) in chunk.char_indices() {
            if is_punctuation(c) {
                if word_start < at && !visit(&chunk[word_start..at]) {
                    return;
                }
                if !visit(&chunk[at..at + c.len_utf8()]) {
                    return;
                }
                word_start = at + c.len_utf8();
            }
        }
        if word_start < chunk.len() && !visit(&chunk[word_start..]) {
            return;
        }
    }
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
        let mut parts = Vec::new();
        for_each_pretoken("hi, there!— ok", |part| {
            parts.push(part);
            true
        });
        assert_eq!(parts, ["hi", ",", "there", "!", "—", "ok"]);
    }
}
