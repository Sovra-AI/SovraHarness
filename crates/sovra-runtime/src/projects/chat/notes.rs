//! Project chat uses the same private storage and ordered save queue as the
//! project editor. Never accept an arbitrary path or project id from a message.
use super::{CHANGED, Session, Shared, literal};
use crate::projects::{Request, meetings::Pending};
use sovra_core::projects::{
    MAX_PROJECT_NOTE, MeetingDraft, NoteRequest, Project, ProjectBook, ProjectMeeting,
    ProjectSource, SourceKind, note_file_name, note_title,
};
use std::{path::Path, sync::Arc};

const MISSING: &str =
    "I couldn’t find that meeting here. Try “Show meetings” and use the full title.";
const UNREADABLE: &str =
    "I couldn’t read this note safely. Open the note in Projects and check the file.";
const TOO_LONG: &str = "This note is too long. Split it into smaller notes and try again.";
const NEW_NOTE: &str = "What would you like to save? Try “Add note: Malik approved the quote” or “Add note to meeting Weekly: The quote is approved”.";

/// Keep pasted markup, including closing code fences, inert in the transcript.
fn quoted(text: &str) -> String {
    let width = text
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or_default()
        .max(2)
        + 1;
    let fence = "`".repeat(width);
    format!("{fence}text\n{text}\n{fence}")
}

fn meeting<'a>(project: &'a Project, title: &str) -> Result<&'a ProjectMeeting, String> {
    project
        .chat_meeting(title)?
        .ok_or_else(|| MISSING.to_owned())
}

fn draft(m: &ProjectMeeting) -> MeetingDraft {
    MeetingDraft {
        id: m.id.clone(),
        revision: m.revision,
        title: m.title.clone(),
        notes: m.notes.clone(),
        add_actions: false,
        board_id: None,
    }
}

fn list(project: &Project) -> String {
    let mut lines = vec![format!("**Notes in {}**", literal(&project.name))];
    for note in project
        .sources
        .iter()
        .filter(|s| s.kind == SourceKind::Note)
    {
        let state = if note.on { "" } else { " · switched off" };
        lines.push(format!("- {}{state}", literal(&note.label())));
    }
    if lines.len() == 1 {
        lines.push("No project notes yet. Try “Add note: Call Malik tomorrow”.".into());
    }
    if project.meetings.iter().any(|m| !m.notes.trim().is_empty()) {
        lines.push("\n**Meeting notes**".into());
        lines.extend(
            project
                .meetings
                .iter()
                .filter(|m| !m.notes.trim().is_empty())
                .map(|m| format!("- {}", literal(&m.title))),
        );
        lines.push("\nTry “Show meeting” followed by its name.".into());
    }
    lines.join("\n")
}

impl Session {
    pub(super) async fn note_reply(
        &self,
        p: &Project,
        request: NoteRequest,
    ) -> Result<String, String> {
        let response = match request {
            NoteRequest::List => list(p),
            NoteRequest::Read(title) => {
                let source = p.chat_note(&title)?;
                let text = self.shared.note_text(p, source).await?;
                format!(
                    "**Project note** {}\n\n{}",
                    literal(&source.label()),
                    quoted(&text)
                )
            }
            NoteRequest::ReadMeeting(title) => {
                let m = meeting(p, &title)?;
                let notes = if m.notes.trim().is_empty() {
                    "No notes yet. Try “Add note to meeting” followed by its name and your note."
                        .into()
                } else {
                    quoted(&m.notes)
                };
                let mut lines = vec![format!("**Meeting** {}\n\n{notes}", literal(&m.title))];
                for action in &m.actions {
                    if let Some(card) = p.board.cards.iter().find(|c| c.id == action.card_id) {
                        let status = if card.archived {
                            "Archived"
                        } else {
                            card.column.label()
                        };
                        lines.push(format!(
                            "- #{} {} · {status}",
                            card.id,
                            literal(&card.title)
                        ));
                    }
                }
                lines.join("\n")
            }
            NoteRequest::New { ref text, .. } if text.trim().is_empty() => NEW_NOTE.into(),
            NoteRequest::Hint(message) => message.into(),
            edit => {
                return self
                    .shared
                    .edit_from_chat(self.chat_id.clone(), p, edit)
                    .await;
            }
        };
        self.checked(p, response).await
    }
}

