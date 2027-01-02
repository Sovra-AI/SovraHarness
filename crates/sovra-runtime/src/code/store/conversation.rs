//! Atomic, bounded conversation snapshots under the metadata book's writer lock.

use super::Store;
use crate::private_storage::{private_file, read_private_vault_now, write_private_vault_now};
use crate::vault::DOMAIN_CODE;
use serde::{Deserialize, Serialize};
use sovra_core::code::{CheckpointLog, CodeSessionSummary, CodeTranscript};
use std::collections::BTreeSet;

const MAX_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::code) struct Conversation {
    pub(in crate::code) version: u32,
    pub(in crate::code) session_id: String,
    pub(in crate::code) folder: String,
    pub(in crate::code) transcript: CodeTranscript,
    pub(in crate::code) history: Option<sovra_adk::CodeHistory>,
    pub(in crate::code) checkpoints: CheckpointLog,
    pub(in crate::code) turn: u32,
    pub(in crate::code) next_call: u64,
    pub(in crate::code) trees: Vec<(u32, String)>,
    #[serde(default)]
    pub(in crate::code) after_trees: Vec<(u32, String)>,
    #[serde(default)]
    pub(in crate::code) rewind_points: Vec<RewindPoint>,
    pub(in crate::code) shown_instructions: BTreeSet<String>,
    #[serde(default)]
    pub(in crate::code) notices: Vec<String>,
    /// Another engine's own conversation for this project: the engine's id and
    /// its session id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(in crate::code) engine_session: Option<(String, String)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::code) struct RewindPoint {
    pub(in crate::code) turn: u32,
    pub(in crate::code) history: sovra_adk::CodeHistoryMark,
    pub(in crate::code) cursor: usize,
    pub(in crate::code) todos: Vec<sovra_core::code::TodoItem>,
    pub(in crate::code) shown_instructions: BTreeSet<String>,
}

impl Conversation {
    /// One in which nothing has been said yet.
    pub(in crate::code) fn empty(session: &CodeSessionSummary) -> Self {
        Self {
            version: 1,
            session_id: session.id.clone(),
            folder: session.folder.clone(),
            transcript: CodeTranscript::default(),
            history: None,
            checkpoints: CheckpointLog::default(),
            turn: 0,
            next_call: 1,
            trees: Vec::new(),
            after_trees: Vec::new(),
            rewind_points: Vec::new(),
            shown_instructions: BTreeSet::new(),
            notices: Vec::new(),
            engine_session: None,
        }
    }

    /// Adds what `record` knows and this was saved too early for. Returns whether that
    /// changed anything.
    pub(in crate::code) fn rejoin(
        &mut self,
        record: &sovra_core::code::unfinished::Unfinished,
    ) -> bool {
        let before = (
            self.transcript.clone(),
            self.turn,
            self.next_call,
            self.notices.len(),
            self.engine_session.clone(),
        );
        record.rejoin(self.turn, &mut self.transcript);
        self.turn = self.turn.max(record.turn);
        self.next_call = self.next_call.max(record.next_call);
        // Taken for a request the agent has no memory of.
        for notice in &record.notices {
            if !self.notices.contains(notice) {
                self.notices.push(notice.clone());
            }
        }
        if record.engine_session.is_some() {
            self.engine_session.clone_from(&record.engine_session);
        }
        before
            != (
                self.transcript.clone(),
                self.turn,
                self.next_call,
                self.notices.len(),
                self.engine_session.clone(),
            )
    }

    fn validate(&self, session: &CodeSessionSummary) -> Result<(), String> {
        if self.version != 1
            || self.session_id != session.id
            || self.folder != session.folder
            || self.transcript.entries.len() > sovra_core::code::MAX_ENTRIES
            || self.trees.len() + self.after_trees.len() > 100_000
            || self
                .trees
                .iter()
                .chain(&self.after_trees)
                .any(|(turn, hash)| {
                    *turn > self.turn.saturating_add(1)
                        || !matches!(hash.len(), 40 | 64)
                        || !hash.bytes().all(|b| b.is_ascii_hexdigit())
                })
            || self.checkpoints.turns().any(|turn| turn > self.turn)
            || self.rewind_points.len() > 100_000
            || self.rewind_points.iter().any(|point| {
                point.turn == 0 || point.turn > self.turn || point.cursor > self.transcript.cursor()
            })
        {
            return Err("Saved Code conversation metadata is invalid or uses an unsupported format. Its file has been preserved.".into());
        }
        if let Some(history) = &self.history {
            history.validate()?;
        }
        Ok(())
    }
}

