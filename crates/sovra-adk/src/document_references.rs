//! Document labels come from the reader, never a model-supplied path. Each
//! prepared reader belongs to a turn, and every run clears its evidence on
//! completion, interruption or error. The plain-text footer travels with chat.
use sovra_core::file_index::{IndexPassage, IndexedFiles, PassageRef};
use std::sync::{Arc, Mutex};

const MAX_REFERENCES: usize = 48;

#[derive(Clone, Default)]
pub(super) struct References(Arc<Mutex<Option<Vec<Source>>>>);
pub(super) struct Guard(References);

struct Source {
    name: String,
    start: u32,
    end: u32,
    reference: Option<PassageRef>,
    words: Vec<String>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.0
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
    }
}

impl References {
    pub(super) fn begin(&self) -> Result<Guard, &'static str> {
        let mut active = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if active.is_some() {
            return Err("This document reader is already answering. Please try again.");
        }
        *active = Some(Vec::new());
        Ok(Guard(self.clone()))
    }
    pub(super) fn indexed(&self, p: &IndexPassage) -> Option<usize> {
        self.record(
            &p.path,
            p.start_line,
            p.end_line,
            Some(p.reference.clone()),
            &p.text,
        )
    }
    pub(super) fn attached(&self, name: &str, start: u32, end: u32, text: &str) -> Option<usize> {
        self.record(name, start, end, None, text)
    }
    fn record(
        &self,
        path: &str,
        start: u32,
        end: u32,
        reference: Option<PassageRef>,
        text: &str,
    ) -> Option<usize> {
        let mut active = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let sources = active.as_mut()?;
        let name = label(path)?;
        if let Some(i) = sources.iter().position(|s| {
            s.name == name && s.start == start && s.end == end && s.reference == reference
        }) {
            return Some(i + 1);
        }
        if sources.len() >= MAX_REFERENCES || start == 0 || end < start {
            return None;
        }
        let words = sovra_core::file_index::content_terms(
            &text[..text.floor_char_boundary(text.len().min(4096))],
        )
        .into_iter()
        .map(|w| w.to_lowercase())
        .take(80)
        .collect();
        sources.push(Source {
            name,
            start,
            end,
            reference,
            words,
        });
        Some(sources.len())
    }

    pub(super) async fn footer(
        &self,
        answer: &str,
        reader: Option<&Arc<dyn IndexedFiles>>,
        documents_only: bool,
    ) -> Option<String> {
        if answer.trim().is_empty() {
            return None;
        }
        let sources = {
            let mut active = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            std::mem::take(active.as_mut()?)
        };
        if sources.is_empty() {
            return None;
        }
        let answer = answer.to_lowercase();
        let words = answer
            .split(|ch: char| !ch.is_alphanumeric() && !matches!(ch, '-' | '_'))
            .map(|word| word.trim_matches(['-', '_']))
            .collect::<std::collections::HashSet<_>>();
        let mut named = Vec::new();
        let markers = answer
            .split('[')
            .skip(1)
            .filter_map(|s| s.split_once(']')?.0.parse::<usize>().ok())
            .collect::<std::collections::HashSet<_>>();
        if documents_only && markers.iter().any(|&n| n == 0 || n > sources.len()) {
            return None;
        }
        let mut matches = Vec::new();
        for (i, s) in sources.iter().enumerate() {
            let filename = s.name.rsplit('/').next().unwrap_or(&s.name).to_lowercase();
            if markers.contains(&(i + 1)) || (markers.is_empty() && answer.contains(&filename)) {
                named.push(i);
            } else if s
                .words
                .iter()
                .filter(|w| words.contains(w.as_str()))
                .take(2)
                .count()
                >= 2
                || s.words.iter().any(|w| {
                    w.len() >= 3
                        && w.contains(|c: char| c.is_ascii_digit())
                        && words.contains(w.as_str())
                })
            {
                matches.push(i);
            }
        }
        // If a model omitted the markers we can say which passages it was
        // given. Do not turn every background search into an asserted citation.
        let explicit = !named.is_empty();
        let selected = if explicit { named } else { matches };
        let required = selected.len();
        let mut rows = Vec::new();
        for i in selected.into_iter().take(12) {
            let s = &sources[i];
            let mut name = s.name.clone();
            if let Some(reference) = &s.reference {
                let Some(reader) = reader else { continue };
                let Ok(current) = reader.read(reference.clone()).await else {
                    continue;
                };
                if current.reference != *reference
                    || label(&current.path).as_ref() != Some(&s.name)
                    || current.start_line != s.start
                    || current.end_line != s.end
                {
                    continue;
                }
                let Ok(display) = reader.citation_path(&current).await else {
                    continue;
                };
                let Some(display) = label(&display) else {
                    continue;
                };
                name = display;
            }
            let range = if s.start == s.end {
                format!("line {}", s.start)
            } else {
                format!("lines {}–{}", s.start, s.end)
            };
            rows.push(format!("- [{}] `{name}` · {range}", i + 1));
        }
        if rows.is_empty() || (documents_only && rows.len() != required) {
            return None;
        }
        let note = if explicit {
            ""
        } else {
            "\n\nThese passages were provided to the AI. Check them against the answer."
        };
        Some(format!(
            "\n\n**Document references**\n\n{}{note}",
            rows.join("\n")
        ))
    }
}