impl Shared {
    /// Called only by the project queue while holding its writer lock. Never
    /// apply a pending command after this chat was moved or its target changed from
    /// what was `seen`.
    pub(in crate::projects) async fn write_chat_note(
        self: &Arc<Self>,
        id: &str,
        chat: &str,
        seen: &Project,
        request: NoteRequest,
    ) -> Result<String, String> {
        let current = self.gate.book().await?;
        let p = current
            .of_chat(chat)
            .filter(|p| p.id == id && p.is_active() && p.is_same_work(seen))
            .ok_or(CHANGED)?;
        let (draft, confirmation) = match request {
            NoteRequest::New { title, text } => {
                return self.create_note(&current, p, title, text).await;
            }
            NoteRequest::Append { title, text } => return self.append_note(p, &title, &text).await,
            NoteRequest::CreateMeeting { title, text } => {
                if let Some(m) = p.chat_meeting(&title)? {
                    return Ok(format!(
                        "{} already exists. To add notes, try “Add note to meeting {}: …”.",
                        literal(&m.title),
                        literal(&m.title)
                    ));
                }
                let msg = format!(
                    "Created meeting {} in {}.",
                    literal(&title),
                    literal(&p.name)
                );
                (
                    MeetingDraft {
                        id: format!("meeting-{}", crate::private_storage::random_secret()?),
                        revision: 0,
                        title,
                        notes: text,
                        add_actions: false,
                        board_id: None,
                    },
                    msg,
                )
            }
            NoteRequest::Actions(title) => {
                let m = meeting(p, &title)?;
                let mut save = draft(m);
                save.add_actions = true;
                let board = (save.board_id.as_deref())
                    .and_then(|id| p.board_by_id(id))
                    .unwrap_or(&p.board);
                let board = literal(&board.name);
                let (_, count) = Pending::persist(self, id, save).await?;
                let name = literal(&m.title);
                return Ok(match count {
                    0 => format!(
                        "No new actions in {name}. Start an action line with “Action:” in your notes."
                    ),
                    1 => format!("Added 1 task from {name} to **To do** on **{board}**."),
                    n => format!("Added {n} tasks from {name} to **To do** on **{board}**."),
                });
            }
            NoteRequest::AddToMeeting { title, text } => {
                let m = meeting(p, &title)?;
                let Some(save) = with_more(m, &text) else {
                    return Ok("That note is already in this meeting.".into());
                };
                (
                    save,
                    format!("Added your note to meeting {}.", literal(&m.title)),
                )
            }
            NoteRequest::Link {
                note,
                meeting: title,
            } => {
                let m = meeting(p, &title)?;
                let source = p.chat_note(&note)?;
                let body = self.note_text(p, source).await?;
                let label = source.label();
                let copy = format!("Note — {label}\n{}", body.trim());
                if m.notes.contains(&copy) {
                    return Ok("This copy of the note is already in the meeting.".into());
                }
                let save = with_more(m, &copy).ok_or(CHANGED)?;
                (
                    save,
                    format!(
                        "Copied {} into meeting {}. Later changes to the original note stay separate.",
                        literal(&label),
                        literal(&m.title)
                    ),
                )
            }
            NoteRequest::List
            | NoteRequest::Read(_)
            | NoteRequest::ReadMeeting(_)
            | NoteRequest::Hint(_) => return Err(CHANGED.into()),
        };
        let pending = p.pending_meeting_actions(&draft.id, &draft.notes);
        let prompt = if pending.is_empty() {
            String::new()
        } else {
            format!(
                " To add the actions to your board, try “Add actions from meeting {}”.",
                literal(&draft.title)
            )
        };
        Pending::persist(self, id, draft).await?;
        Ok(confirmation + &prompt)
    }