fn name(id: &str) -> Result<String, String> {
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid Code conversation identity.".into());
    }
    Ok(format!("conversation-{id}.json"))
}

impl Store {
    pub(in crate::code) async fn conversation(
        &self,
        session: &CodeSessionSummary,
    ) -> Result<Option<Conversation>, String> {
        let filename = name(&session.id)?;
        let directory = self.directory.clone();
        let path = directory.join(&filename);
        let session = session.clone();
        let owner = self.lock.clone();
        let vault = self.vault.clone();
        tokio::task::spawn_blocking(move || {
            let _owner = owner;
            match std::fs::symlink_metadata(&path) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(_) => return Err("Could not inspect the saved Code conversation.".into()),
                Ok(_) => private_file(&path)?,
            }
            let bytes =
                read_private_vault_now(&directory, &filename, DOMAIN_CODE, &vault, MAX_BYTES)
                    .map_err(|error| {
                        if error.contains("exceeds its limit") {
                            "The saved Code conversation exceeds its size limit. Its file has been preserved.".into()
                        } else {
                            error
                        }
                    })?;
            let saved: Conversation = serde_json::from_slice(&bytes).map_err(|_| {
                "The saved Code conversation could not be decoded. Its file has been preserved."
            })?;
            saved.validate(&session)?;
            Ok(Some(saved))
        })
        .await
        .map_err(|_| "Reading the saved Code conversation stopped unexpectedly.")?
    }

    pub(in crate::code) async fn save_conversation(
        &self,
        session: CodeSessionSummary,
        saved: Conversation,
    ) -> Result<(), String> {
        let store = self.clone();
        tokio::task::spawn_blocking(move || store.write_conversation(&session, &saved))
            .await
            .map_err(|_| "Saving the Code conversation stopped unexpectedly.")?
    }

    /// Replaces the saved conversation, whole or not at all. Blocking.
    pub(in crate::code) fn write_conversation(
        &self,
        session: &CodeSessionSummary,
        saved: &Conversation,
    ) -> Result<(), String> {
        let name = name(&session.id)?;
        saved.validate(session)?;
        let bytes =
            serde_json::to_vec(saved).map_err(|_| "Could not encode the Code conversation.")?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(
                "The Code conversation exceeds its size limit. The previous save is unchanged."
                    .to_owned(),
            );
        }
        #[cfg(test)]
        held::wait(&self.directory);
        write_private_vault_now(&self.directory, &name, DOMAIN_CODE, &self.vault, &bytes)
            .map_err(|error| format!("Could not save the Code conversation. {error}"))
    }
}

/// Plays a disk that has stopped answering, for one folder.
#[cfg(test)]
pub(in crate::code) mod held {
    use std::path::{Path, PathBuf};
    use std::sync::{Condvar, Mutex, PoisonError};

    static FOLDERS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    static RELEASED: Condvar = Condvar::new();

    /// Conversations in the folder are written again once this is dropped.
    pub(in crate::code) struct Held(PathBuf);

    pub(in crate::code) fn hold(folder: &Path) -> Held {
        let mut folders = FOLDERS.lock().unwrap_or_else(PoisonError::into_inner);
        folders.push(folder.to_owned());
        Held(folder.to_owned())
    }

