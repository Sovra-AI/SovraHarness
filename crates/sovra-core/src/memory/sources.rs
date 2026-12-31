//! Original evidence stays distinct from model interpretations and personal facts.

use super::{Episode, EpisodeId, EpisodeKind, MemoryError, MemorySearch, Timestamp};

/// Origins are assigned by producers, never inferred from model output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemorySourceOrigin {
    UserStatement,
    AssistantOutput,
    DocumentClaim,
    LegacyUnknown,
}

/// This first source reader admits only explicitly private conversation evidence.
/// Unknown legacy permissions are never promoted to private access by migration.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemorySourceScope {
    Private,
    Unknown,
}

/// An exact span in one immutable source version. It does not assert current truth.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct MemorySourceEvidence {
    pub citation: String,
    pub source_id: EpisodeId,
    pub version: u64,
    pub origin: MemorySourceOrigin,
    pub scope: MemorySourceScope,
    pub conversation: String,
    pub source_time: Timestamp,
    pub start: usize,
    pub end: usize,
    pub quote: String,
    /// Supporting facts have changed by the requested knowledge/validity dates.
    /// The original helper wording remains historical evidence, not current truth.
    pub support_changed: bool,
}

/// Preserve evidence from different search terms before applying the shared limit.
/// Versions remain distinct; repeated hits in one leg cannot receive extra votes.
pub fn fuse_memory_sources(
    mut legs: Vec<Vec<MemorySourceEvidence>>,
    limit: usize,
) -> Vec<MemorySourceEvidence> {
    // A smaller bounded leg is more selective; prefer it when ranks tie.
    legs.sort_by_key(Vec::len);
    super::ranked_fusion(legs, limit, |source| {
        (source.source_id.clone(), source.version)
    })
    .into_iter()
    .map(|(source, _)| source)
    .collect()
}

/// Keep a few other statements from a conversation that already matched.
///
/// Callers pass only statements that share a distinctive question word and
/// are not already ranked. At most two are placed immediately after the first
/// ranked statement from that conversation, and the shared result limit still
/// applies.
pub fn attach_conversation_sources(
    ranked: Vec<MemorySourceEvidence>,
    same_conversation: Vec<MemorySourceEvidence>,
    limit: usize,
) -> Vec<MemorySourceEvidence> {
    const EXTRAS_PER_CONVERSATION: usize = 2;
    let mut pending: std::collections::BTreeMap<String, Vec<MemorySourceEvidence>> =
        std::collections::BTreeMap::new();
    for source in same_conversation {
        pending
            .entry(source.conversation.clone())
            .or_default()
            .push(source);
    }
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut added = std::collections::BTreeMap::<String, usize>::new();
    for source in ranked {
        if out.len() >= limit {
            break;
        }
        let conversation = source.conversation.clone();
        if seen.insert((source.source_id.clone(), source.version)) {
            out.push(source);
        }
        let Some(extras) = pending.get_mut(&conversation) else {
            continue;
        };
        while out.len() < limit
            && added.get(&conversation).copied().unwrap_or(0) < EXTRAS_PER_CONVERSATION
        {
            let Some(index) = extras
                .iter()
                .position(|extra| !seen.contains(&(extra.source_id.clone(), extra.version)))
            else {
                break;
            };
            let extra = extras.remove(index);
            *added.entry(conversation.clone()).or_default() += 1;
            seen.insert((extra.source_id.clone(), extra.version));
            out.push(extra);
        }
    }
    out
}

/// Wording of a helper reply that reports its own search came up empty.
const ABSENCE_REPORTS: &[&str] = &[
    "couldn't find",
    "could not find",
    "can't find",
    "cannot find",
    "unable to find",
    "not able to find",
    "don't have any information",
    "do not have any information",
    "don't have any record",
    "do not have any record",
    "don't have a record",
    "do not have a record",
    "don't have information",
    "don't see any",
    "do not see any",
    "no results",
    "isn't stored",
    "is not stored",
    "isn't a recorded",
    "isn't any recorded",
    "no recorded",
    // It asked for more instead of answering, and its question is long past.
    "i don't have enough information",
    "i do not have enough information",
    "i don't have enough context",
    "i need more information",
    "i need more context",
];

