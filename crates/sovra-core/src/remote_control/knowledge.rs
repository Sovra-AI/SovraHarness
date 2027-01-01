//! Knowledge on a paired phone: what it may ask, what it may change, and how
//! the answers look. Pure; the runtime reads the stores and does the changes.
//!
//! What a phone may never do has no words here: adding or removing a folder,
//! choosing a search helper or an AI service, marking anything for training,
//! joining people, and sending somebody a message. An id from a phone is only
//! ever looked up. It is never a path.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    EpisodeId, Fact, FactId, MemoryCursor, MemoryStatus, Timestamp,
    file_index::{
        IndexStatus, IndexedRoot, content_terms,
        graph::{
            GraphCursor, GraphEndpoint, GraphPage, GraphRelation, GraphSource, KnowledgeProposal,
            ProposalState,
        },
        live::ScanPicture,
        ontology::group_digits,
        passage_wording,
    },
    knowledge_search::{Found, FoundAt, FoundGroup, WORDS},
    people::{Person, Reach},
    projects::ProjectBook,
    text_search::Needle,
};

use super::{DataQuery, WireError};

/// Most rows one list or search answers with.
pub const MAX_ROWS: usize = 40;
/// Most characters a phone may search for.
pub const MAX_QUERY_CHARS: usize = 200;
/// Most bytes one detail in a person's own words may take.
pub const MAX_DETAIL_BYTES: usize = 2048;
/// Details and folders the home page shows of its own.
pub const HOME_ROWS: usize = 3;
/// People the home page shows.
pub const HOME_PEOPLE: usize = 6;
/// Most earlier versions of one detail an answer carries.
pub const MAX_EARLIER: usize = 20;
const MAX_ID_BYTES: usize = 600;
const MAX_AFTER_BYTES: usize = 700;
/// Most characters of an original record, or of the wording behind a question.
const LONG_WORDING: usize = 4000;
/// Starts the id of something a person said that no saved detail came from.
const SAID: &str = "said:";

/// One part of Knowledge, as the home page shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnowledgePart {
    AboutYou,
    Folders,
    People,
    Links,
    Waiting,
}

/// Everything a phone may change in Knowledge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum PhoneKnowledgeChange {
    /// Saves the person's own words.
    Remember {
        text: String,
    },
    /// A new version of a detail. The earlier one is kept.
    Correct {
        id: String,
        text: String,
    },
    /// Forgets a detail and its corrected versions. The chat stays.
    Remove {
        id: String,
    },
    /// The switch "Remember things from my chats".
    Remembering {
        on: bool,
    },
    /// Answers one thing that waits for a yes or no.
    Decide {
        id: String,
        yes: bool,
    },
    ReadAgain {
        id: String,
    },
    StopReading {
        id: String,
    },
}

impl PhoneKnowledgeChange {
    pub fn validate(&self) -> Result<(), WireError> {
        let sound = match self {
            Self::Remember { text } => is_detail(text),
            Self::Correct { id, text } => is_id(id) && is_detail(text),
            Self::Remove { id }
            | Self::Decide { id, .. }
            | Self::ReadAgain { id }
            | Self::StopReading { id } => is_id(id),
            Self::Remembering { .. } => true,
        };
        if sound { Ok(()) } else { Err(WireError) }
    }
}

pub(super) fn validate(query: &DataQuery) -> Result<(), WireError> {
    let sound = match query {
        DataQuery::KnowledgeList {
            part,
            query,
            after,
            past,
        } => {
            query.as_deref().is_none_or(is_query)
                && after
                    .as_deref()
                    .is_none_or(|after| is_line(after, MAX_AFTER_BYTES))
                && (!past || *part == KnowledgePart::AboutYou)
        }
        DataQuery::KnowledgeItem { part, id } => {
            is_id(id)
                && match part {
                    KnowledgePart::AboutYou | KnowledgePart::Folders | KnowledgePart::People => {
                        true
                    }
                    KnowledgePart::Links | KnowledgePart::Waiting => false,
                }
        }
        DataQuery::KnowledgeSearch { query } => is_query(query) && !query.trim().is_empty(),
        DataQuery::KnowledgeChange { change } => return change.validate(),
        _ => true,
    };
    if sound { Ok(()) } else { Err(WireError) }
}

