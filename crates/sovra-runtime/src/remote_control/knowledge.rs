//! Knowledge for a paired phone, answered from the stores and services and
//! never from the window, so it is there while the window is closed.
//!
//! What a phone changes takes the same way as a change at the computer: the
//! same queue, the same checks and the same events, so an open window shows it.

use std::{sync::Arc, time::Duration};

use async_channel::Sender;
use serde_json::Value;
use sovra_core::{
    Command, EpisodeId, Fact, FactId, MEMORY_REVIEW_SESSION, MemoryAction, MemoryConnectionReason,
    MemoryCorrection, MemoryError, MemoryListQuery, MemoryNote, MemoryPage, MemorySourceOrigin,
    MemoryStatus, MemoryStore, PeopleBook,
    file_index::{
        FileIndex, IndexCommand, IndexError, IndexStatus, IndexedRoot,
        graph::{GraphQuery, KnowledgeProposal},
    },
    knowledge_analysis::FindingKind,
    knowledge_search::{self, FoundAt},
    remote_control::{
        DataQuery, ErrorCode, KnowledgePart, PhoneKnowledgeChange, RemoteResponse,
        knowledge::{self as pages, FromChat, Home, MAX_ROWS, Original, Peek, Remembering},
    },
};

use super::refusal;
use crate::{
    file_index::Folders,
    knowledge_analysis::Searcher,
    memory_review::{MemoryChanges, NotChanged},
    models::RememberingSwitch,
    remembering::MemoryControl,
};

/// How long one part of the home page may take. Shorter than a whole answer
/// may, so that one slow part does not take the others with it.
const PART_TIMEOUT: Duration = Duration::from_secs(6);
/// Corrections followed from an old detail to the one that stands now.
const MAX_VERSIONS: usize = 8;
/// Pages of links read to find one with something in it.
const MAX_EMPTY_PAGES: usize = 10;
/// The store hands out the newest few questions. With this many there may be
/// older ones behind them.
const MOST_ASKED: usize = 8;
/// What the stores take for a search, in bytes.
const DETAIL_SEARCH_BYTES: usize = 512;
const LINK_SEARCH_BYTES: usize = 240;

const DETAILS_FAILED: &str = "Sovra could not read your saved details just now. Try again.";
const NO_DETAILS: &str = "Saved details are not available on this computer right now.";
const FOLDERS_FAILED: &str = "Sovra could not read your folders just now. Try again.";
const NO_FOLDERS: &str = "Folders are not available on this computer right now.";
const LINKS_FAILED: &str = "Sovra could not read how things connect just now. Try again.";
const WAITING_FAILED: &str = "Sovra could not read what waits for you just now. Try again.";
const LIST_CHANGED: &str = "This list changed on the computer. Open it again.";
const DETAIL_GONE: &str = "This detail is no longer here. Go back and look again.";
const FOLDER_GONE: &str = "This folder is no longer connected. Go back and look again.";
const PERSON_GONE: &str = "This person is no longer in the list. Go back and look again.";
const DETAIL_CHANGED: &str = "This detail changed on the computer. Read it again first.";
const ONLY_SAID: &str =
    "This is what you said in a chat, not a saved detail, so it cannot be changed here.";

/// Said when nobody can tell whether a change was made.
pub(super) const CHANGE_UNKNOWN: &str =
    "Sovra could not confirm this change. Look again before you send it once more.";

type Answer = Result<Value, Box<RemoteResponse>>;

fn unavailable(message: &str) -> Box<RemoteResponse> {
    refusal(ErrorCode::StorageUnavailable, message)
}

fn gone(message: &str) -> Box<RemoteResponse> {
    refusal(ErrorCode::InvalidRequest, message)
}

fn stale(message: &str) -> Box<RemoteResponse> {
    refusal(ErrorCode::StaleObservation, message)
}

