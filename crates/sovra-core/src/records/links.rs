//! Ties from a plan or a pack to the live decisions and outside parties.
//!
//! A tie remembers what it saw when it was saved. The runtime reads the same
//! record again whenever the plan or pack is opened, so a plan cannot quietly
//! drift away from what the company does and a pack can show that the history
//! it relied on is still kept.

use serde::{Deserialize, Serialize};

use super::{CompanyRecord, RecordDraft, RecordError, RecordKind, RecordStatus};
use crate::decisions::{DecisionRecord, DecisionStatus, decision_time};
use crate::{LocalZone, Timestamp};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LinkKind {
    Decision,
    Party,
}

impl LinkKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Decision => "Decision",
            Self::Party => "Outside party",
        }
    }

    /// Control-ID stem. Never shown.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Decision => "decision",
            Self::Party => "party",
        }
    }
}

/// What a linked record said at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkSeen {
    pub title: String,
    pub status: String,
    /// An accepted decision, or an outside party still in use.
    pub live: bool,
    pub revision: u64,
    pub versions: usize,
    /// The working, in plain lines: who drafted and accepted it, what it cited,
    /// which model wrote the reply it started from.
    pub facts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordLink {
    pub to: LinkKind,
    pub id: String,
    /// Written by the runtime at save. A form sends `None`.
    #[serde(default)]
    pub seen: Option<LinkSeen>,
}

/// The same linked record, read again now. `None` when it cannot be found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkLive {
    pub to: LinkKind,
    pub id: String,
    pub now: Option<LinkSeen>,
}

/// A record a form may tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkChoice {
    pub to: LinkKind,
    pub id: String,
    pub title: String,
    pub status: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkStanding {
    Same,
    Changed,
    NotLive,
    HistoryLost,
    Missing,
}

impl LinkStanding {
    pub fn words(self) -> &'static str {
        match self {
            Self::Same => "Unchanged since this was saved. Its history is still kept.",
            Self::Changed => {
                "Changed since this was saved. Its earlier versions are still kept. Look at it again."
            }
            Self::NotLive => {
                "Not a live position right now. Its history is still kept. Look at it again."
            }
            Self::HistoryLost => "Earlier versions this relied on are missing.",
            Self::Missing => "Could not be found on this computer.",
        }
    }
}

impl LinkSeen {
    pub fn of_decision(
        record: &DecisionRecord,
        now: Timestamp,
        zone: &LocalZone,
    ) -> Result<Self, RecordError> {
        let read = |error: crate::decisions::DecisionError| RecordError(error.to_string());
        let version = record.current().map_err(read)?;
        let status = record.summary().map_err(read)?.status(now, zone);
        let draft = &version.draft;
        let mut facts = vec![
            format!("Answer: {}", draft.decision),
            format!(
                "Drafted by {} on {}",
                version.drafted_by.name,
                decision_time(version.saved_at, zone)
            ),
            version.accepted.as_ref().map_or_else(
                || "Not accepted by a second person.".to_owned(),
                |accepted| {
                    format!(
                        "Accepted by {} on {}",
                        accepted.by.name,
                        decision_time(accepted.at, zone)
                    )
                },
            ),
            format!("Review on {}", draft.review_on),
        ];
        facts.extend(
            draft
                .evidence
                .iter()
                .map(|evidence| format!("Document cited: {}", evidence.reference)),
        );
        facts.push(match (&draft.chat, &draft.chat_model) {
            (Some(chat), Some(model)) => format!(
                "Started from a chat reply ({}). Model that wrote it: {model}.",
                chat.reference
            ),
            (Some(chat), None) => format!(
                "Started from a chat reply ({}). The model that wrote it was not recorded.",
                chat.reference
            ),
            (None, _) => "Written by a person. No AI reply is attached.".to_owned(),
        });
        Ok(Self {
            title: draft.question.clone(),
            status: status.label().to_owned(),
            live: status == DecisionStatus::Accepted,
            revision: record.revision,
            versions: record.versions.len(),
            facts,
        })
    }

    pub fn of_party(
        record: &CompanyRecord,
        now: Timestamp,
        zone: &LocalZone,
    ) -> Result<Self, RecordError> {
        let version = record.current()?;
        let status = record.summary()?.status(now, zone);
        let draft = &version.draft;
        let mut facts = vec![format!("Kind: {}", draft.type_label)];
        facts.extend(
            draft
                .sections
                .iter()
                .filter(|section| !section.text.trim().is_empty())
                .map(|section| format!("{}: {}", section.heading, section.text)),
        );
        facts.push(if draft.date.is_empty() {
            "No end date is written.".to_owned()
        } else {
            format!("Expires on {}", draft.date)
        });
        facts.push(format!(
            "Last saved by {} on {}",
            version.saved_by.name,
            decision_time(version.saved_at, zone)
        ));
        Ok(Self {
            title: draft.title.clone(),
            status: status.label(RecordKind::Party).to_owned(),
            live: status == RecordStatus::Current,
            revision: record.revision,
            versions: record.versions.len(),
            facts,
        })
    }
}

/// How a tie stands now against what it saw when it was saved.
pub fn standing(link: &RecordLink, live: &[LinkLive]) -> LinkStanding {
    let now = live
        .iter()
        .find(|candidate| candidate.to == link.to && candidate.id == link.id)
        .and_then(|candidate| candidate.now.as_ref());
    match (now, &link.seen) {
        (None, _) | (_, None) => LinkStanding::Missing,
        (Some(now), Some(seen)) if now.versions < seen.versions => LinkStanding::HistoryLost,
        (Some(now), Some(_)) if !now.live => LinkStanding::NotLive,
        (Some(now), Some(seen)) if now.revision != seen.revision => LinkStanding::Changed,
        (Some(_), Some(_)) => LinkStanding::Same,
    }
}

/// Whether anything this record is tied to moved after it was saved.
pub fn needs_another_look(draft: &RecordDraft, live: &[LinkLive]) -> bool {
    draft
        .links
        .iter()
        .any(|link| standing(link, live) != LinkStanding::Same)
}