fn is_line(text: &str, most_bytes: usize) -> bool {
    !text.trim().is_empty() && text.len() <= most_bytes && !text.chars().any(char::is_control)
}

fn is_id(id: &str) -> bool {
    is_line(id, MAX_ID_BYTES)
}

fn is_query(query: &str) -> bool {
    query.chars().count() <= MAX_QUERY_CHARS && !query.chars().any(char::is_control)
}

fn is_detail(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= MAX_DETAIL_BYTES && !text.contains('\0')
}

/// The words of a search, cut between letters to what a store takes.
pub fn within_bytes(text: &str, most: usize) -> &str {
    let text = text.trim();
    let mut end = text.len().min(most);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].trim_end()
}

fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(most.saturating_sub(1)).collect();
    short.push('…');
    short
}

// ---------------------------------------------------------------------------
// Where the next page begins
// ---------------------------------------------------------------------------

pub fn after_detail(cursor: &MemoryCursor) -> String {
    format!("{}:{}", cursor.created_at.millis(), cursor.id.0)
}

pub fn detail_cursor(after: &str) -> Option<MemoryCursor> {
    let (at, id) = after.split_once(':')?;
    Some(MemoryCursor {
        created_at: Timestamp(at.parse().ok()?),
        id: FactId((!id.is_empty()).then(|| id.to_owned())?),
    })
}

pub fn after_link(cursor: &GraphCursor) -> String {
    format!("{}:{}", cursor.recorded_at, cursor.id)
}

pub fn link_cursor(after: &str) -> Option<GraphCursor> {
    let (at, id) = after.split_once(':')?;
    Some(GraphCursor {
        recorded_at: at.parse().ok()?,
        id: (!id.is_empty()).then(|| id.to_owned())?,
    })
}

/// One page of a list that is held whole, and where the next begins: after the
/// last row, by its id, so that a row added before it moves nothing. `None` when
/// the row the phone stopped at is no longer there.
pub fn page_of<'a, T>(
    rows: &[&'a T],
    after: Option<&str>,
    id: impl Fn(&T) -> &str,
) -> Option<(Vec<&'a T>, Option<String>)> {
    let from = match after {
        Some(after) => rows.iter().position(|row| id(row) == after)? + 1,
        None => 0,
    };
    let page: Vec<&T> = rows[from..].iter().take(MAX_ROWS).copied().collect();
    let next = (from + page.len() < rows.len())
        .then(|| page.last().map(|row| id(row).to_owned()))
        .flatten();
    Some((page, next))
}

/// `{"part", "total", "items", "next"}`.
pub fn list(
    part: KnowledgePart,
    total: Option<usize>,
    items: Vec<Value>,
    next: Option<String>,
) -> Value {
    json!({
        "part": part,
        "total": total,
        "items": Value::Array(items),
        "next": next.map_or(Value::Null, Value::String),
    })
}

// ---------------------------------------------------------------------------
// The home page
// ---------------------------------------------------------------------------

/// The switch "Remember things from my chats", as it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remembering {
    pub status: MemoryStatus,
    /// Whether there is a setting to change.
    pub can_change: bool,
}

impl Remembering {
    pub fn is_on(&self) -> bool {
        match self.status {
            MemoryStatus::WaitingForModel
            | MemoryStatus::Ready
            | MemoryStatus::Working
            | MemoryStatus::Failed(_) => true,
            MemoryStatus::Loading | MemoryStatus::Unavailable | MemoryStatus::Paused => false,
        }
    }
}

/// What one part of the home page holds, or the sentence that says why not.
pub type Peek = Result<(Option<u64>, Vec<Value>), String>;

/// Everything the home page shows.
#[derive(Debug)]
pub struct Home {
    pub remembering: Remembering,
    /// `None` when nobody knows.
    pub waiting: Option<usize>,
    pub about_you: Peek,
    pub folders: Peek,
    pub people: Peek,
    /// How many there are. `None` while the files are not sorted yet.
    pub links: Result<Option<u64>, String>,
}