fn not_here(error: &MemoryError) -> bool {
    matches!(
        error,
        MemoryError::NotFound(_) | MemoryError::InvalidInput(_)
    )
}

/// Everything Knowledge is made of. Each piece may be missing in a session.
#[derive(Clone)]
pub(crate) struct PhoneKnowledge {
    pub(crate) details: Option<Arc<dyn MemoryStore>>,
    pub(crate) changes: MemoryChanges,
    pub(crate) control: MemoryControl,
    /// `None` where there are no settings to save the choice in.
    pub(crate) switch: Option<RememberingSwitch>,
    pub(crate) folders: Option<Folders>,
    pub(crate) people: Arc<tokio::sync::RwLock<PeopleBook>>,
    pub(crate) searcher: Searcher,
    /// The way a press in the window takes.
    pub(crate) commands: Sender<Command>,
}

impl PhoneKnowledge {
    /// Answers what asks about Knowledge. `None` for anything else.
    pub(super) async fn answer(&self, query: &DataQuery) -> Option<RemoteResponse> {
        let answer = match query {
            DataQuery::Knowledge {} => Ok(self.home().await),
            DataQuery::KnowledgeList {
                part,
                query,
                after,
                past,
            } => {
                let words = query.as_deref().unwrap_or_default().trim();
                let after = after.as_deref();
                match part {
                    KnowledgePart::AboutYou => self.details(words, after, *past).await,
                    KnowledgePart::Folders => self.folders(words, after).await,
                    KnowledgePart::People => self.people(words, after).await,
                    KnowledgePart::Links => self.links(words, after).await,
                    KnowledgePart::Waiting => self.waiting(words, after).await,
                }
            }
            DataQuery::KnowledgeItem { part, id } => match part {
                KnowledgePart::AboutYou => self.detail(id).await,
                KnowledgePart::Folders => self.folder(id).await,
                KnowledgePart::People => self.person(id).await,
                KnowledgePart::Links | KnowledgePart::Waiting => {
                    Err(gone("This cannot be opened by itself."))
                }
            },
            DataQuery::KnowledgeSearch { query } => self.search(query).await,
            DataQuery::KnowledgeChange { change } => self.change(change).await,
            _ => return None,
        };
        Some(match answer {
            Ok(value) => RemoteResponse::Result { value },
            Err(response) => *response,
        })
    }

    fn store(&self) -> Result<&Arc<dyn MemoryStore>, Box<RemoteResponse>> {
        self.details.as_ref().ok_or_else(|| unavailable(NO_DETAILS))
    }

    fn remembering(&self) -> Remembering {
        let status = if self.details.is_some() {
            self.control.status()
        } else {
            MemoryStatus::Unavailable
        };
        Remembering {
            can_change: self.switch.is_some()
                && !matches!(status, MemoryStatus::Unavailable | MemoryStatus::Loading),
            status,
        }
    }

    // --- The home page -----------------------------------------------------

    async fn home(&self) -> Value {
        let (about_you, roots, waiting, links) = tokio::join!(
            in_time(self.newest(), DETAILS_FAILED),
            in_time(self.roots(), FOLDERS_FAILED),
            in_time(self.asked(), WAITING_FAILED),
            in_time(self.link_count(), LINKS_FAILED),
        );
        let folders: Peek = roots.map(|roots| {
            let rows = pages::first_to_look_at(&roots)
                .into_iter()
                .take(pages::HOME_ROWS)
                .map(|root| pages::folder(root, self.is_queued(&root.id)))
                .collect();
            (u64::try_from(roots.len()).ok(), rows)
        });
        // Read last, so that nobody waits for the slow parts to change it.
        let people = self.people.read().await;
        let faces = people
            .people
            .iter()
            .take(pages::HOME_PEOPLE)
            .map(pages::person)
            .collect();
        Home {
            remembering: self.remembering(),
            waiting: waiting.ok().map(|asked| asked.shown.len()),
            about_you,
            folders,
            people: Ok((u64::try_from(people.people.len()).ok(), faces)),
            links,
        }
        .page()
    }

