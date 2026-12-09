//! The check before new work starts.
//!
//! It compares the names written on a new piece of work with the names on every
//! open piece of work and says where they meet: the company already holds the
//! other side, a promise names one of the parties, or one person is in two places.
//! Names are matched as written. Whether a match is a problem is a person's call.

use serde::{Deserialize, Serialize};

use super::{ACTING_FOR, OTHER_SIDE, PEOPLE, PROMISES, RecordDraft, RecordSummary};
use crate::Timestamp;
use crate::decisions::DecisionPerson;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Clash {
    /// The company is already on the other side from this party.
    OtherSide,
    /// A written promise names this party.
    Promise,
    /// The same person appears in two places.
    Person,
}

impl Clash {
    pub fn label(self) -> &'static str {
        match self {
            Self::OtherSide => "The company already holds the other side",
            Self::Promise => "A promise names this party",
            Self::Person => "The same person in two places",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub clash: Clash,
    /// The name as the person wrote it on the new work.
    pub name: String,
    pub words: String,
    /// The other piece of work, when the person asking may open it.
    pub work: Option<String>,
}

/// What the check said when a version was saved. Kept with that version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckNote {
    pub at: Timestamp,
    /// How many other open pieces of work were read.
    pub works: usize,
    /// The clashes the person saw before choosing to go ahead. Empty means none.
    pub findings: Vec<String>,
}

/// Letters and digits in lower case, single spaces between words. "Acme, Ltd."
/// and "acme ltd" are one name; "Acme Limited" is another.
fn key(name: &str) -> String {
    let mut key = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_alphanumeric() {
            key.extend(ch.to_lowercase());
        } else if !key.ends_with(' ') && !key.is_empty() {
            key.push(' ');
        }
    }
    key.truncate(key.trim_end().len());
    key
}

/// Whether `sentence` contains `name` as whole words.
fn names(sentence: &str, name: &str) -> bool {
    let name = key(name);
    name.chars().count() > 1 && format!(" {} ", key(sentence)).contains(&format!(" {name} "))
}

fn same(a: &str, b: &str) -> bool {
    let a = key(a);
    !a.is_empty() && a == key(b)
}

/// Every place the new work meets an open piece of work. `skip` is the record
/// being edited. A piece of work `viewer` is not on is named only by whom to ask.
pub fn check_new_work(
    draft: &RecordDraft,
    skip: Option<&str>,
    existing: &[RecordSummary],
    viewer: &DecisionPerson,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    for other in existing
        .iter()
        .filter(|other| !other.closed && skip != Some(other.id.as_str()))
    {
        let open = other.may_open(viewer);
        let place = if open {
            format!("“{}”", other.title)
        } else if other.owner.is_empty() {
            "a piece of work you are not on".to_owned()
        } else {
            format!("a piece of work you are not on (ask {})", other.owner)
        };
        let mut add = |clash, name: &str, words: String| {
            findings.push(Finding {
                clash,
                name: name.to_owned(),
                words,
                work: open.then(|| other.id.clone()),
            });
        };
        for name in draft.list(ACTING_FOR) {
            if other.list(OTHER_SIDE).iter().any(|side| same(side, name)) {
                add(
                    Clash::OtherSide,
                    name,
                    format!("You would act for {name}. In {place} {name} is the other side."),
                );
            }
        }
        for name in draft.list(OTHER_SIDE) {
            if other.list(ACTING_FOR).iter().any(|side| same(side, name)) {
                add(
                    Clash::OtherSide,
                    name,
                    format!(
                        "{name} would be the other side. The company already acts for {name} in {place}."
                    ),
                );
            }
        }
        let parties = |lists: [&[String]; 2]| lists.concat();
        for name in parties([draft.list(ACTING_FOR), draft.list(OTHER_SIDE)]) {
            for promise in other.list(PROMISES) {
                if names(promise, &name) {
                    add(
                        Clash::Promise,
                        &name,
                        if open {
                            format!("A promise in {place} names {name}: “{promise}”")
                        } else {
                            format!("A promise in {place} names {name}.")
                        },
                    );
                }
            }
            if other.list(PEOPLE).iter().any(|person| same(person, &name)) {
                add(
                    Clash::Person,
                    &name,
                    format!("{name} is a party here and one of the people on {place}."),
                );
            }
        }
        for name in parties([other.list(ACTING_FOR), other.list(OTHER_SIDE)]) {
            for promise in draft.list(PROMISES) {
                if names(promise, &name) {
                    add(
                        Clash::Promise,
                        &name,
                        format!("Your promise “{promise}” names a party in {place}."),
                    );
                }
            }
        }
        for person in draft.list(PEOPLE) {
            if other.list(PEOPLE).iter().any(|theirs| same(theirs, person)) {
                add(
                    Clash::Person,
                    person,
                    format!(
                        "{person} is also on {place}. What is known in one must not reach the other."
                    ),
                );
            }
            if [ACTING_FOR, OTHER_SIDE]
                .iter()
                .any(|list| other.list(*list).iter().any(|side| same(side, person)))
            {
                add(
                    Clash::Person,
                    person,
                    format!("{person} is on this work and is a party in {place}."),
                );
            }
        }
    }
    findings
}

impl CheckNote {
    pub fn of(findings: &[Finding], works: usize, at: Timestamp) -> Self {
        Self {
            at,
            works,
            findings: findings
                .iter()
                .map(|finding| format!("{}: {}", finding.clash.label(), finding.words))
                .collect(),
        }
    }

    /// The saved check in one sentence.
    pub fn sentence(&self) -> String {
        let works = match self.works {
            1 => "1 other open piece of work".to_owned(),
            count => format!("{count} other open pieces of work"),
        };
        if self.findings.is_empty() {
            format!("Checked against {works} before saving. No clash was found.")
        } else {
            format!(
                "Checked against {works} before saving. The person saw {} and chose to go ahead.",
                match self.findings.len() {
                    1 => "1 clash".to_owned(),
                    count => format!("{count} clashes"),
                }
            )
        }
    }
}
