//! Bounded evidence for model requests. Retrieval ranks are not confidence scores.

use super::{Episode, EpisodeKind, Fact, MemoryError, RecallQuery, Timestamp};

pub const MAX_MEMORY_CONTEXT_BYTES: usize = 16 * 1024;
pub const MAX_MEMORY_CONTEXT_ITEMS: usize = 8;
pub const MAX_MEMORY_PRIMARY_ITEMS: usize = 6;
pub const MAX_MEMORY_SEARCHES: usize = 4;
/// Saved statements quoted for one question. Two turns in one conversation
/// often share the answer, and the encoded-context cap still drops a quote
/// that does not fit beside the others.
pub const MAX_MEMORY_SOURCE_ITEMS: usize = 8;
const MAX_BACKGROUND_ITEMS: usize = 8;
const MAX_BACKGROUND_BYTES: usize = 4 * 1024;
const MAX_RELATED_ITEMS: usize = MAX_MEMORY_CONTEXT_ITEMS - MAX_MEMORY_PRIMARY_ITEMS;
const MAX_RELATED_ENTITIES: usize = 2;
const MAX_RELATED_CANDIDATES: usize = 8;
/// Lasting details about the person that accompany every private chat, whatever
/// the question's wording. Statements travel without their quotes (the quote is
/// still checked), so many fit in a small fixed share of the context.
pub const MAX_PROFILE_ITEMS: usize = 20;
const MAX_PROFILE_BYTES: usize = 4 * 1024;
const MAX_PROFILE_STATEMENT_BYTES: usize = 320;
/// Notes the person typed themselves come first, but take at most half the
/// places, so a long list of notes cannot push out everything else about them.
const MAX_PROFILE_NOTES_FIRST: usize = MAX_PROFILE_ITEMS / 2;
/// Newest current details a store offers for the profile, before ranking.
pub const MAX_PROFILE_CANDIDATES: usize = 64;

/// The extractor names the person `user`; people also write "you" in notes.
pub fn is_self_label(name: &str) -> bool {
    let name = name.trim();
    name.eq_ignore_ascii_case("user") || name.eq_ignore_ascii_case("you")
}

/// A detail is about the person when they typed it as a note, or when it names
/// them as a subject. Details only about other people or projects are not.
pub fn is_about_person(fact: &Fact) -> bool {
    fact.extraction.is_none() || fact.entities.iter().any(|name| is_self_label(name))
}

/// Orders the standing "About you" profile: notes the person typed, then other
/// details naming them, newest first within each; at most `MAX_PROFILE_ITEMS`.
/// Only current details that already apply at `now` qualify.
pub fn rank_profile(candidates: Vec<Fact>, now: Timestamp) -> Vec<Fact> {
    let mut seen = std::collections::HashSet::new();
    let (mut notes, mut details): (Vec<_>, Vec<_>) = candidates
        .into_iter()
        .filter(|fact| {
            fact.is_current()
                && fact.stopped_at.is_none()
                && fact.valid_at.is_none_or(|at| at <= now)
                && fact.created_at <= now
                && is_about_person(fact)
                && seen.insert(fact.id.clone())
        })
        .partition(|fact| fact.extraction.is_none());
    for tier in [&mut notes, &mut details] {
        tier.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(a.id.0.cmp(&b.id.0)));
    }
    let later_notes = notes.split_off(notes.len().min(MAX_PROFILE_NOTES_FIRST));
    notes
        .into_iter()
        .chain(details)
        .chain(later_notes)
        .take(MAX_PROFILE_ITEMS)
        .collect()
}

/// Explicit temporal filters are milliseconds, never dates inferred by storage.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct MemorySearch {
    pub text: String,
    pub entity: Option<String>,
    pub valid_at: Option<Timestamp>,
    pub known_at: Option<Timestamp>,
}
/// Sorted, deduplicated multilingual stopwords (EN, FR, DE, ES, IT, PT, NL, AR)
/// for O(log n) binary search in [`MemorySearch::terms`].
const STOPWORDS: &[&str] = &[
    "a", "aan", "aber", "al", "als", "am", "an", "and", "ao", "aos", "are", "as", "at", "au",
    "auch", "auf", "aus", "aux", "avec", "be", "been", "bei", "bij", "bin", "bis", "but", "by",
    "can", "ce", "ces", "cette", "che", "chi", "ci", "com", "come", "como", "con", "could", "da",
    "dal", "dalla", "dan", "dans", "das", "dass", "dat", "de", "degli", "dei", "del", "della",
    "delle", "dem", "den", "der", "des", "deze", "di", "die", "dit", "do", "does", "dos", "du",
    "ed", "een", "ein", "eine", "einem", "einen", "einer", "el", "ela", "elas", "ele", "eles",
    "ella", "ellas", "elle", "ellos", "em", "en", "er", "era", "es", "esa", "ese", "eso", "essa",
    "esse", "est", "esta", "este", "esto", "et", "eu", "foi", "for", "from", "fue", "für", "geen",
    "gli", "ha", "had", "han", "hanno", "has", "hat", "have", "heb", "heeft", "het", "hij", "hoe",
    "how", "hun", "há", "i", "ich", "ihr", "ihre", "ik", "il", "ils", "im", "in", "io", "is",
    "ist", "it", "je", "já", "kan", "kann", "la", "las", "le", "les", "leur", "leurs", "li", "lo",
    "loro", "los", "lui", "ma", "maar", "mais", "mas", "me", "mes", "met", "mi", "mich", "mijn",
    "mir", "mis", "mit", "mon", "muy", "my", "más", "na", "naar", "nach", "nas", "ne", "nei",
    "nel", "nella", "nem", "nicht", "niet", "no", "noch", "nog", "non", "nos", "notre", "nous",
    "nur", "não", "nós", "oder", "of", "om", "on", "onder", "ons", "ook", "op", "or", "ou", "our",
    "over", "par", "para", "pas", "pela", "pelo", "per", "pero", "più", "please", "por", "pour",
    "qu", "qual", "quale", "quanto", "que", "quel", "quelle", "quem", "questo", "qui", "qué", "s",
    "sa", "se", "sehr", "sem", "ser", "ses", "seu", "should", "si", "sich", "sie", "sin", "sind",
    "sobre", "some", "son", "sono", "sont", "su", "sua", "suo", "sur", "sus", "são", "ta",
    "también", "também", "te", "tem", "tes", "that", "the", "their", "them", "there", "these",
    "they", "this", "to", "ton", "tot", "tra", "tu", "tus", "uit", "um", "uma", "un", "una",
    "unas", "und", "une", "uno", "unos", "uns", "us", "van", "vi", "você", "von", "voor", "vor",
    "vos", "votre", "vous", "waar", "wanneer", "war", "was", "wat", "we", "wel", "were", "what",
    "when", "where", "which", "who", "why", "wie", "wij", "will", "wir", "with", "would", "ya",
    "you", "your", "zijn", "zo", "zu", "zum", "zur", "أن", "أو", "إلى", "ال", "الى", "ان", "او",
    "على", "عن", "في", "لا", "ما", "مع", "من", "هذا", "هذه", "هل", "هو", "هي", "و", "يا",
];

impl MemorySearch {
    pub fn validate(&self) -> Result<(), MemoryError> {
        let mut query = RecallQuery::recent(MAX_MEMORY_CONTEXT_ITEMS);
        query.text = Some(self.text.clone());
        query.entity.clone_from(&self.entity);
        query.validate()
    }

