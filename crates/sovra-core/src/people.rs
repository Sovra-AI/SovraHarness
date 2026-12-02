//! One person, many ways to reach them.
//!
//! Phone numbers and email addresses join records of the same person. A shared
//! first name never does. Telegram is only a chat that is already known.

use serde::{Deserialize, Serialize};

use crate::connections::{ChannelError, ChannelKind};

/// Shown when `WhatsApp` has linked and shared nobody yet.
pub const EMPTY_PEOPLE_NOTE: &str = "No one has synced yet. When WhatsApp shares people from your phone, they show up here. You can message them before they write to you.";

/// Shown when a contact pull fails. People already saved stay in the list.
pub const PEOPLE_PULL_FAILED_NOTE: &str =
    "WhatsApp could not share people just now. Anyone already saved stays in the list.";

/// A way to reach someone. Everyday words, not service jargon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reach {
    Phone,
    WhatsApp,
    Telegram,
    Email,
}

impl Reach {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Phone => "Phone",
            Self::WhatsApp => "WhatsApp",
            Self::Telegram => "Telegram",
            Self::Email => "Email",
        }
    }
}

/// One saved way to reach a person. `key` is the join key, not the words on screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handle {
    pub reach: Reach,
    pub key: String,
    pub label: String,
}

/// A person in the list. The id stays stable when handles are added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub id: String,
    pub name: String,
    pub handles: Vec<Handle>,
}

impl Person {
    /// The name on the card. A missing name uses the first saved handle.
    pub fn title(&self) -> String {
        let name = clean_name(&self.name);
        if !name.is_empty() {
            return name;
        }
        self.handles
            .first()
            .map_or_else(|| "Saved person".to_owned(), |handle| handle.label.clone())
    }

    /// One or two letters for the round badge beside the name ("Aiden Hall" → "AH").
    pub fn initials(&self) -> String {
        let name = clean_name(&self.name);
        let letters: String = name
            .split_whitespace()
            .filter_map(|word| word.chars().find(|c| c.is_alphanumeric()))
            .take(2)
            .flat_map(char::to_uppercase)
            .collect();
        if letters.is_empty() {
            "#".to_owned()
        } else {
            letters
        }
    }

    /// Whether `query` finds this person: every word must appear in the name, a
    /// saved number or address, or an app name. Digits match a number however it
    /// was written, so "07398 923" and "+44 7398923" both find +447398923102.
    pub fn matches(&self, query: &str) -> bool {
        self.matches_query(query, true)
    }

    fn matches_query(&self, query: &str, include_channel_labels: bool) -> bool {
        let words: Vec<_> = query
            .split_whitespace()
            .map(crate::text_search::Needle::new)
            .collect();
        if words.is_empty() {
            return true;
        }
        let name = self.name.as_str();
        let numbers: Vec<String> = self
            .handles
            .iter()
            .map(|handle| digits_only(&handle.label))
            .filter(|digits| !digits.is_empty())
            .collect();
        // A query that is only a number may be typed with spaces or a leading 0.
        let query_digits = digits_only(query);
        if !query.chars().any(char::is_alphabetic) && query_digits.len() >= 3 {
            let trimmed = query_digits.trim_start_matches('0');
            return numbers.iter().any(|number| {
                number.contains(&query_digits) || (!trimmed.is_empty() && number.contains(trimmed))
            });
        }
        let words_typed = query.split_whitespace();
        words.iter().zip(words_typed).all(|(word, typed)| {
            word.found_in(name)
                || self.handles.iter().any(|handle| {
                    // A hidden WhatsApp id is not something a person types or says.
                    let address = include_channel_labels || whatsapp_lid(&handle.key).is_none();
                    (address && word.found_in(&handle.label))
                        || (include_channel_labels && word.found_in(handle.reach.label()))
                })
                || {
                    let digits = digits_only(typed);
                    digits.len() >= 3 && numbers.iter().any(|number| number.contains(&digits))
                }
        })
    }

    /// A real phone number, not a hidden `WhatsApp` id.
    pub fn has_phone_number(&self) -> bool {
        self.handles.iter().any(|handle| {
            matches!(handle.reach, Reach::Phone | Reach::WhatsApp)
                && phone_digits(&handle.key).is_some()
        })
    }

    /// What a lookup may tell the helper about this person.
    pub fn found(&self) -> Found {
        let mut phones: Vec<String> = Vec::new();
        let mut emails: Vec<String> = Vec::new();
        for handle in &self.handles {
            match handle.reach {
                Reach::Phone | Reach::WhatsApp => {
                    if let Some(digits) = phone_digits(&handle.key) {
                        let phone = format!("+{digits}");
                        if !phones.contains(&phone) {
                            phones.push(phone);
                        }
                    }
                }
                Reach::Email => {
                    if !emails.contains(&handle.label) {
                        emails.push(handle.label.clone());
                    }
                }
                Reach::Telegram => {}
            }
        }
        Found {
            id: self.id.clone(),
            name: self.title(),
            channels: self.channel_labels(),
            phones,
            emails,
        }
    }

    /// Channel words in a stable order, with no duplicates.
    pub fn channel_labels(&self) -> Vec<&'static str> {
        [Reach::Phone, Reach::WhatsApp, Reach::Telegram, Reach::Email]
            .into_iter()
            .filter(|reach| self.handles.iter().any(|handle| handle.reach == *reach))
            .map(Reach::label)
            .collect()
    }
}

/// Everyone Sovra can message, plus a short note when the list is empty or a pull failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PeopleBook {
    #[serde(default)]
    pub people: Vec<Person>,
    #[serde(default)]
    pub next_id: u64,
    #[serde(default)]
    pub note: Option<String>,
    /// Only pairs actually supplied by `WhatsApp` join hidden ids to phone numbers.
    #[serde(default)]
    whatsapp_phones: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    whatsapp_saved_names: std::collections::BTreeSet<String>,
}

/// A contact the linked `WhatsApp` account synced. A hidden id is addressable even
/// when `WhatsApp` has not shared its phone number; it must never become a phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncedContact {
    pub name: String,
    pub phone: String,
    pub lid: Option<String>,
    /// Address-book names take precedence over names from profile/history metadata.
    pub is_saved: bool,
    pub removed: bool,
}

/// What a typed name means. More than one match is never collapsed to the first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameMatch {
    None,
    One(String),
    Many,
}

/// One person a lookup found, with every way to reach them the helper may use.
/// Each candidate carries its id so a choice the user makes can be acted on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub id: String,
    pub name: String,
    pub channels: Vec<&'static str>,
    /// Real numbers as `+digits`. A hidden `WhatsApp` id is never shown as one.
    pub phones: Vec<String>,
    pub emails: Vec<String>,
}

