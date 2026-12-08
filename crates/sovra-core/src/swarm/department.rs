//! Departments: each business unit (legal, finance, engineering) keeps custody of
//! its own memory.
//!
//! A department is a set of people and a policy. The rules are enforced **before**
//! retrieval and before replication (principle 4, "filter before retrieval"): a
//! person outside a department never gets its items in a search, and its items are
//! only ever copied to computers that belong to its members. Sending a department's
//! words to a cloud model, or letting them train a shared model, are two more
//! switches that start off.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::group::{DeviceId, PersonId};

/// The longest department id: a short slug such as `legal` or `finance-emea`.
pub const MAX_DEPARTMENT_ID_CHARS: usize = 48;

/// A department's stable slug.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct DepartmentId(String);

/// Why a department id was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DepartmentIdError {
    #[error(
        "a department id needs 1 to {MAX_DEPARTMENT_ID_CHARS} lowercase letters, digits or dashes"
    )]
    Invalid,
}

impl DepartmentId {
    pub fn new(slug: impl Into<String>) -> Result<Self, DepartmentIdError> {
        let slug = slug.into();
        let valid = !slug.is_empty()
            && slug.len() <= MAX_DEPARTMENT_ID_CHARS
            && !slug.starts_with('-')
            && !slug.ends_with('-')
            && slug
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if valid {
            Ok(Self(slug))
        } else {
            Err(DepartmentIdError::Invalid)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The id for a name a person typed, or `None` when the name has no letters
    /// or digits in any script.
    ///
    /// - A name in plain Latin letters and digits keeps its readable slug
    ///   ("Legal & HR" → `legal-hr`), as it always has, so saved ids still match.
    /// - A name with any other letters ("法務", "Юристы", "Légal") cannot be spelled
    ///   in a slug without dropping them, which used to refuse the name or merge
    ///   two different names into one id. It gets `d-` and twelve hex digits of the
    ///   hash of the name instead (lowercased, spaces collapsed).
    ///
    /// To change a department that already exists, look it up by the name people
    /// see first: [`Self::resolve`].
    pub fn from_name(name: &str) -> Option<Self> {
        let folded = name
            .split_whitespace()
            .map(str::to_lowercase)
            .collect::<Vec<_>>()
            .join(" ");
        let mut slug = String::new();
        for c in folded.chars() {
            if c.is_ascii_alphanumeric() {
                slug.push(c);
            } else if !slug.is_empty() && !slug.ends_with('-') {
                slug.push('-');
            }
        }
        let slug: String = slug.chars().take(MAX_DEPARTMENT_ID_CHARS).collect();
        let slug = slug.trim_end_matches('-');
        let lossy = folded.chars().any(|c| c.is_alphanumeric() && !c.is_ascii());
        if lossy {
            let hex = blake3::hash(folded.as_bytes()).to_hex();
            return Self::new(format!("d-{}", &hex[..12])).ok();
        }
        Self::new(slug).ok()
    }

    /// The id to save a department under when a person types `name`: the id of
    /// the department already shown under that name (ignoring case and extra
    /// spaces), else [`Self::from_name`]. Departments made before ids could hold
    /// every script keep their old id this way.
    pub fn resolve<'a>(
        name: &str,
        existing: impl IntoIterator<Item = (&'a Self, &'a str)>,
    ) -> Option<Self> {
        let fold = |text: &str| {
            text.split_whitespace()
                .map(str::to_lowercase)
                .collect::<Vec<_>>()
                .join(" ")
        };
        let wanted = fold(name);
        existing
            .into_iter()
            .find(|(_, shown)| !wanted.is_empty() && fold(shown) == wanted)
            .map(|(id, _)| id.clone())
            .or_else(|| Self::from_name(name))
    }
}

impl TryFrom<String> for DepartmentId {
    type Error = DepartmentIdError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<DepartmentId> for String {
    fn from(value: DepartmentId) -> Self {
        value.0
    }
}

impl std::fmt::Display for DepartmentId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Whether a department's knowledge may train a shared model.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrainingConsent {
    /// Never. The default, and the only sensible setting for matter lanes in law.
    #[default]
    Off,
    /// Only examples a person approved, only with privacy noise and secure sums.
    ApprovedExamples,
}

/// One business unit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Department {
    pub id: DepartmentId,
    /// The name people see ("Legal").
    pub name: String,
    pub members: BTreeSet<PersonId>,
    /// Who may approve something leaving this department. Empty means any member.
    #[serde(default)]
    pub approvers: BTreeSet<PersonId>,
    /// Whether its words may be sent to a model outside the company's computers.
    #[serde(default)]
    pub cloud_allowed: bool,
    #[serde(default)]
    pub training: TrainingConsent,
}

