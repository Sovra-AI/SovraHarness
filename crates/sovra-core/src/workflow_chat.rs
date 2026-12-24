//! The chat a workflow writes its own lines into: which thread it is, how it
//! is made the first time, and how one of its lines is told from a person's
//! or a helper's.
//!
//! Two things must agree on this for ever: the action that writes a line
//! (`chat.say`) and the screen that opens a workflow's chat. Both call the
//! functions here, so neither can find a different thread than the other.
//!
//! Pure: no store is asked and no clock is read.

use std::fmt::Write as _;

use crate::chat_history::{ChatThread, ConversationKind};
use crate::workflows::WorkflowId;
use crate::{ChatMessage, MessageRole, Speaker, Timestamp};

/// What every workflow chat's id starts with, and no other chat's does.
///
/// An ordinary chat is `chat-…`, a scheduled run `sched-…`, a chat that
/// answers a messaging service `whatsapp:…` or `telegram:…`. A project's chats
/// are ordinary chats. None of them can start with this.
pub const WORKFLOW_CHAT_PREFIX: &str = "workflow-chat-";

/// What a workflow's chat is called when its workflow has no name to give it.
pub const WORKFLOW_CHAT_TITLE: &str = "Workflow";

/// Who a workflow's own lines are shown as written by.
pub const WORKFLOW_WRITER: &str = "Workflow";

/// What the writer's id of every line a workflow wrote starts with.
const WORKFLOW_WRITER_PREFIX: &str = "workflow:";

/// The id of the one chat `workflow` writes its lines into.
///
/// The same for the same workflow for ever: it is worked out from the
/// workflow's id and nothing else, under a label that is never reused for
/// anything else. A workflow's id can be any text, so the chat's id does not
/// hold it: it holds a hash of it, which is always a short, plain name.
pub fn workflow_chat_id(workflow: &WorkflowId) -> String {
    let hash = blake3::derive_key(
        "sovra workflow chat thread v1",
        workflow.as_str().as_bytes(),
    );
    let mut id = String::from(WORKFLOW_CHAT_PREFIX);
    for byte in &hash[..16] {
        // Writing into a `String` cannot fail.
        let _ = write!(id, "{byte:02x}");
    }
    id
}

