//! Splits a streamed Markdown reply into segments that render as separate,
//! virtualized list rows. A reply rendered as one row is laid out in full on every
//! streamed update, so frame cost grew with its length; per-segment rows keep the
//! cost proportional to what is on screen, and only the last segment changes.
//!
//! Splits happen only where Markdown is self-contained: at a non-indented line that
//! follows a blank line, outside fenced code. Scanning is incremental — each call
//! looks only at new bytes. A split is decided as soon as the byte that starts the
//! new segment arrives, so it never lands inside text that is already on screen.
//!
//! A single paragraph can be very long (a wall of prose with no blank lines). Such a
//! plain paragraph is also split softly between sentences once it passes
//! [`SOFT_SPLIT_BYTES`], never inside inline code or emphasis; the continuation is
//! drawn without a paragraph gap.

/// Segments grow to at least this many bytes before the next safe split.
pub(crate) const SEGMENT_BYTES: usize = 1536;

/// A plain paragraph longer than this is split between sentences.
pub(crate) const SOFT_SPLIT_BYTES: usize = 3072;

/// The openings of the hidden reference tokens (`sovra_core::memory::citations`).
const CITATION_PREFIXES: [&str; 2] = ["[memory:", "[source:"];

/// Cuts a trailing, still-arriving start of a `[memory:…]` / `[source:…]` token
/// (`[`, `[mem`, `[source`) off text that is still streaming.
///
/// The transcript feeds Markdown by appending, so text on screen must only grow.
/// Core hides a token once its whole opening has arrived; before that the opening
/// would be shown and then vanish from the middle of the reply. Holding it back
/// keeps the visible text append-only: if it turns out to be ordinary words it is
/// released by a later, longer text.
pub(crate) fn hold_back_partial_citation(text: &str) -> &str {
    let bytes = text.as_bytes();
    let longest = CITATION_PREFIXES[0].len() - 1;
    for held in (1..=longest.min(bytes.len())).rev() {
        let tail = &bytes[bytes.len() - held..];
        if CITATION_PREFIXES
            .iter()
            .any(|prefix| prefix.as_bytes().starts_with(tail))
        {
            // `tail` is ASCII, so the cut is on a character boundary.
            return &text[..text.len() - held];
        }
    }
    text
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts about the line being read; an enum would be artificial"
)]
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Segmenter {
    /// Byte offsets where segments after the first begin.
    boundaries: Vec<usize>,
    /// For each boundary: whether it splits a paragraph between sentences.
    soft: Vec<bool>,
    /// Inline markers on the current line when it is plain prose (eligible for
    /// sentence splits); `None` for headings, lists, quotes, tables and code.
    plain: Option<Markers>,
    /// The markers at the end of the previous line, when that line was plain
    /// prose of the paragraph still open: emphasis or a link can run on over
    /// a line break. `None` when the next line starts a paragraph afresh or
    /// follows a line that was not scanned (a list item, a quote, a table).
    carried: Option<Markers>,
    /// The previous line ended its own block (a heading or a code fence), so
    /// the next line starts a paragraph even without a blank line between.
    after_block: bool,
    /// How far into the current line sentence splits have been considered.
    line_scanned: usize,
    /// Start of the line being scanned (all earlier lines are complete).
    scanned: usize,
    /// Whether the split decision for the line at `scanned` has been made.
    decided: bool,
    /// The open code fence: its character and length.
    fence: Option<(char, usize)>,
    previous_blank: bool,
    segment_start: usize,
    /// A link reference definition (`[label]: url`) can resolve links anywhere in
    /// the reply, so such replies are kept whole.
    keep_whole: bool,
}