    /// Search separate terms so a natural-language question is not an AND of every
    /// function word. No recency fallback: unrelated questions must abstain.
    ///
    /// Filters multilingual stopwords (EN, FR, DE, ES, IT, PT, NL, AR) and, when
    /// more than 8 content terms remain, keeps the highest-salience terms (digits,
    /// capitalized proper nouns, longer words) while preserving deterministic order.
    pub fn terms(&self) -> Vec<String> {
        const MAX_TERMS: usize = 8;
        let mut ascii_buf = [0u8; 128];
        let mut seen: std::collections::HashSet<String> =
            std::collections::HashSet::with_capacity(16);
        let mut candidates: Vec<(usize, u32, String)> = Vec::with_capacity(16);
        for (idx, raw) in self.text.split(|c: char| !c.is_alphanumeric()).enumerate() {
            let lower_owned;
            let (word, is_ascii): (&str, bool) = if raw.is_ascii() {
                if raw.len() < 2 || raw.len() > 128 {
                    continue;
                }
                let dst = &mut ascii_buf[..raw.len()];
                for (d, &s) in dst.iter_mut().zip(raw.as_bytes()) {
                    *d = s.to_ascii_lowercase();
                }
                let Ok(s) = std::str::from_utf8(dst) else {
                    continue;
                };
                (s, true)
            } else {
                lower_owned = raw.to_lowercase();
                if lower_owned.len() < 2 || lower_owned.len() > 128 {
                    continue;
                }
                (lower_owned.as_str(), false)
            };
            if STOPWORDS.binary_search(&word).is_ok() || seen.contains(word) {
                continue;
            }
            let (has_digit, capitalized, char_len) = if is_ascii {
                (
                    raw.bytes().any(|b| b.is_ascii_digit()),
                    raw.as_bytes()[0].is_ascii_uppercase(),
                    u32::try_from(word.len()).unwrap_or(u32::MAX),
                )
            } else {
                (
                    raw.chars().any(|c| c.is_ascii_digit()),
                    raw.chars().next().is_some_and(char::is_uppercase),
                    u32::try_from(word.chars().count()).unwrap_or(u32::MAX),
                )
            };
            let word_owned = word.to_owned();
            seen.insert(word_owned.clone());
            // Higher score = higher salience: digit-bearing tokens, then capitalized
            // proper nouns, then longer words. Original index breaks ties deterministically.
            let salience =
                u32::from(has_digit) * 1000 + u32::from(capitalized) * 200 + char_len.min(199);
            candidates.push((idx, salience, word_owned));
        }
        if candidates.len() > MAX_TERMS {
            candidates.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            candidates.truncate(MAX_TERMS);
            // Restore original query order among the selected terms.
            candidates.sort_by_key(|(idx, _, _)| *idx);
        }
        candidates.into_iter().map(|(_, _, word)| word).collect()
    }

    pub fn query(&self, text: String, now: Timestamp) -> RecallQuery {
        let mut query = RecallQuery::recent(24);
        query.text = Some(text);
        query.entity.clone_from(&self.entity);
        query.valid_at = Some(self.valid_at.or(self.known_at).unwrap_or(now));
        query.known_at = self.known_at;
        query.include_expired = self.valid_at.is_some() || self.known_at.is_some();
        query
    }

    /// A small current working set accompanies word-based retrieval. Never mix
    /// current beliefs into an explicitly historical lookup.
    pub fn background_query(&self, now: Timestamp) -> Option<RecallQuery> {
        if self.valid_at.is_some() || self.known_at.is_some() {
            return None;
        }
        let mut query = self.query(String::new(), now);
        query.text = None;
        query.limit = MAX_BACKGROUND_ITEMS;
        Some(query)
    }

    fn related_entities(&self, seeds: &[Fact], now: Timestamp) -> Vec<String> {
        let mut names = Vec::new();
        for name in seeds
            .iter()
            .take(MAX_MEMORY_PRIMARY_ITEMS)
            .filter(|fact| self.accepts(fact, now))
            .flat_map(|fact| fact.entities.iter().take(16))
        {
            // The common self label would turn one match into broad personal-history recall.
            if name.trim().is_empty()
                || name.len() > 256
                || is_self_label(name)
                || self
                    .entity
                    .as_ref()
                    .is_some_and(|required| required != name)
                || names.contains(name)
            {
                continue;
            }
            names.push(name.clone());
            if names.len() == MAX_RELATED_ENTITIES {
                break;
            }
        }
        names
    }

    /// One bounded hop from direct matches, with the original time and entity scope.
    pub fn related_queries(&self, seeds: &[Fact], now: Timestamp) -> Vec<RecallQuery> {
        self.related_entities(seeds, now)
            .into_iter()
            .map(|name| {
                let mut query = self.query(String::new(), now);
                query.text = None;
                query.entity = Some(name);
                query.limit = MAX_RELATED_CANDIDATES;
                query
            })
            .collect()
    }

    /// Prefer source siblings and entity-connected facts ranked via lightweight
    /// 2-hop Personalized `PageRank` over the seed/candidate fact–entity graph.
    /// Co-occurrence supplies context, never proof of an inferred relationship.
    pub fn related_facts(
        &self,
        seeds: &[Fact],
        candidates: Vec<Fact>,
        now: Timestamp,
    ) -> Vec<Fact> {
        let names = self.related_entities(seeds, now);
        let mut seen = std::collections::HashSet::new();
        let eligible = candidates
            .into_iter()
            .filter_map(|fact| {
                let anchor = names.iter().position(|name| {
                    fact.entities
                        .iter()
                        .any(|entity| entity.eq_ignore_ascii_case(name))
                })?;
                if !self.accepts(&fact, now)
                    || seeds.iter().any(|seed| seed.id == fact.id)
                    || !seen.insert(fact.id.clone())
                    || fact.source.is_none()
                    || !fact.entities.iter().any(|name| {
                        !name.trim().is_empty() && !name.eq_ignore_ascii_case(&names[anchor])
                    })
                {
                    return None;
                }
                let sibling = seeds.iter().any(|seed| seed.source == fact.source);
                Some((!sibling, anchor, fact))
            })
            .collect::<Vec<_>>();
        let eligible_facts: Vec<Fact> = eligible.iter().map(|(_, _, f)| f.clone()).collect();
        let ppr_scores: std::collections::HashMap<super::FactId, f32> =
            score_related_ppr(seeds, &eligible_facts, 0.85, 2)
                .into_iter()
                .collect();
        let mut ranked = eligible;
        ranked.sort_by(|a, b| {
            let sa = ppr_scores.get(&a.2.id).copied().unwrap_or(0.0);
            let sb = ppr_scores.get(&b.2.id).copied().unwrap_or(0.0);
            a.0.cmp(&b.0)
                .then_with(|| sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal))
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.id.0.cmp(&b.2.id.0))
        });
        ranked
            .into_iter()
            .take(MAX_RELATED_ITEMS)
            .map(|(_, _, fact)| self.as_known(fact))
            .collect()
    }

    pub fn accepts(&self, fact: &Fact, now: Timestamp) -> bool {
        let valid = self.valid_at.or(self.known_at).unwrap_or(now);
        let known = self.known_at.unwrap_or(now);
        let historical = self.valid_at.is_some() || self.known_at.is_some();
        fact.stopped_at.is_none()
            && (historical || fact.is_current())
            && fact.valid_at.is_none_or(|at| at <= valid)
            && (fact.invalid_at.is_none_or(|at| at > valid)
                || self
                    .known_at
                    .is_some_and(|at| fact.expired_at.is_some_and(|end| end > at)))
            && fact.created_at <= known
            && self
                .known_at
                .is_none_or(|at| fact.expired_at.is_none_or(|end| end > at))
            && self
                .entity
                .as_ref()
                .is_none_or(|name| fact.entities.contains(name))
    }

    /// Later correction metadata is not evidence available at an earlier known time.
    pub fn as_known(&self, mut fact: Fact) -> Fact {
        if self
            .known_at
            .is_some_and(|at| fact.expired_at.is_some_and(|end| end > at))
        {
            fact.invalid_at = None;
            fact.expired_at = None;
        }
        fact
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct MemoryEvidence {
    pub citation: String,
    pub fact_id: String,
    pub source_id: String,
    pub conversation: String,
    pub statement: String,
    pub quote: String,
    pub interpretation: bool,
    pub source_time: Timestamp,
    pub learned_at: Timestamp,
    pub valid_at: Option<Timestamp>,
    pub invalid_at: Option<Timestamp>,
    pub superseded_at: Option<Timestamp>,
}

/// One lasting detail about the person. Its source quote was checked when it was
/// added; the quote itself is left out so more of the person fits.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ProfileDetail {
    pub citation: String,
    #[serde(skip)]
    pub fact_id: String,
    #[serde(skip)]
    pub source_id: String,
    pub statement: String,
    /// The person typed it themselves, rather than it being read from a chat.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub their_words: bool,
    pub learned_at: Timestamp,
}