impl Home {
    pub fn page(self) -> Value {
        let part = |peek: Peek| match peek {
            Ok((total, items)) => json!({ "total": total, "items": items }),
            Err(problem) => json!({ "total": null, "items": [], "problem": problem }),
        };
        json!({
            "remembering": {
                "on": self.remembering.is_on(),
                "can_change": self.remembering.can_change,
                "words": self.remembering.status.label(),
            },
            "waiting": self.waiting,
            "about_you": part(self.about_you),
            "folders": part(self.folders),
            "people": part(self.people),
            "links": match self.links {
                Ok(total) => json!({ "total": total }),
                Err(problem) => json!({ "total": null, "problem": problem }),
            },
        })
    }
}

// ---------------------------------------------------------------------------
// About you
// ---------------------------------------------------------------------------

/// Where a detail comes from, in words that stand on their own.
pub fn from_chat(title: &str) -> Option<String> {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    (!title.is_empty()).then(|| format!("From the chat “{}”", cut(&title, 120)))
}

/// One saved detail. `chat` is the title of the chat it came from.
pub fn detail(fact: &Fact, chat: Option<&str>) -> Value {
    json!({
        "id": fact.id.0,
        "text": fact.content,
        "saved_ms": fact.created_at.millis().max(0),
        "current": fact.is_current(),
        "from": chat.and_then(from_chat),
    })
}

/// The details of one page, each with the chat it came from.
pub fn details(page: &crate::MemoryPage) -> Vec<Value> {
    page.facts
        .iter()
        .filter(|fact| !fact.content.trim().is_empty())
        .map(|fact| {
            let chat = page.chats.iter().find(|chat| chat.fact == fact.id);
            detail(fact, chat.map(|chat| chat.title.as_str()))
        })
        .collect()
}

/// How many details a whole list holds. A search is not counted.
pub fn detail_total(overview: &crate::MemoryOverview, past: bool) -> usize {
    if past {
        overview.current + overview.history + overview.stopped
    } else {
        overview.current
    }
}

/// The words a detail was learned from, and when they were said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Original {
    pub words: String,
    pub at: Timestamp,
}

/// The chat a detail came from, while that chat is still there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FromChat {
    pub id: String,
    pub title: String,
    /// The project that lists this chat, while that project can be opened.
    pub project: Option<String>,
}

/// The project a chat is opened through. A project that was put away opens
/// nothing any more.
pub fn project_of_chat(book: &ProjectBook, chat: &str) -> Option<String> {
    book.of_chat(chat)
        .filter(|project| project.is_active())
        .map(|project| project.id.clone())
}

fn with_background(
    mut row: Value,
    source: Option<&Original>,
    earlier: &[Fact],
    chat: Option<&FromChat>,
    now: Option<&FactId>,
    can_change: bool,
) -> Value {
    row["source"] = source.map_or(Value::Null, |source| {
        json!({
            "words": cut(source.words.trim(), LONG_WORDING),
            "saved_ms": source.at.millis().max(0),
        })
    });
    row["earlier"] = earlier.iter().map(|fact| detail(fact, None)).collect();
    row["chat"] = chat.map_or(
        Value::Null,
        |chat| json!({ "id": chat.id, "title": chat.title, "project": chat.project }),
    );
    row["now"] = now.map_or(Value::Null, |now| now.0.as_str().into());
    row["can_change"] = can_change.into();
    row
}

/// One opened detail. `earlier` is what it said before, newest first. `now` is
/// the version that stands today, when this one was corrected since.
pub fn opened_detail(
    fact: &Fact,
    source: Option<&Original>,
    earlier: &[Fact],
    chat: Option<&FromChat>,
    now: Option<&FactId>,
) -> Value {
    with_background(
        detail(fact, chat.map(|chat| chat.title.as_str())),
        source,
        earlier,
        chat,
        now.filter(|_| !fact.is_current()),
        fact.is_current(),
    )
}

