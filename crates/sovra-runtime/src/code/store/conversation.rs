//! Atomic, bounded conversation snapshots under the metadata book's writer lock.

use super::Store;
use crate::private_storage::{private_file, write_private_bytes_owned};
use serde::{Deserialize, Serialize};
use sovra_core::code::{CheckpointLog, CodeSessionSummary, CodeTranscript};
use std::{collections::BTreeSet, fs::File, io::Read as _};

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
        let path = self.directory.join(name(&session.id)?);
        let session = session.clone();
        let owner = self.lock.clone();
        tokio::task::spawn_blocking(move || {
            let _owner = owner;
            match std::fs::symlink_metadata(&path) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(_) => return Err("Could not inspect the saved Code conversation.".into()),
                Ok(_) => private_file(&path)?,
            }
            let file = File::open(path).map_err(|_| "Could not open the saved Code conversation.")?;
            let mut bytes = Vec::new();
            file.take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|_| "Could not read the saved Code conversation.")?;
            if bytes.len() as u64 > MAX_BYTES {
                return Err("The saved Code conversation exceeds its size limit. Its file has been preserved.".into());
            }
            let saved: Conversation = serde_json::from_slice(&bytes).map_err(|_| "The saved Code conversation could not be decoded. Its file has been preserved.")?;
            saved.validate(&session)?;
            Ok(Some(saved))
        }).await.map_err(|_| "Reading the saved Code conversation stopped unexpectedly.")?
    }

    pub(in crate::code) async fn save_conversation(
        &self,
        session: CodeSessionSummary,
        saved: Conversation,
    ) -> Result<(), String> {
        let name = name(&session.id)?;
        let bytes = tokio::task::spawn_blocking(move || {
            saved.validate(&session)?;
            let bytes = serde_json::to_vec(&saved)
                .map_err(|_| "Could not encode the Code conversation.")?;
            if bytes.len() as u64 > MAX_BYTES {
                return Err(
                    "The Code conversation exceeds its size limit. The previous save is unchanged."
                        .to_owned(),
                );
            }
            Ok(bytes)
        })
        .await
        .map_err(|_| "Encoding the Code conversation stopped unexpectedly.")??;
        write_private_bytes_owned(&self.directory, &name, bytes, self.lock.clone())
            .await
            .map_err(|error| format!("Could not save the Code conversation. {error}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::code::{Before, CodeEntry, PermissionMode};

    fn session(folder: &std::path::Path) -> CodeSessionSummary {
        CodeSessionSummary {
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
}