impl Segmenter {
    /// Scans the bytes of `text` added since the last call. `text` must extend the
    /// text previously scanned. New boundaries never precede the previous length.
    pub(crate) fn advance(&mut self, text: &str) {
        loop {
            let line_start = self.scanned;
            let Some(rest) = text.get(line_start..) else {
                return;
            };
            if !self.decided {
                // The rule needs only the line's first byte: a non-blank, non-indented
                // line after a blank one. Deciding now keeps splits ahead of the text
                // that has already been rendered.
                let Some(first) = rest.chars().next() else {
                    return;
                };
                if !self.keep_whole
                    && !matches!(first, '\n' | '\r' | ' ' | '\t')
                    && self.previous_blank
                    && self.fence.is_none()
                    && line_start - self.segment_start >= SEGMENT_BYTES
                {
                    self.boundaries.push(line_start);
                    self.soft.push(false);
                    self.segment_start = line_start;
                }
                // Prose that continues a paragraph keeps the markers its
                // earlier lines left open; with those unknown it is not split.
                let fresh = self.previous_blank || line_start == 0 || self.after_block;
                self.plain = if !first.is_alphabetic() {
                    None
                } else if fresh {
                    Some(Markers::default())
                } else {
                    self.carried
                };
                self.line_scanned = line_start;
                self.decided = true;
            }
            let line_end = rest.find('\n').map(|offset| line_start + offset);
            if self.plain.is_some() && self.fence.is_none() && !self.keep_whole {
                self.split_sentences(text, line_end.unwrap_or(text.len()));
            }
            let Some(offset) = line_end.map(|end| end - line_start) else {
                return;
            };
            let line = &rest[..offset];
            if self.fence.is_none() && is_reference_definition(line) {
                self.keep_whole = true;
                self.boundaries.clear();
                self.soft.clear();
            }
            let scanned = self.plain.is_some() && self.fence.is_none() && !self.keep_whole;
            let was_fenced = self.fence.is_some();
            self.track_fence(line.trim_start());
            self.carried = if scanned { self.plain } else { None };
            self.after_block =
                was_fenced || self.fence.is_some() || line.trim_start().starts_with('#');
            self.previous_blank = line.trim().is_empty();
            self.scanned = line_start + offset + 1;
            self.decided = false;
        }
    }

    /// A segmenter that never splits.
    pub(crate) fn whole() -> Self {
        Self {
            keep_whole: true,
            ..Self::default()
        }
    }

    pub(crate) fn boundaries(&self) -> &[usize] {
        &self.boundaries
    }

    /// Whether boundary `index` splits a paragraph between sentences.
    pub(crate) fn is_soft(&self, index: usize) -> bool {
        self.soft.get(index).copied().unwrap_or(false)
    }

    /// Considers new bytes of the current plain line, up to `end`, for a split at
    /// the start of a sentence (`. `, `! ` or `? ` followed by a capital letter).
    fn split_sentences(&mut self, text: &str, end: usize) {
        let from = self.line_scanned;
        let Some(mut markers) = self.plain else {
            return;
        };
        // A caller that replaced earlier text instead of extending it must never
        // panic the UI thread: a bad range is skipped, not sliced.
        let Some(line) = text.get(from..end) else {
            self.line_scanned = end;
            return;
        };
        for (offset, c) in line.char_indices() {
            let at = from + offset;
            markers.count(c);
            if c.is_uppercase()
                && at - self.segment_start >= SOFT_SPLIT_BYTES
                && markers.balanced()
                && [". ", "! ", "? "]
                    .iter()
                    .any(|end| text[..at].ends_with(end))
            {
                self.boundaries.push(at);
                self.soft.push(true);
                self.segment_start = at;
            }
        }
        self.plain = Some(markers);
        self.line_scanned = end;
    }

    /// Whether the reply must render as a single segment.
    pub(crate) fn keep_whole(&self) -> bool {
        self.keep_whole
    }

    fn track_fence(&mut self, line: &str) {
        let Some(marker) = line.chars().next().filter(|c| matches!(c, '`' | '~')) else {
            return;
        };
        let length = line.chars().take_while(|c| *c == marker).count();
        if length < 3 {
            return;
        }
        match self.fence {
            None => self.fence = Some((marker, length)),
            Some((open, open_length))
                if open == marker
                    && length >= open_length
                    && line[length * marker.len_utf8()..].trim().is_empty() =>
            {
                self.fence = None;
            }
            Some(_) => {}
        }
    }
}