    async fn newest(&self) -> Peek {
        let Some(store) = &self.details else {
            return Err(NO_DETAILS.into());
        };
        let page = store
            .list_memories(MemoryListQuery {
                limit: pages::HOME_ROWS,
                ..MemoryListQuery::default()
            })
            .await
            .map_err(|error| {
                tracing::warn!(%error, "a phone could not read the newest details");
                DETAILS_FAILED.to_owned()
            })?;
        let total = page
            .overview
            .as_ref()
            .and_then(|overview| u64::try_from(pages::detail_total(overview, false)).ok());
        Ok((total, pages::details(&page)))
    }

    /// How many links the files hold. `None` while they are not sorted.
    async fn link_count(&self) -> Result<Option<u64>, String> {
        if self.folders.is_none() {
            return Err(NO_FOLDERS.into());
        }
        let overview = self
            .read_folders(LINKS_FAILED, |store| {
                store
                    .automatic()
                    .map_or(Ok(None), |sorted| sorted.overview(None))
            })
            .await?;
        Ok(overview.map(|overview| {
            overview
                .counts
                .iter()
                .find(|(kind, _)| *kind == FindingKind::Relation)
                .map_or(0, |(_, count)| *count)
        }))
    }

    // --- Lists -------------------------------------------------------------

    async fn details(&self, words: &str, after: Option<&str>, past: bool) -> Answer {
        let store = self.store()?;
        let before = match after {
            Some(after) => Some(pages::detail_cursor(after).ok_or_else(|| stale(LIST_CHANGED))?),
            None => None,
        };
        let page = store
            .list_memories(MemoryListQuery {
                search: pages::within_bytes(words, DETAIL_SEARCH_BYTES).to_owned(),
                include_history: past,
                before,
                limit: MAX_ROWS,
                with_overview: words.is_empty(),
                ..MemoryListQuery::default()
            })
            .await
            .map_err(|error| {
                tracing::warn!(%error, "a phone could not read the saved details");
                unavailable(DETAILS_FAILED)
            })?;
        let rows = pages::details(&page);
        let total = match &page.overview {
            Some(overview) if words.is_empty() => Some(pages::detail_total(overview, past)),
            // Everything that was found is on this one page.
            _ if after.is_none() && page.next.is_none() => Some(rows.len()),
            _ => None,
        };
        let next = page.next.as_ref().map(pages::after_detail);
        Ok(pages::list(KnowledgePart::AboutYou, total, rows, next))
    }

    async fn folders(&self, words: &str, after: Option<&str>) -> Answer {
        let roots = self.roots().await.map_err(|error| unavailable(&error))?;
        let found = pages::folders_matching(&roots, words);
        let (page, next) = pages::page_of(&found, after, |root| root.id.as_str())
            .ok_or_else(|| stale(LIST_CHANGED))?;
        let rows = page
            .into_iter()
            .map(|root| pages::folder(root, self.is_queued(&root.id)))
            .collect();
        Ok(pages::list(
            KnowledgePart::Folders,
            Some(found.len()),
            rows,
            next,
        ))
    }

    async fn people(&self, words: &str, after: Option<&str>) -> Answer {
        let book = self.people.read().await;
        let found = book.search(words);
        let (page, next) = pages::page_of(&found, after, |person| person.id.as_str())
            .ok_or_else(|| stale(LIST_CHANGED))?;
        let rows = page.into_iter().map(pages::person).collect();
        Ok(pages::list(
            KnowledgePart::People,
            Some(found.len()),
            rows,
            next,
        ))
    }