/// Wording of a helper reply that only announces a search it is about to make.
const SEARCH_ANNOUNCEMENTS: &[&str] = &[
    "let me look",
    "let me search",
    "let me check",
    "i need to search",
    "i'll search",
    "i will search",
    "i'll look",
];

/// Longer replies that announce a search usually go on to answer.
const ANNOUNCEMENT_ONLY_BYTES: usize = 400;

/// Whether two texts are the same words, whatever their capitals, spaces and punctuation.
fn same_words(one: &str, other: &str) -> bool {
    let words = |text| {
        str::split(text, |letter: char| !letter.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
    };
    words(one).eq(words(other))
}

/// Leaves out what tells an AI nothing: the question it is about to answer (`asked`), when
/// the person asked it before in the same words, and all but the latest of the same
/// sentence. Seen live: four copies of the question and two of an earlier wrong answer
/// went with it, and a 7B model gave that answer once more.
pub fn without_repeats(
    sources: impl IntoIterator<Item = MemorySourceEvidence>,
    asked: Option<&str>,
) -> Vec<MemorySourceEvidence> {
    let mut kept: Vec<MemorySourceEvidence> = Vec::new();
    for source in sources {
        if source.origin == MemorySourceOrigin::UserStatement
            && asked.is_some_and(|asked| same_words(asked, &source.quote))
        {
            continue;
        }
        match kept
            .iter_mut()
            .find(|held| held.origin == source.origin && same_words(&held.quote, &source.quote))
        {
            Some(held) if held.source_time < source.source_time => *held = source,
            Some(_) => {}
            None => kept.push(source),
        }
    }
    kept
}

impl MemorySourceEvidence {
    /// A helper reply saying it could not find something records that one
    /// search came up empty, and a short reply that only announces a search
    /// records nothing at all; neither is a fact about the world. Seen live:
    /// such replies, recalled in later chats, were repeated word for word
    /// although the answer was in a connected file beside the question.
    pub fn is_helper_absence_report(&self) -> bool {
        if self.origin != MemorySourceOrigin::AssistantOutput {
            return false;
        }
        let text = self.quote.to_lowercase().replace('\u{2019}', "'");
        ABSENCE_REPORTS.iter().any(|phrase| text.contains(phrase))
            || (text.len() <= ANNOUNCEMENT_ONLY_BYTES
                && SEARCH_ANNOUNCEMENTS
                    .iter()
                    .any(|phrase| text.contains(phrase)))
    }

    /// Called only after storage has checked admission and current permissions.
    pub fn private_user(source: &Episode, query: &MemorySearch) -> Result<Self, MemoryError> {
        if !matches!(source.kind, EpisodeKind::UserMessage | EpisodeKind::Note) {
            return Err(MemoryError::InvalidInput(
                "not user-authored evidence".into(),
            ));
        }
        Self::private_admitted(source, query)
    }

    /// Storage must verify explicit permission and complete helper dependencies first.
    pub fn private_admitted(source: &Episode, query: &MemorySearch) -> Result<Self, MemoryError> {
        let origin = match source.kind {
            EpisodeKind::UserMessage | EpisodeKind::Note => MemorySourceOrigin::UserStatement,
            EpisodeKind::AgentMessage => MemorySourceOrigin::AssistantOutput,
            EpisodeKind::ToolCall | EpisodeKind::ToolResult => {
                return Err(MemoryError::InvalidInput(
                    "tool records need their own permission contract".into(),
                ));
            }
        };
        let terms = query.terms();
        let matched = find_term_offset(&source.content, &terms, false)
            .or_else(|| find_term_offset(&source.content, &terms, true))
            .unwrap_or(0);
        let mut start = matched.saturating_sub(256);
        while !source.content.is_char_boundary(start) {
            start -= 1;
        }
        let mut end = (start + 1536).min(source.content.len());
        while !source.content.is_char_boundary(end) {
            end -= 1;
        }
        Ok(Self {
            citation: format!("source:{}", source.id.0),
            source_id: source.id.clone(),
            version: 1,
            origin,
            scope: MemorySourceScope::Private,
            conversation: source.session_id.clone(),
            source_time: source.occurred_at,
            start,
            end,
            quote: source.content[start..end].to_owned(),
            support_changed: false,
        })
    }
}

/// Finds the first byte offset matching any query term. When `stem_prefix` is
/// true, compares only the first 4 characters of terms of length >= 4 at word
/// starts so stemmed matches (e.g. "gardening" matching "garden") still center
/// the snippet window on the relevant paragraph.
fn find_term_offset(content: &str, terms: &[String], stem_prefix: bool) -> Option<usize> {
    let mut prev_alnum = false;
    for (offset, ch) in content.char_indices() {
        let is_word_start = !prev_alnum && ch.is_alphanumeric();
        prev_alnum = ch.is_alphanumeric();
        if stem_prefix && !is_word_start {
            continue;
        }
        let hit = terms.iter().any(|term| {
            let needle_storage;
            let needle = if stem_prefix {
                if term.chars().count() < 4 {
                    return false;
                }
                needle_storage = term.chars().take(4).collect::<String>();
                needle_storage.as_str()
            } else {
                term.as_str()
            };
            let text = &content.as_bytes()[offset..];
            // Terms are lowercase. An ASCII one compares bytes in place instead
            // of lowercasing a copy at every offset.
            if needle.is_ascii() {
                text.get(..needle.len())
                    .is_some_and(|text| text.eq_ignore_ascii_case(needle.as_bytes()))
            } else {
                // A copy is lowercased only where the first letter already
                // matches, not at every offset.
                content[offset..].get(..needle.len()).is_some_and(|text| {
                    let mut wanted = needle.chars();
                    text.chars()
                        .next()
                        .is_some_and(|first| first.to_lowercase().all(|c| wanted.next() == Some(c)))
                        && text.to_lowercase() == needle
                })
            }
        });
        if hit {
            return Some(offset);
        }
    }
    None
}

/// Local review metadata. Unknown legacy values stay unknown; review does not grant recall access.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemorySourceMetadata {
    pub attribution: Option<super::MemorySourceAttribution>,
    pub admitted_at: Option<Timestamp>,
    pub origin: MemorySourceOrigin,
    pub scope: MemorySourceScope,
    pub version: Option<u64>,
    pub revoked_at: Option<Timestamp>,
    pub processing: Option<super::MemoryJobState>,
    pub detail_count: Option<usize>,
}

