//! The chats a paired phone looks at every few seconds: the list, and the one it has open.
//!
//! A chat is saved whole in one row, so reading the row is reading everything that was
//! said in it. What was read for the last look is therefore kept here, and only a chat
//! that was written since is read again.
//!
//! [`SurrealStore`] is the only one to write in `chat_thread`, and every such write goes
//! through [`SurrealStore::writing_chat`]. What is kept belongs to the opened database and
//! goes with it, so nothing of it is left when Sovra is locked.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use sovra_core::{ChatSummary, ChatThread, MemoryError, MemoryStore as _};
use surrealdb::types::SurrealValue;

use super::{ChatThreadRow, SurrealStore, backend};

#[cfg(test)]
pub(crate) mod tests;

/// What the last looks read, shared by the clones of one store.
#[derive(Clone, Default)]
pub(crate) struct ShownChats(Arc<Mutex<Shown>>);

#[derive(Default)]
struct Shown {
    /// Goes up whenever a write of any chat begins or ends.
    clock: u64,
    writes: HashMap<String, Writes>,
    list: Option<List>,
    open: Option<Arc<ChatThread>>,
}

/// The writes of one chat.
#[derive(Default)]
struct Writes {
    /// Stays above zero when the writer was dropped before it heard how it went: the
    /// database may still do it, so that chat is read each time from then on.
    going_on: usize,
    /// The clock when one last began or ended.
    last: u64,
}

/// The list as it was read when the clock stood at `at`.
#[derive(Clone)]
struct List {
    limit: usize,
    at: u64,
    chats: Arc<[ChatSummary]>,
}

/// A chat's place in the list.
#[derive(Debug, SurrealValue)]
struct PlaceRow {
    session_id: String,
    pinned: bool,
    updated_at: i64,
}

// Without what the chats say: a store may be named in a log.
impl std::fmt::Debug for ShownChats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShownChats").finish_non_exhaustive()
    }
}

impl ShownChats {
    fn lock(&self) -> MutexGuard<'_, Shown> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Writes {
    /// Whether what was read of the chat at `at` may no longer be what is saved.
    fn since(&self, at: u64) -> bool {
        self.going_on > 0 || self.last > at
    }
}

impl Shown {
    fn write_begins(&mut self, chat: &str) {
        self.clock += 1;
        let writes = self.writes.entry(chat.to_owned()).or_default();
        writes.going_on += 1;
        writes.last = self.clock;
        self.open.take_if(|open| open.id == chat);
    }

    fn write_ended(&mut self, chat: &str) {
        self.clock += 1;
        if let Some(writes) = self.writes.get_mut(chat) {
            writes.going_on -= 1;
            writes.last = self.clock;
        }
    }

    fn written_since(&self, at: u64) -> Vec<String> {
        let written = self.writes.iter().filter(|(_, writes)| writes.since(at));
        written.map(|(chat, _)| chat.clone()).collect()
    }
}

/// The list after the chats in `read` were written, when all they did is move to the top:
/// they were listed before, and are now the newest, each at a time of its own. Anything
/// else may bring in another chat, or put two of one time in another order.
fn moved_to_the_top(
    before: &[ChatSummary],
    read: &[ChatSummary],
    others: &[ChatSummary],
) -> Option<Vec<ChatSummary>> {
    let mut chats = read.to_vec();
    chats.sort_by_key(|chat| std::cmp::Reverse(chat.updated_at));
    let first_of_others = chats.len();
    chats.extend_from_slice(others);
    let listed_before = |chat: &ChatSummary| {
        let mut was = before.iter().filter(|was| was.id == chat.id);
        was.any(|was| was.pinned == chat.pinned)
    };
    let the_same_chats = chats.len() == before.len() && read.iter().all(listed_before);
    let each_newer_than_the_next = chats
        .windows(2)
        .take(first_of_others)
        .all(|pair| pair[0].updated_at > pair[1].updated_at);
    (the_same_chats && each_newer_than_the_next).then_some(chats)
}

impl SurrealStore {
    /// Does `write`, which changes what is saved of `chat`.
    pub(crate) async fn writing_chat<T>(&self, chat: &str, write: impl Future<Output = T>) -> T {
        self.shown.lock().write_begins(chat);
        let done = write.await;
        self.shown.lock().write_ended(chat);
        done
    }

    /// The chat as it is saved, read again only when it was written since the last look.
    pub(crate) async fn shown_chat(
        &self,
        chat: &str,
    ) -> Result<Option<Arc<ChatThread>>, MemoryError> {
        self.ensure_unlocked()?;
        let at = {
            let shown = self.shown.lock();
            if let Some(open) = shown.open.as_ref().filter(|open| open.id == chat) {
                return Ok(Some(Arc::clone(open)));
            }
            shown.clock
        };
        let read = self.chat_thread(chat).await?.map(Arc::new);
        let mut shown = self.shown.lock();
        if read.is_some() && !shown.writes.get(chat).is_some_and(|w| w.since(at)) {
            shown.open.clone_from(&read);
        }
        Ok(read)
    }