    async fn links(&self, words: &str, after: Option<&str>) -> Answer {
        let text = pages::within_bytes(words, LINK_SEARCH_BYTES).to_owned();
        let mut query = GraphQuery {
            text: (!text.is_empty()).then_some(text),
            hops: 1,
            limit: MAX_ROWS,
            before: match after {
                Some(after) => Some(pages::link_cursor(after).ok_or_else(|| stale(LIST_CHANGED))?),
                None => None,
            },
            ..GraphQuery::default()
        };
        // A page can hold nothing but links whose files have changed since. A
        // phone is given the next one that has something to show.
        for _ in 0..MAX_EMPTY_PAGES {
            let asked = query.clone();
            let page = self
                .read_folders(LINKS_FAILED, move |store| match store.knowledge() {
                    Some(links) => links.query(&asked).map(Some),
                    None => Ok(None),
                })
                .await
                .map_err(|error| unavailable(&error))?;
            let Some(page) = page else {
                return Ok(pages::list(KnowledgePart::Links, None, vec![], None));
            };
            if page.relations.is_empty() && page.next.is_some() {
                query.before = page.next;
                continue;
            }
            let rows: Vec<Value> = page
                .relations
                .iter()
                .map(|link| pages::link(link, &page))
                .collect();
            let total = (after.is_none() && page.next.is_none()).then_some(rows.len());
            let next = page.next.as_ref().map(pages::after_link);
            return Ok(pages::list(KnowledgePart::Links, total, rows, next));
        }
        Err(unavailable(LINKS_FAILED))
    }

    async fn waiting(&self, words: &str, after: Option<&str>) -> Answer {
        let asked = self.asked().await.map_err(|error| unavailable(&error))?;
        let words = words.to_lowercase();
        let rows: Vec<(String, Value)> = asked
            .shown
            .iter()
            .map(|asked| (pages::waiting_id(asked), pages::waiting(asked)))
            .filter(|(_, row)| {
                ["sentence", "where", "wording"].iter().any(|part| {
                    row[part]
                        .as_str()
                        .is_some_and(|text| text.to_lowercase().contains(&words))
                })
            })
            .collect();
        let found: Vec<_> = rows.iter().collect();
        let (page, next) = pages::page_of(&found, after, |(id, _)| id.as_str())
            .ok_or_else(|| stale(LIST_CHANGED))?;
        let page = page.into_iter().map(|(_, row)| row.clone()).collect();
        Ok(pages::list(
            KnowledgePart::Waiting,
            Some(found.len()),
            page,
            next,
        ))
    }

    // --- One opened thing --------------------------------------------------

    async fn detail(&self, id: &str) -> Answer {
        let store = self.store()?;
        if let Some(record) = pages::record_of(id) {
            return self.record(store, &record, id).await;
        }
        let fact = match store.memory_fact(&FactId(id.to_owned())).await {
            Ok(fact) => fact,
            Err(error) if not_here(&error) => return Err(gone(DETAIL_GONE)),
            Err(error) => {
                tracing::warn!(%error, "a phone could not open a detail");
                return Err(unavailable(DETAILS_FAILED));
            }
        };
        let earlier = earlier(store, &fact).await;
        let (source, chat) = match &fact.source {
            Some(source) => self.background(store, source).await,
            None => (None, None),
        };
        let now = if fact.is_current() {
            None
        } else {
            standing_version(store, &fact.id).await
        };
        Ok(pages::opened_detail(
            &fact,
            source.as_ref(),
            &earlier,
            chat.as_ref(),
            now.as_ref(),
        ))
    }

    /// Something the person said, which a search found and no detail stands for.
    async fn record(&self, store: &Arc<dyn MemoryStore>, record: &EpisodeId, id: &str) -> Answer {
        let (Some(said), chat) = self.background(store, record).await else {
            return Err(gone(DETAIL_GONE));
        };
        let derived = from_record(store, record).await;
        Ok(pages::opened_record(
            id,
            &said,
            chat.as_ref(),
            &derived.facts,
        ))
    }