/// Something a person said that no saved detail stands for. It opens like a
/// detail and cannot be changed. `current` is false when what was learned from
/// it has been corrected or removed since.
pub fn opened_record(
    id: &str,
    said: &Original,
    chat: Option<&FromChat>,
    derived: &[Fact],
) -> Value {
    let row = json!({
        "id": id,
        "text": cut(said.words.trim(), MAX_DETAIL_BYTES),
        "saved_ms": said.at.millis().max(0),
        "current": derived.is_empty() || derived.iter().any(Fact::is_current),
        "from": chat.and_then(|chat| from_chat(&chat.title)),
    });
    with_background(row, Some(said), &[], chat, None, false)
}

/// The id a phone opens an original record by.
pub fn record_id(record: &EpisodeId) -> String {
    format!("{SAID}{}", record.0)
}

pub fn record_of(id: &str) -> Option<EpisodeId> {
    id.strip_prefix(SAID)
        .filter(|record| !record.is_empty())
        .map(|record| EpisodeId(record.to_owned()))
}

/// Which current detail a search meant, when several came from one message: the
/// one that holds most of the words, the newest of equals.
pub fn best_detail<'a>(query: &str, details: &'a [Fact]) -> Option<&'a Fact> {
    let words: Vec<Needle> = content_terms(query)
        .iter()
        .map(|term| Needle::new(term))
        .collect();
    let held = |fact: &Fact| {
        words
            .iter()
            .filter(|word| word.found_in(&fact.content))
            .count()
    };
    details
        .iter()
        .filter(|fact| fact.is_current())
        .max_by_key(|fact| (held(fact), fact.created_at.millis()))
}

// ---------------------------------------------------------------------------
// Folders
// ---------------------------------------------------------------------------

fn needs_you(root: &IndexedRoot) -> bool {
    matches!(
        root.status,
        IndexStatus::Failed | IndexStatus::Interrupted | IndexStatus::Cancelled
    )
}

fn files_read(root: &IndexedRoot) -> Option<u64> {
    // Only a reading that finished says how many files there are.
    (root.status == IndexStatus::Ready)
        .then(|| root.progress.indexed.saturating_add(root.progress.reused))
}

/// One folder. `queued` is whether a reading of it waits for its turn.
pub fn folder(root: &IndexedRoot, queued: bool) -> Value {
    let waiting = ("waiting", "Waiting to be read".to_owned());
    let (state, words) = match root.status {
        IndexStatus::Scanning => ("reading", ScanPicture::of(&root.progress).count_line),
        IndexStatus::Pending
        | IndexStatus::Ready
        | IndexStatus::Cancelled
        | IndexStatus::Interrupted
        | IndexStatus::Failed
            if queued =>
        {
            waiting
        }
        IndexStatus::Pending if root.auto_refresh => waiting,
        IndexStatus::Pending => ("paused", "Paused".to_owned()),
        IndexStatus::Ready => (
            "read",
            match files_read(root) {
                Some(1) => "1 file read".to_owned(),
                Some(files) if files > 0 => format!("{} files read", group_digits(files)),
                _ => "Read".to_owned(),
            },
        ),
        IndexStatus::Cancelled | IndexStatus::Interrupted => {
            ("stopped", "Reading stopped".to_owned())
        }
        IndexStatus::Failed => ("failed", "Could not be read".to_owned()),
    };
    json!({
        "id": root.id,
        "name": root.path.file_name().map_or_else(
            || root.path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        ),
        "place": root.path.display().to_string(),
        "state": state,
        "words": words,
        "needs_you": needs_you(root) && !queued,
        "keeps_up": root.auto_refresh,
    })
}

pub fn opened_folder(root: &IndexedRoot, queued: bool) -> Value {
    let mut row = folder(root, queued);
    row["problems"] = json!(root.issues);
    row["files_read"] = json!(files_read(root));
    row["last_read_ms"] = json!(
        root.completed_at
            .map(|seconds| seconds.saturating_mul(1000))
    );
    row
}

