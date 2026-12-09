//! Company records beside decisions: the register of outside parties, separate
//! pieces of work, packs that show the working, and plans tied to live records.
//!
//! One model serves every kind; what differs between kinds is a row in [`KINDS`].
//! Identity, time, the language of record and the computer's name are supplied by
//! the runtime. Names are matched as written and prose is never interpreted, so
//! nothing here carries the rules of a market, licence or industry.

use serde::{Deserialize, Serialize};

use crate::decisions::{
    DecisionAcceptance, DecisionEnding, DecisionEvidence, DecisionPerson, review_date,
};
use crate::{LocalZone, Timestamp};

pub mod check;
pub mod links;
mod text;

#[cfg(test)]
mod tests;

pub use check::{CheckNote, Clash, Finding, check_new_work};
pub use links::{LinkChoice, LinkKind, LinkLive, LinkSeen, LinkStanding, RecordLink};

pub const RECORD_PAGE_SIZE: usize = 100;
const MAX_VERSIONS: usize = 128;
const MAX_TEXT: usize = 16_384;
const MAX_LIST: usize = 64;
const MAX_LINKS: usize = 32;
const MAX_HEADINGS: usize = 12;
/// Where the one settings row lives in the shared record table.
pub const SETTINGS_KEY: &str = "settings";

/// The lists a piece of work keeps, in [`KindSpec::lists`] order.
pub const ACTING_FOR: usize = 0;
pub const OTHER_SIDE: usize = 1;
pub const PEOPLE: usize = 2;
pub const PROMISES: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RecordKind {
    Party,
    Work,
    Pack,
    Plan,
}

/// A page of the company records screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RecordPage {
    Kind(RecordKind),
    /// The language of record, this computer's name and the pack headings.
    Settings,
}

/// A date a record carries, and whether a record may be saved without it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateSpec {
    pub label: &'static str,
    pub required: bool,
}

/// Everything that differs between kinds of record. Adding a kind is one row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KindSpec {
    pub kind: RecordKind,
    /// Storage key, ID prefix and control-ID stem. Never shown.
    pub slug: &'static str,
    pub page: &'static str,
    pub one: &'static str,
    pub about: &'static str,
    pub name_label: &'static str,
    pub types: &'static [&'static str],
    /// The same headings every time. Empty when the company chooses its own.
    pub headings: &'static [&'static str],
    /// Lists of names or sentences, one entry per line.
    pub lists: &'static [&'static str],
    pub date: Option<DateSpec>,
    /// Which other records this kind may be tied to.
    pub links: &'static [LinkKind],
    /// Shows the working: quoted documents and the computer it was made on.
    pub working: bool,
    /// Counts only after a second person accepts it.
    pub second_person: bool,
    /// Opened only by the people on it, and checked for a clash before it starts.
    pub walled: bool,
    pub current: &'static str,
    pub date_arrived: &'static str,
    pub closed: &'static str,
    pub close_action: &'static str,
    pub close_reason: &'static str,
}