    /// The words the person said in a record and the chat they were said in. Words
    /// that were withdrawn, and words that were not the person's, are not shown.
    async fn background(
        &self,
        store: &Arc<dyn MemoryStore>,
        record: &EpisodeId,
    ) -> (Option<Original>, Option<FromChat>) {
        let Ok(found) = store.review_memory_source(record).await else {
            return (None, None);
        };
        let session = found.episode.session_id;
        let chat = if session.trim().is_empty() || session == MEMORY_REVIEW_SESSION {
            None
        } else {
            store.chat_thread(&session).await.ok().flatten()
        };
        let theirs = found.metadata.revoked_at.is_none()
            && found.metadata.origin == MemorySourceOrigin::UserStatement
            && !found.episode.content.trim().is_empty();
        (
            theirs.then_some(Original {
                words: found.episode.content,
                at: found.episode.occurred_at,
            }),
            chat.map(|chat| FromChat {
                // Projects that are not read yet say nothing.
                project: self
                    .control
                    .projects()
                    .current()
                    .and_then(|book| pages::project_of_chat(&book, &chat.id)),
                id: chat.id,
                title: chat.title,
            }),
        )
    }

    async fn folder(&self, id: &str) -> Answer {
        let roots = self.roots().await.map_err(|error| unavailable(&error))?;
        let root = roots
            .iter()
            .find(|root| root.id == id)
            .ok_or_else(|| gone(FOLDER_GONE))?;
        Ok(pages::opened_folder(root, self.is_queued(id)))
    }

    async fn person(&self, id: &str) -> Answer {
        let book = self.people.read().await;
        let person = book
            .people
            .iter()
            .find(|person| person.id == id)
            .ok_or_else(|| gone(PERSON_GONE))?;
        Ok(pages::opened_person(
            person,
            &book.possible_duplicates(id, pages::HOME_PEOPLE),
        ))
    }

    // --- Search ------------------------------------------------------------

    async fn search(&self, query: &str) -> Answer {
        let words = query.trim();
        let mut report = self.searcher.search(words).await;
        // What is saved can change while it is being searched. Once more then
        // reads it as it is now. Projects that did not open have been waited
        // for already, and a second wait would outlast the phone's patience.
        if report.is_err() && self.control.projects().current().is_some() {
            report = self.searcher.search(words).await;
        }
        let report = report.map_err(|error| {
            tracing::warn!(%error, "a phone's search failed");
            unavailable("Sovra could not search just now. Try again.")
        })?;
        let found = {
            let people = self.people.read().await;
            knowledge_search::found(words, &report, &people)
        };
        let mut rows = Vec::new();
        for found in found.iter().take(MAX_ROWS) {
            let detail = match (&found.at, &self.details) {
                (FoundAt::Record(record), Some(store)) => {
                    current_detail(store, record, words).await
                }
                _ => None,
            };
            rows.push(pages::hit(found, detail.as_deref()));
        }
        let roots = match &self.folders {
            Some(_) => self.roots().await.unwrap_or_default(),
            None => vec![],
        };
        let note = pages::search_note(
            &report.notices,
            &roots,
            self.details.is_none() || self.control.enabled(),
        );
        Ok(pages::found(query, &rows, note.as_deref()))
    }

    // --- Changes -----------------------------------------------------------

    async fn change(&self, change: &PhoneKnowledgeChange) -> Answer {
        match change {
            PhoneKnowledgeChange::Remember { text } => self.remember(text).await,
            PhoneKnowledgeChange::Correct { id, text } => self.correct(id, text).await,
            PhoneKnowledgeChange::Remove { id } => self.remove(id).await,
            PhoneKnowledgeChange::Remembering { on } => self.switch_remembering(*on).await,
            PhoneKnowledgeChange::Decide { id, yes } => self.decide(id, *yes).await,
            PhoneKnowledgeChange::ReadAgain { id } => self.read_again(id).await,
            PhoneKnowledgeChange::StopReading { id } => self.stop_reading(id).await,
        }
    }