impl Department {
    /// A department with no cloud and no training, the safe default.
    pub fn new(id: DepartmentId, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            members: BTreeSet::new(),
            approvers: BTreeSet::new(),
            cloud_allowed: false,
            training: TrainingConsent::Off,
        }
    }

    /// Whether `person` may sign off on something leaving this department.
    pub fn may_approve(&self, person: &PersonId) -> bool {
        if self.approvers.is_empty() {
            self.members.contains(person)
        } else {
            self.approvers.contains(person)
        }
    }
}

/// Every department in the company and which person owns each computer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Directory {
    pub departments: BTreeMap<DepartmentId, Department>,
    /// The person each enrolled computer belongs to.
    pub devices: BTreeMap<DeviceId, PersonId>,
}

/// Why a department rule refused something.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CustodyError {
    #[error("there is no department called {0}")]
    UnknownDepartment(DepartmentId),
    #[error("that computer isn't enrolled")]
    UnknownDevice,
    #[error("that person isn't in {0}")]
    NotAMember(DepartmentId),
    #[error("{0} keeps its words on the company's own computers")]
    CloudBlocked(DepartmentId),
    #[error("{0} hasn't agreed to train shared models")]
    TrainingOff(DepartmentId),
}

impl Directory {
    pub fn add(&mut self, department: Department) {
        self.departments.insert(department.id.clone(), department);
    }

    pub fn department(&self, id: &DepartmentId) -> Result<&Department, CustodyError> {
        self.departments
            .get(id)
            .ok_or_else(|| CustodyError::UnknownDepartment(id.clone()))
    }

    /// The departments `person` belongs to.
    pub fn departments_of(&self, person: &PersonId) -> BTreeSet<DepartmentId> {
        self.departments
            .values()
            .filter(|department| department.members.contains(person))
            .map(|department| department.id.clone())
            .collect()
    }

    /// Whether `person` may read items of `department`.
    pub fn may_read(&self, person: &PersonId, department: &DepartmentId) -> bool {
        self.departments
            .get(department)
            .is_some_and(|d| d.members.contains(person))
    }

    /// Search hits `person` may see, in their original order. Applied to the
    /// candidates before ranking or any model sees them.
    pub fn filter_for<'a, T>(
        &self,
        person: &PersonId,
        hits: impl IntoIterator<Item = (&'a DepartmentId, T)>,
    ) -> Vec<T> {
        let mine = self.departments_of(person);
        hits.into_iter()
            .filter(|(department, _)| mine.contains(*department))
            .map(|(_, hit)| hit)
            .collect()
    }

    /// Whether an item of `department` may be copied onto computer `to`: only to a
    /// computer owned by one of the department's members.
    pub fn may_replicate(
        &self,
        department: &DepartmentId,
        to: &DeviceId,
    ) -> Result<(), CustodyError> {
        let owner = self.devices.get(to).ok_or(CustodyError::UnknownDevice)?;
        if self.department(department)?.members.contains(owner) {
            Ok(())
        } else {
            Err(CustodyError::NotAMember(department.clone()))
        }
    }

    /// Whether `department`'s words may reach a cloud model.
    pub fn may_use_cloud(&self, department: &DepartmentId) -> Result<(), CustodyError> {
        if self.department(department)?.cloud_allowed {
            Ok(())
        } else {
            Err(CustodyError::CloudBlocked(department.clone()))
        }
    }

    /// Whether `department` contributes to shared training.
    pub fn may_train(&self, department: &DepartmentId) -> Result<(), CustodyError> {
        match self.department(department)?.training {
            TrainingConsent::ApprovedExamples => Ok(()),
            TrainingConsent::Off => Err(CustodyError::TrainingOff(department.clone())),
        }
    }