pub const KINDS: [KindSpec; 4] = [
    KindSpec {
        kind: RecordKind::Party,
        slug: "party",
        page: "Outside parties",
        one: "outside party",
        about: "One page for each vendor, partner, tool or service your company depends on, with the same headings every time.",
        name_label: "Name",
        types: &["Vendor", "Partner", "Tool", "Service"],
        headings: &[
            "What it is",
            "Why we use it",
            "Who owns it inside the company",
            "What was checked",
            "What is watched",
            "What has gone wrong",
        ],
        lists: &[],
        date: Some(DateSpec {
            label: "When it expires (YYYY-MM-DD, or leave empty)",
            required: false,
        }),
        links: &[],
        working: false,
        second_person: false,
        walled: false,
        current: "In use",
        date_arrived: "Expired — look at this page again",
        closed: "No longer used",
        close_action: "Stop using this outside party",
        close_reason: "Why is it no longer used?",
    },
    KindSpec {
        kind: RecordKind::Work,
        slug: "work",
        page: "Pieces of work",
        one: "piece of work",
        about: "Keep what the company knows about one customer, deal, project or team inside it, and check for a clash before new work starts.",
        name_label: "Name of this work",
        types: &["Customer", "Deal", "Project", "Team"],
        headings: &["What this work is", "What we know", "What we agreed"],
        lists: &[
            "Who we act for",
            "The other side",
            "People on this work",
            "Promises that limit other work",
        ],
        date: None,
        links: &[],
        working: false,
        second_person: false,
        walled: true,
        current: "Open",
        date_arrived: "Open",
        closed: "Closed",
        close_action: "Close this piece of work",
        close_reason: "Why is this work closed?",
    },
    KindSpec {
        kind: RecordKind::Pack,
        slug: "pack",
        page: "Packs",
        one: "pack",
        about: "One saved pack for whoever asks: which computer, which model, which documents, who accepted the answer, and that the history is still kept.",
        name_label: "What this pack is about",
        types: &["Customer", "Board", "Insurer", "Auditor", "Someone else"],
        headings: &[],
        lists: &[],
        date: None,
        links: &[LinkKind::Decision, LinkKind::Party],
        working: true,
        second_person: false,
        walled: false,
        current: "Saved",
        date_arrived: "Saved",
        closed: "Withdrawn",
        close_action: "Withdraw this pack",
        close_reason: "Why is this pack withdrawn?",
    },
    KindSpec {
        kind: RecordKind::Plan,
        slug: "plan",
        page: "Plans",
        one: "plan",
        about: "A recovery plan, or a plan for stopping a product, tied to your live decisions and outside parties so it cannot drift away from them.",
        name_label: "Name of this plan",
        types: &["Recovery plan", "Plan for stopping a product"],
        headings: &[
            "What this plan covers",
            "What starts it",
            "Steps, in order",
            "Who leads and who must be told",
            "How we will know it worked",
        ],
        lists: &[],
        date: Some(DateSpec {
            label: "Look at this plan again on (YYYY-MM-DD)",
            required: true,
        }),
        links: &[LinkKind::Decision, LinkKind::Party],
        working: false,
        second_person: true,
        walled: false,
        current: "Accepted plan",
        date_arrived: "Review due — look at this plan again",
        closed: "No longer the plan",
        close_action: "End this plan",
        close_reason: "Why is this no longer the plan?",
    },
];

impl RecordKind {
    pub fn spec(self) -> &'static KindSpec {
        match self {
            Self::Party => &KINDS[0],
            Self::Work => &KINDS[1],
            Self::Pack => &KINDS[2],
            Self::Plan => &KINDS[3],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct RecordError(pub String);

fn fits(value: &str, label: &str, limit: usize) -> Result<(), RecordError> {
    if value.len() > limit {
        return Err(RecordError(format!("{label} must fit in {limit} bytes.")));
    }
    Ok(())
}

fn required(value: &str, label: &str, limit: usize) -> Result<(), RecordError> {
    if value.trim().is_empty() {
        return Err(RecordError(format!("{label} is required.")));
    }
    fits(value, label, limit)
}

/// The language that counts as the record, and one that may sit beside it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Languages {
    pub record: String,
    pub second: String,
}

impl Languages {
    /// Plain words for a copy or a page; empty when the company chose none.
    pub fn sentence(&self) -> String {
        match (self.record.is_empty(), self.second.is_empty()) {
            (true, _) => String::new(),
            (false, true) => format!("Language of record: {}.", self.record),
            (false, false) => format!(
                "Language of record: {}. {} sits beside it and is not the record.",
                self.record, self.second
            ),
        }
    }
}

/// What the company chose once for all of its records on this computer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordSettings {
    #[serde(default)]
    pub revision: u64,
    pub language: String,
    pub second_language: String,
    /// The company's own name for this computer; a pack says where it was made.
    pub computer: String,
    /// The headings every pack uses. Empty means [`DEFAULT_PACK_HEADINGS`].
    pub pack_headings: Vec<String>,
    #[serde(default)]
    pub saved_by: Option<DecisionPerson>,
    #[serde(default)]
    pub saved_at: Option<Timestamp>,
}