    async fn remember(&self, text: &str) -> Answer {
        self.store()?;
        let new = self
            .changes
            .make(MemoryAction::Remember(MemoryNote {
                text: text.to_owned(),
            }))
            .await
            .map_err(|error| not_changed(&error, "Sovra could not save this. Try again."))?;
        Ok(pages::changed(
            "Saved. Sovra will remember this.",
            Some(&new.0),
        ))
    }

    /// The detail a change is about, as it stands now.
    async fn to_change(&self, id: &str) -> Result<Fact, Box<RemoteResponse>> {
        let store = self.store()?;
        if pages::record_of(id).is_some() {
            return Err(gone(ONLY_SAID));
        }
        match store.memory_fact(&FactId(id.to_owned())).await {
            Ok(fact) => Ok(fact),
            Err(error) if not_here(&error) => Err(stale(DETAIL_CHANGED)),
            Err(error) => {
                tracing::warn!(%error, "a phone could not read the detail it changes");
                Err(unavailable(DETAILS_FAILED))
            }
        }
    }

    async fn correct(&self, id: &str, text: &str) -> Answer {
        if !self.to_change(id).await?.is_current() {
            return Err(stale(DETAIL_CHANGED));
        }
        let made = self
            .changes
            .make(MemoryAction::Correct(MemoryCorrection {
                target: FactId(id.to_owned()),
                text: text.to_owned(),
            }))
            .await;
        match made {
            Ok(new) => Ok(pages::changed("Saved as a new version.", Some(&new.0))),
            // Somebody else was quicker, between the look and the change.
            Err(NotChanged::Refused(_)) if !self.to_change(id).await?.is_current() => {
                Err(stale(DETAIL_CHANGED))
            }
            Err(error) => Err(not_changed(
                &error,
                "Sovra could not save your correction. Try again.",
            )),
        }
    }

    async fn remove(&self, id: &str) -> Answer {
        const DONE: &str =
            "Sovra no longer uses this. The words and the chat stay on your computer.";
        let fact = self.to_change(id).await?;
        if fact.stopped_at.is_some() {
            return Ok(pages::changed(DONE, None));
        }
        if !fact.is_current() {
            return Err(stale(DETAIL_CHANGED));
        }
        match self
            .changes
            .make(MemoryAction::Remove(FactId(id.to_owned())))
            .await
        {
            Ok(_) => Ok(pages::changed(DONE, None)),
            Err(NotChanged::Refused(_)) if self.to_change(id).await?.stopped_at.is_some() => {
                Ok(pages::changed(DONE, None))
            }
            Err(error) => Err(not_changed(
                &error,
                "Sovra could not remove this. Try again.",
            )),
        }
    }

    async fn switch_remembering(&self, on: bool) -> Answer {
        let Some(switch) = self
            .switch
            .as_ref()
            .filter(|_| self.remembering().can_change)
        else {
            return Err(unavailable(
                "This switch cannot be changed on this computer right now.",
            ));
        };
        switch.set(on).await.map_err(|error| {
            tracing::warn!(%error, "a phone could not switch remembering");
            unavailable(if on {
                "Sovra could not save this choice, so remembering stays off. Try again."
            } else {
                "Sovra stopped remembering for now, but could not save this choice. Try again."
            })
        })?;
        Ok(pages::changed(
            if on {
                "Sovra remembers useful things from your chats."
            } else {
                "Sovra no longer remembers things from your chats. What is saved stays."
            },
            None,
        ))
    }