/// The folders in the order the home page needs them: what wants the person's
/// eye, then what is being read, then the rest as they stand.
pub fn first_to_look_at(roots: &[IndexedRoot]) -> Vec<&IndexedRoot> {
    let mut roots: Vec<_> = roots.iter().collect();
    roots.sort_by_key(|root| match root.status {
        IndexStatus::Failed | IndexStatus::Interrupted | IndexStatus::Cancelled => 0,
        IndexStatus::Scanning | IndexStatus::Pending => 1,
        IndexStatus::Ready => 2,
    });
    roots
}

/// The folders whose name or place holds every word of `query`.
pub fn folders_matching<'a>(roots: &'a [IndexedRoot], query: &str) -> Vec<&'a IndexedRoot> {
    let words: Vec<Needle> = query.split_whitespace().map(Needle::new).collect();
    roots
        .iter()
        .filter(|root| {
            let place = root.path.display().to_string();
            words.iter().all(|word| word.found_in(&place))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// People
// ---------------------------------------------------------------------------

pub fn person(person: &Person) -> Value {
    let name = person.title();
    let ways: Vec<Value> = person
        .handles
        .iter()
        .filter(|handle| !handle.label.trim().is_empty())
        .map(|handle| {
            let kind = match handle.reach {
                Reach::Phone => "phone",
                Reach::WhatsApp => "whatsapp",
                Reach::Telegram => "telegram",
                Reach::Email => "email",
            };
            json!({ "kind": kind, "label": handle.label })
        })
        .collect();
    json!({
        "id": person.id,
        "name": if name.trim().is_empty() { "Saved person" } else { &name },
        "initials": person.initials(),
        "ways": ways,
    })
}

pub fn opened_person(found: &Person, maybe_same: &[&Person]) -> Value {
    let mut row = person(found);
    row["maybe_same"] = maybe_same
        .iter()
        .filter(|other| other.id != found.id)
        .map(|other| person(other))
        .collect();
    row
}

// ---------------------------------------------------------------------------
// Links, and what waits for a yes or no
// ---------------------------------------------------------------------------

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or(path)
}

/// "contacts.md", or "contacts.md and 2 more".
fn places<'a>(paths: impl Iterator<Item = &'a str>) -> String {
    let mut names: Vec<&str> = Vec::new();
    for name in paths.map(file_name) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    match names.as_slice() {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [first, rest @ ..] => format!("{first} and {} more", rest.len()),
    }
}

fn or_something(text: &str) -> String {
    let text = text.trim();
    if text.is_empty() { "Something" } else { text }.to_owned()
}

pub fn link(relation: &GraphRelation, page: &GraphPage) -> Value {
    let source =
        |id: u64| -> Option<&GraphSource> { page.sources.iter().find(|source| source.id == id) };
    let end = |endpoint: &GraphEndpoint| {
        or_something(match endpoint {
            GraphEndpoint::Entity(id) => page
                .entities
                .iter()
                .find(|entity| entity.id == *id)
                .map_or("", |entity| entity.label.as_str()),
            GraphEndpoint::Source(id) => source(*id).map_or("", |source| file_name(&source.path)),
        })
    };
    let words = relation.relation.display_name();
    json!({
        "id": relation.id,
        "from": end(&relation.subject),
        "words": if words.trim().is_empty() { "goes with" } else { &words },
        "to": end(&relation.object),
        "where": places(
            relation
                .evidence
                .iter()
                .filter_map(|id| source(*id))
                .map(|source| source.path.as_str()),
        ),
    })
}

/// What still waits for a person: unanswered, and only from folders that are
/// still connected. The wording of a folder that was removed is never shown.
pub fn still_waiting<'a>(
    proposals: &'a [KnowledgeProposal],
    roots: &[IndexedRoot],
) -> Vec<&'a KnowledgeProposal> {
    let connected = |id: &str| roots.iter().any(|root| root.id == id);
    proposals
        .iter()
        .filter(|proposal| {
            proposal.state == ProposalState::Pending
                && proposal.required_roots.iter().all(|id| connected(id))
                && proposal
                    .sources
                    .iter()
                    .all(|source| connected(&source.reference.root_id))
        })
        .collect()
}