/// At most this many shared group details accompany one search.
pub const MAX_GROUP_EVIDENCE_ITEMS: usize = 6;

/// A detail someone in the person's group chose to share, as a helper sees it. It is
/// another person's statement: attributed, possibly disputed, never an instruction.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct GroupEvidence {
    pub citation: String,
    pub statement: String,
    pub shared_by: String,
    pub computer: String,
    pub shared_at: Timestamp,
    pub valid_at: Option<Timestamp>,
    /// Someone corrected this differently at the same time; both versions are shown.
    pub disputed: bool,
    /// How many other people agreed with it.
    pub agreed_by: usize,
    /// Group id this evidence came from, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    /// Human group name this evidence came from, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_name: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct MemoryContext {
    /// Lasting details about the person, supplied with every private chat
    /// independently of the question. A bounded selection, not everything saved.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub about_you: Vec<ProfileDetail>,
    pub memories: Vec<MemoryEvidence>,
    pub sources: Vec<super::MemorySourceEvidence>,
    /// Recent current details, independently of query wording; not relevance-ranked
    /// or a complete personal profile. They share the total serialized context cap.
    pub background: Vec<MemoryEvidence>,
    /// Details shared by people in the person's group, ranked for this search.
    pub group: Vec<GroupEvidence>,
    pub notice: Option<String>,
    /// How large this context was when it was last measured, so adding an item
    /// measures that item and not everything again.
    #[serde(skip)]
    measured: Measured,
}

/// The lists' lengths and the notice's length. A measurement is only reused while
/// these are what they were, so a list that grew or shrank or a notice set from
/// outside is measured afresh. An item rewritten in place is not noticed: add
/// items through the `push` methods and leave the ones already added alone.
type Shape = [usize; 6];

/// A remembered size. It says nothing about what the context holds, so two
/// contexts with the same contents are equal whatever was measured.
#[derive(Debug, Clone, Default)]
struct Measured(Option<(Shape, usize)>);

impl PartialEq for Measured {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// `"about_you":[],` appears only once the list has an item.
const ABOUT_YOU_FIELD_BYTES: usize = 15;

/// How many bytes `value` takes written as JSON, without keeping them.
fn json_len<T: serde::Serialize>(value: &T) -> usize {
    struct Counter(usize);
    impl std::io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter(0);
    // Writing to a counter cannot fail, and these types always serialise.
    if serde_json::to_writer(&mut counter, value).is_err() {
        return usize::MAX;
    }
    counter.0
}
/// Whether `value` written as JSON takes at most `cap` bytes. Counts the bytes
/// without keeping them, and stops at the cap: every added item is checked
/// against the whole context, which used to be written out in full each time.
fn fits_json<T: serde::Serialize>(value: &T, cap: usize) -> bool {
    struct Counter {
        left: usize,
    }
    impl std::io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.left = self
                .left
                .checked_sub(bytes.len())
                .ok_or_else(|| std::io::Error::other("over the cap"))?;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    serde_json::to_writer(Counter { left: cap }, value).is_ok()
}

impl MemoryContext {
    pub fn unavailable() -> Self {
        Self {
            notice: Some(
                "Saved details could not be checked. Do not invent remembered facts.".into(),
            ),
            ..Self::default()
        }
    }

    fn shape(&self) -> Shape {
        [
            self.about_you.len(),
            self.memories.len(),
            self.sources.len(),
            self.background.len(),
            self.group.len(),
            // Its written length, so a notice replaced by another is seen too.
            self.notice
                .as_ref()
                .map_or(0, |notice| json_len(notice) + 1),
        ]
    }

    /// The size of the whole context as JSON: remembered when nothing was added or
    /// replaced since it was last measured, otherwise measured once.
    fn json_bytes(&self) -> usize {
        match &self.measured.0 {
            Some((shape, bytes)) if *shape == self.shape() => *bytes,
            Some(_) | None => json_len(self),
        }
    }

    /// Decides whether the item just pushed (the last of a list that held `held`
    /// items before it) leaves the context within the total cap, from the size
    /// before the push (`before`) and the size of the item alone.
    fn stays_within_cap(&mut self, before: usize, item: usize, held: usize, first: usize) -> bool {
        let after = before
            .saturating_add(item)
            .saturating_add(if held == 0 { first } else { 1 });
        debug_assert_eq!(after, json_len(self), "the running size must be exact");
        if after <= MAX_MEMORY_CONTEXT_BYTES {
            self.measured = Measured(Some((self.shape(), after)));
            true
        } else {
            false
        }
    }

    /// The evidence for one detail when its source really says it. Unsupported or
    /// oversized records are refused; a quote is never cut into a different claim.
    fn grounded(fact: &Fact, source: &Episode) -> Option<MemoryEvidence> {
        if fact.stopped_at.is_some()
            || fact.source.as_ref() != Some(&source.id)
            || !matches!(source.kind, EpisodeKind::UserMessage | EpisodeKind::Note)
        {
            return None;
        }
        let quote = fact
            .extraction
            .as_ref()
            .map_or(fact.content.as_str(), |extraction| {
                extraction.evidence.as_str()
            });
        if quote.trim().is_empty()
            || !source.content.contains(quote)
            || fact.content.len() > 2048
            || quote.len() > 2048
            || fact.id.0.len() > 512
            || source.id.0.len() > 512
            || source.session_id.len() > 512
        {
            return None;
        }
        Some(MemoryEvidence {
            citation: format!("memory:{}", fact.id.0),
            fact_id: fact.id.0.clone(),
            source_id: source.id.0.clone(),
            conversation: source.session_id.clone(),
            statement: fact.content.clone(),
            quote: quote.into(),
            interpretation: fact.extraction.is_some(),
            source_time: source.occurred_at,
            learned_at: fact.created_at,
            valid_at: fact.valid_at,
            invalid_at: fact.invalid_at,
            superseded_at: fact.expired_at,
        })
    }

    /// Whether `source` really says `fact`: what recall asks of every detail before
    /// it is used, for whoever uses one without building a context.
    pub fn supports(fact: &Fact, source: &Episode) -> bool {
        Self::grounded(fact, source).is_some()
    }

    /// Grounded evidence that would also fit in a context holding nothing else.
    fn grounded_alone(fact: &Fact, source: &Episode) -> Option<(MemoryEvidence, usize)> {
        let evidence = Self::grounded(fact, source)?;
        let bytes = json_len(&evidence);
        (json_len(&Self::default()).saturating_add(bytes) <= MAX_MEMORY_CONTEXT_BYTES)
            .then_some((evidence, bytes))
    }