    async fn decide(&self, id: &str, yes: bool) -> Answer {
        const ANSWERED: &str = "This no longer waits for an answer.";
        let Some(folders) = self.folders.clone() else {
            return Err(unavailable(NO_FOLDERS));
        };
        let asked = self.asked().await.map_err(|error| unavailable(&error))?;
        let waits = asked.has(id);
        if !waits && !asked.maybe_more {
            return Ok(pages::changed(ANSWERED, None));
        }
        let Ok(number) = id.parse() else {
            return Ok(pages::changed(ANSWERED, None));
        };
        let decided = tokio::task::spawn_blocking(move || folders.review(number, yes))
            .await
            .map_err(|_| refusal(ErrorCode::OutcomeUnknown, CHANGE_UNKNOWN))?;
        if let Err(error) = decided {
            if !waits {
                // Answered already, or an older one that can no longer be
                // answered. The store does not say which.
                return Err(stale("This is not among what waits now. Look again."));
            }
            if !self
                .asked()
                .await
                .map_err(|error| unavailable(&error))?
                .has(id)
            {
                return Ok(pages::changed(ANSWERED, None));
            }
            tracing::warn!(%error, "a phone could not answer what waits");
            return Err(unavailable(if yes {
                "Sovra could not save this. The file it came from may have changed since. \
                     If so, say no and ask your helper to look at the file again."
            } else {
                "Sovra could not save your answer. Try again."
            }));
        }
        Ok(pages::changed(
            if yes {
                "Saved. It is on your map now."
            } else {
                "Sovra will not keep this."
            },
            None,
        ))
    }

    async fn read_again(&self, id: &str) -> Answer {
        self.connected(id).await?;
        if self.is_queued(id) {
            return Ok(pages::changed(
                "Sovra is already reading this folder.",
                None,
            ));
        }
        self.press(IndexCommand::Refresh {
            root_id: id.to_owned(),
        })?;
        Ok(pages::changed("Sovra is reading this folder again.", None))
    }

    async fn stop_reading(&self, id: &str) -> Answer {
        let root = self.connected(id).await?;
        let waits = root.status == IndexStatus::Pending && root.auto_refresh;
        if root.status != IndexStatus::Scanning && !waits && !self.is_queued(id) {
            return Ok(pages::changed("This folder is not being read.", None));
        }
        self.press(IndexCommand::Cancel {
            root_id: id.to_owned(),
        })?;
        Ok(pages::changed(
            "Sovra stops reading this folder. What it has read so far stays.",
            None,
        ))
    }

    /// An id from a phone only ever picks one of the connected folders.
    async fn connected(&self, id: &str) -> Result<IndexedRoot, Box<RemoteResponse>> {
        self.roots()
            .await
            .map_err(|error| unavailable(&error))?
            .into_iter()
            .find(|root| root.id == id)
            .ok_or_else(|| stale(FOLDER_GONE))
    }

    fn press(&self, command: IndexCommand) -> Result<(), Box<RemoteResponse>> {
        self.commands
            .try_send(Command::FileIndex(command))
            .map_err(|_| unavailable("Sovra is closing on the computer."))
    }

    // --- The folders' store, off the async threads -------------------------

    fn is_queued(&self, id: &str) -> bool {
        self.folders
            .as_ref()
            .is_some_and(|folders| folders.is_queued(id))
    }

    async fn read_folders<T: Send + 'static>(
        &self,
        problem: &str,
        read: impl FnOnce(&dyn FileIndex) -> Result<T, IndexError> + Send + 'static,
    ) -> Result<T, String> {
        let Some(folders) = &self.folders else {
            return Err(NO_FOLDERS.into());
        };
        let store = folders.store().clone();
        match tokio::task::spawn_blocking(move || read(store.as_ref())).await {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => {
                tracing::warn!(%error, "a phone could not read the folders");
                Err(problem.to_owned())
            }
            Err(error) => {
                tracing::warn!(%error, "reading the folders for a phone stopped");
                Err(problem.to_owned())
            }
        }
    }

    async fn roots(&self) -> Result<Vec<IndexedRoot>, String> {
        self.read_folders(FOLDERS_FAILED, |store| store.list())
            .await
    }

    /// What waits for a yes or no, from folders that are still connected.
    async fn asked(&self) -> Result<Asked, String> {
        self.read_folders(WAITING_FAILED, |store| {
            let asked = store
                .knowledge()
                .ok_or_else(|| IndexError("The questions of this store are missing.".into()))?
                .pending()?;
            // Read after the questions, so a folder removed meanwhile counts.
            let roots = store.list()?;
            Ok(Asked {
                maybe_more: asked.len() >= MOST_ASKED,
                shown: pages::still_waiting(&asked, &roots)
                    .into_iter()
                    .cloned()
                    .collect(),
            })
        })
        .await
    }
}

