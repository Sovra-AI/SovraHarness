//! Turning the person's text into short lessons a chat model can learn from.
//!
//! The text is cut into passages at paragraph and sentence breaks. Each passage
//! becomes one exchange: a question made from the passage's opening words, and
//! the passage itself as the answer. The model learns only from the answers
//! (the questions are there to keep its chat habits), so it picks up what the
//! text says and how it says it while still replying as a chat model.
//!
//! Every tenth passage is kept back and never learned from. Sovra measures the
//! model on those before and after teaching, which is the honest "did it learn"
//! number: it shows whether the model learned the text's ways, not whether it
//! memorised it.

use serde::{Deserialize, Serialize};

/// Aim for passages about this long, in bytes: a few sentences, well inside
/// the model's reading window once it is turned into pieces of text.
pub const PASSAGE_BYTES: usize = 640;
/// Passages shorter than this are joined to the next one.
const MIN_PASSAGE_BYTES: usize = 120;
/// Words of a passage's opening used in its question.
const LEAD_WORDS: usize = 8;
/// One passage in this many is kept back for checking.
pub const CHECK_EVERY: usize = 10;
/// Most passages kept back, so checking stays quick on a long text.
pub const MAX_CHECK_LESSONS: usize = 24;

/// One exchange to learn from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lesson {
    pub question: String,
    pub answer: String,
}

/// The lessons of one run: the ones learned from, and the ones kept back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lessons {
    pub learn: Vec<Lesson>,
    pub check: Vec<Lesson>,
}

/// Cuts `text` into passages of about [`PASSAGE_BYTES`], breaking between
/// paragraphs first, then between sentences, then between words. Never inside a
/// character.
pub fn passages(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    let flush = |current: &mut String, out: &mut Vec<String>| {
        let passage = current.trim();
        if !passage.is_empty() {
            match out.last_mut() {
                Some(last) if last.len() < MIN_PASSAGE_BYTES => {
                    last.push_str("\n\n");
                    last.push_str(passage);
                }
                _ => out.push(passage.to_owned()),
            }
        }
        current.clear();
    };
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    for paragraph in text.split("\n\n") {
        let paragraph = paragraph.trim();
        if paragraph.is_empty() {
            continue;
        }
        if !current.is_empty() && current.len() + paragraph.len() > PASSAGE_BYTES {
            flush(&mut current, &mut out);
        }
        if paragraph.len() <= PASSAGE_BYTES {
            if !current.is_empty() {
                current.push_str("\n\n");
            }
            current.push_str(paragraph);
            continue;
        }
        for piece in sentences(paragraph) {
            if !current.is_empty() && current.len() + piece.len() + 1 > PASSAGE_BYTES {
                flush(&mut current, &mut out);
            }
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(piece);
        }
    }
    flush(&mut current, &mut out);
    // A short passage at the very end has nothing after it to join.
    if out.len() > 1
        && out
            .last()
            .is_some_and(|last| last.len() < MIN_PASSAGE_BYTES)
        && let Some(last) = out.pop()
        && let Some(before) = out.last_mut()
    {
        before.push_str("\n\n");
        before.push_str(&last);
    }
    out
}

/// Splits a long paragraph into sentences, and a sentence longer than a passage
/// into runs of words. Pieces keep their own punctuation.
fn sentences(paragraph: &str) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut start = 0;
    let bytes = paragraph.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        let ends = matches!(byte, b'.' | b'!' | b'?')
            && bytes.get(index + 1).is_none_or(u8::is_ascii_whitespace);
        if ends {
            pieces.push(paragraph[start..=index].trim());
            start = index + 1;
        }
    }
    if start < paragraph.len() {
        pieces.push(paragraph[start..].trim());
    }
    pieces
        .into_iter()
        .filter(|piece| !piece.is_empty())
        .flat_map(words_within)
        .collect()
}

/// A piece no longer than a passage, cut between words (or, for a run with no
/// spaces, between characters).
fn words_within(piece: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = piece;
    while rest.len() > PASSAGE_BYTES {
        let mut cut = PASSAGE_BYTES;
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        let at = rest[..cut].rfind(char::is_whitespace).unwrap_or(cut);
        let at = if at == 0 { cut } else { at };
        out.push(rest[..at].trim());
        rest = rest[at..].trim_start();
    }
    if !rest.is_empty() {
        out.push(rest);
    }
    out
}

/// The opening words of a passage, for its question.
fn lead(passage: &str) -> String {
    let words: Vec<&str> = passage.split_whitespace().take(LEAD_WORDS).collect();
    let lead = words.join(" ");
    let lead = lead.trim_end_matches(|c: char| c.is_ascii_punctuation());
    if passage.split_whitespace().count() > LEAD_WORDS {
        format!("{lead}…")
    } else {
        lead.to_owned()
    }
}

/// The question for passage number `index`. Three phrasings take turns, so the
/// model does not learn that only one way of asking gets an answer.
fn question(index: usize, passage: &str) -> String {
    let lead = lead(passage);
    match index % 3 {
        0 => format!("Tell me about: {lead}"),
        1 => format!("What do my notes say about \"{lead}\"?"),
        _ => format!("Write the part that begins: {lead}"),
    }
}

/// The lessons for `text`. The same text always gives the same lessons.
pub fn lessons(text: &str) -> Lessons {
    let passages = passages(text);
    let keep_back = passages.len() >= 2;
    let mut lessons = Lessons::default();
    for (index, passage) in passages.iter().enumerate() {
        let lesson = Lesson {
            question: question(index, passage),
            answer: passage.clone(),
        };
        // The 10th, 20th, … passage, and with fewer than ten the last one.
        let checked = keep_back
            && lessons.check.len() < MAX_CHECK_LESSONS
            && ((index + 1) % CHECK_EVERY == 0
                || (passages.len() < CHECK_EVERY && index + 1 == passages.len()));
        if checked {
            lessons.check.push(lesson);
        } else {
            lessons.learn.push(lesson);
        }
    }
    lessons
}

/// The order lessons are read in during pass `pass` over them: every lesson once,
/// shuffled by a fixed rule, so a resumed run reads exactly what it would have.
pub fn lesson_order(count: usize, pass: u32, seed: u64) -> Vec<usize> {
    let mut order: Vec<usize> = (0..count).collect();
    let mut state = seed ^ (u64::from(pass).wrapping_mul(0xA076_1D64_78BD_642F));
    // Fisher–Yates with SplitMix64.
    for index in (1..count).rev() {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        let pick = usize::try_from(z % (index as u64 + 1)).unwrap_or(0);
        order.swap(index, pick);
    }
    order
}