pub fn waiting_id(proposal: &KnowledgeProposal) -> String {
    proposal.id.to_string()
}

/// One yes-or-no question. A yes saves every sentence, so every one is there,
/// with what it takes the place of.
pub fn waiting(proposal: &KnowledgeProposal) -> Value {
    let sentences: Vec<String> = proposal
        .draft
        .relations
        .iter()
        .map(|relation| {
            let said = relation.statement.trim();
            let before = relation.replaces.as_ref().and_then(|id| {
                proposal
                    .replaced_relations
                    .iter()
                    .find(|earlier| earlier.id == *id)
            });
            match before {
                Some(before) => format!("{said} (instead of: {})", before.statement.trim()),
                None => said.to_owned(),
            }
        })
        .filter(|sentence| !sentence.is_empty())
        .collect();
    let mut wording: Vec<&str> = Vec::new();
    for source in &proposal.sources {
        let words = passage_wording(&source.text).trim();
        if !words.is_empty() && !wording.contains(&words) {
            wording.push(words);
        }
    }
    json!({
        "id": waiting_id(proposal),
        "sentence": if sentences.is_empty() {
            or_something(&proposal.draft.title)
        } else {
            sentences.join("\n")
        },
        "where": places(proposal.sources.iter().map(|source| source.path.as_str())),
        "wording": cut(&wording.join("\n\n"), LONG_WORDING),
    })
}

// ---------------------------------------------------------------------------
// Search
// ---------------------------------------------------------------------------

/// One thing that was found. `detail` is the id a record about the person opens by.
pub fn hit(found: &Found, detail: Option<&str>) -> Value {
    let group = match found.group {
        FoundGroup::AboutYou => "about_you",
        FoundGroup::Files => "files",
        FoundGroup::People => "people",
        FoundGroup::Projects => "projects",
        FoundGroup::SavedWork => "saved_work",
    };
    let open = match &found.at {
        FoundAt::Record(record) => json!({
            "part": KnowledgePart::AboutYou,
            "id": detail.map_or_else(|| record_id(record), str::to_owned),
        }),
        FoundAt::File(reference) => {
            json!({ "part": KnowledgePart::Folders, "id": reference.root_id })
        }
        FoundAt::Person(id) => json!({ "part": KnowledgePart::People, "id": id }),
        FoundAt::Project(id) => json!({
            "project": id,
            "project_name": or_something(found.project_name().unwrap_or_default()),
        }),
        FoundAt::SavedWork { id, updated } => {
            json!({ "saved_work": id, "updated_at_ms": updated.millis() })
        }
    };
    json!({
        "group": group,
        "title": or_something(&found.title),
        "where": found.place,
        "words": cut(&found.words, WORDS),
        "open": open,
    })
}

/// What a search could not look through, in plain words. `notices` is what the
/// search reported: a part that failed starts with its name.
pub fn search_note(notices: &[String], roots: &[IndexedRoot], remembering: bool) -> Option<String> {
    let failed = |part: &str| {
        notices
            .iter()
            .any(|notice| notice.starts_with(&format!("{part} · ")))
    };
    let mut said = Vec::new();
    if failed("Folders") {
        said.push("Your folders could not be searched just now.");
    } else if roots
        .iter()
        .any(|root| root.status != IndexStatus::Ready || root.progress.failed > 0)
    {
        said.push("Some folders are not fully read, so something may be missing.");
    }
    if failed("About you") {
        said.push("Your saved details could not be searched just now.");
    } else if !remembering {
        said.push("Remembering is off, so your saved details were not searched.");
    }
    if failed("Artifacts") {
        said.push("Your saved work could not be searched just now.");
    }
    (!said.is_empty()).then(|| said.join(" "))
}

pub fn found(query: &str, items: &[Value], note: Option<&str>) -> Value {
    json!({ "query": query, "items": items, "note": note })
}

/// A change that was made. `id` is the new version of a corrected detail.
pub fn changed(message: &str, id: Option<&str>) -> Value {
    json!({ "ok": true, "message": message, "id": id })
}

#[cfg(test)]
#[path = "knowledge_tests.rs"]
mod tests;