/// What the helper may see. The full list is never returned for an empty question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    Ask { count: usize },
    None,
    One(Found),
    Many(Vec<Found>),
}

/// Everyday family words people save contacts under. A word only stands in for
/// its relatives when the word itself finds nobody.
const RELATIVES: [&[&str]; 8] = [
    &["dad", "father", "papa", "daddy", "pops", "pa"],
    &["mum", "mom", "mother", "mummy", "mommy", "mama", "ma"],
    &["brother", "bro"],
    &["sister", "sis"],
    &[
        "grandma",
        "nan",
        "nana",
        "nanna",
        "granny",
        "gran",
        "grandmother",
    ],
    &["grandad", "granddad", "grandpa", "grandfather", "gramps"],
    &["wife", "wifey"],
    &["husband", "hubby"],
];

/// Words in a request that are not part of anyone's name ("my dad" → "dad").
const FILLER: [&str; 4] = ["my", "our", "the", "to"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum JoinClass {
    Phone,
    Email,
    Telegram,
}

/// How many rows the People page used to draw before "Show more".
/// The list now scrolls every match. A book larger than this is the case a
/// paged list would have hidden.
pub const PEOPLE_PAGE: usize = 40;

/// A name word on more cards than this is too common to suggest a duplicate.
const RARE_NAME_WORD: usize = 3;

fn name_words(name: &str) -> Vec<String> {
    clean_name(name)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= 3)
        .map(str::to_lowercase)
        .collect()
}