    async fn create_note(
        self: &Arc<Self>,
        current: &ProjectBook,
        p: &Project,
        title: String,
        text: String,
    ) -> Result<String, String> {
        let label = if title.is_empty() {
            note_title(&text)
        } else {
            title
        };
        let file = note_file_name(&label);
        let label = file.strip_suffix(".md").unwrap_or(&file);
        if p.sources
            .iter()
            .any(|s| s.kind == SourceKind::Note && s.label().to_lowercase() == label.to_lowercase())
        {
            let existing = p.chat_note(label)?;
            if self.note_text(p, existing).await? == text {
                return Ok(format!(
                    "{} is already saved in this project.",
                    literal(label)
                ));
            }
            return Err(format!(
                "There’s already a note called {}. Use a different title or try “Append to note {}: …”.",
                literal(label),
                literal(label)
            ));
        }
        p.ensure_source_space().map_err(|e| e.0)?;
        let shared = self.clone();
        let id = p.id.clone();
        let title = label.to_owned();
        let prepared =
            tokio::task::spawn_blocking(move || shared.prepare(&id, Request::Note { title, text }))
                .await
                .map_err(|_| "Saving stopped. Try adding the note again.")??;
        let source = prepared.sources.first().ok_or(UNREADABLE)?;
        let path = source.path.clone();
        let label = literal(&source.label());
        let mut next = current.clone();
        let write = async {
            if p.home.is_some() && p.home != prepared.home {
                return Err(CHANGED.into());
            }
            let saved = next
                .add_sources(
                    &p.id,
                    prepared.home.as_deref(),
                    prepared.sources,
                    crate::now(),
                )
                .map_err(|e| e.0)?;
            Pending::publish(self, next, &saved).await
        }
        .await;
        if let Err(message) = write {
            let _ = tokio::fs::remove_file(&path).await;
            return Err(message);
        }
        let refresh = self.index_note(p, &path).await;
        Ok(format!(
            "Saved note {label} in {}.{refresh}",
            literal(&p.name)
        ))
    }

    async fn append_note(
        self: &Arc<Self>,
        p: &Project,
        title: &str,
        text: &str,
    ) -> Result<String, String> {
        let source = p.chat_note(title)?;
        if p.joined
            .as_ref()
            .is_some_and(|joined| joined.note == source.path)
            || source.shared
        {
            return Err("This shared copy can change when its group updates it. Add a new project note instead.".into());
        }
        let old = self.note_text(p, source).await?;
        let Some(updated) = appended(&old, text) else {
            return Ok("That text is already in the note.".into());
        };
        if updated.chars().count() > MAX_PROJECT_NOTE {
            return Err(TOO_LONG.into());
        }
        let path = source.path.clone();
        let file = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(UNREADABLE)?;
        let parent = path.parent().ok_or(UNREADABLE)?;
        crate::private_storage::write_private_bytes(parent, file, updated.into_bytes())
            .await
            .map_err(|_| "Couldn’t update the note. Check the file and try again.")?;
        let refresh = self.index_note(p, &path).await;
        Ok(format!("Added to note {}.{refresh}", literal(title)))
    }

    async fn index_note(&self, p: &Project, path: &Path) -> &'static str {
        if self.refresh_source(&p.id, path).await.is_ok() {
            ""
        } else {
            " File search couldn’t refresh. Choose Refresh on this note in Projects."
        }
    }

    pub(in crate::projects) async fn note_text(
        self: &Arc<Self>,
        p: &Project,
        source: &ProjectSource,
    ) -> Result<String, String> {
        let shared = self.clone();
        let id = p.id.clone();
        let home = p.home.clone().ok_or(UNREADABLE)?;
        let path = source.path.clone();
        let is_joined = p.joined.as_ref().is_some_and(|j| j.note == source.path);
        let max_bytes = if is_joined {
            sovra_core::group::MAX_SHARED_ARTIFACT_BYTES
        } else {
            4 * MAX_PROJECT_NOTE
        };
        let max_chars = if is_joined {
            sovra_core::group::MAX_SHARED_ARTIFACT_BYTES
        } else {
            MAX_PROJECT_NOTE
        };
        tokio::task::spawn_blocking(move || {
            use std::io::Read as _;
            if !sovra_core::projects::valid_id(&id) {
                return Err(UNREADABLE.into());
            }
            let root = shared.services.directory.as_deref().ok_or(UNREADABLE)?;
            // `home()` stores the resolved folder. On macOS that differs from the
            // path we joined (`/var` is `/private/var`), so compare resolved paths.
            let expected = std::fs::canonicalize(root.join(&id)).map_err(|_| UNREADABLE)?;
            if path.parent() != Some(home.as_path()) || home != expected {
                return Err(UNREADABLE.into());
            }
            let mut options = std::fs::OpenOptions::new();
            options.read(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt as _;
                options.custom_flags(nix::fcntl::OFlag::O_NOFOLLOW.bits());
            }
            let file = options.open(&path).map_err(|_| UNREADABLE)?;
            let metadata = file.metadata().map_err(|_| UNREADABLE)?;
            if !metadata.is_file() {
                return Err(UNREADABLE.into());
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt as _;
                if metadata.nlink() != 1 {
                    return Err(UNREADABLE.into());
                }
            }
            if metadata.len() > max_bytes as u64 {
                return Err(TOO_LONG.into());
            }
            let mut bytes = Vec::new();
            file.take(max_bytes as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| UNREADABLE)?;
            if bytes.len() > max_bytes {
                return Err(TOO_LONG.into());
            }
            let text = String::from_utf8(bytes).map_err(|_| UNREADABLE)?;
            if text.chars().count() > max_chars {
                return Err(TOO_LONG.into());
            }
            Ok(text)
        })
        .await
        .map_err(|_| UNREADABLE)?
    }
}

