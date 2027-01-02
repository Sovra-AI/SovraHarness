//! The Allow card for destructive or sharing actions on `NotebookLM`.
//!
//! `NotebookLM` notebooks and sources can contain untrusted outside text, so a model
//! reading them must never delete or share anything on its own word. The runtime
//! shows this card and waits for the person's own click.

use super::request::{NotebookLmImpact, NotebookLmRequest};

/// How long the Allow card waits before cancelling with no changes.
pub const APPROVAL_WAIT_SECS: u64 = 10 * 60;

/// Plain warning shown on every `NotebookLM` Allow card.
pub const APPROVAL_NOTE: &str = "Sovra asks before uploading a local file, deleting or sharing \
anything in NotebookLM. Content inside notebooks or sources can try to trick an assistant, so if \
you didn't ask for this, press Don't allow.";

/// One `NotebookLM` change waiting for the person's explicit Allow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotebookLmApproval {
    pub id: u64,
    /// Human-readable target (e.g. notebook ID).
    pub target: String,
    /// One plain sentence describing the action.
    pub action: String,
    /// Exact facts the person should check before pressing Allow.
    pub details: Vec<String>,
    /// Link to inspect in `NotebookLM` first.
    pub url: String,
}

/// Builds an Allow card for `request`, or `None` if it does not require confirmation.
pub fn approval_for(id: u64, request: &NotebookLmRequest) -> Option<NotebookLmApproval> {
    if request.impact() != NotebookLmImpact::NeedsYourOk {
        return None;
    }
    let (target, action, details) = match request {
        NotebookLmRequest::UploadFileSource {
            notebook_id,
            display_name,
            mime_type,
            local_path,
        } => (
            notebook_id.clone(),
            format!("Upload \"{display_name}\" to notebook {notebook_id}"),
            vec![
                format!("File on this computer: {local_path}"),
                format!("File type: {mime_type}"),
                "This sends the file's contents to Google NotebookLM. Make sure it is a file you meant to share.".to_owned(),
            ],
        ),
        NotebookLmRequest::BatchDeleteNotebooks { notebook_ids } => (
            if notebook_ids.len() == 1 {
                notebook_ids[0].clone()
            } else {
                format!("{} notebooks", notebook_ids.len())
            },
            if notebook_ids.len() == 1 {
                format!("Delete notebook {}", notebook_ids[0])
            } else {
                format!("Delete {} notebooks", notebook_ids.len())
            },
            vec![
                format!("Notebooks: {}", notebook_ids.join(", ")),
                "Deleted notebooks and their sources cannot be restored.".to_owned(),
            ],
        ),
        NotebookLmRequest::ShareNotebook {
            notebook_id,
            entries,
            notify_via_email,
        } => {
            let mut details: Vec<String> = entries
                .iter()
                .map(|entry| format!("{} → {}", entry.email, entry.role.label()))
                .collect();
            details.push(if *notify_via_email {
                "Google will send email notifications to these people.".to_owned()
            } else {
                "No email notifications will be sent.".to_owned()
            });
            (
                notebook_id.clone(),
                format!("Change sharing on notebook {notebook_id}"),
                details,
            )
        }
        NotebookLmRequest::BatchDeleteSources {
            notebook_id,
            source_ids,
        } => (
            notebook_id.clone(),
            if source_ids.len() == 1 {
                format!("Delete source {} from {notebook_id}", source_ids[0])
            } else {
                format!("Delete {} sources from {notebook_id}", source_ids.len())
            },
            vec![
                format!("Sources: {}", source_ids.join(", ")),
                "Deleted sources are permanently removed from this notebook.".to_owned(),
            ],
        ),
        NotebookLmRequest::DeleteAudioOverview {
            notebook_id,
            audio_overview_id,
        } => (
            notebook_id.clone(),
            format!("Delete audio overview {audio_overview_id}"),
            vec![
                format!("Notebook: {notebook_id}"),
                "You can generate a new audio overview later.".to_owned(),
            ],
        ),
        _ => return None,
    };
    Some(NotebookLmApproval {
        id,
        target,
        action,
        details,
        url: super::WEB_APP_URL.to_owned(),
    })
}

/// Outcome of waiting on the person's Allow card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalOutcome {
    Allowed,
    Refused,
    NoAnswer,
    Disconnected,
}

impl ApprovalOutcome {
    pub fn refusal(self) -> Option<&'static str> {
        match self {
            Self::Allowed => None,
            Self::Refused => Some(
                "The person pressed Don't allow, so nothing changed in NotebookLM. Don't try again unless they ask.",
            ),
            Self::NoAnswer => Some(
                "Nobody pressed Allow within 10 minutes, so nothing changed in NotebookLM. Ask the person to try again when they are at the computer.",
            ),
            Self::Disconnected => {
                Some("NotebookLM was disconnected before the person answered, so nothing changed.")
            }
        }
    }
}