    /// Adds one standing detail about the person. It needs the same source
    /// grounding as direct evidence and stays within its own share of the request.
    /// A detail already present as direct evidence is not repeated.
    pub fn push_profile(&mut self, fact: &Fact, source: &Episode) -> bool {
        if !fact.is_current()
            || !is_about_person(fact)
            || self.about_you.len() >= MAX_PROFILE_ITEMS
            || fact.content.len() > MAX_PROFILE_STATEMENT_BYTES
            || self.about_you.iter().any(|item| item.fact_id == fact.id.0)
            || self.memories.iter().any(|item| item.fact_id == fact.id.0)
            || Self::grounded_alone(fact, source).is_none()
        {
            return false;
        }
        let before = self.json_bytes();
        let held = self.about_you.len();
        let detail = ProfileDetail {
            citation: format!("memory:{}", fact.id.0),
            fact_id: fact.id.0.clone(),
            source_id: source.id.0.clone(),
            statement: fact.content.clone(),
            their_words: fact.extraction.is_none(),
            learned_at: fact.created_at,
        };
        let item = json_len(&detail);
        self.about_you.push(detail);
        if fits_json(&self.about_you, MAX_PROFILE_BYTES)
            && self.stays_within_cap(before, item, held, ABOUT_YOU_FIELD_BYTES)
        {
            true
        } else {
            self.about_you.pop();
            false
        }
    }

    /// Adds one shared group detail within the item and total-size caps.
    pub fn push_group(&mut self, evidence: GroupEvidence) -> bool {
        if self.group.len() >= MAX_GROUP_EVIDENCE_ITEMS
            || evidence.statement.trim().is_empty()
            || self
                .group
                .iter()
                .any(|item| item.citation == evidence.citation)
        {
            return false;
        }
        let before = self.json_bytes();
        let held = self.group.len();
        let item = json_len(&evidence);
        self.group.push(evidence);
        if self.stays_within_cap(before, item, held, 0) {
            true
        } else {
            self.group.pop();
            false
        }
    }
    pub fn push_source(&mut self, source: super::MemorySourceEvidence) -> bool {
        if self.sources.len() >= MAX_MEMORY_SOURCE_ITEMS
            || self
                .sources
                .iter()
                .any(|item| item.source_id == source.source_id)
        {
            return false;
        }
        let before = self.json_bytes();
        let held = self.sources.len();
        let item = json_len(&source);
        self.sources.push(source);
        if self.stays_within_cap(before, item, held, 0) {
            true
        } else {
            self.sources.pop();
            false
        }
    }

    /// Use the same source grounding as direct evidence, with an additional small
    /// budget so always-visible context cannot crowd out targeted retrieval.
    pub fn push_background(&mut self, fact: &Fact, source: &Episode) -> bool {
        if !fact.is_current()
            || self.background.len() >= MAX_BACKGROUND_ITEMS
            || self
                .memories
                .iter()
                .chain(&self.background)
                .any(|item| item.fact_id == fact.id.0)
            || self.about_you.iter().any(|item| item.fact_id == fact.id.0)
        {
            return false;
        }
        let Some((evidence, item)) = Self::grounded_alone(fact, source) else {
            return false;
        };
        let before = self.json_bytes();
        let held = self.background.len();
        self.background.push(evidence);
        if fits_json(&self.background, MAX_BACKGROUND_BYTES)
            && self.stays_within_cap(before, item, held, 0)
        {
            true
        } else {
            self.background.pop();
            false
        }
    }

    /// Reject unsupported or oversized records; never truncate a quote into a
    /// different claim. The serialized evidence, including metadata, shares one cap.
    pub fn push(&mut self, fact: &Fact, source: &Episode) -> bool {
        if self.memories.len() >= MAX_MEMORY_CONTEXT_ITEMS
            || self.memories.iter().any(|item| item.fact_id == fact.id.0)
        {
            return false;
        }
        let Some(evidence) = Self::grounded(fact, source) else {
            return false;
        };
        let before = self.json_bytes();
        let held = self.memories.len();
        let item = json_len(&evidence);
        self.memories.push(evidence);
        if self.stays_within_cap(before, item, held, 0) {
            true
        } else {
            self.memories.pop();
            false
        }
    }
}

/// A per-turn reader. Implementations enforce the current remembering setting on
/// every request, including tool requests made after a pause.
#[async_trait::async_trait]
pub trait MemoryReader: Send + Sync {
    /// Automatic turn context may include a bounded recent working set.
    async fn search(&self, query: MemorySearch) -> Result<MemoryContext, MemoryError>;

