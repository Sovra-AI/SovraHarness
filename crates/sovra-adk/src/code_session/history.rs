//! Versioned model history. SDK events stay private to the adapter; the runtime
//! stores this opaque value alongside its own transcript and checkpoints.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use adk_session::{CreateRequest, GetRequest, InMemorySessionService, ListRequest, SessionService};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{CodeHelper, Compaction};
use crate::DEFAULT_USER_ID;

const VERSION: u32 = 1;
const MAX_GENERATIONS: usize = 512;
const MAX_EVENTS: usize = 100_000;

/// Opaque, versioned conversation state; serializable without exposing SDK types
/// or retaining credentials from the model connection. Debug reports counts only.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodeHistory {
    version: u32,
    current: Compaction,
    conversations: BTreeMap<u32, Conversation>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Conversation {
    state: HashMap<String, Value>,
    events: Vec<adk_core::Event>,
}

/// A turn boundary stores event positions and session state, never another copy
/// of the model messages. The prefix identity detects stale or mismatched marks.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodeHistoryMark {
    current: Compaction,
    conversations: BTreeMap<u32, ConversationMark>,
}

impl std::fmt::Debug for CodeHistoryMark {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodeHistoryMark")
            .field("generation", &self.current.generation)
            .field("conversations", &self.conversations.len())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConversationMark {
    events: usize,
    last_id: Option<String>,
    state: HashMap<String, Value>,
}

impl std::fmt::Debug for CodeHistory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodeHistory")
            .field("version", &self.version)
            .field("generations", &self.conversations.len())
            .field(
                "events",
                &self
                    .conversations
                    .values()
                    .map(|c| c.events.len())
                    .sum::<usize>(),
            )
            .finish_non_exhaustive()
    }
}

impl CodeHistory {
    /// Records a rewind position without copying message or tool-result bodies.
    pub fn mark(&self) -> CodeHistoryMark {
        CodeHistoryMark {
            current: self.current.clone(),
            conversations: self
                .conversations
                .iter()
                .map(|(generation, conversation)| {
                    (
                        *generation,
                        ConversationMark {
                            events: conversation.events.len(),
                            last_id: conversation.events.last().map(|event| event.id.clone()),
                            state: conversation.state.clone(),
                        },
                    )
                })
                .collect(),
        }
    }

    /// Produces an independent history at a verified boundary, including the
    /// compaction state active then. The original remains available for recovery.
    pub fn rewound(&self, mark: &CodeHistoryMark) -> Result<Self, String> {
        self.validate()?;
        let mut conversations = BTreeMap::new();
        for (generation, boundary) in &mark.conversations {
            let conversation = self
                .conversations
                .get(generation)
                .ok_or("The Code rewind boundary no longer belongs to this conversation.")?;
            let events = conversation
                .events
                .get(..boundary.events)
                .ok_or("The Code rewind boundary exceeds the saved conversation.")?;
            if events.last().map(|event| &event.id) != boundary.last_id.as_ref() {
                return Err(
                    "The Code rewind boundary does not match the saved conversation.".into(),
                );
            }
            conversations.insert(
                *generation,
                Conversation {
                    state: boundary.state.clone(),
                    events: events.to_vec(),
                },
            );
        }
        let history = Self {
            version: VERSION,
            current: mark.current.clone(),
            conversations,
        };
        history.validate()?;
        Ok(history)
    }

    /// Checks the version and structural bounds without constructing a model.
    pub fn validate(&self) -> Result<(), String> {
        if self.version != VERSION {
            return Err("This Code conversation uses an unsupported format. Its saved history has been preserved.".into());
        }
        // Compaction commits a summary first; the next turn creates its new
        // conversation lazily. A save between those operations is valid.
        let current_exists = match self.conversations.last_key_value() {
            None => self.current.generation == 0,
            Some((&latest, _)) => {
                latest == self.current.generation
                    || (latest.checked_add(1) == Some(self.current.generation)
                        && self.current.summary.is_some())
            }
        };
        if self.conversations.len() > MAX_GENERATIONS
            || !current_exists
            || self
                .conversations
                .values()
                .map(|c| c.events.len())
                .sum::<usize>()
                > MAX_EVENTS
            || self
                .conversations
                .keys()
                .any(|generation| *generation > self.current.generation)
        {
            return Err("The saved Code conversation exceeds its history limits or has an invalid generation. Its saved history has been preserved.".into());
        }
        Ok(())
    }
}

fn conversation_id(session: &str, generation: u32) -> String {
    if generation == 0 {
        session.to_owned()
    } else {
        format!("{session}-{generation}")
    }
}

impl CodeHelper {
    /// Captures complete model messages and tool responses, including conversations
    /// before compaction. Call only between owned turns/compactions.
    pub async fn history(&self) -> Result<CodeHistory, String> {
        let sessions = self
            .sessions
            .list(ListRequest {
                app_name: self.harness.app_name.clone(),
                user_id: DEFAULT_USER_ID.into(),
                limit: Some(MAX_GENERATIONS + 1),
                offset: None,
            })
            .await
            .map_err(|error| self.harness.safe_error(&error))?;
        let mut conversations = BTreeMap::new();
        for session in sessions {
            let generation = if session.id() == self.session_id {
                0
            } else {
                session
                    .id()
                    .strip_prefix(&format!("{}-", self.session_id))
                    .and_then(|value| value.parse().ok())
                    .ok_or("Code history contains an unexpected conversation identity.")?
            };
            let mut events = session.events().all();
            // Diagnostic request dumps are unnecessary for replay and may contain
            // provider transport configuration. Keep only conversation events.
            for event in &mut events {
                event.llm_request = None;
            }
            conversations.insert(
                generation,
                Conversation {
                    state: session.state().all(),
                    events,
                },
            );
        }
        let history = CodeHistory {
            version: VERSION,
            current: self.state().clone(),
            conversations,
        };
        history.validate()?;
        Ok(history)
    }

    /// Restores into a fresh service, so malformed history cannot partially replace
    /// a live conversation. Identities are rebased for resume and future forks.
    pub async fn with_history(mut self, history: CodeHistory) -> Result<Self, String> {
        history.validate()?;
        let sessions = Arc::new(InMemorySessionService::new());
        for (generation, conversation) in history.conversations {
            let id = conversation_id(&self.session_id, generation);
            sessions
                .create(CreateRequest {
                    app_name: self.harness.app_name.clone(),
                    user_id: DEFAULT_USER_ID.into(),
                    session_id: Some(id.clone()),
                    state: HashMap::new(),
                })
                .await
                .map_err(|error| self.harness.safe_error(&error))?;
            for event in conversation.events {
                sessions
                    .append_event(&id, event)
                    .await
                    .map_err(|error| self.harness.safe_error(&error))?;
            }
            let restored = sessions
                .get(GetRequest {
                    app_name: self.harness.app_name.clone(),
                    user_id: DEFAULT_USER_ID.into(),
                    session_id: id.clone(),
                    num_recent_events: None,
                    after: None,
                })
                .await
                .map_err(|error| self.harness.safe_error(&error))?;
            if restored.state().all() != conversation.state {
                // Direct state writes need not have a corresponding event. This
                // content-free state event restores them without a model message.
                let mut event = adk_core::Event::new("sovra-history-restore");
                event.author = "SovraHistory".into();
                event.actions.state_delta = conversation.state;
                sessions
                    .append_event(&id, event)
                    .await
                    .map_err(|error| self.harness.safe_error(&error))?;
            }
        }
        self.sessions = sessions;
        self.compaction = Arc::new(std::sync::Mutex::new(history.current));
        Ok(self)
    }
}