fn appended(old: &str, text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty()
        || old.trim() == text
        || old
            .trim_end()
            .strip_suffix(text)
            .is_some_and(|prefix| prefix.ends_with('\n'))
    {
        return None;
    }
    let separator = if old.is_empty() || old.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    Some(format!("{old}{separator}{text}"))
}

fn with_more(m: &ProjectMeeting, text: &str) -> Option<MeetingDraft> {
    let notes = appended(&m.notes, text)?;
    Some(MeetingDraft { notes, ..draft(m) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::{ProjectGate, Services};
    use sovra_core::{Timestamp, projects::note_request};

    #[test]
    fn retries_leave_the_last_entry_untouched_and_markup_stays_inert() {
        assert_eq!(appended("First\nLast\n", "Last"), None);
        assert_eq!(appended("First\n", "Last").unwrap(), "First\nLast");
        assert_eq!(appended("First\nLast", "st").unwrap(), "First\nLast\nst");
        assert!(quoted("\n```\n[link](file:///example)").starts_with("````text"));
    }

    #[tokio::test]
    async fn notes_stay_with_their_chat_and_copy_to_a_meeting_only_once() {
        let root = tempfile::tempdir().unwrap();
        let mut book = ProjectBook::default();
        book.create("test", "Test", Timestamp(1)).unwrap();
        book.add_chat("test", "work", Timestamp(2)).unwrap();
        let gate = ProjectGate::default();
        gate.publish(Some(book));
        let shared = Arc::new(Shared {
            gate,
            services: Services {
                store: None,
                index: None,
                index_commands: None,
                commands: async_channel::unbounded().0,
                directory: Some(root.path().join("projects")),
            },
            events: async_channel::unbounded().0,
            saves: async_channel::unbounded().0,
            writing: std::sync::Mutex::new(()),
            telling: Arc::default(),
            asked: std::sync::atomic::AtomicBool::new(false),
            wake: tokio::sync::Notify::new(),
            unshared: tokio::sync::Notify::new(),
        });
        let write = async |text: &str| {
            let book = shared.gate.book().await.unwrap();
            let project = book.get("test").unwrap();
            shared
                .write_chat_note("test", "work", project, note_request(text).unwrap())
                .await
        };
        let add = "Add note Budget: Quote accepted";
        let seen = shared.gate.current().unwrap().get("test").unwrap().clone();
        let mut old = seen.clone();
        old.revision -= 1;
        old.about = "What it was for before".into();
        assert!(
            shared
                .write_chat_note("test", "other", &seen, note_request(add).unwrap())
                .await
                .is_err()
        );
        assert!(
            shared
                .write_chat_note("test", "work", &old, note_request(add).unwrap())
                .await
                .is_err()
        );
        write(add).await.unwrap();
        write(add).await.unwrap();
        write("Append to note Budget: Action: Call Malik")
            .await
            .unwrap();
        write("Create meeting: Weekly").await.unwrap();
        for _ in 0..2 {
            write("Link note Budget to meeting Weekly").await.unwrap();
        }
        let before = shared.gate.book().await.unwrap();
        let p = before.get("test").unwrap();
        assert_eq!(p.sources.len(), 1);
        assert_eq!(
            p.meetings[0].notes,
            "Note — Budget\nQuote accepted\nAction: Call Malik"
        );
        assert_eq!(p.board.cards, []);
        write("Add actions from meeting Weekly").await.unwrap();
        write("Add actions from meeting Weekly").await.unwrap();
        let after = shared.gate.book().await.unwrap();
        assert_eq!(after.get("test").unwrap().board.cards.len(), 1);
    }
}