/// Inline markers seen so far in a paragraph; a sentence split needs each of
/// them closed so it never lands inside `code`, *emphasis*, **strong** or
/// ~~struck~~ text, or inside a [link](and its address). Two halves of any of
/// those would be drawn as literal punctuation.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Markers {
    backticks: usize,
    stars: usize,
    underscores: usize,
    /// Open `[` not yet closed: link text.
    brackets: usize,
    /// Inside the `(…)` that directly follows `]`: a link's address and title.
    destination: bool,
    /// Inside `~~…~~`.
    struck: bool,
    /// The character before this one, to see `](` and `~~`.
    previous: Option<char>,
}

impl Markers {
    fn count(&mut self, c: char) {
        let previous = self.previous.replace(c);
        match c {
            '`' => self.backticks += 1,
            '*' => self.stars += 1,
            '_' => self.underscores += 1,
            '[' => self.brackets += 1,
            ']' => self.brackets = self.brackets.saturating_sub(1),
            '(' if previous == Some(']') => self.destination = true,
            ')' => self.destination = false,
            '~' if previous == Some('~') => {
                self.struck = !self.struck;
                // A third tilde starts a new pair, it does not end this one.
                self.previous = None;
            }
            _ => {}
        }
    }

    fn balanced(self) -> bool {
        self.backticks.is_multiple_of(2)
            && self.stars.is_multiple_of(2)
            && self.underscores.is_multiple_of(2)
            && self.brackets == 0
            && !self.destination
            && !self.struck
    }
}

