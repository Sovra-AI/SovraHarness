//! Assess a single research chapter before spending another model call on it.
//! A citation proves a link was observed. It cannot establish factual accuracy.

use std::collections::HashSet;

use super::{ResearchDepth, ResearchSource, report_citation_count, urls_in, without_source_list};

const REPETITION: &str = "The same passage repeats. Replace repetitions with distinct findings.";
const FOOTER_ONLY: &str = "Put matching source links beside the claims they support.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Assessment {
    pub words: usize,
    pub citations: usize,
    pub inline_citations: usize,
    pub issue: Option<&'static str>,
}

impl Assessment {
    pub fn repetitive(&self) -> bool {
        self.issue == Some(REPETITION)
    }

    /// Keep the original on a tie. Extra words cannot compensate for losing evidence.
    pub fn better_than(&self, other: &Self) -> bool {
        let score = |item: &Self| {
            (
                item.issue.is_none(),
                item.citations > 0,
                item.issue != Some(REPETITION),
                item.inline_citations > 0,
                item.words >= 100,
                item.inline_citations.min(2),
                item.citations.min(2),
                item.words.min(1100),
            )
        };
        score(self) > score(other)
    }
}

pub fn assessment(depth: ResearchDepth, text: &str, sources: &[ResearchSource]) -> Assessment {
    let (body, cited_lines) = prose(text);
    let words = body.len();
    let citations = report_citation_count(text, sources);
    let inline_citations = report_citation_count(&cited_lines, sources);
    let issue = if depth == ResearchDepth::Short {
        None
    } else if words >= 40 && body.windows(5).collect::<HashSet<_>>().len() < words / 2 {
        Some(REPETITION)
    } else if inline_citations == 0 {
        Some(FOOTER_ONLY)
    } else if depth == ResearchDepth::VeryDetailed && inline_citations < 2 {
        Some("Cite two distinct web sources beside the claims they support.")
    } else if depth == ResearchDepth::VeryDetailed && words < 500 {
        Some("Expand the chapter to 750–1,100 words with concrete examples and evidence.")
    } else if depth == ResearchDepth::Detailed && words < 200 {
        Some("Expand the chapter to 350–600 words with concrete examples and evidence.")
    } else {
        None
    };
    Assessment {
        words,
        citations,
        inline_citations,
        issue,
    }
}

/// Compare adjacent word pairs so two chapters can share terminology and sources
/// without being mistaken for copies. Require substantial overlap on both sides.
pub fn repeats(text: &str, other: &str) -> bool {
    let (left, _) = prose(text);
    let (right, _) = prose(other);
    if left == right {
        return !left.is_empty();
    }
    if left.len().min(right.len()) < 7 {
        return false;
    }
    let a: HashSet<_> = left.windows(2).collect();
    let b: HashSet<_> = right.windows(2).collect();
    a.intersection(&b).count() * 4 >= a.len().max(b.len()) * 3
}

/// The writer may echo several truncated excerpts, none of which on its own
/// looks like a duplicate chapter. Measure how much of the overview was copied.
pub fn copies_findings<'a>(text: &str, chapters: impl IntoIterator<Item = &'a str>) -> bool {
    let (words, _) = prose(text);
    let mut passages: HashSet<_> = words.windows(8).collect();
    let total = passages.len();
    if total < 20 {
        return false;
    }
    for chapter in chapters {
        let (body, _) = prose(chapter);
        for passage in body.windows(8) {
            passages.remove(passage);
        }
    }
    passages.len() * 2 < total
}

fn prose(text: &str) -> (Vec<String>, String) {
    let mut words = Vec::new();
    let mut cited_lines = String::new();
    for line in without_source_list(text).lines().map(str::trim) {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        let start = words.len();
        let mut rest = line;
        let urls = urls_in(line);
        for url in &urls {
            if let Some((before, after)) = rest.split_once(url) {
                let plain = before
                    .strip_suffix("](")
                    .and_then(|s| s.rsplit_once('['))
                    .map_or(before, |(body, _)| body);
                add_words(plain, &mut words);
                rest = after;
            }
        }
        add_words(rest, &mut words);
        let reference = line
            .split_once(char::is_whitespace)
            .is_some_and(|(marker, _)| {
                let number = marker.trim_matches(['[', ']', '.', ')']);
                !number.is_empty() && number != marker && number.bytes().all(|c| c.is_ascii_digit())
            });
        if !urls.is_empty()
            && words.len() >= start + 3
            && (!reference || line.contains("](") && !line.contains(". ["))
        {
            cited_lines.push_str(line);
            cited_lines.push('\n');
        }
    }
    (words, cited_lines)
}