    /// The same chats in the same order as `list_chat_threads`.
    pub(crate) async fn shown_list(&self, limit: usize) -> Result<Arc<[ChatSummary]>, MemoryError> {
        self.ensure_unlocked()?;
        let (at, list, written) = {
            let shown = self.shown.lock();
            let list = shown.list.clone().filter(|list| list.limit == limit);
            let written = list.as_ref().map(|list| shown.written_since(list.at));
            (shown.clock, list, written.unwrap_or_default())
        };
        let chats = match list {
            Some(list) if written.is_empty() => return Ok(list.chats),
            Some(list) => {
                let kept = list.chats.iter().filter(|chat| !written.contains(&chat.id));
                let others: Vec<ChatSummary> = kept.cloned().collect();
                let read = self.read_summaries(&written).await?;
                match moved_to_the_top(&list.chats, &read, &others) {
                    Some(chats) => chats,
                    None => self.list_anew(limit, [others, read].concat()).await?,
                }
            }
            None => self.list_anew(limit, Vec::new()).await?,
        };
        let chats: Arc<[ChatSummary]> = chats.into();
        self.shown.lock().list = Some(List {
            limit,
            at,
            chats: Arc::clone(&chats),
        });
        Ok(chats)
    }

    /// `fields` of the chats a list of so many shows, newest first. `place` tells of a row
    /// whether the chat is pinned, and when it was updated.
    ///
    /// Pinned conversations are kept whatever their age: listing only the most recent ones
    /// made a pinned conversation unreachable once enough newer ones existed. Both reads
    /// walk the `updated_at` index; the rest of the list is the most recent of the others.
    pub(crate) async fn listed_chats<Row: SurrealValue>(
        &self,
        fields: &str,
        limit: usize,
        place: impl Fn(&Row) -> (bool, i64),
    ) -> Result<Vec<Row>, MemoryError> {
        let mut found = self
            .query(
                &format!(
                    "SELECT {fields} FROM chat_thread WHERE deleted_at IS NONE AND pinned = true \
                     ORDER BY updated_at DESC LIMIT $limit; \
                     SELECT {fields} FROM chat_thread WHERE deleted_at IS NONE \
                     ORDER BY updated_at DESC LIMIT $limit;"
                ),
                ("limit", i64::try_from(limit).unwrap_or(i64::MAX)),
            )
            .await?;
        let mut rows: Vec<Row> = found.take(0).map_err(|e| backend(&e))?;
        let recent: Vec<Row> = found.take(1).map_err(|e| backend(&e))?;
        for row in recent {
            if rows.len() >= limit {
                break;
            }
            if !place(&row).0 {
                rows.push(row);
            }
        }
        rows.sort_by_key(|row| std::cmp::Reverse(place(row).1));
        Ok(rows)
    }

    /// Finds out which chats are listed, and reads those that are not `known`.
    async fn list_anew(
        &self,
        limit: usize,
        known: Vec<ChatSummary>,
    ) -> Result<Vec<ChatSummary>, MemoryError> {
        let mut known: HashMap<String, ChatSummary> = known
            .into_iter()
            .map(|chat| (chat.id.clone(), chat))
            .collect();
        let places: Vec<PlaceRow> = self
            .listed_chats("session_id, pinned, updated_at", limit, |row: &PlaceRow| {
                (row.pinned, row.updated_at)
            })
            .await?;
        let missing: Vec<String> = places
            .iter()
            .filter(|place| !known.contains_key(&place.session_id))
            .map(|place| place.session_id.clone())
            .collect();
        for chat in self.read_summaries(&missing).await? {
            known.insert(chat.id.clone(), chat);
        }
        let mut chats: Vec<ChatSummary> = places
            .iter()
            .filter_map(|place| known.remove(&place.session_id))
            .collect();
        chats.sort_by_key(|chat| std::cmp::Reverse(chat.updated_at));
        Ok(chats)
    }

    /// Reads these chats whole, in this order, and leaves out those that are deleted.
    async fn read_summaries(&self, chats: &[String]) -> Result<Vec<ChatSummary>, MemoryError> {
        if chats.is_empty() {
            return Ok(Vec::new());
        }
        let rows: Vec<ChatThreadRow> = self
            .query(
                &format!(
                    "SELECT {} FROM chat_thread \
                     WHERE session_id IN $chats AND deleted_at IS NONE;",
                    ChatThreadRow::FIELDS
                ),
                ("chats", chats.to_vec()),
            )
            .await?
            .take(0)
            .map_err(|e| backend(&e))?;
        let mut rows: HashMap<String, ChatThreadRow> = rows
            .into_iter()
            .map(|row| (row.session_id.clone(), row))
            .collect();
        chats
            .iter()
            .filter_map(|chat| rows.remove(chat))
            .map(|row| Ok(ChatSummary::of(&row.into_thread()?)))
            .collect()
    }
}