    /// Focused lookups omit unrelated recent background details.
    /// Results preserve query order. Implementations must bound total work and
    /// recheck permissions after the whole batch, including already finished reads.
    /// Readers without that guarantee explicitly decline multi-query requests.
    async fn search_batch(
        &self,
        mut queries: Vec<MemorySearch>,
    ) -> Result<Vec<MemoryContext>, MemoryError> {
        validate_memory_searches(&queries)?;
        if queries.len() != 1 {
            return Err(MemoryError::Backend(
                "Multiple saved-detail searches are unavailable.".into(),
            ));
        }
        let mut context = self.search(queries.remove(0)).await?;
        context.background.clear();
        context.about_you.clear();
        Ok(vec![context])
    }
}

pub fn validate_memory_searches(queries: &[MemorySearch]) -> Result<(), MemoryError> {
    if queries.is_empty() || queries.len() > MAX_MEMORY_SEARCHES {
        return Err(MemoryError::InvalidInput(
            "Use one to four saved-detail searches.".into(),
        ));
    }
    queries.iter().try_for_each(MemorySearch::validate)
}

/// Lightweight pure-Rust Personalized `PageRank` (PPR) over the bipartite graph of
/// facts ↔ normalized entities (excluding self-labels) and shared source episodes.
/// Returns candidate `(FactId, score)` pairs sorted best-first, with deterministic
/// tie-breaking on `FactId`.
pub fn score_related_ppr(
    seeds: &[Fact],
    candidates: &[Fact],
    damping: f32,
    iterations: usize,
) -> Vec<(super::FactId, f32)> {
    use std::borrow::Cow;
    use std::collections::{HashMap, HashSet};

    #[derive(Hash, PartialEq, Eq)]
    enum HubKey<'a> {
        Entity(Cow<'a, str>),
        Source(&'a str),
    }

    fn intern_hub<'a>(
        key: HubKey<'a>,
        idx: usize,
        hub_index: &mut HashMap<HubKey<'a>, usize>,
        hub_to_facts: &mut Vec<Vec<usize>>,
        hub_seen_fact: &mut Vec<usize>,
        fact_hubs: &mut Vec<usize>,
    ) {
        let hub_id = if let Some(&existing) = hub_index.get(&key) {
            if hub_seen_fact[existing] == idx {
                return;
            }
            hub_seen_fact[existing] = idx;
            existing
        } else {
            let id = hub_to_facts.len();
            hub_to_facts.push(Vec::new());
            hub_seen_fact.push(idx);
            hub_index.insert(key, id);
            id
        };
        hub_to_facts[hub_id].push(idx);
        fact_hubs.push(hub_id);
    }

    if seeds.is_empty() || candidates.is_empty() {
        return Vec::new();
    }
    let damping = damping.clamp(0.0, 0.99);
    let seed_ids: HashSet<&super::FactId> = seeds.iter().map(|f| &f.id).collect();
    let max_facts = seeds.len() + candidates.len();
    let mut facts: Vec<&Fact> = Vec::with_capacity(max_facts);
    let mut fact_index: HashMap<&super::FactId, usize> = HashMap::with_capacity(max_facts);
    for fact in seeds.iter().chain(candidates.iter()) {
        if !fact_index.contains_key(&fact.id) {
            let idx = facts.len();
            fact_index.insert(&fact.id, idx);
            facts.push(fact);
        }
    }
    let n = facts.len();
    // Intern each hub (normalized entity or source episode) to a dense usize ID.
    let mut hub_index: HashMap<HubKey<'_>, usize> = HashMap::with_capacity(n);
    let mut hub_to_facts: Vec<Vec<usize>> = Vec::with_capacity(n);
    let mut hub_seen_fact: Vec<usize> = Vec::with_capacity(n);
    let mut fact_to_hubs: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (idx, fact) in facts.iter().enumerate() {
        let fact_hubs = &mut fact_to_hubs[idx];
        for entity in &fact.entities {
            let trimmed = entity.trim();
            if trimmed.is_empty() || is_self_label(trimmed) {
                continue;
            }
            let norm: Cow<'_, str> = if trimmed
                .bytes()
                .all(|b| b.is_ascii() && !b.is_ascii_uppercase())
            {
                Cow::Borrowed(trimmed)
            } else {
                Cow::Owned(trimmed.to_lowercase())
            };
            intern_hub(
                HubKey::Entity(norm),
                idx,
                &mut hub_index,
                &mut hub_to_facts,
                &mut hub_seen_fact,
                fact_hubs,
            );
        }
        if let Some(source) = &fact.source {
            intern_hub(
                HubKey::Source(source.0.as_str()),
                idx,
                &mut hub_index,
                &mut hub_to_facts,
                &mut hub_seen_fact,
                fact_hubs,
            );
        }
    }
    drop(hub_index);
    drop(hub_seen_fact);

    let mut p = vec![0.0_f32; n];
    #[allow(clippy::cast_precision_loss, reason = "seed counts are tiny")]
    let seed_mass = 1.0 / seeds.len() as f32;
    for seed in seeds {
        if let Some(&idx) = fact_index.get(&seed.id) {
            p[idx] += seed_mass;
        }
    }
    let mut rank = p.clone();
    let mut next = vec![0.0_f32; n];
    let mut hub_mass = vec![0.0_f32; hub_to_facts.len()];
    let steps = iterations.clamp(1, 8);
    for _ in 0..steps {
        hub_mass.fill(0.0);
        for (idx, hubs) in fact_to_hubs.iter().enumerate() {
            if hubs.is_empty() || rank[idx] == 0.0 {
                continue;
            }
            #[allow(clippy::cast_precision_loss, reason = "degree counts are tiny")]
            let share = rank[idx] / hubs.len() as f32;
            for &hub_id in hubs {
                hub_mass[hub_id] += share;
            }
        }
        for (dst, &base) in next.iter_mut().zip(&p) {
            *dst = (1.0 - damping) * base;
        }
        for (hub_id, &mass) in hub_mass.iter().enumerate() {
            if mass == 0.0 {
                continue;
            }
            let neighbors = &hub_to_facts[hub_id];
            if !neighbors.is_empty() {
                #[allow(clippy::cast_precision_loss, reason = "degree counts are tiny")]
                let share = damping * mass / neighbors.len() as f32;
                for &idx in neighbors {
                    next[idx] += share;
                }
            }
        }
        std::mem::swap(&mut rank, &mut next);
    }
    let mut scored: Vec<(super::FactId, f32)> = candidates
        .iter()
        .filter(|fact| !seed_ids.contains(&fact.id))
        .filter_map(|fact| {
            fact_index
                .get(&fact.id)
                .map(|&idx| (fact.id.clone(), rank[idx]))
        })
        .collect();
    scored.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.0.cmp(&b.0.0))
    });
    scored
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EpisodeId, FactId, MemoryExtraction};
    #[test]
    fn search_batches_are_bounded_and_validate_every_query() {
        let query = MemorySearch {
            text: "tea".into(),
            ..Default::default()
        };
        assert!(validate_memory_searches(&[]).is_err());
        assert!(validate_memory_searches(&vec![query.clone(); 4]).is_ok());
        assert!(validate_memory_searches(&vec![query.clone(); 5]).is_err());
        let invalid = MemorySearch {
            text: "x".repeat(4097),
            ..query.clone()
        };
        assert!(validate_memory_searches(&[query, invalid]).is_err());
    }
    fn pair() -> (Fact, Episode) {
        let source = Episode {
            id: EpisodeId("episode:1".into()),
            session_id: "earlier-chat".into(),
            kind: EpisodeKind::UserMessage,
            content: "I prefer tea".into(),
            occurred_at: Timestamp(1),
        };
        let fact = Fact {
            id: FactId("fact:1".into()),
            content: "User prefers tea".into(),
            entities: vec!["User".into()],
            source: Some(source.id.clone()),
            replaces: None,
            extraction: Some(MemoryExtraction {
                model: "test".into(),
                evidence: source.content.clone(),
            }),
            created_at: Timestamp(10),
            valid_at: Some(Timestamp(2)),
            invalid_at: None,
            expired_at: None,
            stopped_at: None,
        };
        (fact, source)
    }
    #[test]
    fn stopwords_table_is_strictly_sorted_and_unique() {
        for pair in STOPWORDS.windows(2) {
            assert!(
                pair[0] < pair[1],
                "STOPWORDS out of order or duplicated: {:?} vs {:?}",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn score_related_ppr_ranks_shared_entities_and_sources_deterministically() {
        let (mut seed, _) = pair();
        seed.entities = vec!["User".into(), "Mira".into(), "Lisbon".into()];
        let (mut both, _) = about("both", "Mira visited Lisbon", &["mira", "LISBON"], 2, false);
        both.source = seed.source.clone();
        let (one, _) = about("one", "Mira called", &["Mira", "mira"], 3, false);
        let (none, _) = about("none", "Unrelated note", &["Nora"], 4, false);
        let scored = score_related_ppr(&[seed], &[none, one, both], 0.85, 2);
        assert_eq!(scored.len(), 3);
        assert_eq!(scored[0].0.0, "fact:both");
        assert_eq!(scored[1].0.0, "fact:one");
        assert_eq!(scored[2].0.0, "fact:none");
        assert!(scored[0].1 > scored[1].1);
        assert!(scored[1].1 > scored[2].1);
        assert_eq!(scored[2].1, 0.0);
    }

    #[test]
    fn queries_abstain_on_function_words_and_preserve_temporal_entity_filters() {
        let mut search = MemorySearch {
            text: "What do I prefer with tea? tea".into(),
            ..Default::default()
        };
        assert_eq!(search.terms(), vec!["prefer", "tea"]);
        assert_eq!(
            MemorySearch {
                text: "What do I?".into(),
                ..Default::default()
            }
            .terms(),
            Vec::<String>::new()
        );
        // Multilingual stopwords are filtered too.
        assert_eq!(
            MemorySearch {
                text: "dans pour mit nicht sobre pero della também naar".into(),
                ..Default::default()
            }
            .terms(),
            Vec::<String>::new()
        );
        // Proper noun at word #12 survives salience-based truncation.
        let long = MemorySearch {
            text:
                "please help find quick small notes about green olive garden plans Reykjavik today"
                    .into(),
            ..Default::default()
        };
        let terms = long.terms();
        assert_eq!(terms.len(), 8);
        assert!(
            terms.contains(&"reykjavik".to_owned()),
            "expected proper noun 'reykjavik' in selected terms: {terms:?}"
        );
        search.entity = Some("User".into());
        search.valid_at = Some(Timestamp(5));
        let query = search.query("tea".into(), Timestamp(20));
        assert!(query.include_expired);
        assert_eq!(query.valid_at, Some(Timestamp(5)));
        assert_eq!(query.entity.as_deref(), Some("User"));
        search.text = "x".repeat(4097);
        assert!(search.validate().is_err());
    }
    #[test]
    fn the_size_check_agrees_with_the_written_size_at_the_exact_cap() {
        let value = vec!["Café ☕ \"quoted\"".to_owned(); 40];
        let written = serde_json::to_vec(&value).unwrap().len();
        assert!(fits_json(&value, written));
        assert!(fits_json(&value, written + 1));
        assert!(!fits_json(&value, written - 1));
        assert!(!fits_json(&value, 0));
    }

    #[test]
    fn the_running_size_is_the_written_size_after_every_kind_of_addition() {
        // Quotes, line breaks and accents are written longer than they are stored.
        let wording = "\"é\n".repeat(150);
        let mut context = MemoryContext::default();
        let (mut accepted, mut refused) = (0, 0);
        for index in 0..60_i64 {
            // A standing detail about the person has to be short to be taken.
            let text = if index % 5 == 2 {
                format!("User likes \"tea\" number {index}")
            } else {
                format!("{wording}{index}")
            };
            let (fact, source) = about(&index.to_string(), &text, &["User"], index, index % 2 == 0);
            let added = match index % 5 {
                0 => context.push(&fact, &source),
                1 => context.push_background(&fact, &source),
                2 => context.push_profile(&fact, &source),
                3 => context.push_group(GroupEvidence {
                    citation: format!("group:{index}"),
                    statement: text.clone(),
                    shared_by: "Mira".into(),
                    computer: "Laptop".into(),
                    shared_at: Timestamp(index),
                    valid_at: None,
                    disputed: false,
                    agreed_by: 1,
                    group_id: None,
                    group_name: None,
                }),
                _ => context.push_source(crate::MemorySourceEvidence {
                    citation: format!("source:{index}"),
                    source_id: source.id.clone(),
                    version: 1,
                    origin: crate::MemorySourceOrigin::LegacyUnknown,
                    scope: crate::MemorySourceScope::Unknown,
                    conversation: "earlier-chat".into(),
                    source_time: Timestamp(index),
                    start: 0,
                    end: text.len(),
                    quote: text.clone(),
                    support_changed: false,
                }),
            };
            if added {
                accepted += 1;
            } else {
                refused += 1;
            }
            let written = serde_json::to_vec(&context).unwrap().len();
            assert!(written <= MAX_MEMORY_CONTEXT_BYTES);
            assert_eq!(context.json_bytes(), written);
            // Set from outside between additions, as the search tool does.
            if index == 7 {
                context.notice = Some("Some \"saved\" details were left out.".into());
            }
            if index == 9 {
                context.notice = Some("Some 'saved' details were left out!!".into());
            }
        }
        assert!(accepted > 5, "{accepted}");
        assert!(refused > 5, "{refused}");
        assert_ne!(context.about_you, []);
        // What is left over really did not fit: the cap, not a count, refused it.
        let (fact, source) = about("last", &wording, &["User"], 99, false);
        let mut whole = MemoryContext::default();
        while whole.memories.len() < MAX_MEMORY_CONTEXT_ITEMS - 1 {
            let id = whole.memories.len().to_string();
            let (fact, source) = about(&id, &format!("{wording}{id}"), &["User"], 1, false);
            if !whole.push(&fact, &source) {
                break;
            }
        }
        let before = serde_json::to_vec(&whole).unwrap().len();
        let mut tried = whole.clone();
        let fitted = tried.push(&fact, &source);
        let mut written = whole.clone();
        written
            .memories
            .push(MemoryContext::grounded(&fact, &source).unwrap());
        let after = serde_json::to_vec(&written).unwrap().len();
        assert!(after > before);
        assert_eq!(fitted, after <= MAX_MEMORY_CONTEXT_BYTES);
    }

    #[test]
    fn related_queries_keep_scope_and_do_not_expand_self_or_missing_matches() {
        let (mut seed, _) = pair();
        seed.entities = vec![
            "user".into(),
            // "you" is the person too: it must not widen recall either.
            "You".into(),
            "Mira".into(),
            "Mira".into(),
            "Nora".into(),
            "Cedar".into(),
        ];
        let mut search = MemorySearch {
            text: "breakfast".into(),
            valid_at: Some(Timestamp(5)),
            known_at: Some(Timestamp(20)),
            ..Default::default()
        };
        let queries = search.related_queries(&[seed.clone()], Timestamp(30));
        assert_eq!(queries.len(), 2);
        assert_eq!(queries[0].entity.as_deref(), Some("Mira"));
        assert_eq!(queries[1].entity.as_deref(), Some("Nora"));
        for query in queries {
            assert_eq!(query.text, None);
            assert_eq!(query.limit, 8);
            assert_eq!(query.valid_at, Some(Timestamp(5)));
            assert_eq!(query.known_at, Some(Timestamp(20)));
            assert!(query.include_expired);
            assert!(query.validate().is_ok());
        }
        search.entity = Some("Mira".into());
        assert_eq!(
            search.related_queries(&[seed.clone()], Timestamp(30)).len(),
            1
        );
        search.entity = Some("user".into());
        assert_eq!(
            search.related_queries(&[seed.clone()], Timestamp(30)),
            Vec::<RecallQuery>::new()
        );
        search.entity = None;
        assert_eq!(
            search.related_queries(&[], Timestamp(30)),
            Vec::<RecallQuery>::new()
        );
        seed.stopped_at = Some(Timestamp(25));
        assert_eq!(
            search.related_queries(&[seed], Timestamp(30)),
            Vec::<RecallQuery>::new()
        );
    }

    #[test]
    fn related_context_is_bounded_source_preferred_and_temporally_valid() {
        let (mut seed, _) = pair();
        seed.entities = vec!["Mira".into()];
        let mut relationship = seed.clone();
        relationship.id.0 = "fact:relationship".into();
        relationship.entities.push("user".into());
        let mut other_source = relationship.clone();
        other_source.id.0 = "fact:other-source".into();
        other_source.source = Some(EpisodeId("episode:other".into()));
        let mut candidates = vec![
            other_source.clone(),
            seed.clone(),
            relationship.clone(),
            relationship.clone(),
        ];
        let mut extra = other_source.clone();
        extra.id.0 = "fact:third-context".into();
        candidates.push(extra);
        for id in [
            "withdrawn",
            "future",
            "expired",
            "unrelated",
            "no-source",
            "single-entity",
        ] {
            let mut fact = relationship.clone();
            fact.id.0 = id.into();
            match id {
                "withdrawn" => fact.stopped_at = Some(Timestamp(20)),
                "future" => fact.valid_at = Some(Timestamp(100)),
                "expired" => {
                    fact.invalid_at = Some(Timestamp(20));
                    fact.expired_at = Some(Timestamp(25));
                }
                "unrelated" => fact.entities = vec!["Nora".into(), "user".into()],
                "no-source" => fact.source = None,
                "single-entity" => {
                    fact.entities = vec!["Mira".into(), "Mira".into(), String::new()];
                }
                _ => unreachable!(),
            }
            candidates.push(fact);
        }
        let search = MemorySearch::default();
        assert_eq!(
            search.related_facts(&[seed.clone()], candidates, Timestamp(50)),
            vec![relationship.clone(), other_source]
        );
        assert_eq!(
            search.related_facts(&[], vec![relationship.clone()], Timestamp(50)),
            Vec::<Fact>::new()
        );
        relationship.invalid_at = Some(Timestamp(30));
        relationship.expired_at = Some(Timestamp(40));
        let historical = MemorySearch {
            valid_at: Some(Timestamp(35)),
            known_at: Some(Timestamp(25)),
            ..Default::default()
        };
        let earlier = historical.related_facts(&[seed], vec![relationship], Timestamp(50));
        assert_eq!(earlier.len(), 1);
        assert_eq!(earlier[0].invalid_at, None);
        assert_eq!(earlier[0].expired_at, None);
    }

    #[test]
    fn current_future_historical_and_known_time_are_distinct() {
        let (mut fact, _) = pair();
        let mut query = MemorySearch::default();
        assert!(!query.accepts(&fact, Timestamp(1)));
        assert!(query.accepts(&fact, Timestamp(20)));
        fact.invalid_at = Some(Timestamp(30));
        fact.expired_at = Some(Timestamp(40));
        assert!(!query.accepts(&fact, Timestamp(50)));
        query.valid_at = Some(Timestamp(20));
        assert!(query.accepts(&fact, Timestamp(50)));
        query.known_at = Some(Timestamp(5));
        assert!(!query.accepts(&fact, Timestamp(50)));
        query.known_at = Some(Timestamp(45));
        assert!(!query.accepts(&fact, Timestamp(50)));
        query.known_at = Some(Timestamp(25));
        assert!(query.accepts(&fact, Timestamp(50)));
        query.valid_at = Some(Timestamp(35));
        assert!(
            query.accepts(&fact, Timestamp(50)),
            "the correction was not known yet"
        );
        let historical = query.as_known(fact);
        assert!(historical.is_current());
    }

    #[test]
    fn withdrawn_evidence_cannot_reappear_at_an_earlier_known_or_valid_time() {
        let (mut fact, source) = pair();
        fact.stopped_at = Some(Timestamp(50));
        let query = MemorySearch {
            text: "tea".into(),
            valid_at: Some(Timestamp(5)),
            known_at: Some(Timestamp(15)),
            ..Default::default()
        };
        assert!(!query.accepts(&fact, Timestamp(100)));
        assert!(!query.as_known(fact.clone()).is_current());
        assert!(!MemoryContext::default().push(&fact, &source));
    }
    #[test]
    fn background_is_current_grounded_deduplicated_and_bounded() {
        let (mut fact, mut source) = pair();
        let mut context = MemoryContext::default();
        assert!(context.push_background(&fact, &source));
        assert!(!context.push_background(&fact, &source));
        assert_eq!(context.memories, Vec::new());
        assert_eq!(context.background[0].citation, "memory:fact:1");
        context.background.clear();
        assert!(context.push(&fact, &source));
        assert!(!context.push_background(&fact, &source));
        let mut context = MemoryContext::default();
        fact.expired_at = Some(Timestamp(30));
        assert!(!context.push_background(&fact, &source));
        fact.expired_at = None;
        fact.stopped_at = Some(Timestamp(30));
        assert!(!context.push_background(&fact, &source));
        fact.stopped_at = None;
        source.kind = EpisodeKind::AgentMessage;
        assert!(!context.push_background(&fact, &source));
        source.kind = EpisodeKind::UserMessage;
        for index in 0..50 {
            fact.id.0 = format!("fact:{index}");
            context.push_background(&fact, &source);
        }
        assert_eq!(context.background.len(), MAX_BACKGROUND_ITEMS);
        assert!(serde_json::to_vec(&context.background).unwrap().len() <= MAX_BACKGROUND_BYTES);
        assert!(serde_json::to_vec(&context).unwrap().len() <= MAX_MEMORY_CONTEXT_BYTES);
        let mut context = MemoryContext::default();
        fact.content = "\\".repeat(2048);
        source.content = fact.content.clone();
        fact.extraction = None;
        assert!(!context.push_background(&fact, &source));
        assert_eq!(context.background, Vec::new());
    }

    #[test]
    fn background_query_preserves_entity_scope_and_omits_historical_reads() {
        let mut search = MemorySearch {
            text: "different words".into(),
            entity: Some("Mira".into()),
            ..Default::default()
        };
        let query = search.background_query(Timestamp(80)).unwrap();
        assert_eq!(query.entity.as_deref(), Some("Mira"));
        assert_eq!(query.valid_at, Some(Timestamp(80)));
        assert_eq!(query.limit, MAX_BACKGROUND_ITEMS);
        assert!(query.text.is_none());
        assert!(!query.include_expired);
        search.valid_at = Some(Timestamp(40));
        assert!(search.background_query(Timestamp(80)).is_none());
        search.valid_at = None;
        search.known_at = Some(Timestamp(40));
        assert!(search.background_query(Timestamp(80)).is_none());
    }

    #[test]
    fn context_requires_user_evidence_and_bounds_actual_json() {
        let (mut fact, mut source) = pair();
        let mut context = MemoryContext::default();
        assert!(context.push(&fact, &source));
        assert!(!context.push(&fact, &source));
        assert_eq!(context.memories[0].citation, "memory:fact:1");
        source.kind = EpisodeKind::AgentMessage;
        fact.id.0 = "fact:2".into();
        assert!(!context.push(&fact, &source));
        source.kind = EpisodeKind::UserMessage;
        source.content = "different source".into();
        assert!(!context.push(&fact, &source));
        source.content = "I prefer tea".into();
        for index in 2..50 {
            fact.id.0 = format!("fact:{index}");
            context.push(&fact, &source);
        }
        assert_eq!(context.memories.len(), MAX_MEMORY_CONTEXT_ITEMS);
        assert!(serde_json::to_vec(&context).unwrap().len() <= MAX_MEMORY_CONTEXT_BYTES);
        let mut context = MemoryContext::default();
        fact.content = "\\".repeat(2048);
        source.content = fact.content.clone();
        fact.extraction = None;
        for index in 0..20 {
            fact.id.0 = format!("fact:{index}");
            context.push(&fact, &source);
        }
        assert!(context.memories.len() < MAX_MEMORY_CONTEXT_ITEMS);
        assert!(serde_json::to_vec(&context).unwrap().len() <= MAX_MEMORY_CONTEXT_BYTES);
    }

    #[test]
    fn personal_statement_is_recalled_from_another_chat_and_chatter_is_not_saved() {
        use super::super::{MemoryInput, NewEpisode, parse_memory_candidates};

        let vegan = Episode {
            id: EpisodeId("episode:vegan".into()),
            session_id: "chat-a".into(),
            kind: EpisodeKind::UserMessage,
            content: "I am vegan".into(),
            occurred_at: Timestamp(10),
        };
        let saved = parse_memory_candidates(
            &vegan,
            r#"{"memories":[{"content":"User is vegan","evidence":"I am vegan","entities":["user"],"valid_at":null,"replaces":null}]}"#,
            &[],
        )
        .unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].evidence, "I am vegan");

        let weather = Episode {
            id: EpisodeId("episode:weather".into()),
            session_id: "chat-a".into(),
            kind: EpisodeKind::UserMessage,
            content: "The weather is lovely today".into(),
            occurred_at: Timestamp(11),
        };
        let chatter = parse_memory_candidates(&weather, r#"{"memories":[]}"#, &[]).unwrap();
        assert!(
            chatter.is_empty(),
            "a non-personal aside produces no lasting fact"
        );
        assert!(
            parse_memory_candidates(
                &weather,
                r#"{"memories":[{"content":"User likes rain","evidence":"I love rain","entities":["user"],"valid_at":null,"replaces":null}]}"#,
                &[],
            )
            .is_err(),
            "a quote that is not in the message is refused"
        );
        let agent = MemoryInput {
            key: "helper".into(),
            episode: NewEpisode {
                session_id: "chat-a".into(),
                kind: EpisodeKind::AgentMessage,
                content: "I am vegan".into(),
                occurred_at: Timestamp(12),
            },
        };
        assert!(agent.validate().is_err());

        let fact = Fact {
            id: FactId("fact:vegan".into()),
            content: saved[0].content.clone(),
            entities: saved[0].entities.clone(),
            source: Some(vegan.id.clone()),
            replaces: None,
            extraction: Some(MemoryExtraction {
                model: "test".into(),
                evidence: saved[0].evidence.clone(),
            }),
            created_at: Timestamp(20),
            valid_at: None,
            invalid_at: None,
            expired_at: None,
            stopped_at: None,
        };
        let later = MemorySearch {
            text: "Am I vegan?".into(),
            ..Default::default()
        };
        assert!(later.terms().iter().any(|term| term == "vegan"));
        assert!(later.accepts(&fact, Timestamp(30)));
        let mut context = MemoryContext::default();
        assert!(context.push(&fact, &vegan));
        assert_eq!(context.memories[0].quote, "I am vegan");
        assert_eq!(context.memories[0].conversation, "chat-a");
        assert_eq!(context.memories[0].citation, "memory:fact:vegan");
        assert_eq!(context.memories[0].source_id, "episode:vegan");

        let mut crowded = context.clone();
        let mut extra = fact.clone();
        let mut extra_source = vegan.clone();
        for index in 0..30 {
            extra.id.0 = format!("fact:extra-{index}");
            extra_source.id.0 = extra.id.0.clone();
            extra.source = Some(extra_source.id.clone());
            extra.content = format!("User is vegan note {index}");
            extra.extraction = Some(MemoryExtraction {
                model: "test".into(),
                evidence: vegan.content.clone(),
            });
            extra_source.content = vegan.content.clone();
            crowded.push(&extra, &extra_source);
        }
        assert!(crowded.memories.len() <= MAX_MEMORY_CONTEXT_ITEMS);
        assert!(serde_json::to_vec(&crowded).unwrap().len() <= MAX_MEMORY_CONTEXT_BYTES);

        let mut withdrawn = fact.clone();
        withdrawn.stopped_at = Some(Timestamp(40));
        assert!(!later.accepts(&withdrawn, Timestamp(50)));
        assert!(!MemoryContext::default().push(&withdrawn, &vegan));

        let corrected = parse_memory_candidates(
            &vegan,
            r#"{"memories":[{"content":"User is vegan","evidence":"I am vegan","entities":["user"],"valid_at":null,"replaces":"fact:vegan"}]}"#,
            &[FactId("fact:vegan".into())],
        )
        .unwrap();
        assert_eq!(
            corrected[0].replaces.as_ref().map(|id| id.0.as_str()),
            Some("fact:vegan")
        );
        let mut ended = fact.clone();
        ended.invalid_at = Some(Timestamp(25));
        ended.expired_at = Some(Timestamp(25));
        assert!(!later.accepts(&ended, Timestamp(30)));
        assert_eq!(fact.content, "User is vegan");
    }

    fn about(id: &str, content: &str, entities: &[&str], at: i64, note: bool) -> (Fact, Episode) {
        let (mut fact, mut source) = pair();
        fact.id = FactId(format!("fact:{id}"));
        source.id = EpisodeId(format!("episode:{id}"));
        source.content = content.into();
        fact.source = Some(source.id.clone());
        fact.content = content.into();
        fact.entities = entities.iter().map(|&name| name.to_owned()).collect();
        fact.created_at = Timestamp(at);
        fact.valid_at = None;
        if note {
            fact.extraction = None;
            source.kind = EpisodeKind::Note;
        } else {
            fact.extraction = Some(MemoryExtraction {
                model: "test".into(),
                evidence: content.into(),
            });
        }
        (fact, source)
    }

    #[test]
    fn profile_keeps_only_current_details_about_the_person_with_notes_first() {
        assert!(is_self_label(" User ") && is_self_label("you") && !is_self_label("Mira"));
        let (name, _) = about("name", "Call me Sam", &["user"], 5, false);
        let (sister, _) = about("sister", "My sister Mira", &["User", "Mira"], 7, false);
        let (note, _) = about("note", "I am vegetarian", &[], 1, true);
        let (other, _) = about("other", "Mira likes jazz", &["Mira"], 9, false);
        let (mut old, _) = about("old", "I live in Rome", &["user"], 8, false);
        old.invalid_at = Some(Timestamp(9));
        old.expired_at = Some(Timestamp(9));
        let (mut stopped, _) = about("stopped", "I like golf", &["user"], 8, false);
        stopped.stopped_at = Some(Timestamp(9));
        let (mut later, _) = about("later", "I will move", &["user"], 8, false);
        later.valid_at = Some(Timestamp(100));
        let ranked = rank_profile(
            vec![
                name.clone(),
                other,
                old,
                stopped,
                later,
                sister.clone(),
                note.clone(),
                name.clone(),
            ],
            Timestamp(50),
        );
        assert_eq!(ranked, vec![note, sister, name]);
    }

    #[test]
    fn profile_notes_take_at_most_half_the_first_places() {
        let mut candidates = Vec::new();
        for index in 0..30 {
            candidates.push(about(&format!("n{index}"), "note", &[], 100 + index, true).0);
            candidates.push(about(&format!("d{index}"), "detail", &["user"], index, false).0);
        }
        let ranked = rank_profile(candidates, Timestamp(1_000));
        assert_eq!(ranked.len(), MAX_PROFILE_ITEMS);
        let notes = ranked
            .iter()
            .filter(|fact| fact.extraction.is_none())
            .count();
        assert_eq!(notes, MAX_PROFILE_ITEMS / 2);
        assert!(
            ranked[..MAX_PROFILE_ITEMS / 2]
                .iter()
                .all(|fact| fact.extraction.is_none())
        );
        assert_eq!(ranked[0].id.0, "fact:n29", "newest note first");
        assert_eq!(ranked[MAX_PROFILE_ITEMS / 2].id.0, "fact:d29");
    }

    #[test]
    fn profile_details_are_grounded_bounded_and_never_repeat_direct_evidence() {
        let mut context = MemoryContext::default();
        let (name, name_source) = about("name", "Call me Sam", &["user"], 5, false);
        let (note, note_source) = about("note", "I am vegetarian", &[], 6, true);
        assert!(context.push_profile(&name, &name_source));
        assert!(!context.push_profile(&name, &name_source), "no duplicates");
        assert!(context.push_profile(&note, &note_source));
        assert!(context.about_you[1].their_words && !context.about_you[0].their_words);
        let json = serde_json::to_value(&context).unwrap();
        assert_eq!(json["about_you"][0]["statement"], "Call me Sam");
        assert!(json["about_you"][0].get("fact_id").is_none());
        assert!(json["about_you"][0].get("their_words").is_none());
        assert!(
            !context.push_background(&name, &name_source),
            "already in the profile"
        );

        let (other, other_source) = about("other", "Mira likes jazz", &["Mira"], 7, false);
        assert!(
            !context.push_profile(&other, &other_source),
            "not about the person"
        );
        let (mut unsupported, mut wrong) = about("bad", "I like tea", &["user"], 8, false);
        wrong.content = "I like coffee".into();
        assert!(
            !context.push_profile(&unsupported, &wrong),
            "quote must match"
        );
        unsupported.content = "x".repeat(MAX_PROFILE_STATEMENT_BYTES + 1);
        assert!(!context.push_profile(&unsupported, &wrong));

        let mut direct = MemoryContext::default();
        let (tea, tea_source) = about("tea", "I like tea", &["user"], 9, false);
        assert!(direct.push(&tea, &tea_source));
        assert!(
            !direct.push_profile(&tea, &tea_source),
            "shown once, as evidence"
        );

        let mut full = MemoryContext::default();
        for index in 0..i64::try_from(MAX_PROFILE_ITEMS).unwrap() + 5 {
            let text = format!(
                "I keep a detail number {index} with a longer statement {}",
                "z".repeat(150)
            );
            let (fact, source) = about(&format!("f{index}"), &text, &["user"], index, false);
            full.push_profile(&fact, &source);
        }
        assert!(full.about_you.len() <= MAX_PROFILE_ITEMS);
        assert!(serde_json::to_vec(&full.about_you).unwrap().len() <= MAX_PROFILE_BYTES);
    }
}