    impl Drop for Held {
        fn drop(&mut self) {
            FOLDERS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|folder| *folder != self.0);
            RELEASED.notify_all();
        }
    }

    pub(super) fn wait(folder: &Path) {
        let folders = FOLDERS.lock().unwrap_or_else(PoisonError::into_inner);
        drop(RELEASED.wait_while(folders, |held| held.iter().any(|held| held == folder)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::code::{Before, CodeEntry, PermissionMode};

    fn session(folder: &std::path::Path) -> CodeSessionSummary {
        CodeSessionSummary {
            feature: None,
            last_active: None,
            number: None,
            id: "a".repeat(64),
            title: "Saved conversation".into(),
            folder: folder.to_string_lossy().into_owned(),
            mode: PermissionMode::Manual,
            model: None,
            draft: String::new(),
            archived: false,
            device: None,
            language: None,
            worktree_root: None,
            project: None,
            thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
            engine: None,
            agent: None,
            surface: sovra_core::code::Surface::Transcript,
        }
    }

    #[tokio::test]
    async fn private_snapshot_round_trip_keeps_transcript_todos_and_checkpoints() {
        let temp = tempfile::tempdir().unwrap();
        let folder = std::fs::canonicalize(temp.path()).unwrap();
        let session = session(&folder);
        let directory = folder.join("code");
        let (store, _) = Store::open(directory.clone()).unwrap();
        let shared = crate::code::turn::Shared::new(&session.id, &session.folder, session.mode);
        shared.begin_turn();
        shared
            .checkpoints
            .lock()
            .unwrap()
            .record(1, "src/main.rs", Before::Missing);
        let transcript = CodeTranscript {
            entries: vec![CodeEntry::Prompt("Keep my work".into())],
            todos: vec![sovra_core::code::TodoItem {
                content: "Check results".into(),
                status: sovra_core::code::TodoStatus::Pending,
            }],
            undoable: true,
            ..CodeTranscript::default()
        };
        store
            .save_conversation(session.clone(), shared.saved(None, transcript.clone()))
            .await
            .unwrap();
        drop(store);
        let (store, _) = Store::open(directory.clone()).unwrap();
        let restored = store.conversation(&session).await.unwrap().unwrap();
        assert_eq!(restored.transcript, transcript);
        assert_eq!(restored.turn, 1);
        assert_eq!(
            restored.checkpoints.rewind_to(1)["src/main.rs"],
            Before::Missing
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(
                std::fs::metadata(directory.join(name(&session.id).unwrap()))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
    }

    #[tokio::test]
    async fn corrupt_and_future_conversations_are_preserved_and_retryable() {
        let temp = tempfile::tempdir().unwrap();
        let folder = std::fs::canonicalize(temp.path()).unwrap();
        let session = session(&folder);
        let directory = folder.join("code");
        let (store, _) = Store::open(directory.clone()).unwrap();
        let shared = crate::code::turn::Shared::new(&session.id, &session.folder, session.mode);
        store
            .save_conversation(
                session.clone(),
                shared.saved(None, CodeTranscript::default()),
            )
            .await
            .unwrap();
        let path = directory.join(name(&session.id).unwrap());
        let original = std::fs::read(&path).unwrap();
        let mut future: serde_json::Value = serde_json::from_slice(&original).unwrap();
        future["version"] = 999.into();
        for invalid in [
            b"invalid json".to_vec(),
            serde_json::to_vec(&future).unwrap(),
        ] {
            std::fs::write(&path, &invalid).unwrap();
            assert!(store.conversation(&session).await.is_err());
            assert_eq!(std::fs::read(&path).unwrap(), invalid);
        }
        std::fs::write(&path, original).unwrap();
        assert!(store.conversation(&session).await.unwrap().is_some());
    }

    /// A conversation as the reducer stamps it: two entries with a time and,
    /// before them, one from before times were kept.
    fn timed() -> CodeTranscript {
        let mut state = sovra_core::code::CodeState::default();
        for (clock, prompt) in [(0, "from before"), (1_000, "first"), (2_000, "second")] {
            state.clock = sovra_core::Timestamp(clock);
            state.apply(&sovra_core::code::CodeEvent::Steered {
                session_id: "a".into(),
                prompt: prompt.into(),
            });
        }
        state.transcripts.remove("a").unwrap()
    }

    fn times(transcript: &CodeTranscript) -> Vec<Option<i64>> {
        (0..transcript.entries.len())
            .map(|index| transcript.time(index).map(sovra_core::Timestamp::millis))
            .collect()
    }

    #[tokio::test]
    async fn saved_entries_come_back_with_their_times() {
        let temp = tempfile::tempdir().unwrap();
        let folder = std::fs::canonicalize(temp.path()).unwrap();
        let session = session(&folder);
        let directory = folder.join("code");
        let (store, _) = Store::open(directory.clone()).unwrap();
        let shared = crate::code::turn::Shared::new(&session.id, &session.folder, session.mode);
        let transcript = timed();
        assert_eq!(times(&transcript), [None, Some(1_000), Some(2_000)]);
        store
            .save_conversation(session.clone(), shared.saved(None, transcript.clone()))
            .await
            .unwrap();
        drop(store);
        let (store, _) = Store::open(directory.clone()).unwrap();
        let restored = store.conversation(&session).await.unwrap().unwrap();
        assert_eq!(restored.transcript, transcript);
        assert_eq!(
            times(&restored.transcript),
            [None, Some(1_000), Some(2_000)]
        );
    }

    #[tokio::test]
    async fn a_conversation_saved_before_times_still_loads() {
        let temp = tempfile::tempdir().unwrap();
        let folder = std::fs::canonicalize(temp.path()).unwrap();
        let session = session(&folder);
        let directory = folder.join("code");
        let (store, _) = Store::open(directory.clone()).unwrap();
        let shared = crate::code::turn::Shared::new(&session.id, &session.folder, session.mode);
        store
            .save_conversation(session.clone(), shared.saved(None, timed()))
            .await
            .unwrap();
        // What a build from before times wrote: the same file without them.
        let path = directory.join(name(&session.id).unwrap());
        let mut old: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(
            old["transcript"]
                .as_object_mut()
                .unwrap()
                .remove("times")
                .is_some()
        );
        std::fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
        let restored = store.conversation(&session).await.unwrap().unwrap();
        assert_eq!(restored.transcript.entries.len(), 3);
        // Its entries have no time, and are given none.
        assert_eq!(times(&restored.transcript), [None, None, None]);
    }

    /// An older build refuses a conversation with a field or a version it does
    /// not know. The times are inside the transcript, which takes fields it
    /// does not know, so the file keeps its version and its own fields, and a
    /// conversation nobody stamped is written exactly as before.
    #[tokio::test]
    async fn an_older_build_shape_still_loads() {
        #[derive(Deserialize)]
        struct OlderShape {
            entries: Vec<CodeEntry>,
        }
        let temp = tempfile::tempdir().unwrap();
        let folder = std::fs::canonicalize(temp.path()).unwrap();
        let session = session(&folder);
        let directory = folder.join("code");
        let (store, _) = Store::open(directory.clone()).unwrap();
        let shared = crate::code::turn::Shared::new(&session.id, &session.folder, session.mode);
        let path = directory.join(name(&session.id).unwrap());
        let written = |transcript: CodeTranscript| {
            let (store, session, shared, path) = (&store, &session, &shared, &path);
            async move {
                store
                    .save_conversation(session.clone(), shared.saved(None, transcript))
                    .await
                    .unwrap();
                serde_json::from_slice::<serde_json::Value>(&std::fs::read(path).unwrap()).unwrap()
            }
        };
        let plain = written(CodeTranscript {
            entries: vec![CodeEntry::Prompt("Keep my work".into())],
            ..CodeTranscript::default()
        })
        .await;
        assert!(plain["transcript"].get("times").is_none(), "{plain}");
        let stamped = written(timed()).await;
        assert_eq!(stamped["version"], 1);
        assert_eq!(
            stamped["transcript"]["times"],
            serde_json::json!([null, 1000, 2000])
        );
        let keys = |value: &serde_json::Value| -> Vec<String> {
            value.as_object().unwrap().keys().cloned().collect()
        };
        assert_eq!(
            keys(&stamped),
            keys(&plain),
            "no new field beside the transcript"
        );
        // The transcript as that build reads it: what it knows, nothing refused.
        let before: OlderShape = serde_json::from_value(stamped["transcript"].clone()).unwrap();
        assert_eq!(before.entries.len(), 3);
    }
}