fn digits_only(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

impl PeopleBook {
    /// Everyone `query` finds, in list order; an empty query finds everyone.
    pub fn search(&self, query: &str) -> Vec<&Person> {
        self.people
            .iter()
            .filter(|person| person.matches(query))
            .collect()
    }

    /// Saved people who have a phone number and whom `query` finds, in list order.
    /// An empty query returns every numbered person. There is no page cap.
    /// A hidden `WhatsApp` id is not a phone number, so it is left out of this list.
    pub fn contacts(&self, query: &str) -> Vec<&Person> {
        self.search(query)
            .into_iter()
            .filter(|person| person.has_phone_number())
            .collect()
    }

    /// Cards that might be the same person as `id`: their names share a word of
    /// three or more letters that few cards use (so "Mate" in "Ben Dans Mate" is
    /// no evidence when dozens of names end in it). Most shared words first.
    /// Only a suggestion: a shared first name does not make two people the same.
    pub fn possible_duplicates(&self, id: &str, limit: usize) -> Vec<&Person> {
        let Some(person) = self.people.iter().find(|person| person.id == id) else {
            return Vec::new();
        };
        let mut uses: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for other in &self.people {
            let mut words = name_words(&other.name);
            words.dedup();
            for word in words {
                *uses.entry(word).or_default() += 1;
            }
        }
        let mine = name_words(&person.name);
        let telling: Vec<String> = mine
            .clone()
            .into_iter()
            .filter(|word| uses.get(word).copied().unwrap_or(0) <= RARE_NAME_WORD)
            .collect();
        let mut scored: Vec<(usize, &Person)> = self
            .people
            .iter()
            .filter(|other| other.id != id)
            .map(|other| {
                let theirs = name_words(&other.name);
                // "Dan Barney" inside "Dan Barney New" (or the reverse) is the
                // strongest sign, even when every word is common in the list.
                let contained = mine.len() >= 2 && theirs.len() >= 2 && {
                    let (short, long) = if mine.len() <= theirs.len() {
                        (&mine, &theirs)
                    } else {
                        (&theirs, &mine)
                    };
                    short.iter().all(|word| long.contains(word))
                };
                let shared = theirs.iter().filter(|word| telling.contains(word)).count();
                (if contained { usize::MAX } else { shared }, other)
            })
            .filter(|(shared, _)| *shared > 0)
            .collect();
        // Stable: equal scores keep list order.
        scored.sort_by_key(|(shared, _)| std::cmp::Reverse(*shared));
        scored
            .into_iter()
            .take(limit)
            .map(|(_, other)| other)
            .collect()
    }

    pub fn note_empty_sync(&mut self) {
        if self.people.is_empty() {
            self.note = Some(EMPTY_PEOPLE_NOTE.to_owned());
        }
    }

    pub fn note_pull_failed(&mut self) {
        self.note = Some(PEOPLE_PULL_FAILED_NOTE.to_owned());
    }

    /// Record one synced `WhatsApp` contact. A removal drops only that `WhatsApp` number.
    pub fn apply_synced(&mut self, contact: &SyncedContact) {
        let phone = phone_digits(&contact.phone);
        let lid = contact.lid.as_deref().and_then(whatsapp_lid);
        if let (Some(phone), Some(lid)) = (&phone, &lid) {
            self.whatsapp_phones.insert(lid.clone(), phone.clone());
            let saved_lid_name = if self.whatsapp_saved_names.contains(lid)
                && !self.whatsapp_saved_names.contains(phone)
            {
                self.people
                    .iter()
                    .find(|person| {
                        person
                            .handles
                            .iter()
                            .any(|handle| handle.reach == Reach::WhatsApp && handle.key == *lid)
                    })
                    .map(|person| person.name.clone())
            } else {
                None
            };
            if self.whatsapp_saved_names.remove(lid) {
                self.whatsapp_saved_names.insert(phone.clone());
            }
            // The pair is evidence, unlike a shared name. Keep the earlier card's id.
            let owners = self.owner_ids(Reach::WhatsApp, lid);
            for owner in owners {
                let kept = self.insert(Reach::WhatsApp, phone.clone(), "", Some(&owner));
                if let Some(person) = self.people.iter_mut().find(|person| person.id == kept) {
                    person
                        .handles
                        .retain(|handle| !(handle.reach == Reach::WhatsApp && handle.key == *lid));
                    if let Some(name) = &saved_lid_name {
                        person.name.clone_from(name);
                    }
                }
            }
        }
        let key =
            phone.or_else(|| lid.map(|lid| self.whatsapp_phones.get(&lid).cloned().unwrap_or(lid)));
        let Some(key) = key else {
            return;
        };
        if contact.removed {
            let _ = self.forget_whatsapp_number(&key);
            self.whatsapp_saved_names.remove(&key);
            return;
        }
        let replace_name = contact.is_saved || !self.whatsapp_saved_names.contains(&key);
        if contact.is_saved && !contact.name.trim().is_empty() {
            self.whatsapp_saved_names.insert(key.clone());
        }
        let id = self.insert(Reach::WhatsApp, key, &contact.name, None);
        if !contact.name.trim().is_empty()
            && replace_name
            && let Some(person) = self.people.iter_mut().find(|person| person.id == id)
        {
            person.name = clean_name(&contact.name);
        }
    }

    /// Add a handle from something the person typed or a channel already reported.
    ///
    /// The same phone or email joins onto the person who already has it.
    pub fn observe_handle(&mut self, reach: Reach, value: &str, name: &str) -> bool {
        let Some(mut key) = normalize(reach, value) else {
            return false;
        };
        if reach == Reach::WhatsApp
            && let Some(phone) = self.whatsapp_phones.get(&key)
        {
            key.clone_from(phone);
        }
        let _ = self.insert(reach, key, name, None);
        true
    }

    /// Add a handle to one chosen person, joining anyone else who already has it.
    /// The returned id is the person who kept the handle.
    pub fn attach(&mut self, person_id: &str, reach: Reach, value: &str) -> Result<String, String> {
        if !self.people.iter().any(|person| person.id == person_id) {
            return Err("That person is not in the list.".into());
        }
        let key = normalize(reach, value).ok_or_else(|| hint(reach))?;
        Ok(self.insert(reach, key, "", Some(person_id)))
    }

    /// Join two records the person says are the same. The lower id is kept.
    pub fn link_people(&mut self, a: &str, b: &str) -> Option<String> {
        if a == b
            || !self.people.iter().any(|person| person.id == a)
            || !self.people.iter().any(|person| person.id == b)
        {
            return None;
        }
        let (keep, drop) = if person_number(a) <= person_number(b) {
            (a, b)
        } else {
            (b, a)
        };
        self.merge_into(keep, drop);
        Some(keep.to_owned())
    }

    /// Remove one channel. The person and every other channel stay.
    pub fn drop_reach(&mut self, person_id: &str, reach: Reach) -> bool {
        let Some(person) = self.people.iter_mut().find(|person| person.id == person_id) else {
            return false;
        };
        let before = person.handles.len();
        person.handles.retain(|handle| handle.reach != reach);
        before != person.handles.len()
    }

    pub fn resolve_name(&self, query: &str) -> NameMatch {
        match self.matching(query).as_slice() {
            [] => NameMatch::None,
            [index] => NameMatch::One(self.people[*index].id.clone()),
            _ => NameMatch::Many,
        }
    }

    pub fn lookup(&self, query: &str) -> Lookup {
        if query.trim().is_empty() {
            return Lookup::Ask {
                count: self.people.len(),
            };
        }
        let indexes = self.matching(query);
        match indexes.as_slice() {
            [] => Lookup::None,
            [index] => Lookup::One(self.people[*index].found()),
            many => Lookup::Many(
                many.iter()
                    .map(|index| self.people[*index].found())
                    .collect(),
            ),
        }
    }

    /// The address a review can use. A phone number alone is not a `WhatsApp` handle.
    pub fn messaging_address(
        &self,
        person_id: &str,
        channel: ChannelKind,
    ) -> Result<(String, String), ChannelError> {
        let Some(person) = self.people.iter().find(|person| person.id == person_id) else {
            return Err(ChannelError::Failed(
                "That person is not in the list.".into(),
            ));
        };
        let label = person.title();
        let reach = match channel {
            ChannelKind::WhatsApp => Reach::WhatsApp,
            ChannelKind::Telegram => Reach::Telegram,
        };
        let handles: Vec<_> = person
            .handles
            .iter()
            .filter(|handle| handle.reach == reach)
            .collect();
        match (channel, handles.as_slice()) {
            (ChannelKind::WhatsApp, [handle]) => {
                let address = whatsapp_lid(&handle.key)
                    .unwrap_or_else(|| format!("{}@s.whatsapp.net", handle.key));
                Ok((address, label))
            }
            (ChannelKind::WhatsApp, []) => Err(ChannelError::Failed(format!(
                "{label} is saved, but not on WhatsApp yet. Add a WhatsApp number, or use a phone number starting with +."
            ))),
            (ChannelKind::WhatsApp, _) => Err(ChannelError::Failed(format!(
                "{label} has more than one WhatsApp number. Use the number starting with +."
            ))),
            (ChannelKind::Telegram, [handle]) => Ok((handle.key.clone(), label)),
            (ChannelKind::Telegram, []) => Err(ChannelError::Failed(format!(
                "{label} has no Telegram chat yet. Telegram only knows chats that have already written to your bot, or a chat you add."
            ))),
            (ChannelKind::Telegram, _) => Err(ChannelError::Failed(format!(
                "{label} has more than one Telegram chat. Say which chat number to use."
            ))),
        }
    }

    fn insert(&mut self, reach: Reach, key: String, name: &str, prefer: Option<&str>) -> String {
        if let Some(person_id) = prefer
            && let Some(person) = self.people.iter_mut().find(|person| person.id == person_id)
            && !person
                .handles
                .iter()
                .any(|handle| handle.reach == reach && handle.key == key)
        {
            person.handles.push(handle(reach, key.clone()));
        }
        let owners = self.owner_ids(reach, &key);
        if owners.is_empty() {
            self.next_id = self.next_id.saturating_add(1);
            let id = format!("person-{}", self.next_id);
            self.people.push(Person {
                id: id.clone(),
                name: clean_name(name),
                handles: vec![handle(reach, key)],
            });
            self.note = None;
            return id;
        }
        let keep = self.collapse(&owners);
        if let Some(person) = self.people.iter_mut().find(|person| person.id == keep) {
            if !person
                .handles
                .iter()
                .any(|existing| existing.reach == reach && existing.key == key)
            {
                person.handles.push(handle(reach, key));
            }
            if person.name.trim().is_empty() {
                person.name = clean_name(name);
            }
        }
        self.note = None;
        keep
    }

    fn collapse(&mut self, ids: &[String]) -> String {
        let mut ids = ids.to_vec();
        ids.sort_by_key(|id| person_number(id));
        ids.dedup();
        let Some(keep) = ids.first().cloned() else {
            return String::new();
        };
        for drop_id in ids.iter().skip(1) {
            self.merge_into(&keep, drop_id);
        }
        keep
    }

    fn merge_into(&mut self, keep_id: &str, drop_id: &str) {
        let Some(dropped) = self
            .people
            .iter()
            .find(|person| person.id == drop_id)
            .cloned()
        else {
            return;
        };
        if let Some(keep) = self.people.iter_mut().find(|person| person.id == keep_id) {
            if keep.name.trim().is_empty() {
                keep.name.clone_from(&dropped.name);
            }
            for incoming in dropped.handles {
                if !keep
                    .handles
                    .iter()
                    .any(|handle| handle.reach == incoming.reach && handle.key == incoming.key)
                {
                    keep.handles.push(incoming);
                }
            }
        }
        self.people.retain(|person| person.id != drop_id);
    }

    fn forget_whatsapp_number(&mut self, phone: &str) -> bool {
        let Some(key) = normalize(Reach::WhatsApp, phone) else {
            return false;
        };
        let mut changed = false;
        for person in &mut self.people {
            let before = person.handles.len();
            person
                .handles
                .retain(|handle| !(handle.reach == Reach::WhatsApp && handle.key == key));
            changed |= person.handles.len() != before;
        }
        changed
    }

    fn owner_ids(&self, reach: Reach, key: &str) -> Vec<String> {
        let class = join_class(reach);
        self.people
            .iter()
            .filter(|person| {
                person
                    .handles
                    .iter()
                    .any(|handle| join_class(handle.reach) == class && handle.key == key)
            })
            .map(|person| person.id.clone())
            .collect()
    }

    /// A card saved under exactly the asked name wins over cards that merely
    /// contain it, so "Dad" is not ambiguous beside "Dad Barney New 2025".
    /// Two cards with the same exact name still stay ambiguous.
    fn matching(&self, query: &str) -> Vec<usize> {
        let query = normalized(query);
        if query.is_empty() {
            return Vec::new();
        }
        let found = self.matching_words(&query);
        if !found.is_empty() {
            return found;
        }
        let words: Vec<&str> = query
            .split_whitespace()
            .filter(|word| !FILLER.contains(word))
            .collect();
        let trimmed = words.join(" ");
        if !trimmed.is_empty() && trimmed != query {
            let found = self.matching_words(&trimmed);
            if !found.is_empty() {
                return found;
            }
        }
        let [word] = words.as_slice() else {
            return Vec::new();
        };
        let Some(family) = RELATIVES.iter().find(|family| family.contains(word)) else {
            return Vec::new();
        };
        // Whole words only: "pa" must not find "Pablo". An exact card still wins.
        let relatives: Vec<&str> = family
            .iter()
            .copied()
            .filter(|relative| relative != word)
            .collect();
        let keys: Vec<String> = self
            .people
            .iter()
            .map(|person| name_key(&person.name))
            .collect();
        let exact: Vec<usize> = (0..keys.len())
            .filter(|index| relatives.contains(&keys[*index].as_str()))
            .collect();
        if !exact.is_empty() {
            return exact;
        }
        (0..keys.len())
            .filter(|index| {
                keys[*index]
                    .split(' ')
                    .any(|part| relatives.contains(&part))
            })
            .collect()
    }

    fn matching_words(&self, query: &str) -> Vec<usize> {
        let key = name_key(query);
        let exact: Vec<usize> = self
            .people
            .iter()
            .enumerate()
            .filter(|(_, person)| !key.is_empty() && name_key(&person.name) == key)
            .map(|(index, _)| index)
            .collect();
        if !exact.is_empty() {
            return exact;
        }
        self.people
            .iter()
            .enumerate()
            .filter(|(_, person)| person.matches_query(query, false))
            .map(|(index, _)| index)
            .collect()
    }
}

/// A name compared by its words alone: case, spacing, punctuation and emoji
/// do not matter ("Dad ❤️" is "dad").
fn name_key(name: &str) -> String {
    name.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Digits with a country code, 7–15 long, no leading zero.
/// A `@lid`, group, or other server is not a phone number.
pub fn phone_digits(input: &str) -> Option<String> {
    let trimmed = input.trim();
    let user = if let Some((user, server)) = trimmed.split_once('@') {
        let server = server.split(':').next().unwrap_or(server);
        if server != "s.whatsapp.net" {
            return None;
        }
        user.split(':').next().unwrap_or(user)
    } else {
        trimmed
    };
    if user
        .chars()
        .any(|c| !(c.is_ascii_digit() || c == '+' || c == ' ' || c == '(' || c == ')' || c == '-'))
    {
        return None;
    }
    let digits: String = user.chars().filter(char::is_ascii_digit).collect();
    if (7..=15).contains(&digits.len()) && !digits.starts_with('0') {
        Some(digits)
    } else {
        None
    }
}

fn normalize(reach: Reach, value: &str) -> Option<String> {
    match reach {
        Reach::Phone => phone_digits(value),
        Reach::WhatsApp => phone_digits(value).or_else(|| whatsapp_lid(value)),
        Reach::Email => email_key(value),
        Reach::Telegram => telegram_key(value),
    }
}

/// Canonical hidden `WhatsApp` user id, never a phone number or a group.
pub fn whatsapp_lid(input: &str) -> Option<String> {
    let user = input.trim().strip_suffix("@lid")?;
    let user = match user.split_once(':') {
        Some((user, device))
            if !device.is_empty() && device.chars().all(|c| c.is_ascii_digit()) =>
        {
            user
        }
        Some(_) => return None,
        None => user,
    };
    (!user.is_empty()
        && user.len() <= 20
        && user.chars().all(|c| c.is_ascii_digit())
        && user != "0")
        .then(|| format!("{user}@lid"))
}

fn email_key(input: &str) -> Option<String> {
    let email = input.trim().to_ascii_lowercase();
    let (local, domain) = email.split_once('@')?;
    if local.is_empty()
        || local.contains(' ')
        || !local
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".!#$%&'*+/=?^_`{|}~-".contains(c))
    {
        return None;
    }
    let labels: Vec<_> = domain.split('.').collect();
    if labels.len() < 2
        || labels.iter().any(|label| {
            label.is_empty() || !label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
    {
        return None;
    }
    Some(email)
}

fn telegram_key(input: &str) -> Option<String> {
    let id = input.trim();
    if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
        Some(id.to_owned())
    } else {
        None
    }
}

fn handle(reach: Reach, key: String) -> Handle {
    let label = match reach {
        Reach::WhatsApp if whatsapp_lid(&key).is_some() => "WhatsApp contact".into(),
        Reach::Phone | Reach::WhatsApp => format!("+{key}"),
        Reach::Email => key.clone(),
        Reach::Telegram => format!("Chat {key}"),
    };
    Handle { reach, key, label }
}

fn join_class(reach: Reach) -> JoinClass {
    match reach {
        Reach::Phone | Reach::WhatsApp => JoinClass::Phone,
        Reach::Email => JoinClass::Email,
        Reach::Telegram => JoinClass::Telegram,
    }
}

fn clean_name(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn normalized(text: &str) -> String {
    clean_name(text).to_lowercase()
}

fn person_number(id: &str) -> u64 {
    id.strip_prefix("person-")
        .and_then(|number| number.parse().ok())
        .unwrap_or(0)
}

fn hint(reach: Reach) -> String {
    match reach {
        Reach::Email => "Enter an email address like sam@example.com.".into(),
        Reach::Telegram => "Enter the chat number Telegram already gave this chat.".into(),
        Reach::Phone | Reach::WhatsApp => {
            "Enter a phone number with the country code, like +44 7700 900123.".into()
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_late_phone_pair_keeps_the_saved_name_when_the_phone_card_is_older() {
        let mut book = PeopleBook::default();
        book.observe_handle(Reach::WhatsApp, "+447700900111", "Sammy");
        let mut contact = SyncedContact {
            name: "Sam Rivera".into(),
            phone: String::new(),
            lid: Some("123456789012345@lid".into()),
            is_saved: true,
            removed: false,
        };
        book.apply_synced(&contact);
        contact.phone = "447700900111".into();
        contact.name = "Sammy".into();
        contact.is_saved = false;
        book.apply_synced(&contact);
        assert_eq!(book.people.len(), 1);
        assert_eq!(book.people[0].id, "person-1");
        assert_eq!(book.people[0].name, "Sam Rivera");
    }

    #[test]
    fn hidden_contact_is_searchable_and_later_phone_pair_joins_cards_after_restart() {
        let mut book = PeopleBook::default();
        let mut contact = SyncedContact {
            name: "Sam Rivera".into(),
            phone: String::new(),
            lid: Some("123456789012345@lid".into()),
            is_saved: true,
            removed: false,
        };
        book.apply_synced(&contact);
        let id = book.people[0].id.clone();
        assert_eq!(
            book.messaging_address(&id, ChannelKind::WhatsApp)
                .unwrap()
                .0,
            "123456789012345@lid"
        );
        assert_eq!(book.people[0].handles[0].label, "WhatsApp contact");
        book.observe_handle(Reach::Phone, "+447700900111", "Sam");
        book = serde_json::from_str(&serde_json::to_string(&book).unwrap()).unwrap();
        contact.phone = "447700900111".into();
        book.apply_synced(&contact);
        assert_eq!(book.people.len(), 1);
        assert_eq!(book.people[0].id, id);
        assert_eq!(
            book.messaging_address(&id, ChannelKind::WhatsApp)
                .unwrap()
                .0,
            "447700900111@s.whatsapp.net"
        );
        // An old history chunk must not resurrect another card or replace the saved name.
        book = serde_json::from_str(&serde_json::to_string(&book).unwrap()).unwrap();
        contact.phone.clear();
        contact.name = "Sammy".into();
        contact.is_saved = false;
        book.apply_synced(&contact);
        assert_eq!(book.people.len(), 1);
        assert_eq!(book.people[0].name, "Sam Rivera");
    }

    #[test]
    fn hidden_ids_are_normalized_without_becoming_phone_numbers() {
        assert_eq!(whatsapp_lid("12345:7@lid").as_deref(), Some("12345@lid"));
        for invalid in [
            "12345@g.us",
            "12345@s.whatsapp.net",
            "12345",
            "@lid",
            "abc@lid",
            "0@lid",
            "12:x@lid",
        ] {
            assert!(whatsapp_lid(invalid).is_none(), "{invalid}");
        }
        assert!(phone_digits("123456789012345@lid").is_none());
    }

    #[test]
    fn chat_lookup_finds_last_names_partial_names_and_reordered_words() {
        let mut book = PeopleBook::default();
        book.observe_handle(Reach::WhatsApp, "+447700900111", "Sam Rivera");
        assert_eq!(
            book.lookup("WhatsApp"),
            Lookup::None,
            "an app name is not a recipient"
        );
        for query in ["Rivera", "riv", "rivera sam", "+44 7700 900111"] {
            assert!(matches!(book.lookup(query), Lookup::One { .. }), "{query}");
        }
        book.observe_handle(Reach::WhatsApp, "+447700900222", "Alex Rivera");
        assert!(matches!(book.lookup("Rivera"), Lookup::Many { .. }));
        assert_eq!(book.resolve_name("Rivera"), NameMatch::Many);
    }

    #[test]
    fn a_synced_name_replaces_an_earlier_profile_name() {
        let mut book = PeopleBook::default();
        book.observe_handle(Reach::WhatsApp, "+447700900111", "Sammy");
        book.apply_synced(&SyncedContact {
            name: "Sam Rivera".into(),
            phone: "+447700900111".into(),
            lid: None,
            is_saved: true,
            removed: false,
        });
        assert!(matches!(book.lookup("Sam Rivera"), Lookup::One { .. }));
    }

    #[test]
    fn search_finds_people_by_any_part_of_a_name_number_or_app() {
        let mut book = PeopleBook::default();
        book.observe_handle(Reach::WhatsApp, "+447398923102", "Aiden Hall");
        book.observe_handle(Reach::WhatsApp, "+447525817836", "Aaron Dans Mate");
        book.observe_handle(Reach::WhatsApp, "+66631418232", "Thai 10");
        let names = |query: &str| -> Vec<String> {
            book.search(query)
                .iter()
                .map(|person| person.title())
                .collect()
        };
        assert_eq!(names("").len(), 3, "an empty search shows everyone");
        assert_eq!(names("dan"), ["Aaron Dans Mate"]);
        assert_eq!(names("DAN"), ["Aaron Dans Mate"], "case does not matter");
        assert_eq!(names("aiden hall"), ["Aiden Hall"]);
        assert_eq!(
            names("hall aiden"),
            ["Aiden Hall"],
            "word order does not matter"
        );
        assert_eq!(names("+44 7398"), ["Aiden Hall"]);
        assert_eq!(
            names("07398 923"),
            ["Aiden Hall"],
            "a leading 0 still finds it"
        );
        assert_eq!(names("6663"), ["Thai 10"]);
        assert_eq!(names("whatsapp").len(), 3);
        assert_eq!(names("zebra"), Vec::<String>::new());
        assert!(
            names("12").is_empty(),
            "two digits are too short to match a number"
        );
    }

    #[test]
    fn possible_duplicates_share_a_real_name_word() {
        let mut book = PeopleBook::default();
        book.observe_handle(Reach::WhatsApp, "+447525817836", "Aaron Dans Mate");
        book.observe_handle(Reach::WhatsApp, "+447495594141", "Ben Dans Mate");
        book.observe_handle(Reach::WhatsApp, "+447398923102", "Aiden Hall");
        book.observe_handle(Reach::WhatsApp, "+447000000001", "Al B");
        for (number, name) in [
            ("+447000000002", "Alex Pauls Mate"),
            ("+447000000003", "Barry Chris Mate"),
            ("+447000000004", "James Luke Mate"),
        ] {
            book.observe_handle(Reach::WhatsApp, number, name);
        }
        let aaron = book.people[0].id.clone();
        let names: Vec<String> = book
            .possible_duplicates(&aaron, 5)
            .iter()
            .map(|person| person.title())
            .collect();
        assert_eq!(
            names,
            ["Ben Dans Mate"],
            "a word on many cards is no evidence"
        );
        for (number, name) in [
            ("+447000000005", "Dan Barney"),
            ("+447000000006", "Dan Barney New"),
            ("+447000000007", "Danielle Barney"),
            ("+447000000008", "Sue Barney"),
            ("+447000000009", "Tom Barney"),
        ] {
            book.observe_handle(Reach::WhatsApp, number, name);
        }
        let dan = book.people[7].id.clone();
        let names: Vec<String> = book
            .possible_duplicates(&dan, 5)
            .iter()
            .map(|person| person.title())
            .collect();
        assert_eq!(
            names,
            ["Dan Barney New"],
            "a whole name inside another counts even when its words are common"
        );
        let al = book.people[3].id.clone();
        assert!(
            book.possible_duplicates(&al, 5).is_empty(),
            "short words are not evidence"
        );
        assert_eq!(book.possible_duplicates("missing", 5).len(), 0);
    }

    #[test]
    fn initials_come_from_the_name() {
        let mut book = PeopleBook::default();
        book.observe_handle(Reach::WhatsApp, "+447398923102", "aiden hall");
        book.observe_handle(Reach::WhatsApp, "+447525817836", "");
        assert_eq!(book.people[0].initials(), "AH");
        assert_eq!(book.people[1].initials(), "#");
    }

    use super::*;
    use crate::communications::resolve_recipient;
    use crate::connections::ConnectionsState;

    fn book_with_sam() -> PeopleBook {
        let mut book = PeopleBook::default();
        assert!(book.observe_handle(Reach::WhatsApp, "+44 7700 900111", "Sam Rivera"));
        book
    }

    #[test]
    fn the_same_phone_joins_whatsapp_and_a_phone_number() {
        let mut book = book_with_sam();
        assert!(book.observe_handle(Reach::Phone, "447700900111", ""));
        assert_eq!(book.people.len(), 1);
        assert_eq!(book.people[0].id, "person-1");
        assert_eq!(book.people[0].name, "Sam Rivera");
        assert!(
            book.people[0]
                .handles
                .iter()
                .any(|h| h.reach == Reach::WhatsApp)
        );
        assert!(
            book.people[0]
                .handles
                .iter()
                .any(|h| h.reach == Reach::Phone)
        );
        assert_eq!(book.people[0].handles.len(), 2);
    }

    #[test]
    fn the_same_email_joins_and_a_different_email_does_not() {
        let mut book = PeopleBook::default();
        assert!(book.observe_handle(Reach::Email, "Sam@Example.com", "Sam Rivera"));
        assert!(book.observe_handle(Reach::Email, "sam@example.com", "Someone else"));
        assert_eq!(book.people.len(), 1);
        assert_eq!(book.people[0].name, "Sam Rivera");
        assert!(book.observe_handle(Reach::Email, "ada@example.com", "Ada Lovelace"));
        assert_eq!(book.people.len(), 2);
    }

    #[test]
    fn two_people_who_share_only_a_first_name_stay_separate() {
        let mut book = book_with_sam();
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900222", "Sam Okonkwo"));
        assert_eq!(book.people.len(), 2);
        assert!(matches!(book.resolve_name("Sam"), NameMatch::Many));
        assert!(matches!(book.resolve_name("Sam Rivera"), NameMatch::One(_)));
        assert!(matches!(
            book.resolve_name("Sam Okonkwo"),
            NameMatch::One(_)
        ));
        assert!(matches!(book.resolve_name("Rivera"), NameMatch::One(_)));
    }

    #[test]
    fn the_same_full_name_on_two_numbers_does_not_join() {
        let mut book = PeopleBook::default();
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900111", "Sam Rivera"));
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900222", "Sam Rivera"));
        assert_eq!(book.people.len(), 2);
        assert!(matches!(book.resolve_name("Sam Rivera"), NameMatch::Many));
    }

    #[test]
    fn an_explicit_link_joins_people_who_do_not_share_a_number() {
        let mut book = book_with_sam();
        assert!(book.observe_handle(Reach::Email, "ada@example.com", "Ada Lovelace"));
        let first = book.people[0].id.clone();
        let second = book.people[1].id.clone();
        let kept = book.link_people(&first, &second).expect("joined");
        assert_eq!(kept, "person-1");
        assert_eq!(book.people.len(), 1);
        assert_eq!(book.people[0].channel_labels(), ["WhatsApp", "Email"]);
        assert!(book.observe_handle(Reach::Phone, "+15550000001", "New Person"));
        assert_eq!(book.people[1].id, "person-3");
    }

    #[test]
    fn attaching_a_known_handle_joins_and_dropping_one_channel_leaves_the_others() {
        let mut book = book_with_sam();
        assert!(book.observe_handle(Reach::Telegram, "4242", "Sam"));
        assert_eq!(book.people.len(), 2, "a shared first name is not a join");
        let first = book.people[0].id.clone();
        let kept = book
            .attach(&first, Reach::Telegram, "4242")
            .expect("chat attached");
        assert_eq!(book.people.len(), 1);
        assert_eq!(kept, "person-1");
        let email = book
            .attach("person-1", Reach::Email, "sam.rivera@example.com")
            .expect("email");
        assert_eq!(email, "person-1");
        assert!(book.drop_reach("person-1", Reach::WhatsApp));
        assert_eq!(book.people.len(), 1);
        assert_eq!(book.people[0].channel_labels(), ["Telegram", "Email"]);
        assert!(!book.drop_reach("person-1", Reach::Phone));
    }

    #[test]
    fn an_ambiguous_name_does_not_resolve_to_one_person() {
        let mut state = ConnectionsState::default();
        state
            .people
            .observe_handle(Reach::WhatsApp, "+447700900111", "Sam Rivera");
        let own = "15550000000@s.whatsapp.net";
        let (jid, label) =
            resolve_recipient(&state, ChannelKind::WhatsApp, "Sam Rivera", own).unwrap();
        assert_eq!(jid, "447700900111@s.whatsapp.net");
        assert_eq!(label, "Sam Rivera");
        assert_eq!(state.recent_messages.len(), 0);
        state
            .people
            .observe_handle(Reach::WhatsApp, "+447700900222", "Sam Okonkwo");
        let ambiguous = resolve_recipient(&state, ChannelKind::WhatsApp, "Sam", own).unwrap_err();
        assert!(
            ambiguous.to_string().contains("More than one"),
            "{ambiguous}"
        );
        assert!(resolve_recipient(&state, ChannelKind::WhatsApp, "Sam Rivera", own).is_ok());
        let mut phone_only = ConnectionsState::default();
        phone_only
            .people
            .observe_handle(Reach::Phone, "+447700900111", "Sam Rivera");
        assert!(resolve_recipient(&phone_only, ChannelKind::WhatsApp, "Sam Rivera", own).is_err());
        let mut named = ConnectionsState::default();
        named
            .people
            .observe_handle(Reach::WhatsApp, "+447700900333", "Ada Lovelace");
        named.people.drop_reach("person-1", Reach::WhatsApp);
        named
            .people
            .attach("person-1", Reach::Email, "ada@example.com")
            .unwrap();
        assert_eq!(named.people.people[0].channel_labels(), ["Email"]);
        assert!(resolve_recipient(&named, ChannelKind::WhatsApp, "Ada Lovelace", own).is_err());
    }

    #[test]
    fn contact_search_returns_every_numbered_person_past_the_page_cap() {
        let mut book = PeopleBook::default();
        for index in 0..45 {
            assert!(book.observe_handle(
                Reach::WhatsApp,
                &format!("+447700900{index:03}"),
                &format!("North {index}"),
            ));
        }
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900111", "Dad Barney"));
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900222", "Dad Smith"));
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900333", "Quiet River"));
        assert!(book.observe_handle(Reach::Phone, "+447700900444", "Pat Digits"));
        assert!(book.observe_handle(Reach::Email, "nora@example.com", "Nora Ness"));
        assert!(book.observe_handle(Reach::WhatsApp, "15550000001@lid", "Hidden Pat"));

        let numbered = book.contacts("");
        let everyone = book.search("");
        assert!(numbered.len() > PEOPLE_PAGE);
        assert_eq!(numbered.len(), everyone.len() - 2);
        assert_eq!(everyone.len(), book.people.len());
        assert!(numbered.iter().all(|person| person.has_phone_number()));
        assert!(!numbered.iter().any(|person| person.title() == "Nora Ness"));
        assert!(!numbered.iter().any(|person| person.title() == "Hidden Pat"));
        for person in &numbered {
            assert!(everyone.iter().any(|found| found.id == person.id));
        }
        let quiet = numbered
            .iter()
            .position(|person| person.title() == "Quiet River")
            .expect("digits-only person");
        assert!(quiet >= PEOPLE_PAGE);

        let by_digits = book.contacts("900333");
        assert_eq!(by_digits.len(), 1);
        assert_eq!(by_digits[0].title(), "Quiet River");
        let by_name = book.contacts("Quiet");
        assert_eq!(by_name.len(), 1);
        assert_eq!(by_name[0].id, by_digits[0].id);

        let dads = book.contacts("dad");
        assert_eq!(dads.len(), 2);
        assert_eq!(book.resolve_name("dad"), NameMatch::Many);
        let dad = book.contacts("Dad Barney");
        assert_eq!(dad.len(), 1);
        let (jid, label) = book
            .messaging_address(&dad[0].id, ChannelKind::WhatsApp)
            .expect("one WhatsApp number");
        assert_eq!(jid, "447700900111@s.whatsapp.net");
        assert_eq!(label, "Dad Barney");

        let nora = book.search("Nora Ness");
        assert_eq!(nora.len(), 1);
        assert!(!nora[0].has_phone_number());
        let missing = book
            .messaging_address(&nora[0].id, ChannelKind::WhatsApp)
            .expect_err("no WhatsApp number");
        assert!(missing.to_string().contains("not on WhatsApp"), "{missing}");
        let pat = book.contacts("Pat Digits");
        assert_eq!(pat.len(), 1);
        assert!(pat[0].has_phone_number());
        assert!(
            book.messaging_address(&pat[0].id, ChannelKind::WhatsApp)
                .is_err()
        );

        let hidden = book.search("Hidden Pat");
        assert_eq!(hidden.len(), 1);
        assert!(!hidden[0].has_phone_number());
        let (hidden_address, hidden_label) = book
            .messaging_address(&hidden[0].id, ChannelKind::WhatsApp)
            .expect("a hidden id stays addressable");
        assert_eq!(hidden_address, "15550000001@lid");
        assert_eq!(hidden_label, "Hidden Pat");

        match book.lookup("North") {
            Lookup::Many(names) => {
                assert_eq!(names.len(), 45);
                assert!(names.len() > PEOPLE_PAGE);
                assert!(names.len() > 8);
            }
            other => panic!("every North match must be returned, got {other:?}"),
        }
        match book.lookup("dad") {
            Lookup::Many(names) => assert_eq!(names.len(), 2),
            other => panic!("both Dads must be named, got {other:?}"),
        }
        assert!(matches!(book.lookup(""), Lookup::Ask { .. }));
    }

    #[test]
    fn a_removed_whatsapp_number_leaves_the_other_channels() {
        let mut book = book_with_sam();
        book.attach("person-1", Reach::Email, "sam@example.com")
            .unwrap();
        book.apply_synced(&SyncedContact {
            name: String::new(),
            phone: "+447700900111".into(),
            lid: None,
            is_saved: true,
            removed: true,
        });
        assert_eq!(book.people[0].channel_labels(), ["Email"]);
        book.note_pull_failed();
        assert!(book.note.as_deref().unwrap().contains("already saved"));
        assert_eq!(book.people.len(), 1);
    }

    #[test]
    fn an_empty_sync_names_nobody_and_a_blank_question_lists_nobody() {
        let mut book = PeopleBook::default();
        book.note_empty_sync();
        assert_eq!(book.people.len(), 0);
        assert!(book.note.as_deref().unwrap().contains("before they write"));
        book.observe_handle(Reach::WhatsApp, "+447700900111", "Sam Rivera");
        assert!(book.note.is_none());
        assert!(matches!(book.lookup(""), Lookup::Ask { count: 1 }));
        assert!(matches!(book.lookup("Sam"), Lookup::One { .. }));
        book.observe_handle(Reach::WhatsApp, "+447700900222", "Sam Okonkwo");
        assert!(matches!(book.lookup("Sam"), Lookup::Many { .. }));
    }

    #[test]
    fn older_connections_json_without_a_book_starts_empty() {
        let mut value = serde_json::to_value(ConnectionsState::default()).unwrap();
        value.as_object_mut().unwrap().remove("people");
        value.as_object_mut().unwrap().remove("groups");
        let state: ConnectionsState = serde_json::from_value(value).unwrap();
        assert_eq!(state.people.people.len(), 0);
        assert_eq!(state.groups.len(), 0);
    }

    #[test]
    fn applying_a_contact_and_group_snapshot_stores_both_and_an_empty_pull_does_not_wipe() {
        use crate::connections::{SyncedGroup, is_whatsapp_group_id};

        let mut state = ConnectionsState::default();
        state.people.apply_synced(&SyncedContact {
            name: "Sam Rivera".into(),
            phone: "+447700900111".into(),
            lid: None,
            is_saved: true,
            removed: false,
        });
        assert!(state.upsert_groups(&[SyncedGroup {
            id: "120363111@g.us".into(),
            subject: "School Gate".into(),
        }]));
        assert!(!is_whatsapp_group_id("447700900111@s.whatsapp.net"));
        assert_eq!(state.people.people.len(), 1);
        assert_eq!(state.people.people[0].name, "Sam Rivera");
        assert_eq!(state.groups.len(), 1);
        assert_eq!(state.groups[0].subject, "School Gate");

        let json = serde_json::to_string(&state).unwrap();
        let restored: ConnectionsState = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.people.people[0].name, "Sam Rivera");
        assert_eq!(restored.groups[0].id, "120363111@g.us");
        assert_eq!(restored.groups[0].subject, "School Gate");

        let mut empty_pull = restored;
        empty_pull.people.note_empty_sync();
        assert!(!empty_pull.upsert_groups(&[]));
        assert_eq!(empty_pull.people.people.len(), 1);
        assert_eq!(empty_pull.groups.len(), 1);
        assert!(empty_pull.people.note.is_none());

        let mut vacant = ConnectionsState::default();
        vacant.people.note_empty_sync();
        assert!(vacant.people.note.is_some());
        assert_eq!(vacant.people.people.len(), 0);
        assert_eq!(vacant.groups.len(), 0);

        assert!(!vacant.upsert_groups(&[SyncedGroup {
            id: "447700900111@s.whatsapp.net".into(),
            subject: "Not a group".into(),
        }]));
        assert_eq!(vacant.people.people.len(), 0);
        assert_eq!(vacant.groups.len(), 0);
    }

    #[test]
    fn a_group_is_not_stored_as_a_person() {
        let mut state = ConnectionsState::default();
        state.upsert_groups(&[crate::connections::SyncedGroup {
            id: "120363111@g.us".into(),
            subject: "School Gate".into(),
        }]);
        assert_eq!(state.people.people.len(), 0);
        assert_eq!(state.groups.len(), 1);
        assert!(
            resolve_recipient(
                &state,
                ChannelKind::WhatsApp,
                "School Gate",
                "15550000000@s.whatsapp.net"
            )
            .is_ok()
        );
    }
}

#[cfg(test)]
mod lookup_tests {
    use super::*;
    use crate::communications::resolve_recipient;
    use crate::connections::ConnectionsState;

    fn only(lookup: Lookup) -> Found {
        match lookup {
            Lookup::One(found) => found,
            other => panic!("expected one person, got {other:?}"),
        }
    }

    #[test]
    fn a_card_saved_as_exactly_dad_wins_over_cards_that_contain_dad() {
        let mut book = PeopleBook::default();
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900111", "Dad Barney New 2025"));
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900222", "Dad"));

        let dad = only(book.lookup("Dad"));
        assert_eq!(dad.name, "Dad");
        assert_eq!(dad.phones, ["+447700900222"]);
        assert_eq!(dad.emails, [] as [String; 0]);
        assert_eq!(book.resolve_name("dad"), NameMatch::One(dad.id.clone()));
        for asked in ["my dad", "  DAD ", "father", "Papa", "my father"] {
            assert_eq!(only(book.lookup(asked)).id, dad.id, "{asked}");
        }
        assert_eq!(
            only(book.lookup("Dad Barney New 2025")).phones,
            ["+447700900111"]
        );

        let state = ConnectionsState {
            people: book,
            ..ConnectionsState::default()
        };
        let (jid, label) =
            resolve_recipient(&state, ChannelKind::WhatsApp, "Dad", "me@s.whatsapp.net")
                .expect("an exact name is one person");
        assert_eq!(jid, "447700900222@s.whatsapp.net");
        assert_eq!(label, "Dad");
    }

    #[test]
    fn emoji_and_punctuation_do_not_stop_an_exact_name() {
        let mut book = PeopleBook::default();
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900333", "Mum ❤️"));
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900444", "Mum's friend Jo"));
        assert_eq!(only(book.lookup("mum")).phones, ["+447700900333"]);
        assert_eq!(only(book.lookup("my mom")).phones, ["+447700900333"]);
        assert!(book.observe_handle(Reach::Email, "Jo@Example.com", "Jo Bloggs"));
        let jo = only(book.lookup("jo bloggs"));
        assert_eq!(jo.emails, ["jo@example.com"]);
        assert_eq!(jo.phones, [] as [String; 0]);
    }

    #[test]
    fn an_ambiguous_name_lists_every_candidate_with_a_usable_recipient() {
        let mut book = PeopleBook::default();
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900111", "Dad Barney"));
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900222", "Dad Smith"));
        let Lookup::Many(people) = book.lookup("dad") else {
            panic!("two cards contain dad and neither is exactly Dad");
        };
        assert_eq!(people.len(), 2);
        assert_eq!(people[0].phones, ["+447700900111"]);
        assert_eq!(people[1].phones, ["+447700900222"]);
        assert!(people.iter().all(|found| !found.id.is_empty()));
        assert_eq!(book.resolve_name("dad"), NameMatch::Many);

        // Two cards saved under exactly the same name are still never collapsed.
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900555", "Dad"));
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900666", "dad"));
        assert!(matches!(book.lookup("Dad"), Lookup::Many(people) if people.len() == 2));
    }

    #[test]
    fn a_family_word_only_stands_in_when_the_word_finds_nobody() {
        let mut book = PeopleBook::default();
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900111", "Papa Kevin"));
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900222", "Father Ted"));
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900444", "Pablo Pastor"));
        assert!(matches!(book.lookup("dad"), Lookup::Many(people) if people.len() == 2));
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900333", "Dad"));
        assert_eq!(only(book.lookup("dad")).phones, ["+447700900333"]);
        assert_eq!(book.lookup("uncle"), Lookup::None);
    }
}