/// Whether `thread_id` is the id of some workflow's own chat.
///
/// This is the mark of a workflow's chat. The thread type marks a scheduled
/// chat with its kind, and has no third kind: a new one would change how
/// every saved chat is written and read. The id already says it, to every
/// build that can read a chat at all.
pub fn is_workflow_chat(thread_id: &str) -> bool {
    thread_id
        .strip_prefix(WORKFLOW_CHAT_PREFIX)
        .is_some_and(|hex| {
            hex.len() == 32
                && hex
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
}

/// The chat of `workflow` as it is the first time something is written into
/// it: empty, called what the workflow is called, and made at `created_at`.
///
/// Like a scheduled run's chat it is one nobody typed into first, so it is
/// listed with those and not among the person's own chats. It belongs to no
/// schedule. [`is_workflow_chat`] tells it from a scheduled run's.
pub fn workflow_chat_thread(
    workflow: &WorkflowId,
    title: &str,
    created_at: Timestamp,
) -> ChatThread {
    let title = title.trim();
    ChatThread {
        title: if title.is_empty() {
            WORKFLOW_CHAT_TITLE.to_owned()
        } else {
            title.to_owned()
        },
        kind: ConversationKind::Scheduled,
        ..ChatThread::new(workflow_chat_id(workflow), created_at)
    }
}

/// One line written by `workflow` into its own chat.
///
/// `line_id` is the line's own id inside the chat. A caller that makes it
/// from the key of what it is doing can add the same line twice and have it
/// there once.
///
/// The line is told apart by who it names as its writer
/// ([`is_workflow_line`]): it is not the person's (its role is the
/// assistant's side of the chat, never the user's), and it is not a helper's
/// answer (a helper's line names a team member or nobody, never a workflow).
pub fn workflow_chat_line(
    workflow: &WorkflowId,
    line_id: impl Into<String>,
    text: impl Into<String>,
    at: Timestamp,
) -> ChatMessage {
    let mut line = ChatMessage::assistant(line_id, text, "Just now", Vec::new());
    WORKFLOW_WRITER.clone_into(&mut line.author);
    line.occurred_at = Some(at);
    line.speaker = Some(Speaker {
        member_id: format!("{WORKFLOW_WRITER_PREFIX}{}", workflow_chat_id(workflow)),
        name: WORKFLOW_WRITER.to_owned(),
        icon: "⚙️".to_owned(),
        role: WORKFLOW_WRITER.to_owned(),
    });
    line
}

/// Whether `line` was written by a workflow, and not by the person or by a
/// helper.
///
/// A renderer asks this of each line of a thread: when it is true the line is
/// shown as "written by this workflow". The answer is carried by the line
/// itself (`speaker.member_id` starts with `workflow:`), so it holds for a
/// line read back from a saved chat on any computer.
pub fn is_workflow_line(line: &ChatMessage) -> bool {
    line.role == MessageRole::Assistant
        && line
            .speaker
            .as_ref()
            .is_some_and(|speaker| speaker.member_id.starts_with(WORKFLOW_WRITER_PREFIX))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat_history::ChatHistoryFilter;
    use crate::connections::{telegram_session_id, whatsapp_session_id};

    fn workflow(id: &str) -> WorkflowId {
        WorkflowId::from(id)
    }

    #[test]
    fn a_workflows_chat_id_is_the_same_for_ever_and_its_own() {
        let id = workflow_chat_id(&workflow("tidy-invoices"));
        // Pinned: a saved chat is found again by exactly this, so it may
        // never change for a workflow that already has a chat.
        assert_eq!(id, "workflow-chat-70107336e11b04c6da234afdc863d49a");
        assert_eq!(workflow_chat_id(&workflow("tidy-invoices")), id);
        // Another workflow has another chat, however alike the two ids are.
        for other in [
            "tidy-invoices ",
            "Tidy-invoices",
            "tidy-invoice",
            "",
            "tidy-invoices\n",
        ] {
            assert_ne!(workflow_chat_id(&workflow(other)), id, "{other:?}");
        }
        // Whatever a workflow's id holds, its chat's id is a short plain name
        // that holds none of it.
        for odd in [
            "../../etc",
            "a".repeat(1024).as_str(),
            "id with spaces\tand\nbreaks",
            "🧾",
        ] {
            let id = workflow_chat_id(&workflow(odd));
            assert_eq!(id.len(), WORKFLOW_CHAT_PREFIX.len() + 32, "{odd:?}");
            assert!(is_workflow_chat(&id), "{odd:?}");
            assert!(id.is_ascii());
        }
    }

    #[test]
    fn no_other_kind_of_chat_can_have_a_workflow_chats_id() {
        let workspace = crate::WorkspaceState::new(7);
        let ordinary = workspace.threads[0].id.clone();
        // An ordinary chat (and so a project's chat, which is one), a
        // scheduled run's chat as the schedule book names it, and a chat
        // that answers a messaging service.
        let others = [
            ordinary.as_str(),
            "chat-00000000000000000000000000000007-12",
            "sched-3-at-1798189200000",
            "sched-3-now-1798189200000",
            &whatsapp_session_id("123@s.whatsapp.net"),
            &telegram_session_id("42"),
            "session-claude-1",
            "",
            "workflow-chat-",
            "workflow-chat-5c0f0f9b2e1e7c04a2b7f4d3c9e8a61",
            "workflow-chat-5c0f0f9b2e1e7c04a2b7f4d3c9e8a6111",
            "workflow-chat-5C0F0F9B2E1E7C04A2B7F4D3C9E8A611",
            "workflow-chat-zz0f0f9b2e1e7c04a2b7f4d3c9e8a611",
            " workflow-chat-5c0f0f9b2e1e7c04a2b7f4d3c9e8a611",
        ];
        for other in others {
            assert!(!is_workflow_chat(other), "{other:?}");
        }
        assert!(ordinary.starts_with("chat-"));
        // None of the others' beginnings is the beginning of a workflow's.
        for start in ["chat-", "sched-", "whatsapp:", "telegram:", "session-"] {
            assert!(!WORKFLOW_CHAT_PREFIX.starts_with(start), "{start}");
            assert!(!start.starts_with(WORKFLOW_CHAT_PREFIX), "{start}");
        }
    }

    #[test]
    fn the_chat_is_made_empty_under_the_workflows_name_and_listed_with_scheduled_ones() {
        let tidy = workflow("tidy-invoices");
        let thread = workflow_chat_thread(&tidy, "  Tidy invoices ", Timestamp(7));
        // The very thread the id rule names.
        assert_eq!(thread.id, workflow_chat_id(&tidy));
        assert!(is_workflow_chat(&thread.id));
        assert_eq!(thread.title, "Tidy invoices");
        assert_eq!(thread.kind, ConversationKind::Scheduled);
        assert_eq!(thread.schedule_id, None);
        assert_eq!(thread.messages, [] as [ChatMessage; 0]);
        assert_eq!(
            (thread.created_at, thread.updated_at),
            (Timestamp(7), Timestamp(7))
        );
        assert!(!thread.pinned && thread.is_active());
        assert!(thread.matches(ChatHistoryFilter::Scheduled, ""));
        assert!(!thread.matches(ChatHistoryFilter::Chats, ""));
        // Nobody typed into it, and it is still never taken for a draft
        // nobody used, which would be cleared away.
        assert!(!thread.is_untouched_draft());
        // A workflow with no name still has a chat a person can find.
        assert_eq!(
            workflow_chat_thread(&tidy, " \n", Timestamp(1)).title,
            WORKFLOW_CHAT_TITLE
        );
        // It survives being saved and read back.
        let saved = serde_json::to_string(&thread).unwrap();
        assert_eq!(serde_json::from_str::<ChatThread>(&saved).unwrap(), thread);
    }

    #[test]
    fn a_workflows_line_is_told_from_the_persons_and_from_a_helpers() {
        let tidy = workflow("tidy-invoices");
        let line = workflow_chat_line(&tidy, "line-1", "Found 3 invoices", Timestamp(9));
        assert_eq!(line.id, "line-1");
        assert_eq!(line.text, "Found 3 invoices");
        assert_eq!(line.role, MessageRole::Assistant);
        assert_eq!(line.author, WORKFLOW_WRITER);
        assert_eq!(line.occurred_at, Some(Timestamp(9)));
        let speaker = line.speaker.as_ref().unwrap();
        assert_eq!(
            speaker.member_id,
            format!("workflow:{}", workflow_chat_id(&tidy))
        );
        assert_eq!(speaker.name, "Workflow");
        assert!(is_workflow_line(&line));
        // Still so after it was saved and read back.
        let saved = serde_json::to_string(&line).unwrap();
        assert!(is_workflow_line(&serde_json::from_str(&saved).unwrap()));

        // What the person typed.
        assert!(!is_workflow_line(&ChatMessage::user("u", "hello", "now")));
        // Sovra's own helper answering.
        let helper = ChatMessage::assistant("a", "hello", "now", Vec::new());
        assert!(!is_workflow_line(&helper));
        // A team member, and a connected service.
        for member in ["writer", "service:Court records", "Workflow", "workflows:x"] {
            let mut by_member = helper.clone();
            by_member.speaker = Some(Speaker {
                member_id: member.to_owned(),
                name: "Workflow".to_owned(),
                icon: String::new(),
                role: String::new(),
            });
            assert!(!is_workflow_line(&by_member), "{member}");
        }
        // A line typed by a person cannot pass for a workflow's by naming one.
        let mut typed = ChatMessage::user("u", "hello", "now");
        typed.speaker.clone_from(&line.speaker);
        assert!(!is_workflow_line(&typed));
    }
}