pub const DEFAULT_PACK_HEADINGS: [&str; 4] = [
    "What was asked",
    "What we answered",
    "What we relied on",
    "Who to contact",
];

impl RecordSettings {
    pub fn languages(&self) -> Languages {
        Languages {
            record: self.language.trim().to_owned(),
            second: self.second_language.trim().to_owned(),
        }
    }

    pub fn headings(&self) -> Vec<String> {
        if self.pack_headings.is_empty() {
            DEFAULT_PACK_HEADINGS.map(str::to_owned).to_vec()
        } else {
            self.pack_headings.clone()
        }
    }

    pub fn validate(&self) -> Result<(), RecordError> {
        fits(&self.language, "The language of record", 64)?;
        fits(&self.second_language, "The second language", 64)?;
        fits(&self.computer, "This computer's name", 128)?;
        let languages = self.languages();
        if !languages.second.is_empty() {
            if languages.record.is_empty() {
                return Err(RecordError(
                    "Choose the language of record before adding a second language.".into(),
                ));
            }
            if languages.second.to_lowercase() == languages.record.to_lowercase() {
                return Err(RecordError(
                    "The second language must differ from the language of record.".into(),
                ));
            }
        }
        if self.pack_headings.len() > MAX_HEADINGS {
            return Err(RecordError(format!(
                "A pack has at most {MAX_HEADINGS} headings."
            )));
        }
        for (index, heading) in self.pack_headings.iter().enumerate() {
            required(heading, "A pack heading", 128)?;
            if self.pack_headings[..index]
                .iter()
                .any(|earlier| earlier.trim().to_lowercase() == heading.trim().to_lowercase())
            {
                return Err(RecordError(format!(
                    "The pack heading “{}” is written twice.",
                    heading.trim()
                )));
            }
        }
        Ok(())
    }

    /// The next saved settings. Refuses a change made from a stale page.
    pub fn save(
        &self,
        expected: u64,
        mut next: Self,
        by: DecisionPerson,
        now: Timestamp,
    ) -> Result<Self, RecordError> {
        if self.revision != expected {
            return Err(RecordError(
                "These settings changed. Reopen them before trying again.".into(),
            ));
        }
        require_real_account(&by, "changing the company's record settings")?;
        next.language = next.language.trim().to_owned();
        next.second_language = next.second_language.trim().to_owned();
        next.computer = next.computer.trim().to_owned();
        next.pack_headings = next
            .pack_headings
            .iter()
            .map(|heading| heading.trim().to_owned())
            .filter(|heading| !heading.is_empty())
            .collect();
        next.validate()?;
        next.revision = self.revision + 1;
        next.saved_by = Some(by);
        next.saved_at = Some(now);
        Ok(next)
    }

    pub fn row(&self) -> Result<RecordRow, RecordError> {
        let json = to_json(self)?;
        Ok(RecordRow {
            kind: SETTINGS_KEY.into(),
            id: SETTINGS_KEY.into(),
            revision: self.revision,
            sort: String::new(),
            summary_json: json.clone(),
            record_json: json,
        })
    }
}

/// One heading and what is written under it. `beside` is the same wording in the
/// second language; it is never the record.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    pub heading: String,
    pub text: String,
    #[serde(default)]
    pub beside: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordDraft {
    pub title: String,
    /// One of [`KindSpec::types`].
    pub type_label: String,
    pub sections: Vec<Section>,
    /// One list per [`KindSpec::lists`] entry.
    #[serde(default)]
    pub lists: Vec<Vec<String>>,
    /// Calendar day, YYYY-MM-DD, on the person's clock. Empty when not written.
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub links: Vec<RecordLink>,
    /// Quotations copied from saved answers. Later file edits do not change them.
    #[serde(default)]
    pub passages: Vec<DecisionEvidence>,
    /// The accounts that may open a walled record.
    #[serde(default)]
    pub members: Vec<DecisionPerson>,
}