/// What waits for an answer now.
struct Asked {
    shown: Vec<KnowledgeProposal>,
    /// Older questions may wait behind the ones the store hands out.
    maybe_more: bool,
}

impl Asked {
    fn has(&self, id: &str) -> bool {
        self.shown
            .iter()
            .any(|asked| pages::waiting_id(asked) == id)
    }
}

async fn in_time<T>(
    read: impl Future<Output = Result<T, String>>,
    problem: &str,
) -> Result<T, String> {
    tokio::time::timeout(PART_TIMEOUT, read)
        .await
        .unwrap_or_else(|_| Err(problem.to_owned()))
}

fn not_changed(error: &NotChanged, problem: &str) -> Box<RemoteResponse> {
    match error {
        NotChanged::Busy => refusal(
            ErrorCode::Busy,
            "Sovra is busy saving. Nothing was changed. Try again shortly.",
        ),
        NotChanged::Unknown => refusal(ErrorCode::OutcomeUnknown, CHANGE_UNKNOWN),
        NotChanged::Refused(error) => {
            tracing::warn!(%error, "a phone's change was not made");
            unavailable(problem)
        }
    }
}

/// What a detail said before, newest first.
async fn earlier(store: &Arc<dyn MemoryStore>, fact: &Fact) -> Vec<Fact> {
    let mut before: Vec<Fact> = Vec::new();
    let mut next = fact.replaces.clone();
    while let Some(id) = next.take() {
        let seen = id == fact.id || before.iter().any(|earlier| earlier.id == id);
        if seen || before.len() == pages::MAX_EARLIER {
            break;
        }
        // The detail opens without its past rather than not at all.
        let Ok(earlier) = store.memory_fact(&id).await else {
            break;
        };
        next.clone_from(&earlier.replaces);
        before.push(earlier);
    }
    before
}

/// The details that came from one record, those of the past too.
async fn from_record(store: &Arc<dyn MemoryStore>, record: &EpisodeId) -> MemoryPage {
    store
        .list_memories(MemoryListQuery {
            source: Some(record.clone()),
            include_history: true,
            limit: sovra_core::MAX_MEMORY_PAGE,
            with_overview: false,
            ..MemoryListQuery::default()
        })
        .await
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "the details of a record could not be read");
            MemoryPage::default()
        })
}

/// The detail that stands now for a record a search found, following what has
/// been corrected since. `None` when no detail does.
async fn current_detail(
    store: &Arc<dyn MemoryStore>,
    record: &EpisodeId,
    words: &str,
) -> Option<String> {
    let page = from_record(store, record).await;
    if let Some(fact) = pages::best_detail(words, &page.facts) {
        return Some(fact.id.0.clone());
    }
    let corrected = page.facts.iter().find(|fact| fact.stopped_at.is_none())?;
    standing_version(store, &corrected.id)
        .await
        .map(|now| now.0)
}

/// The version of a corrected detail that stands today. `None` when its last
/// version does not stand any more, or cannot be read.
async fn standing_version(store: &Arc<dyn MemoryStore>, corrected: &FactId) -> Option<FactId> {
    let mut id = corrected.clone();
    for _ in 0..MAX_VERSIONS {
        let newer = store
            .memory_connections(&id)
            .await
            .ok()?
            .connections
            .into_iter()
            .find(|link| link.reason == MemoryConnectionReason::NewerVersion)?
            .fact;
        if newer.is_current() {
            return Some(newer.id);
        }
        id = newer.id;
    }
    None
}