impl Default for MemorySourceMetadata {
    fn default() -> Self {
        Self {
            attribution: None,
            admitted_at: None,
            origin: MemorySourceOrigin::LegacyUnknown,
            scope: MemorySourceScope::Unknown,
            version: None,
            revoked_at: None,
            processing: None,
            detail_count: None,
        }
    }
}

impl MemorySourceMetadata {
    pub fn author_label(&self) -> String {
        if self.origin == MemorySourceOrigin::AssistantOutput
            && let Some(super::MemorySourceAttribution {
                author:
                    super::MemorySourceAuthor::Assistant {
                        speaker: Some(speaker),
                    },
                ..
            }) = &self.attribution
        {
            return format!("A reply from {speaker}");
        }
        self.origin_label().into()
    }

    pub fn origin_label(&self) -> &'static str {
        match self.origin {
            MemorySourceOrigin::UserStatement => "A statement from you",
            MemorySourceOrigin::AssistantOutput => "A reply from a helper",
            MemorySourceOrigin::DocumentClaim => "A claim from a document",
            MemorySourceOrigin::LegacyUnknown => "Origin not recorded",
        }
    }

    pub fn status_label(&self) -> &'static str {
        if self.revoked_at.is_some() {
            return "Stopped using · retained for review";
        }
        match self.processing {
            Some(super::MemoryJobState::Pending) => "Evidence saved · waiting to be checked",
            Some(super::MemoryJobState::Processing) => "Evidence saved · checking details",
            Some(super::MemoryJobState::Complete) => "Evidence saved · check finished",
            Some(super::MemoryJobState::Failed) => "Evidence saved · check needs attention",
            Some(super::MemoryJobState::Cancelled) => "Evidence saved · checking stopped",
            None => "Saved record",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemorySourceRecord {
    pub episode: Episode,
    pub metadata: MemorySourceMetadata,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemorySourceSummary {
    pub id: EpisodeId,
    pub kind: EpisodeKind,
    pub occurred_at: Timestamp,
    pub excerpt: String,
    pub shortened: bool,
    pub metadata: MemorySourceMetadata,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemorySourceCursor {
    pub occurred_at: Timestamp,
    pub id: EpisodeId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemorySourceQuery {
    /// Exact saved fact whose original and repeated evidence selects supporting records.
    pub fact: Option<super::FactId>,
    /// Literal case-insensitive match across the original content, not only its excerpt.
    pub search: String,
    pub include_stopped: bool,
    pub before: Option<MemorySourceCursor>,
    pub limit: usize,
}

impl Default for MemorySourceQuery {
    fn default() -> Self {
        Self {
            fact: None,
            search: String::new(),
            include_stopped: false,
            before: None,
            limit: 20,
        }
    }
}

impl MemorySourceQuery {
    pub fn validate(&self) -> Result<(), MemoryError> {
        if self.search.len() > 512
            || self
                .fact
                .as_ref()
                .is_some_and(|id| id.0.trim().is_empty() || id.0.len() > 512)
            || self.limit == 0
            || self.limit > super::MAX_MEMORY_PAGE
            || self
                .before
                .as_ref()
                .is_some_and(|cursor| cursor.id.0.trim().is_empty() || cursor.id.0.len() > 512)
        {
            return Err(MemoryError::InvalidInput(
                "invalid source browser request".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemorySourcePage {
    pub sources: Vec<MemorySourceSummary>,
    pub next: Option<MemorySourceCursor>,
}

#[cfg(test)]
mod review_tests {
    use super::*;
    #[test]
    fn admitted_helper_spans_remain_exact_and_distinct_from_user_statements() {
        let mut source = Episode {
            id: EpisodeId("episode:helper".into()),
            session_id: "chat".into(),
            kind: EpisodeKind::AgentMessage,
            content: "茶".repeat(900),
            occurred_at: Timestamp(1),
        };
        let query = MemorySearch::default();
        assert!(MemorySourceEvidence::private_user(&source, &query).is_err());
        let evidence = MemorySourceEvidence::private_admitted(&source, &query).unwrap();
        assert_eq!(evidence.origin, MemorySourceOrigin::AssistantOutput);
        assert_eq!(evidence.quote, source.content[evidence.start..evidence.end]);
        assert!(evidence.quote.len() <= 1536);
        source.kind = EpisodeKind::ToolResult;
        assert!(MemorySourceEvidence::private_admitted(&source, &query).is_err());
    }

    #[test]
    fn a_word_with_accents_is_found_whatever_its_capitals() {
        let filler = "x ".repeat(400);
        for written in ["CAFÉ Lumière", "café lumière", "Οδός ΟΔΟΣ"] {
            let source = Episode {
                id: EpisodeId("episode:note".into()),
                session_id: "chat".into(),
                kind: EpisodeKind::Note,
                content: format!("{filler}{written} is where we met."),
                occurred_at: Timestamp(1),
            };
            let wanted = written.split(' ').next_back().unwrap();
            let query = MemorySearch {
                text: wanted.to_lowercase(),
                ..MemorySearch::default()
            };
            let evidence = MemorySourceEvidence::private_admitted(&source, &query).unwrap();
            let at = source.content.rfind(wanted).unwrap();
            assert_eq!(evidence.start, at - 256, "{written}");
            assert!(evidence.quote.contains(wanted), "{written}");
        }
    }

    #[test]
    fn the_question_itself_and_repeated_sentences_are_not_evidence() {
        let evidence = |id: &str, kind, text: &str, at| {
            let source = Episode {
                id: EpisodeId(id.into()),
                session_id: "chat".into(),
                kind,
                content: text.into(),
                occurred_at: Timestamp(at),
            };
            MemorySourceEvidence::private_admitted(&source, &MemorySearch::default()).unwrap()
        };
        let user = EpisodeKind::UserMessage;
        let sources = || {
            [
                evidence("asked", user, "Which of the two cities is larger?", 1),
                evidence("old", user, "I moved to Rome.", 2),
                evidence("new", user, "i moved to rome", 5),
                evidence("reply", EpisodeKind::AgentMessage, "I moved to Rome.", 3),
                evidence("other", user, "I moved to Paris.", 4),
            ]
        };
        let ids = |asked| {
            without_repeats(sources(), asked)
                .into_iter()
                .map(|source| source.source_id.0)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(Some("which of the two cities is larger")),
            ["new", "reply", "other"]
        );
        // Someone who looks for what they asked before finds it.
        assert_eq!(ids(None), ["asked", "new", "reply", "other"]);
    }

    #[test]
    fn helper_replies_that_found_nothing_are_recognised_but_user_words_are_not() {
        let evidence = |kind, text: &str| {
            let source = Episode {
                id: EpisodeId("episode:x".into()),
                session_id: "chat".into(),
                kind,
                content: text.into(),
                occurred_at: Timestamp(1),
            };
            MemorySourceEvidence::private_admitted(&source, &MemorySearch::default()).unwrap()
        };
        for reply in [
            "The search returned no results, which means there isn't a recorded weight reading for Sam.",
            "I couldn’t find any information about a specific thermometer reading.",
            "I don't have any information about that.",
            "I'm sorry, but I don't have any record of your weight on 15 December.",
            "I don't have enough information to determine which of the two cities is larger. Please provide the names of the cities you are referring to.",
            "I need to search for information about Sam's weight. Let me look into your saved details to find this information.",
        ] {
            assert!(
                evidence(EpisodeKind::AgentMessage, reply).is_helper_absence_report(),
                "{reply}"
            );
        }
        assert!(
            !evidence(
                EpisodeKind::AgentMessage,
                "Sam weighed 80.2 kg on 2 February."
            )
            .is_helper_absence_report()
        );
        assert!(
            !evidence(
                EpisodeKind::UserMessage,
                "I couldn't find my keys this morning."
            )
            .is_helper_absence_report(),
            "what the person said is always kept"
        );
    }
    #[test]
    fn unknown_origin_and_checking_are_not_presented_as_personal_facts() {
        let mut metadata = MemorySourceMetadata::default();
        assert_eq!(metadata.origin_label(), "Origin not recorded");
        assert_eq!(metadata.detail_count, None);
        metadata.processing = Some(super::super::MemoryJobState::Complete);
        assert_eq!(metadata.status_label(), "Evidence saved · check finished");
        metadata.revoked_at = Some(Timestamp(1));
        assert_eq!(
            metadata.status_label(),
            "Stopped using · retained for review"
        );
    }

    #[test]
    fn named_helpers_remain_distinct_from_user_and_unknown_authorship() {
        let mut metadata = MemorySourceMetadata {
            origin: MemorySourceOrigin::AssistantOutput,
            attribution: Some(super::super::MemorySourceAttribution {
                producer_key: "reply".into(),
                author: super::super::MemorySourceAuthor::Assistant {
                    speaker: Some("Priya".into()),
                },
                provenance: super::super::MemorySourceProvenance::Team {
                    run_id: "run".into(),
                    member_id: "priya".into(),
                },
            }),
            ..Default::default()
        };
        assert_eq!(metadata.author_label(), "A reply from Priya");
        metadata.origin = MemorySourceOrigin::LegacyUnknown;
        assert_eq!(metadata.author_label(), "Origin not recorded");
        metadata.origin = MemorySourceOrigin::UserStatement;
        assert_eq!(metadata.author_label(), "A statement from you");
    }

    #[test]
    fn source_browser_rejects_unbounded_requests() {
        assert!(MemorySourceQuery::default().validate().is_ok());
        for query in [
            MemorySourceQuery {
                fact: Some(super::super::FactId(String::new())),
                ..Default::default()
            },
            MemorySourceQuery {
                fact: Some(super::super::FactId("f".repeat(513))),
                ..Default::default()
            },
            MemorySourceQuery {
                limit: 0,
                ..Default::default()
            },
            MemorySourceQuery {
                limit: 51,
                ..Default::default()
            },
            MemorySourceQuery {
                search: "茶".repeat(171),
                ..Default::default()
            },
            MemorySourceQuery {
                before: Some(MemorySourceCursor {
                    occurred_at: Timestamp(0),
                    id: EpisodeId(String::new()),
                }),
                ..Default::default()
            },
        ] {
            assert!(query.validate().is_err());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_fusion_keeps_selective_terms_versions_and_deterministic_limits() {
        let source = |id: &str| {
            MemorySourceEvidence::private_user(
                &Episode {
                    id: EpisodeId(id.into()),
                    session_id: "fixture".into(),
                    kind: EpisodeKind::UserMessage,
                    occurred_at: Timestamp(1),
                    content: id.into(),
                },
                &MemorySearch {
                    text: id.into(),
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let answer = source("answer");
        let question = source("question");
        let noise = source("noise");
        let legs = vec![
            vec![question.clone(), noise, source("other")],
            vec![question.clone(), answer.clone()],
        ];
        assert_eq!(
            fuse_memory_sources(legs.clone(), 2),
            vec![question, answer.clone()]
        );
        assert_eq!(fuse_memory_sources(legs, 0), Vec::new());
        let mut revised = answer.clone();
        revised.version = 2;
        assert_eq!(
            fuse_memory_sources(
                vec![vec![answer.clone(), answer.clone(), revised.clone()]],
                8
            ),
            vec![answer, revised]
        );
    }

    #[test]
    fn same_conversation_statement_stays_beside_the_matched_turn() {
        let source = |id: &str, conversation: &str| {
            MemorySourceEvidence::private_user(
                &Episode {
                    id: EpisodeId(id.into()),
                    session_id: conversation.into(),
                    kind: EpisodeKind::UserMessage,
                    occurred_at: Timestamp(1),
                    content: id.into(),
                },
                &MemorySearch {
                    text: id.into(),
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let anchor = source("anchor", "chat");
        let sibling = source("sibling", "chat");
        let other = source("other", "elsewhere");
        let attached = attach_conversation_sources(
            vec![anchor.clone(), other.clone()],
            vec![sibling.clone()],
            3,
        );
        assert_eq!(attached, vec![anchor, sibling, other]);
    }

    #[test]
    fn stemmed_snippet_falls_back_to_prefix_match() {
        let filler = "Notes about daily errands and unrelated topics. ".repeat(50);
        let episode = Episode {
            id: EpisodeId("episode:garden".into()),
            session_id: "conversation".into(),
            kind: EpisodeKind::UserMessage,
            content: format!("{filler} We planted tomatoes in the garden beside the fence."),
            occurred_at: Timestamp(1),
        };
        let query = MemorySearch {
            text: "gardening".into(),
            ..Default::default()
        };
        let span = MemorySourceEvidence::private_user(&episode, &query).unwrap();
        assert!(
            span.start > 1500,
            "expected snippet centered near match, got start={}",
            span.start
        );
        assert!(
            span.quote.contains("garden"),
            "snippet missed stemmed word: {}",
            span.quote
        );
    }

    #[test]
    fn source_spans_preserve_unicode_and_do_not_relabel_assistant_output() {
        let mut episode = Episode {
            id: EpisodeId("episode:span".into()),
            session_id: "conversation".into(),
            kind: EpisodeKind::UserMessage,
            occurred_at: Timestamp(1),
            content: format!(
                "{} The omitted code is cedar. {}",
                "茶".repeat(900),
                "é".repeat(900)
            ),
        };
        let query = MemorySearch {
            text: "cedar".into(),
            ..Default::default()
        };
        let span = MemorySourceEvidence::private_user(&episode, &query).unwrap();
        assert_eq!(span.quote, episode.content[span.start..span.end]);
        assert!(span.quote.contains("cedar"));
        assert!(span.quote.len() <= 1536);
        episode.kind = EpisodeKind::AgentMessage;
        assert!(MemorySourceEvidence::private_user(&episode, &query).is_err());
    }
}