// A scoped answer is buffered until its sources have been rechecked. Do not
// deliver a prefix as if it were the whole reply when a provider runs away.
const MAX_BUFFERED_BYTES: usize = 2 * 1024 * 1024;
#[derive(Default)]
pub(super) struct Answer {
    pub(super) text: String,
    pub(super) overflow: bool,
}
impl Answer {
    pub(super) fn append(&mut self, text: &str) {
        if self.overflow {
            return;
        }
        if self.text.len().saturating_add(text.len()) > MAX_BUFFERED_BYTES {
            self.overflow = true;
            self.text.clear();
            return;
        }
        self.text.push_str(text);
    }
}

fn label(path: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    let name =
        if path.starts_with('/') || path.contains(":/") || path.split('/').any(|part| part == "..")
        {
            path.rsplit('/').next()?
        } else {
            &path
        };
    let clean = name
        .chars()
        .filter(|c| !c.is_control() && !matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .map(|c| if c == '`' { '\u{2032}' } else { c })
        .collect::<String>();
    if clean.trim().is_empty() {
        return None;
    }
    if clean.len() > 512 {
        return Some(format!(
            "…{}",
            &clean[clean.ceil_char_boundary(clean.len() - 500)..]
        ));
    }
    Some(clean)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn only_actual_passages_are_referenced_and_runs_do_not_share_names() {
        let refs = References::default();
        let lease = refs.begin().unwrap();
        assert!(refs.begin().is_err());
        for _ in 0..2 {
            assert_eq!(
                refs.attached("adgm/policy.pdf", 12, 15, "Deadline is July 22"),
                Some(1)
            );
        }
        refs.attached("bills.txt", 100, 103, "Rent and gas");
        assert_eq!(
            refs.footer("July 22 [1].", None, false).await.unwrap(),
            "\n\n**Document references**\n\n- [1] `adgm/policy.pdf` · lines 12–15"
        );
        drop(lease);
        let _again = refs.begin().unwrap();
        assert!(refs.footer("July 22 [1].", None, false).await.is_none());
        refs.attached("/home/private/test.pdf", 7, 7, "An orchid budget of 420");
        assert!(
            refs.footer("The orchid budget is 420.", None, false)
                .await
                .unwrap()
                .contains("`test.pdf` · line 7")
        );
    }
    #[tokio::test]
    async fn a_long_answer_keeps_its_last_citation_and_oversize_replies_are_never_cut_mid_sentence()
    {
        let refs = References::default();
        let _lease = refs.begin().unwrap();
        refs.attached("policy.txt", 2, 2, "The deadline is July");
        let mut answer = Answer::default();
        let lead = "花".repeat(27000);
        answer.append(&lead);
        answer.append(" July [1]");
        assert_eq!(answer.text, format!("{lead} July [1]"));
        assert!(
            refs.footer(&answer.text, None, true)
                .await
                .unwrap()
                .contains("policy.txt")
        );
        answer.append(&"x".repeat(MAX_BUFFERED_BYTES));
        assert!(answer.overflow);
        assert_eq!(answer.text, "");
        answer.append("trailing words");
        assert_eq!(answer.text, "");
        assert_eq!(
            label("a\u{061c}\u{200e}\u{200f}b.md").as_deref(),
            Some("ab.md")
        );
    }

    #[test]
    fn no_absolute_paths_or_markdown_escapes() {
        assert_eq!(
            label("C:\\users\\alex\\quote.pdf").as_deref(),
            Some("quote.pdf")
        );
        assert_eq!(label("../private/file.txt").as_deref(), Some("file.txt"));
        assert_eq!(label("hello`\nthere").as_deref(), Some("hello′there"));
    }
}