impl RecordDraft {
    /// A list by its position; empty when the kind has no such list.
    pub fn list(&self, index: usize) -> &[String] {
        self.lists.get(index).map_or(&[], Vec::as_slice)
    }

    pub fn validate(&self, kind: RecordKind) -> Result<(), RecordError> {
        let spec = kind.spec();
        required(&self.title, spec.name_label, 512)?;
        if !spec.types.contains(&self.type_label.as_str()) {
            return Err(RecordError(format!(
                "Choose what kind of {} this is.",
                spec.one
            )));
        }
        self.validate_sections(spec)?;
        if self.lists.len() != spec.lists.len() {
            return Err(RecordError(format!(
                "This {} form is out of date. Reopen it.",
                spec.one
            )));
        }
        for (label, list) in spec.lists.iter().zip(&self.lists) {
            if list.len() > MAX_LIST {
                return Err(RecordError(format!(
                    "“{label}” holds at most {MAX_LIST} lines."
                )));
            }
            for entry in list {
                required(entry, &format!("Each line under “{label}”"), 512)?;
            }
        }
        if spec.walled && self.list(ACTING_FOR).is_empty() {
            return Err(RecordError(
                "Write who this work is for, one name on each line.".into(),
            ));
        }
        match spec.date {
            Some(date) if date.required || !self.date.is_empty() => {
                record_date(&self.date, &LocalZone::utc())?;
            }
            Some(_) => {}
            None if self.date.is_empty() => {}
            None => {
                return Err(RecordError(format!("A {} has no date.", spec.one)));
            }
        }
        self.validate_ties(spec)
    }

    fn validate_sections(&self, spec: &KindSpec) -> Result<(), RecordError> {
        let stale = || RecordError(format!("The headings changed. Reopen this {}.", spec.one));
        if spec.headings.is_empty() {
            if self.sections.is_empty() || self.sections.len() > MAX_HEADINGS {
                return Err(stale());
            }
        } else if self.sections.len() != spec.headings.len()
            || self
                .sections
                .iter()
                .zip(spec.headings)
                .any(|(section, heading)| section.heading != *heading)
        {
            return Err(stale());
        }
        for (index, section) in self.sections.iter().enumerate() {
            required(&section.heading, "Each heading", 128)?;
            let label = format!("“{}”", section.heading);
            if index == 0 {
                required(&section.text, &label, MAX_TEXT)?;
            } else {
                fits(&section.text, &label, MAX_TEXT)?;
            }
            fits(&section.beside, &label, MAX_TEXT)?;
        }
        Ok(())
    }

    fn validate_ties(&self, spec: &KindSpec) -> Result<(), RecordError> {
        if self.links.len() > MAX_LINKS || self.passages.len() > MAX_LINKS {
            return Err(RecordError(format!(
                "A {} is tied to at most {MAX_LINKS} records and {MAX_LINKS} saved answers.",
                spec.one
            )));
        }
        for (index, link) in self.links.iter().enumerate() {
            required(&link.id, "A linked record", 128)?;
            if !spec.links.contains(&link.to)
                || self.links[..index]
                    .iter()
                    .any(|earlier| earlier.to == link.to && earlier.id == link.id)
            {
                return Err(RecordError(format!(
                    "This {} cannot be tied to that record.",
                    spec.one
                )));
            }
        }
        if !spec.working && !self.passages.is_empty() {
            return Err(RecordError(format!(
                "A {} does not quote saved answers.",
                spec.one
            )));
        }
        for passage in &self.passages {
            required(&passage.reference, "The source of a saved answer", 2_048)?;
            required(&passage.passage, "The wording of a saved answer", 32_768)?;
        }
        if spec.working && self.links.is_empty() && self.passages.is_empty() {
            return Err(RecordError(
                "A pack shows the working. Include at least one decision, outside party or saved answer.".into(),
            ));
        }
        if spec.second_person && self.links.is_empty() {
            return Err(RecordError(
                "Tie this plan to at least one decision or outside party.".into(),
            ));
        }
        if !spec.walled && !self.members.is_empty() {
            return Err(RecordError(format!(
                "A {} is not kept apart; it has no list of people.",
                spec.one
            )));
        }
        if self.members.len() > MAX_LIST {
            return Err(RecordError(format!(
                "At most {MAX_LIST} people can open one piece of work."
            )));
        }
        for member in &self.members {
            required(&member.account_id, "Each person's account", 128)?;
            required(&member.name, "Each person's name", 512)?;
        }
        Ok(())
    }
}