/// `[label]: destination`, indented at most three spaces (`CommonMark` 4.7).
fn is_reference_definition(line: &str) -> bool {
    let indent = line.len() - line.trim_start_matches(' ').len();
    let Some(rest) = line[indent..].strip_prefix('[').filter(|_| indent <= 3) else {
        return false;
    };
    rest.find("]:").is_some_and(|end| {
        end > 0 && !rest[..end].contains(']') && !rest[end + 2..].trim().is_empty()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segments(text: &str) -> Vec<&str> {
        let mut segmenter = Segmenter::default();
        segmenter.advance(text);
        let mut starts = vec![0];
        starts.extend_from_slice(segmenter.boundaries());
        starts.push(text.len());
        starts.windows(2).map(|w| &text[w[0]..w[1]]).collect()
    }

    #[test]
    fn a_partial_citation_opening_is_held_back_at_every_split_point() {
        let reply = "Às you said [memory:fact:m1]. Then [source:ep-2] and [mem is a word [";
        let mut shown = String::new();
        for end in (0..=reply.len()).filter(|end| reply.is_char_boundary(*end)) {
            let hidden = sovra_core::hide_memory_citation_tokens(&reply[..end]);
            let visible = hold_back_partial_citation(&hidden);
            assert!(
                visible.starts_with(shown.as_str()),
                "text on screen was rewritten at byte {end}: {shown:?} -> {visible:?}"
            );
            assert!(!visible.ends_with('['));
            shown = visible.to_owned();
        }
        // Once the reply is complete nothing is held back any more.
        assert_eq!(
            sovra_core::hide_memory_citation_tokens(reply),
            "Às you said . Then  and [mem is a word ["
        );
        assert_eq!(hold_back_partial_citation("plain"), "plain");
        assert_eq!(hold_back_partial_citation("a [memory"), "a ");
        assert_eq!(hold_back_partial_citation("a [sou"), "a ");
        assert_eq!(hold_back_partial_citation("a [memory:"), "a [memory:");
        assert_eq!(hold_back_partial_citation("a [x"), "a [x");
    }

    #[test]
    fn a_replaced_text_never_panics_the_sentence_scan() {
        let mut segmenter = Segmenter::default();
        segmenter.advance("As you said [memo");
        // Shorter up to the first newline than what was already scanned.
        segmenter.advance("As you said .\n\nNext paragraph here.");
        segmenter.advance("É");
    }

    #[test]
    fn short_replies_stay_whole() {
        assert_eq!(segments("Hello\n\nWorld\n").len(), 1);
    }

    #[test]
    fn long_replies_split_at_paragraphs_and_rejoin_exactly() {
        let paragraph = "word ".repeat(100);
        let text = format!("{paragraph}\n\n").repeat(12);
        let parts = segments(&text);
        assert!(parts.len() > 2);
        assert_eq!(parts.concat(), text);
        for part in &parts[1..] {
            assert!(part.starts_with("word"), "splits land on block starts");
        }
    }

    #[test]
    fn never_splits_inside_fenced_code_or_indented_continuations() {
        let filler = "x".repeat(SEGMENT_BYTES);
        let text = format!(
            "{filler}\n\n```rust\nfn a() {{}}\n\nfn b() {{}}\n```\n\n- item\n\n  continued\n\n~~~~\n~~~\n\nstill code\n~~~~\n"
        );
        for part in segments(&text) {
            let fences = part.lines().filter(|l| l.starts_with("```")).count();
            assert!(fences % 2 == 0, "a fence was split: {part:?}");
            assert!(!part.starts_with("  continued"));
            assert!(
                !part.starts_with("still code"),
                "inner ~~~ did not close ~~~~"
            );
        }
    }

    #[test]
    fn replies_with_link_reference_definitions_stay_whole() {
        let paragraph = format!("{} [docs][d]\n\n", "word ".repeat(100));
        let text = format!("{}[d]: https://example.com\n", paragraph.repeat(12));
        let mut segmenter = Segmenter::default();
        segmenter.advance(&text);
        assert!(segmenter.keep_whole());
        assert_eq!(segmenter.boundaries(), &[] as &[usize]);
        assert!(!is_reference_definition("[not a definition] here"));
        assert!(!is_reference_definition("    [code]: indented four"));
    }

    #[test]
    fn streamed_splits_never_land_inside_text_already_scanned() {
        // Regression: splits were decided only once a line was complete, after its
        // partial text had already been rendered, and the UI sliced backwards.
        let code = "```rust\nfn step(input: &str) -> usize {\n    input.len()\n}\n```\n\nExplanation words. ";
        let text = code.repeat(60);
        let mut segmenter = Segmenter::default();
        let mut seen = 0;
        for end in (1..=text.len()).step_by(5).chain([text.len()]) {
            let before = segmenter.boundaries().len();
            segmenter.advance(&text[..end]);
            for boundary in &segmenter.boundaries()[before..] {
                assert!(
                    *boundary >= seen,
                    "split at {boundary} behind rendered {seen}"
                );
            }
            seen = end;
        }
        assert!(segmenter.boundaries().len() > 2);
    }

    #[test]
    fn walls_of_prose_split_softly_between_sentences() {
        let text = "This sentence has `inline code` and **bold** words. ".repeat(200);
        let mut segmenter = Segmenter::default();
        let mut seen = 0;
        for end in (1..=text.len()).step_by(11).chain([text.len()]) {
            let before = segmenter.boundaries().len();
            segmenter.advance(&text[..end]);
            for boundary in &segmenter.boundaries()[before..] {
                assert!(*boundary >= seen, "split behind rendered text");
            }
            seen = end;
        }
        assert!(segmenter.boundaries().len() >= 2);
        for (index, boundary) in segmenter.boundaries().iter().enumerate() {
            assert!(segmenter.is_soft(index));
            assert!(text[*boundary..].starts_with("This sentence"));
            let piece = &text[..*boundary];
            assert_eq!(
                piece.matches('`').count() % 2,
                0,
                "split inside inline code"
            );
            assert_eq!(piece.matches("**").count() % 2, 0, "split inside bold");
        }
    }

    /// Every boundary of `text`, scanned in small steps as a reply streams.
    fn streamed_boundaries(text: &str) -> Vec<usize> {
        let mut segmenter = Segmenter::default();
        for end in (1..=text.len())
            .step_by(13)
            .chain([text.len()])
            .filter(|end| text.is_char_boundary(*end))
        {
            segmenter.advance(&text[..end]);
        }
        let mut whole = Segmenter::default();
        whole.advance(text);
        assert_eq!(segmenter.boundaries(), whole.boundaries());
        segmenter.boundaries().to_vec()
    }

    /// Regression (10.30): a soft split fell between "al. " and "Nature" in a
    /// link's text, so both halves were drawn as literal brackets.
    #[test]
    fn sentence_splits_never_land_inside_a_link_or_struck_text() {
        let filler = "Plain words fill the paragraph here. ".repeat(90);
        for inside in [
            "[Smith et al. Nature 2021](https://example.org/a. B)",
            "[U.S. Department of Energy](https://example.org \"Title. More\")",
            "~~old price. Now gone~~",
            "~~~odd. Tildes~~",
        ] {
            let text = format!("{filler}See {inside} for more. Then it goes on. {filler}");
            assert!(text.len() > 2 * SOFT_SPLIT_BYTES);
            let start = text.find(inside).unwrap();
            let range = start..start + inside.len();
            let boundaries = streamed_boundaries(&text);
            assert!(
                boundaries.iter().any(|at| *at > range.end),
                "the paragraph still splits after {inside:?}"
            );
            for at in boundaries {
                assert!(
                    !(range.start < at && at < range.end),
                    "split at {at} inside {inside:?}"
                );
            }
        }
    }

    /// Regression (10.30): markers were forgotten at each line break, so
    /// emphasis that ran on over a hard-wrapped line could be cut in two.
    #[test]
    fn emphasis_that_spans_a_line_break_is_not_split() {
        let filler = "Plain words fill the paragraph here. ".repeat(90);
        let inside = "*emphasis that starts here\nand ends. Only on this line*";
        let text = format!("{filler}Then {inside} closes. More follows. {filler}\n\n");
        let start = text.find(inside).unwrap();
        let range = start..start + inside.len();
        let boundaries = streamed_boundaries(&text);
        assert!(boundaries.iter().any(|at| *at > range.end));
        for at in boundaries {
            assert!(!(range.start < at && at < range.end), "split at {at}");
        }

        // A paragraph straight under a heading starts afresh and still splits.
        let under_heading = format!("# Title with *one star\n{filler}{filler}");
        assert_ne!(streamed_boundaries(&under_heading), Vec::<usize>::new());
        // Prose that follows a list item with no blank line between is part of
        // that item, whose markers were not counted: it is left whole.
        let under_item = format!("- an item with *one star\n{filler}{filler}");
        assert_eq!(streamed_boundaries(&under_item), [] as [usize; 0]);
    }

    #[test]
    fn block_lines_are_never_split_mid_line() {
        for prefix in ["- ", "> ", "| ", "# ", "1. "] {
            let text = format!(
                "{prefix}{}\n",
                "Words end here. Next one starts. ".repeat(200)
            );
            let mut segmenter = Segmenter::default();
            segmenter.advance(&text);
            assert_eq!(segmenter.boundaries(), &[] as &[usize], "{prefix:?}");
        }
    }

    #[test]
    fn incremental_scanning_matches_a_single_scan() {
        let text = format!("{}\n\n", "token ".repeat(90)).repeat(20);
        let mut streamed = Segmenter::default();
        for end in (0..=text.len()).step_by(7).chain([text.len()]) {
            streamed.advance(&text[..end]);
        }
        let mut whole = Segmenter::default();
        whole.advance(&text);
        assert_eq!(streamed.boundaries(), whole.boundaries());
    }
}
