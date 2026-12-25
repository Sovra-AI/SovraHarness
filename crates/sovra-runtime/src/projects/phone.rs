//! Project reads and revision-checked edits for authenticated paired devices.
//! Source IDs are resolved against the active book, never as filesystem paths.
use super::{Meetings, Shared, meetings::Pending, recording};
use crate::artifacts::ArtifactRuntime;
use serde_json::Value;
use sovra_core::{
    projects::{Project, SourcePage, SourceView},
    remote_control::data::library::{self, Page},
};

pub(crate) const STALE: &str =
    "The project or document changed. Refresh the library and try again.";

pub(crate) struct Link {
    pub(crate) artifacts: ArtifactRuntime,
    pub(crate) id: String,
    pub(crate) revision: u64,
    pub(crate) updated_at_ms: i64,
    pub(crate) linked: bool,
}

impl Link {
    pub(super) async fn apply(self, shared: &Shared, project: &str) -> Result<u64, String> {
        let current = shared.gate.book().await?;
        let before = current
            .get(project)
            .filter(|p| p.is_active() && p.revision == self.revision)
            .ok_or(STALE)?;
        let mut next = (*current).clone();
        let saved = self
            .artifacts
            .set_project_link(
                &mut next,
                project,
                &self.id,
                self.linked,
                Some(self.updated_at_ms),
                crate::now(),
            )
            .map_err(|e| e.0)?;
        if before != &saved {
            Pending::publish(shared, next, &saved).await?;
        }
        Ok(saved.revision)
    }
}

impl Meetings {
    pub(crate) async fn chats(&self, project: &str, open: Option<&str>) -> Result<Value, String> {
        let book = self.book().await?;
        let owner = active(&book, project)?;
        let mut threads = Vec::new();
        if let Some(store) = &self.0.services.store {
            for id in owner.chats.iter().rev().take(super::MAX_LOADED_CHATS) {
                if let Some(thread) = store
                    .chat_thread(id)
                    .await
                    .map_err(|_| "Could not read project history.")?
                    && thread.is_active()
                    && !thread.is_untouched_draft()
                {
                    threads.push(thread);
                }
            }
        }
        if self.book().await?.get(project) != Some(owner) {
            return Err(STALE.into());
        }
        let mut value = sovra_core::remote_control::data::chats(
            &threads,
            Some(super::MAX_LOADED_CHATS),
            open.filter(|chat| owner.chats.iter().any(|id| id == chat)),
        );
        if let Some(rows) = value["chats"].as_array_mut() {
            for row in rows {
                row["project"] = project.into();
            }
        }
        if !threads.is_empty() {
            let _ = self
                .0
                .events
                .try_send(sovra_core::Event::ChatHistoryLoaded { threads });
        }
        Ok(value)
    }

    pub(crate) async fn library(
        &self,
        artifacts: &ArtifactRuntime,
        page: Page<'_>,
    ) -> Result<Value, String> {
        let book = self.book().await?;
        if let Some(id) = page.project {
            active(&book, id)?;
        }
        let mut notice = None;
        let mut items = vec![];
        if page.filter.is_none_or(|kind| kind == "recording")
            && let Some(root) = self.0.services.directory.clone()
        {
            let snapshot = book.clone();
            (items, notice) =
                tokio::task::spawn_blocking(move || recording::library::scan(&root, &snapshot))
                    .await
                    .map_err(|_| "Refresh the library on your computer.")?;
        }
        let mut value = artifacts.phone_library(&book, &items, page).await?;
        if let Some(message) = notice {
            value["notice"] = message.into();
        }
        Ok(value)
    }

    pub(crate) async fn library_item(
        &self,
        artifacts: &ArtifactRuntime,
        project: Option<&str>,
        kind: &str,
        id: &str,
        updated: i64,
        offset: usize,
    ) -> Result<Value, String> {
        let book = self.book().await?;
        let owner = project.map(|key| active(&book, key)).transpose()?;
        let result = match kind {
            "saved" => {
                artifacts
                    .phone_saved_text(owner, id, updated, offset)
                    .await?
            }
            "meeting" => {
                let meeting = owner
                    .and_then(|p| p.meeting(id))
                    .filter(|m| m.updated_at.0 == updated)
                    .ok_or(STALE)?;
                library::text(&meeting.notes, offset)?
            }
            "note" | "folder" | "file" => {
                let p = owner.filter(|p| p.updated_at.0 == updated).ok_or(STALE)?;
                let (_, source) = p
                    .sources
                    .iter()
                    .enumerate()
                    .find(|(i, s)| {
                        s.on && library::source_kind(s) == kind
                            && library::source_id(p.revision, *i) == id
                    })
                    .ok_or(STALE)?;
                self.source_page(&p.id, &source.path, offset).await?
            }
            _ => return Err(STALE.into()),
        };
        if let Some(p) = owner
            && self.book().await?.get(&p.id) != Some(p)
        {
            return Err(STALE.into());
        }
        Ok(result)
    }

    // Offsets combine the index page and a byte position, so even an unusually
    // long passage fits in a bounded reply. No index key comes from the phone.
    async fn source_page(
        &self,
        project: &str,
        path: &std::path::Path,
        offset: usize,
    ) -> Result<Value, String> {
        const STRIDE: usize = 1 << 24;
        let (index, byte) = (offset / STRIDE, offset % STRIDE);
        let view = self.0.read_source(project, path, SourcePage::Open).await?;
        let (body, more) = match view {
            SourceView::Note(note) if index == 0 => (note, false),
            SourceView::Note(_) => return Err(STALE.into()),
            SourceView::Folder(mut folder) => {
                if index > 200 {
                    return Err("For a larger folder, use Ask files in the project.".into());
                }
                for _ in 0..index {
                    let cursor = folder.next_cursor.ok_or(STALE)?;
                    let SourceView::Folder(next) = self
                        .0
                        .read_source(project, path, SourcePage::More(cursor))
                        .await?
                    else {
                        return Err(STALE.into());
                    };
                    folder = next;
                }
                let names = folder
                    .files
                    .iter()
                    .map(|f| f.path.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                (names, folder.next_cursor.is_some())
            }
            SourceView::Part { mut passage, count } => {
                let ordinal = u32::try_from(index).map_err(|_| STALE)?;
                if index > 0 {
                    let mut reference = passage.reference;
                    reference.ordinal = ordinal;
                    let SourceView::Part { passage: next, .. } = self
                        .0
                        .read_source(project, path, SourcePage::Part { reference, count })
                        .await?
                    else {
                        return Err(STALE.into());
                    };
                    passage = next;
                }
                (passage.text, u64::from(ordinal) + 1 < count)
            }
        };
        if body.len() >= STRIDE {
            return Err("Open this document on your computer.".into());
        }
        let mut page = library::text(&body, byte)?;
        let next = if let Some(n) = page["next_offset"].as_u64() {
            Some(index * STRIDE + usize::try_from(n).map_err(|_| STALE)?)
        } else if more {
            (index + 1).checked_mul(STRIDE)
        } else {
            None
        };
        page["next_offset"] = serde_json::json!(next);
        Ok(page)
    }
}

pub(crate) fn active<'a>(
    book: &'a sovra_core::projects::ProjectBook,
    id: &str,
) -> Result<&'a Project, String> {
    book.get(id)
        .filter(|p| p.is_active())
        .ok_or_else(|| STALE.into())
}