/// What the runtime knows at the moment of a save and writes into the version.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stamp {
    pub languages: Languages,
    pub computer: String,
    pub check: Option<CheckNote>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordVersion {
    pub draft: RecordDraft,
    pub saved_by: DecisionPerson,
    pub saved_at: Timestamp,
    #[serde(default)]
    pub languages: Languages,
    /// The company's name for the computer this version was saved on.
    #[serde(default)]
    pub computer: String,
    /// What the check for a clash said before this version was saved.
    #[serde(default)]
    pub check: Option<CheckNote>,
    #[serde(default)]
    pub accepted: Option<DecisionAcceptance>,
    #[serde(default)]
    pub closed: Option<DecisionEnding>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompanyRecord {
    pub kind: RecordKind,
    pub id: String,
    /// Changes on every mutation, including acceptance and closing, to reject stale actions.
    pub revision: u64,
    pub versions: Vec<RecordVersion>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordStatus {
    Current,
    NeedsAcceptance,
    DateArrived,
    Closed,
}

impl RecordStatus {
    pub fn label(self, kind: RecordKind) -> &'static str {
        let spec = kind.spec();
        match self {
            Self::Current => spec.current,
            Self::NeedsAcceptance => "Needs a second person's acceptance",
            Self::DateArrived => spec.date_arrived,
            Self::Closed => spec.closed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordSummary {
    pub kind: RecordKind,
    pub id: String,
    pub revision: u64,
    pub title: String,
    pub type_label: String,
    pub date: String,
    pub accepted: bool,
    pub closed: bool,
    pub versions: usize,
    /// Account IDs that may open a walled record; empty for an open kind.
    #[serde(default)]
    pub members: Vec<String>,
    /// Whom to ask about a walled record: the first person on it.
    #[serde(default)]
    pub owner: String,
    /// A walled record's lists, read by the check for a clash.
    #[serde(default)]
    pub lists: Vec<Vec<String>>,
    /// Withheld from a person who is not on this record.
    #[serde(default)]
    pub hidden: bool,
}

impl RecordSummary {
    /// The date falls due at the start of its day on `zone`'s clock.
    pub fn status(&self, now: Timestamp, zone: &LocalZone) -> RecordStatus {
        if self.closed {
            RecordStatus::Closed
        } else if self.kind.spec().second_person && !self.accepted {
            RecordStatus::NeedsAcceptance
        } else if !self.date.is_empty() && record_date(&self.date, zone).is_ok_and(|at| now >= at) {
            RecordStatus::DateArrived
        } else {
            RecordStatus::Current
        }
    }

    pub fn list(&self, index: usize) -> &[String] {
        self.lists.get(index).map_or(&[], Vec::as_slice)
    }

    pub fn may_open(&self, by: &DecisionPerson) -> bool {
        !self.kind.spec().walled || self.members.contains(&by.account_id)
    }

    /// What a person who is not on a walled record may see: that it exists, what
    /// kind it is and whom to ask. Its name and lists stay inside.
    #[must_use]
    pub fn seen_by(mut self, by: &DecisionPerson) -> Self {
        if !self.may_open(by) {
            self.title = format!("A {} you are not on", self.kind.spec().one);
            self.lists.clear();
            self.members.clear();
            self.hidden = true;
        }
        self
    }
}

/// One row of the shared record table. Core owns the wording of both columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordRow {
    pub kind: String,
    pub id: String,
    pub revision: u64,
    /// Lists are read in this order.
    pub sort: String,
    pub summary_json: String,
    pub record_json: String,
}

fn to_json<T: Serialize>(value: &T) -> Result<String, RecordError> {
    serde_json::to_string(value)
        .map_err(|error| RecordError(format!("This record could not be written: {error}")))
}

/// Reads a stored column. An unreadable row is reported, never guessed at.
pub fn from_json<T: for<'a> Deserialize<'a>>(json: &str) -> Result<T, RecordError> {
    serde_json::from_str(json)
        .map_err(|error| RecordError(format!("A saved record could not be read: {error}")))
}

/// A guest visit is not a named person.
fn require_real_account(by: &DecisionPerson, doing: &str) -> Result<(), RecordError> {
    required(&by.account_id, "A signed-in account", 128)?;
    required(&by.name, "The person's name", 512)?;
    if by.account_id == crate::auth::GUEST_ACCOUNT_ID {
        return Err(RecordError(format!(
            "Sign in with your own account before {doing}."
        )));
    }
    Ok(())
}

/// A strict calendar day that begins at its first moment on `zone`'s clock.
pub fn record_date(value: &str, zone: &LocalZone) -> Result<Timestamp, RecordError> {
    review_date(value, zone)
        .map_err(|_| RecordError("Use a real date as YYYY-MM-DD, from 1970 to 9999.".into()))
}

impl CompanyRecord {
    pub fn create(
        kind: RecordKind,
        id: String,
        draft: RecordDraft,
        by: DecisionPerson,
        now: Timestamp,
        stamp: Stamp,
    ) -> Result<Self, RecordError> {
        required(&id, "The record ID", 128)?;
        Ok(Self {
            kind,
            id,
            revision: 1,
            versions: vec![version(kind, draft, by, now, stamp)?],
        })
    }

    pub fn current(&self) -> Result<&RecordVersion, RecordError> {
        self.versions
            .last()
            .ok_or_else(|| RecordError("This record has no saved version.".into()))
    }

    pub fn summary(&self) -> Result<RecordSummary, RecordError> {
        let version = self.current()?;
        let walled = self.kind.spec().walled;
        Ok(RecordSummary {
            kind: self.kind,
            id: self.id.clone(),
            revision: self.revision,
            title: version.draft.title.clone(),
            type_label: version.draft.type_label.clone(),
            date: version.draft.date.clone(),
            accepted: version.accepted.is_some(),
            closed: version.closed.is_some(),
            versions: self.versions.len(),
            members: version
                .draft
                .members
                .iter()
                .map(|member| member.account_id.clone())
                .collect(),
            owner: version
                .draft
                .members
                .first()
                .map(|member| member.name.clone())
                .unwrap_or_default(),
            lists: if walled {
                version.draft.lists.clone()
            } else {
                Vec::new()
            },
            hidden: false,
        })
    }

    pub fn row(&self) -> Result<RecordRow, RecordError> {
        let summary = self.summary()?;
        self.current()?.draft.validate(self.kind)?;
        Ok(RecordRow {
            kind: self.kind.spec().slug.into(),
            id: self.id.clone(),
            revision: self.revision,
            sort: summary.title.trim().to_lowercase(),
            summary_json: to_json(&summary)?,
            record_json: to_json(self)?,
        })
    }

    fn check_revision(&self, expected: u64) -> Result<(), RecordError> {
        if self.revision != expected {
            return Err(RecordError(format!(
                "This {} changed. Reopen it before trying again.",
                self.kind.spec().one
            )));
        }
        Ok(())
    }

    /// A walled record opens only for the people on it.
    pub fn can_open(&self, by: &DecisionPerson) -> Result<(), RecordError> {
        if !self.kind.spec().walled {
            return Ok(());
        }
        require_real_account(by, "opening a piece of work that is kept apart")?;
        if self
            .current()?
            .draft
            .members
            .iter()
            .any(|member| member.account_id == by.account_id)
        {
            Ok(())
        } else {
            Err(RecordError(
                "You are not on this piece of work, so it stays closed to you. Ask someone who is on it.".into(),
            ))
        }
    }

    pub fn edit(
        &self,
        expected: u64,
        draft: RecordDraft,
        by: DecisionPerson,
        now: Timestamp,
        stamp: Stamp,
    ) -> Result<Self, RecordError> {
        self.check_revision(expected)?;
        self.can_open(&by)?;
        if self.versions.len() >= MAX_VERSIONS {
            return Err(RecordError(format!(
                "This record has {MAX_VERSIONS} versions. Start a new {} and name this one in it.",
                self.kind.spec().one
            )));
        }
        let mut next = self.clone();
        next.versions
            .push(version(self.kind, draft, by, now, stamp)?);
        next.revision += 1;
        Ok(next)
    }

    pub fn can_accept(
        &self,
        by: &DecisionPerson,
        now: Timestamp,
        zone: &LocalZone,
        live: &[LinkLive],
    ) -> Result<(), RecordError> {
        let spec = self.kind.spec();
        let version = self.current()?;
        if !spec.second_person {
            return Err(RecordError(format!(
                "A {} is kept as saved; it needs no acceptance.",
                spec.one
            )));
        }
        require_real_account(by, "accepting a company record")?;
        if self
            .versions
            .iter()
            .any(|version| version.saved_by.account_id == by.account_id)
        {
            return Err(RecordError(format!(
                "A second person must sign in with their own account to accept this {}. Its writers cannot accept it.",
                spec.one
            )));
        }
        if version.accepted.is_some() || version.closed.is_some() {
            return Err(RecordError(format!(
                "Save a new version before accepting this {} again.",
                spec.one
            )));
        }
        version.draft.validate(self.kind)?;
        if !version.draft.date.is_empty() && now >= record_date(&version.draft.date, zone)? {
            return Err(RecordError(
                "The date to look again has arrived. Save a new version with a later date.".into(),
            ));
        }
        if links::needs_another_look(&version.draft, live) {
            return Err(RecordError(format!(
                "A decision or outside party this {} is tied to has changed. Save a new version before accepting it.",
                spec.one
            )));
        }
        Ok(())
    }

    pub fn accept(
        &self,
        expected: u64,
        by: DecisionPerson,
        now: Timestamp,
        zone: &LocalZone,
        live: &[LinkLive],
    ) -> Result<Self, RecordError> {
        self.check_revision(expected)?;
        self.can_accept(&by, now, zone, live)?;
        let mut next = self.clone();
        if let Some(version) = next.versions.last_mut() {
            version.accepted = Some(DecisionAcceptance { by, at: now });
        }
        next.revision += 1;
        Ok(next)
    }

    /// Ends a record without deleting it: no longer used, closed, withdrawn or ended.
    pub fn close(
        &self,
        expected: u64,
        reason: String,
        by: DecisionPerson,
        now: Timestamp,
    ) -> Result<Self, RecordError> {
        self.check_revision(expected)?;
        self.can_open(&by)?;
        required(&reason, "The reason", 8_192)?;
        require_real_account(&by, "ending a company record")?;
        if self.current()?.closed.is_some() {
            return Err(RecordError(format!(
                "This {} has already ended.",
                self.kind.spec().one
            )));
        }
        let mut next = self.clone();
        if let Some(version) = next.versions.last_mut() {
            version.closed = Some(DecisionEnding {
                by,
                at: now,
                reason,
            });
        }
        next.revision += 1;
        Ok(next)
    }
}

fn version(
    kind: RecordKind,
    mut draft: RecordDraft,
    by: DecisionPerson,
    now: Timestamp,
    stamp: Stamp,
) -> Result<RecordVersion, RecordError> {
    let spec = kind.spec();
    required(&by.account_id, "A signed-in account", 128)?;
    required(&by.name, "The person's name", 512)?;
    if spec.walled {
        require_real_account(&by, "keeping a piece of work apart")?;
        // Whoever saves a piece of work stays on it; it can never lock everyone out.
        if !draft
            .members
            .iter()
            .any(|member| member.account_id == by.account_id)
        {
            draft.members.insert(0, by.clone());
        }
    }
    draft.validate(kind)?;
    if draft.links.iter().any(|link| link.seen.is_none()) {
        return Err(RecordError(
            "A record this is tied to could not be found. Reopen the form and choose again.".into(),
        ));
    }
    if spec.working && stamp.computer.trim().is_empty() {
        return Err(RecordError(
            "Name this computer under Record settings first. A pack says which computer it was made on.".into(),
        ));
    }
    Ok(RecordVersion {
        draft,
        saved_by: by,
        saved_at: now,
        languages: stamp.languages,
        computer: stamp.computer,
        check: stamp.check,
        accepted: None,
        closed: None,
    })
}

/// Everything a form needs before it opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub kind: RecordKind,
    pub settings: RecordSettings,
    /// Decisions and outside parties this kind may be tied to.
    pub choices: Vec<LinkChoice>,
    /// The accounts on this computer, for choosing who is on a piece of work.
    pub people: Vec<DecisionPerson>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordCommand {
    Load {
        kind: RecordKind,
        offset: usize,
    },
    Open {
        kind: RecordKind,
        id: String,
    },
    Prepare {
        kind: RecordKind,
    },
    /// `acknowledged` says the person saw the clashes and chose to go ahead.
    Save {
        kind: RecordKind,
        id: Option<String>,
        expected_revision: u64,
        draft: Box<RecordDraft>,
        acknowledged: bool,
    },
    /// Says what a new piece of work would clash with, without saving anything.
    Check {
        id: Option<String>,
        draft: Box<RecordDraft>,
    },
    Accept {
        kind: RecordKind,
        id: String,
        expected_revision: u64,
    },
    Close {
        kind: RecordKind,
        id: String,
        expected_revision: u64,
        reason: String,
    },
    LoadSettings,
    SaveSettings {
        expected_revision: u64,
        settings: Box<RecordSettings>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordEvent {
    Listed {
        kind: RecordKind,
        records: Vec<RecordSummary>,
        offset: usize,
        more: bool,
    },
    Opened {
        record: Box<CompanyRecord>,
        live: Vec<LinkLive>,
    },
    Saved {
        record: Box<CompanyRecord>,
        live: Vec<LinkLive>,
    },
    Prepared(Box<Prepared>),
    /// `held` means a save is waiting for the person to read these clashes.
    Checked {
        findings: Vec<Finding>,
        works: usize,
        held: bool,
    },
    Settings(Box<RecordSettings>),
    Error(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecordBook {
    /// Which kind `records` lists; `None` before the first page arrives.
    pub kind: Option<RecordKind>,
    pub records: Vec<RecordSummary>,
    pub offset: usize,
    pub more: bool,
    pub open: Option<Box<CompanyRecord>>,
    /// How each record the open one is tied to stands right now.
    pub live: Vec<LinkLive>,
    pub prepared: Option<Box<Prepared>>,
    pub settings: Option<Box<RecordSettings>>,
    pub error: Option<String>,
}

impl RecordBook {
    pub fn apply(&mut self, event: &RecordEvent) {
        self.error = None;
        match event {
            RecordEvent::Listed {
                kind,
                records,
                offset,
                more,
            } => {
                self.kind = Some(*kind);
                self.records.clone_from(records);
                self.offset = *offset;
                self.more = *more;
            }
            RecordEvent::Opened { record, live } | RecordEvent::Saved { record, live } => {
                self.open = Some(record.clone());
                self.live.clone_from(live);
                if let Ok(summary) = record.summary()
                    && let Some(existing) = self
                        .records
                        .iter_mut()
                        .find(|existing| existing.kind == record.kind && existing.id == record.id)
                {
                    *existing = summary;
                }
            }
            RecordEvent::Prepared(prepared) => {
                self.settings = Some(Box::new(prepared.settings.clone()));
                self.prepared = Some(prepared.clone());
            }
            RecordEvent::Settings(settings) => self.settings = Some(settings.clone()),
            RecordEvent::Checked { .. } => {}
            RecordEvent::Error(message) => self.error = Some(message.clone()),
        }
    }
}