fn add_words(text: &str, out: &mut Vec<String>) {
    for token in text
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|t| !t.is_empty())
    {
        // Approximate word units for common scripts written without spaces.
        if token.starts_with(|ch| matches!(ch, '一'..='鿿' | 'ぁ'..='ヿ' | 'ก'..='๛')) {
            let mut chars = token.chars();
            while let Some(first) = chars.next() {
                let mut word = first.to_string();
                if let Some(second) = chars.next() {
                    word.push(second);
                }
                out.push(word);
            }
        } else {
            out.push(token.to_lowercase());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sources() -> [ResearchSource; 2] {
        ["one", "two"].map(|name| ResearchSource {
            title: name.into(),
            url: format!("https://example.test/{name}"),
            read: true,
        })
    }

    fn prose(count: usize) -> String {
        (0..count)
            .map(|n| format!("detail{n}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn long_chapters_need_real_links_in_the_text_and_enough_detail() {
        let assess = |text: &str| assessment(ResearchDepth::VeryDetailed, text, &sources());
        let links = "[one](https://example.test/one) [two](https://example.test/two)";
        let full = assess(&format!("{} {links}", prose(500)));
        assert_eq!(full.words, 500);
        assert_eq!(full.citations, 2);
        assert_eq!(full.issue, None);
        let short = assess(&format!("{} {links}", prose(499)));
        let footer = assess(&format!("{}\n\n## Sources\n{links}", prose(700)));
        let invented = assess(&format!(
            "{} https://example.test/one https://example.test/one https://example.test/fake",
            prose(600)
        ));
        assert_eq!(invented.citations, 1);
        for weak in [short, footer, invented] {
            assert!(weak.issue.is_some());
            assert!(full.better_than(&weak));
            assert!(!weak.better_than(&full));
        }
    }

    #[test]
    fn a_numbered_bibliography_alone_is_not_an_inline_citation() {
        let text = "This needs supporting evidence [1].\n\n[1] An unrelated product manual (https://example.test/one)\n2. A different official page https://example.test/two";
        let check = assessment(ResearchDepth::VeryDetailed, text, &sources());
        assert_eq!(check.citations, 2);
        assert_eq!(check.inline_citations, 0);
        let cited =
            format!("This page explains the approach [source](https://example.test/one).\n{text}");
        assert_eq!(
            assessment(ResearchDepth::VeryDetailed, &cited, &sources()).inline_citations,
            1
        );
    }

    #[test]
    fn shorter_depths_have_their_own_requirements() {
        let assess = |text: &str| assessment(ResearchDepth::Detailed, text, &sources());
        let cited = assess(&format!("{} https://example.test/one", prose(200)));
        assert_eq!(cited.issue, None);
        assert!(
            assess(&format!("{} https://example.test/one", prose(199)))
                .issue
                .is_some()
        );
        let unsupported = assess(&prose(800));
        assert!(unsupported.issue.is_some());
        assert!(cited.better_than(&unsupported));
        assert_eq!(
            assessment(ResearchDepth::Short, "A quick note.", &[]).issue,
            None
        );
    }

    #[test]
    fn a_repeated_answer_is_detected_despite_different_titles_and_sources() {
        let sentence =
            "Independent worktrees let helpers edit files without overwriting one another.";
        let first = format!("## Git\n{sentence}\n\nSources\n- Git — https://example.test/one");
        let second = "### Interoperability\nIndependent **worktrees** let assistants edit files without overwriting one another. [2](https://example.test/two)";
        assert!(repeats(&first, second));
        assert!(!repeats(
            &first,
            "Use a shared queue to assign a single owner to each task."
        ));
        assert!(!repeats("## Title", "## Title"));
        let padded = format!("{} [1](https://example.test/one)", sentence.repeat(60));
        let weak = assessment(ResearchDepth::Detailed, &padded, &sources());
        assert!(weak.repetitive());
        let real = assessment(
            ResearchDepth::Detailed,
            &format!("{} https://example.test/one", prose(180)),
            &sources(),
        );
        assert!(real.better_than(&weak));
    }

    #[test]
    fn a_synthesis_cannot_concatenate_excerpts_of_several_chapters() {
        let first = prose(200);
        let second = first.replace("detail", "finding");
        let pasted = format!(
            "## Summary\n{}\n---\n{}\nA final thought.",
            prose(80),
            prose(90).replace("detail", "finding")
        );
        assert!(!repeats(&pasted, &first));
        assert!(copies_findings(
            &pasted,
            [&first, &second].map(String::as_str)
        ));
        assert!(!copies_findings(
            &format!("{} {}", prose(9), prose(130).replace("detail", "advice")),
            [&first, &second].map(String::as_str)
        ));
    }

    #[test]
    fn counts_unspaced_prose_without_losing_unicode() {
        let text = "每个助手都可以使用独立的工作目录。";
        assert!(assessment(ResearchDepth::Detailed, text, &[]).words > 4);
        assert!(repeats(text, text));
    }
}