    /// The enrolled computers that may hold `department`'s items.
    pub fn custodians(&self, department: &DepartmentId) -> BTreeSet<DeviceId> {
        let Some(department) = self.departments.get(department) else {
            return BTreeSet::new();
        };
        self.devices
            .iter()
            .filter(|(_, owner)| department.members.contains(owner))
            .map(|(device, _)| *device)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(n: u8) -> PersonId {
        PersonId([n; 32])
    }
    fn device(n: u8) -> DeviceId {
        DeviceId([n; 32])
    }
    fn id(slug: &str) -> DepartmentId {
        DepartmentId::new(slug).expect("valid slug")
    }

    fn company() -> Directory {
        let mut directory = Directory::default();
        let mut legal = Department::new(id("legal"), "Legal");
        legal.members.insert(person(1));
        let mut finance = Department::new(id("finance"), "Finance");
        finance.members.extend([person(2), person(3)]);
        finance.training = TrainingConsent::ApprovedExamples;
        directory.add(legal);
        directory.add(finance);
        directory.devices.extend([
            (device(1), person(1)),
            (device(2), person(2)),
            (device(3), person(3)),
        ]);
        directory
    }

    #[test]
    fn slugs_are_short_lowercase_words() {
        assert!(DepartmentId::new("finance-emea").is_ok());
        for bad in ["", "Legal", "-x", "x-", "a b", &"x".repeat(49)] {
            assert!(DepartmentId::new(bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            DepartmentId::from_name("  Legal & HR "),
            Some(id("legal-hr"))
        );
        assert_eq!(
            DepartmentId::from_name("Finance (EMEA)"),
            Some(id("finance-emea"))
        );
        assert_eq!(DepartmentId::from_name("—!"), None);
        assert!(DepartmentId::from_name(&"a b ".repeat(40)).is_some());
    }

    #[test]
    fn a_name_in_any_script_gets_its_own_id_and_latin_names_keep_theirs() {
        for name in ["法務", "Юристы", "فريق", "Νομικό", "משפטי", "Légal"] {
            let made = DepartmentId::from_name(name).expect(name);
            assert!(made.as_str().starts_with("d-"), "{name}: {made}");
            assert_eq!(made.as_str().len(), 14);
            // The same name always gives the same id, whatever its case or spacing.
            assert_eq!(
                DepartmentId::from_name(&format!("  {} ", name.to_uppercase())),
                Some(made)
            );
        }
        // Names that used to lose their letters and land on one id no longer do.
        assert_ne!(
            DepartmentId::from_name("Légal"),
            DepartmentId::from_name("Lugal")
        );
        assert_ne!(
            DepartmentId::from_name("法務"),
            DepartmentId::from_name("財務")
        );
        assert_ne!(
            DepartmentId::from_name("Équipe A"),
            DepartmentId::from_name("quipe A")
        );
        // Plain names keep the ids already saved in group histories.
        for (name, slug) in [
            ("Legal", "legal"),
            ("Legal & HR", "legal-hr"),
            ("Finance — EMEA 2", "finance-emea-2"),
        ] {
            assert_eq!(DepartmentId::from_name(name), Some(id(slug)), "{name}");
        }
        assert_eq!(DepartmentId::from_name("   "), None);
    }

    #[test]
    fn typing_the_name_of_an_existing_department_finds_its_saved_id() {
        // Made before ids could hold accents: saved as `l-gal`, shown as "Légal".
        let old = id("l-gal");
        let existing = [(&old, "Légal")];
        assert_eq!(
            DepartmentId::resolve(" légal ", existing),
            Some(old.clone())
        );
        assert_eq!(
            DepartmentId::resolve("Lugal", existing),
            Some(id("lugal")),
            "a new name gets its own id"
        );
        assert_eq!(DepartmentId::resolve("  ", existing), None);
    }

    #[test]
    fn search_hits_are_filtered_by_department_before_anyone_sees_them() {
        let directory = company();
        let (legal, finance) = (id("legal"), id("finance"));
        let hits = [(&legal, "contract"), (&finance, "budget"), (&legal, "nda")];
        assert_eq!(directory.filter_for(&person(1), hits), ["contract", "nda"]);
        assert_eq!(directory.filter_for(&person(2), hits), ["budget"]);
        assert_eq!(directory.filter_for(&person(9), hits), Vec::<&str>::new());
    }

    #[test]
    fn items_only_replicate_to_their_departments_computers() {
        let directory = company();
        assert!(directory.may_replicate(&id("finance"), &device(3)).is_ok());
        assert_eq!(
            directory.may_replicate(&id("finance"), &device(1)),
            Err(CustodyError::NotAMember(id("finance")))
        );
        assert_eq!(
            directory.may_replicate(&id("finance"), &device(7)),
            Err(CustodyError::UnknownDevice)
        );
        assert_eq!(
            directory.custodians(&id("finance")),
            BTreeSet::from([device(2), device(3)])
        );
    }

    #[test]
    fn cloud_and_training_start_off() {
        let directory = company();
        assert_eq!(
            directory.may_use_cloud(&id("legal")),
            Err(CustodyError::CloudBlocked(id("legal")))
        );
        assert_eq!(
            directory.may_train(&id("legal")),
            Err(CustodyError::TrainingOff(id("legal")))
        );
        assert!(directory.may_train(&id("finance")).is_ok());
    }
}
