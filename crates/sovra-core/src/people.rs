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
        self.matches_query(&PeopleQuery::new(query))
    }

    /// [`Self::matches`] with the query prepared once for a whole list.
    pub fn matches_query(&self, query: &PeopleQuery) -> bool {
        if query.words.is_empty() {
            return true;
        }
        // Read in place: no list of digit strings is built per person.
        let number_holds = |digits: &str| {
            self.handles
                .iter()
                .any(|handle| digits_contain(&handle.label, digits))
        };
        // A query that is only a number may be typed with spaces or a leading 0.
        if let Some(digits) = &query.number {
            let trimmed = digits.trim_start_matches('0');
            return number_holds(digits) || (!trimmed.is_empty() && number_holds(trimmed));
        }
        let name = self.title();
        query.words.iter().all(|(word, digits)| {
            word.found_in(&name)
                || self.handles.iter().any(|handle| {
                    word.found_in(&handle.label) || word.found_in(handle.reach.label())
                })
                || digits.as_deref().is_some_and(number_holds)
        })
    }

    fn has(&self, handle: &Handle) -> bool {
        self.handles
            .iter()
            .any(|own| own.reach == handle.reach && own.key == handle.key)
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
    /// Cards joined onto others, in the order that was done. Books saved before
    /// this was kept have none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub joined: Vec<JoinedCard>,
    /// Pairs of cards the person said are two different people.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub different: Vec<(String, String)>,
}

/// A card that was joined onto another one, kept as it was so that the two can
/// be separated again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinedCard {
    /// The card that stayed, and has the ways to reach of both.
    pub onto: String,
    /// The card that went, as it was.
    pub card: Person,
    /// The card that stayed had no name of its own, and took this one's.
    #[serde(default)]
    pub gave_name: bool,
}

/// What on the People page something that went wrong is about, so that it is
/// said there and not on another page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeopleTopic {
    /// Preparing a message to this recipient, as it was asked for.
    Message { recipient: String },
    /// Adding a way to reach this person.
    Reach { person_id: String, reach: Reach },
    /// Joining this card with another one, or separating it again.
    Card { person_id: String },
}

/// A contact the linked `WhatsApp` account synced. Groups and hidden ids never appear here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncedContact {
    pub name: String,
    pub phone: String,
    pub removed: bool,
}

/// What a typed name means. More than one match is never collapsed to the first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameMatch {
    None,
    One(String),
    Many,
}

/// One saved person a lookup may show. `id` is stable (`person-3`); callers that
/// store a recipient prefix it as `person:person-3`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundPerson {
    pub id: String,
    pub name: String,
    pub channels: Vec<&'static str>,
    /// Real numbers as `+digits`. A hidden `WhatsApp` id is never shown as one.
    pub phones: Vec<String>,
    pub emails: Vec<String>,
}

/// What the helper may see. The full list is never returned for an empty question.
/// A name looks through every saved person, not only the first word of the name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    Ask {
        count: usize,
    },
    None {
        searched: usize,
    },
    One {
        id: String,
        name: String,
        channels: Vec<&'static str>,
        phones: Vec<String>,
        emails: Vec<String>,
    },
    Many {
        searched: usize,
        total: usize,
        people: Vec<FoundPerson>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JoinClass {
    Phone,
    Email,
    Telegram,
}

/// People listed at once on the People page; "Show more" adds another page,
/// so a phone book of hundreds stays quick to scroll and to read.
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

/// Whether the digits of `label`, ignoring everything between them, contain
/// `wanted` (digits only, not empty). Same answer as
/// `digits_only(label).contains(wanted)` without building the string.
fn digits_contain(label: &str, wanted: &str) -> bool {
    let wanted = wanted.as_bytes();
    let digits = || label.bytes().filter(u8::is_ascii_digit);
    let count = digits().count();
    if wanted.is_empty() || count < wanted.len() {
        return false;
    }
    (0..=count - wanted.len()).any(|start| {
        digits()
            .skip(start)
            .take(wanted.len())
            .eq(wanted.iter().copied())
    })
}

/// A People search, prepared once and then matched against every person: the
/// typed words lowercased, and the digits worth matching against numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeopleQuery {
    /// Each typed word, with its digits when it has three or more.
    words: Vec<(crate::text_search::Needle, Option<String>)>,
    /// The query's digits when it is only a number of three or more digits.
    number: Option<String>,
}

impl PeopleQuery {
    pub fn new(query: &str) -> Self {
        let digits = digits_only(query);
        Self {
            words: query
                .split_whitespace()
                .map(|typed| {
                    let digits = digits_only(typed);
                    (
                        crate::text_search::Needle::new(typed),
                        (digits.len() >= 3).then_some(digits),
                    )
                })
                .collect(),
            number: (!query.chars().any(char::is_alphabetic) && digits.len() >= 3)
                .then_some(digits),
        }
    }

    /// An empty query finds everyone.
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }
}

impl PeopleBook {
    /// Everyone `query` finds, in list order; an empty query finds everyone.
    pub fn search(&self, query: &str) -> Vec<&Person> {
        let query = PeopleQuery::new(query);
        self.people
            .iter()
            .filter(|person| person.matches_query(&query))
            .collect()
    }

    /// [`Self::search`] as places in `people`, so a page can keep the answer
    /// for as long as the list and the query stay the same.
    pub fn search_places(&self, query: &str) -> Vec<usize> {
        let query = PeopleQuery::new(query);
        if query.is_empty() {
            return (0..self.people.len()).collect();
        }
        self.people
            .iter()
            .enumerate()
            .filter(|(_, person)| person.matches_query(&query))
            .map(|(place, _)| place)
            .collect()
    }

    /// [`Self::possible_duplicates`] as places in `people`.
    pub fn possible_duplicate_places(&self, id: &str, limit: usize) -> Vec<usize> {
        self.possible_duplicates(id, limit)
            .into_iter()
            .filter_map(|found| self.people.iter().position(|person| person.id == found.id))
            .collect()
    }

    /// Cards that might be the same person as `id`: their names share a word of
    /// three or more letters that few cards use (so "Mate" in "Ben Dans Mate" is
    /// no evidence when dozens of names end in it). Most shared words first.
    /// Only a suggestion: a shared first name does not make two people the same.
    /// A card the person said is somebody else is never suggested again.
    pub fn possible_duplicates(&self, id: &str, limit: usize) -> Vec<&Person> {
        let Some(person) = self.people.iter().find(|person| person.id == id) else {
            return Vec::new();
        };
        let different = self.said_different(id);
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
            .filter(|other| other.id != id && !different.contains(&other.id.as_str()))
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

    /// The last time `WhatsApp` was asked for people did not work.
    pub fn pull_failed(&self) -> bool {
        self.note.as_deref() == Some(PEOPLE_PULL_FAILED_NOTE)
    }

    /// `WhatsApp` answered. Says whether there was a failure to forget.
    pub fn note_pull_worked(&mut self) -> bool {
        let failed = self.pull_failed();
        if failed {
            self.note = None;
        }
        failed
    }

    /// Record one synced `WhatsApp` contact. A removal drops only that `WhatsApp` number.
    pub fn apply_synced(&mut self, contact: &SyncedContact) {
        let _ = self.apply_synced_changed(contact);
    }

    /// [`Self::apply_synced`], saying whether the book is any different
    /// afterwards. A phone replays its whole address book on every link, mostly
    /// contacts already here; this lets the caller skip the screen update and
    /// the save without keeping a copy of the book to compare against.
    pub fn apply_synced_changed(&mut self, contact: &SyncedContact) -> bool {
        if contact.removed {
            return self.forget_whatsapp_number(&contact.phone);
        }
        let Some(key) = normalize(Reach::WhatsApp, &contact.phone) else {
            return false;
        };
        let mut changed = false;
        let _ = self.insert_noting(Reach::WhatsApp, key, &contact.name, None, &mut changed);
        changed
    }

    /// Add a handle from something the person typed or a channel already reported.
    ///
    /// The same phone or email joins onto the person who already has it.
    pub fn observe_handle(&mut self, reach: Reach, value: &str, name: &str) -> bool {
        let Some(key) = normalize(reach, value) else {
            return false;
        };
        let _ = self.insert(reach, key, name, None);
        true
    }

    /// Add a handle to one chosen person, joining anyone else who already has it.
    /// The returned id is the person who kept the handle. Somebody the person
    /// said is a different one is never joined this way.
    pub fn attach(&mut self, person_id: &str, reach: Reach, value: &str) -> Result<String, String> {
        let Some(person) = self.card_now(person_id) else {
            return Err("That person is not in the list.".into());
        };
        let mut kept = person.id.clone();
        let key = normalize(reach, value).ok_or_else(|| hint(reach))?;
        // Joined before the handle is added: each card is then put away as it
        // was, and separating them gives the handle back to who had it.
        for owner in self.owner_ids(reach, &key) {
            if self.are_different(&kept, &owner) {
                let owner = self.card_now(&owner).map(Person::title).unwrap_or_default();
                return Err(format!(
                    "That is already saved with {owner}, and you said they are two different people."
                ));
            }
            if let Some(stays) = self.link_people(&kept, &owner) {
                kept = stays;
            }
        }
        Ok(self.insert(reach, key, "", Some(&kept)))
    }

    /// Which of two cards stays when they are joined, and which one goes: the
    /// older one stays. `None` when they are not two cards of this list.
    pub fn would_join(&self, a: &str, b: &str) -> Option<(&Person, &Person)> {
        let a = self.people.iter().find(|person| person.id == a)?;
        let b = self.people.iter().find(|person| person.id == b)?;
        if a.id == b.id {
            return None;
        }
        Some(if person_number(&a.id) <= person_number(&b.id) {
            (a, b)
        } else {
            (b, a)
        })
    }

    /// Join two records the person says are the same. The lower id is kept.
    /// [`Self::separate`] undoes it.
    pub fn link_people(&mut self, a: &str, b: &str) -> Option<String> {
        let (keep, drop) = self.would_join(a, b)?;
        let (keep, drop) = (keep.id.clone(), drop.id.clone());
        // What is said now takes the place of what was said before.
        self.forget_different(&keep, &drop);
        self.merge_into(&keep, &drop);
        Some(keep)
    }

    /// Separate a card that was joined onto another one, by the id it had. Both
    /// are then as they were. What came since stays with the card that stayed,
    /// and what the phone has taken back stays away. Returns the id of the card
    /// that stayed.
    pub fn separate(&mut self, id: &str) -> Option<String> {
        let at = self.joined.iter().position(|joined| joined.card.id == id)?;
        let onto = self.joined[at].onto.clone();
        // A card that was itself joined onto another one has to come back first.
        let kept = self.people.iter_mut().find(|person| person.id == onto)?;
        let joined = self.joined.remove(at);
        let mut card = joined.card;
        card.handles.retain(|own| kept.has(own));
        kept.handles.retain(|handle| !card.has(handle));
        if joined.gave_name && kept.name == card.name {
            kept.name.clear();
        }
        // The list stays in the order people came in.
        let place = self
            .people
            .iter()
            .position(|person| person_number(&person.id) > person_number(&card.id))
            .unwrap_or(self.people.len());
        self.people.insert(place, card);
        Some(onto)
    }

    /// The card an id stands for now: itself, or the one it was joined onto.
    pub fn card_now(&self, id: &str) -> Option<&Person> {
        let mut id = id;
        // Every card that went is on the list once, so this ends.
        for _ in 0..=self.joined.len() {
            if let Some(person) = self.people.iter().find(|person| person.id == id) {
                return Some(person);
            }
            id = &self.joined.iter().find(|joined| joined.card.id == id)?.onto;
        }
        None
    }

    /// The cards joined straight onto this one, each of which can be separated.
    pub fn joined_onto<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a Person> {
        self.joined
            .iter()
            .filter(move |joined| joined.onto == id)
            .map(|joined| &joined.card)
    }

    /// Every id that stands for this card: its own and those joined onto it.
    pub fn ids_of<'a>(&'a self, id: &'a str) -> Vec<&'a str> {
        let mut ids = vec![id];
        let mut next = 0;
        while let Some(onto) = ids.get(next).copied() {
            next += 1;
            for card in self.joined_onto(onto) {
                if !ids.contains(&card.id.as_str()) {
                    ids.push(&card.id);
                }
            }
        }
        ids
    }

    /// Remember that two cards are two different people, or forget it, so that
    /// Sovra asks again. Says whether that changed anything.
    pub fn set_different(&mut self, a: &str, b: &str, different: bool) -> bool {
        if !different {
            return self.forget_different(a, b);
        }
        if self.would_join(a, b).is_none() || self.are_different(a, b) {
            return false;
        }
        self.different.push((a.to_owned(), b.to_owned()));
        true
    }

    /// Whether the person said these two cards are different people.
    pub fn are_different(&self, a: &str, b: &str) -> bool {
        self.said_different(a).contains(&b)
    }

    /// The cards the person said are somebody else than this one.
    pub fn said_different(&self, id: &str) -> Vec<&str> {
        let now = |id: &str| self.card_now(id).map(|person| person.id.as_str());
        let mut others: Vec<&str> = self
            .different
            .iter()
            .filter_map(|(a, b)| match (now(a)?, now(b)?) {
                (a, b) if a == id => Some(b),
                (a, b) if b == id => Some(a),
                _ => None,
            })
            .filter(|other| *other != id)
            .collect();
        others.sort_unstable();
        others.dedup();
        others
    }

    fn forget_different(&mut self, a: &str, b: &str) -> bool {
        let of =
            |id: &str| -> Vec<String> { self.ids_of(id).into_iter().map(str::to_owned).collect() };
        let (a, b) = (of(a), of(b));
        let before = self.different.len();
        self.different
            .retain(|(x, y)| !(a.contains(x) && b.contains(y) || a.contains(y) && b.contains(x)));
        before != self.different.len()
    }

    /// Who already has this way to be reached, typed as a person types it.
    pub fn who_has(&self, reach: Reach, value: &str) -> Option<&Person> {
        let key = normalize(reach, value)?;
        let owner = self.owner_ids(reach, &key).into_iter().next()?;
        self.people.iter().find(|person| person.id == owner)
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
        match self.people_for(query).as_slice() {
            [] => NameMatch::None,
            [person] => NameMatch::One(person.id.clone()),
            _ => NameMatch::Many,
        }
    }

    /// Everyone `query` finds. An empty question finds nobody here (the People
    /// page uses [`Self::search`] for that). A card saved under exactly the asked
    /// name wins over cards that merely contain it, so "Dad" is one person beside
    /// "Dad Barney New 2025". Several words that match nobody fall back to the
    /// longest word, so "my dad" still finds Dad, and a family word that finds
    /// nobody tries its everyday relatives ("father" finds a card saved as Dad).
    pub fn people_for(&self, query: &str) -> Vec<&Person> {
        // A card with no number, address or chat left cannot be reached, so it
        // never makes a reachable namesake ambiguous.
        let found = self.matching_people(query);
        if found.iter().any(|person| !person.handles.is_empty()) {
            found
                .into_iter()
                .filter(|person| !person.handles.is_empty())
                .collect()
        } else {
            found
        }
    }

    fn matching_people(&self, query: &str) -> Vec<&Person> {
        let direct = self.named(query);
        if !direct.is_empty() {
            return direct;
        }
        let word = if query.split_whitespace().count() < 2 {
            query.trim()
        } else {
            let Some(word) = query
                .split_whitespace()
                .filter(|word| word.chars().count() >= 3)
                .max_by_key(|word| word.chars().count())
            else {
                return direct;
            };
            let found = self.named(word);
            if !found.is_empty() {
                return found;
            }
            word
        };
        self.relatives_of(word)
    }

    /// Cards saved under exactly `query` (ignoring case, spacing, punctuation and
    /// emoji); otherwise every card that contains it.
    fn named(&self, query: &str) -> Vec<&Person> {
        let key = name_key(query);
        let exact: Vec<&Person> = self
            .people
            .iter()
            .filter(|person| !key.is_empty() && name_key(&person.name) == key)
            .collect();
        if exact.is_empty() {
            self.search(query)
        } else {
            exact
        }
    }

    /// Cards named with a relative of a family word. Whole words only, so "pa"
    /// never finds "Pablo"; a card that is exactly the relative still wins.
    fn relatives_of(&self, word: &str) -> Vec<&Person> {
        let word = name_key(word);
        let Some(family) = RELATIVES
            .iter()
            .find(|family| family.contains(&word.as_str()))
        else {
            return Vec::new();
        };
        let relatives: Vec<&str> = family
            .iter()
            .copied()
            .filter(|relative| *relative != word)
            .collect();
        let exact: Vec<&Person> = self
            .people
            .iter()
            .filter(|person| relatives.contains(&name_key(&person.name).as_str()))
            .collect();
        if !exact.is_empty() {
            return exact;
        }
        self.people
            .iter()
            .filter(|person| {
                name_key(&person.name)
                    .split(' ')
                    .any(|part| relatives.contains(&part))
            })
            .collect()
    }

    pub fn lookup(&self, query: &str) -> Lookup {
        if query.trim().is_empty() {
            return Lookup::Ask {
                count: self.people.len(),
            };
        }
        let found = self.people_for(query);
        match found.as_slice() {
            [] => Lookup::None {
                searched: self.people.len(),
            },
            [person] => {
                let found = found_person(person);
                Lookup::One {
                    id: found.id,
                    name: found.name,
                    channels: found.channels,
                    phones: found.phones,
                    emails: found.emails,
                }
            }
            many => Lookup::Many {
                searched: self.people.len(),
                total: many.len(),
                people: many
                    .iter()
                    .take(PEOPLE_PAGE)
                    .map(|person| found_person(person))
                    .collect(),
            },
        }
    }

    /// The address a review can use. A phone number alone is not a `WhatsApp` handle.
    pub fn messaging_address(
        &self,
        person_id: &str,
        channel: ChannelKind,
    ) -> Result<(String, String), ChannelError> {
        let Some(person) = self.card_now(person_id) else {
            return Err(ChannelError::Failed(
                "That person is not in the list.".into(),
            ));
        };
        let label = person.title();
        let reach = match channel {
            ChannelKind::WhatsApp => Reach::WhatsApp,
            ChannelKind::Telegram => Reach::Telegram,
        };
        let mut handles: Vec<_> = person
            .handles
            .iter()
            .filter(|handle| handle.reach == reach)
            .collect();
        // A card that was joined onto this one still stands for what it came
        // with, so a message that was planned for it goes where it was meant
        // to. For the whole person, two numbers stay a question.
        if person.id != person_id {
            let own: Vec<_> = handles
                .iter()
                .copied()
                .filter(|handle| {
                    self.joined
                        .iter()
                        .any(|joined| joined.card.id == person_id && joined.card.has(handle))
                })
                .collect();
            if !own.is_empty() {
                handles = own;
            }
        }
        match (channel, handles.as_slice()) {
            (ChannelKind::WhatsApp, [handle]) => {
                Ok((format!("{}@s.whatsapp.net", handle.key), label))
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
        self.insert_noting(reach, key, name, prefer, &mut false)
    }

    /// [`Self::insert`], setting `changed` when anything in the book moved.
    fn insert_noting(
        &mut self,
        reach: Reach,
        key: String,
        name: &str,
        prefer: Option<&str>,
        changed: &mut bool,
    ) -> String {
        *changed |= self.note.is_some();
        if let Some(person_id) = prefer
            && let Some(person) = self.people.iter_mut().find(|person| person.id == person_id)
            && !person
                .handles
                .iter()
                .any(|handle| handle.reach == reach && handle.key == key)
        {
            person.handles.push(handle(reach, key.clone()));
            *changed = true;
        }
        let owners = self.owner_ids(reach, &key);
        if owners.is_empty() {
            *changed = true;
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
        let people_before = self.people.len();
        let keep = self.collapse(&owners);
        // Two records that shared the handle were joined into one.
        *changed |= self.people.len() != people_before;
        if let Some(person) = self.people.iter_mut().find(|person| person.id == keep) {
            if !person
                .handles
                .iter()
                .any(|existing| existing.reach == reach && existing.key == key)
            {
                person.handles.push(handle(reach, key));
                *changed = true;
            }
            if person.name.trim().is_empty() {
                let name = clean_name(name);
                *changed |= name != person.name;
                person.name = name;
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
        let mut gave_name = false;
        if let Some(keep) = self.people.iter_mut().find(|person| person.id == keep_id) {
            if keep.name.trim().is_empty() && !dropped.name.trim().is_empty() {
                keep.name.clone_from(&dropped.name);
                gave_name = true;
            }
            for incoming in &dropped.handles {
                if !keep.has(incoming) {
                    keep.handles.push(incoming.clone());
                }
            }
        }
        self.people.retain(|person| person.id != drop_id);
        self.joined.push(JoinedCard {
            onto: keep_id.to_owned(),
            card: dropped,
            gave_name,
        });
    }

    fn forget_whatsapp_number(&mut self, phone: &str) -> bool {
        let Some(key) = phone_digits(phone) else {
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
}

fn found_person(person: &Person) -> FoundPerson {
    let mut phones: Vec<String> = Vec::new();
    let mut emails: Vec<String> = Vec::new();
    for handle in &person.handles {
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
    FoundPerson {
        id: person.id.clone(),
        name: person.title(),
        channels: person.channel_labels(),
        phones,
        emails,
    }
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
        Reach::Phone | Reach::WhatsApp => phone_digits(value),
        Reach::Email => email_key(value),
        Reach::Telegram => telegram_key(value),
    }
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
        assert_eq!(
            names("aiden 7398"),
            ["Aiden Hall"],
            "a name and part of a number"
        );
        // The places agree with the people for every query above.
        for query in [
            "",
            "dan",
            "+44 7398",
            "07398 923",
            "whatsapp",
            "zebra",
            "12",
            "  ",
        ] {
            let places = book.search_places(query);
            let found: Vec<&str> = book.search(query).iter().map(|p| p.id.as_str()).collect();
            let by_place: Vec<&str> = places
                .iter()
                .map(|at| book.people[*at].id.as_str())
                .collect();
            assert_eq!(by_place, found, "{query:?}");
        }
        // Reading a number's digits in place gives the same answer as writing
        // them out first.
        for (label, wanted) in [
            ("+44 7398-923 102", "7398923"),
            ("+44 7398-923 102", "447"),
            ("+44 7398-923 102", "102"),
            ("+44 7398-923 102", "1020"),
            ("+44 7398-923 102", "99"),
            ("no digits", "123"),
            ("12", "123"),
        ] {
            assert_eq!(
                digits_contain(label, wanted),
                digits_only(label).contains(wanted),
                "{label:?} {wanted:?}"
            );
        }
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
        assert_eq!(
            book.possible_duplicate_places(&aaron, 5)
                .iter()
                .map(|at| book.people[*at].title())
                .collect::<Vec<_>>(),
            names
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
        // A last name that belongs to one saved person is that person.
        assert_eq!(
            book.resolve_name("Rivera"),
            NameMatch::One("person-1".into())
        );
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

    fn mia_twice() -> PeopleBook {
        let mut book = PeopleBook::default();
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900111", "Mia Ito"));
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900222", "Dad"));
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900333", "Mia Ito new"));
        book
    }

    #[test]
    fn two_joined_cards_are_separated_again_as_they_were() {
        let mut book = mia_twice();
        let before = book.people.clone();
        let (stays, goes) = book.would_join("person-3", "person-1").expect("two cards");
        assert_eq!(
            (stays.id.as_str(), goes.id.as_str()),
            ("person-1", "person-3")
        );
        assert_eq!(
            book.link_people("person-3", "person-1").as_deref(),
            Some("person-1")
        );
        assert_eq!(book.people.len(), 2);
        assert_eq!(
            book.card_now("person-3").map(Person::title).as_deref(),
            Some("Mia Ito")
        );
        assert_eq!(
            book.joined_onto("person-1")
                .map(Person::title)
                .collect::<Vec<_>>(),
            ["Mia Ito new"]
        );
        assert_eq!(book.ids_of("person-1"), ["person-1", "person-3"]);

        assert_eq!(book.separate("person-3").as_deref(), Some("person-1"));
        assert_eq!(book.people, before, "the same cards, in the same order");
        assert_eq!(book.joined, []);
        assert_eq!(
            book.separate("person-3"),
            None,
            "there is nothing left to undo"
        );
        assert_eq!(
            book.possible_duplicates("person-1", 5)[0].id,
            "person-3",
            "undoing says nothing about who they are, so Sovra may ask again"
        );
    }

    #[test]
    fn separating_keeps_what_came_since_and_not_what_the_phone_took_back() {
        let mut book = PeopleBook::default();
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900111", ""));
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900222", "Mia Ito"));
        book.attach("person-2", Reach::Email, "mia@example.com")
            .unwrap();
        book.link_people("person-1", "person-2").unwrap();
        assert_eq!(
            book.people[0].name, "Mia Ito",
            "a card without a name takes the other's"
        );
        book.attach("person-1", Reach::Email, "mia@work.example")
            .unwrap();
        book.apply_synced(&SyncedContact {
            name: String::new(),
            phone: "+447700900222".into(),
            removed: true,
        });

        book.separate("person-2").unwrap();
        let labels = |at: usize| -> Vec<String> {
            book.people[at]
                .handles
                .iter()
                .map(|handle| handle.label.clone())
                .collect()
        };
        assert_eq!(labels(0), ["+447700900111", "mia@work.example"]);
        assert_eq!(labels(1), ["mia@example.com"]);
        assert_eq!(book.people[0].name, "", "the name went back with its card");
        assert_eq!(book.people[1].name, "Mia Ito");
    }

    #[test]
    fn cards_joined_one_after_the_other_come_apart_from_the_last() {
        let mut book = mia_twice();
        let before = book.people.clone();
        book.link_people("person-2", "person-3").unwrap();
        book.link_people("person-1", "person-2").unwrap();
        assert_eq!(book.card_now("person-3").unwrap().id, "person-1");
        assert_eq!(
            book.ids_of("person-1"),
            ["person-1", "person-2", "person-3"]
        );
        assert_eq!(
            book.separate("person-3"),
            None,
            "the card it belongs to is not here"
        );
        assert_eq!(book.people.len(), 1, "and nothing was lost by asking");
        assert_eq!(book.separate("person-2").as_deref(), Some("person-1"));
        assert_eq!(book.separate("person-3").as_deref(), Some("person-2"));
        assert_eq!(book.people, before);
    }

    #[test]
    fn different_people_are_not_suggested_again_until_the_person_says_so() {
        let mut book = mia_twice();
        assert_eq!(book.possible_duplicates("person-1", 5)[0].id, "person-3");
        assert!(book.set_different("person-3", "person-1", true));
        assert!(
            !book.set_different("person-1", "person-3", true),
            "said once is enough"
        );
        assert!(!book.set_different("person-1", "person-1", true));
        assert!(!book.set_different("person-1", "nobody", true));
        for id in ["person-1", "person-3"] {
            assert!(book.possible_duplicates(id, 5).is_empty(), "{id}");
        }
        assert_eq!(book.said_different("person-1"), ["person-3"]);

        // It holds for the whole person, also when a card is joined to another.
        book.link_people("person-2", "person-3").unwrap();
        assert!(book.are_different("person-1", "person-2"));
        book.separate("person-3").unwrap();
        assert!(!book.are_different("person-1", "person-2"));
        assert!(book.are_different("person-1", "person-3"));

        assert!(book.set_different("person-1", "person-3", false));
        assert_eq!(book.possible_duplicates("person-1", 5)[0].id, "person-3");
        // Joining them by hand says they are one, whatever was said before.
        book.set_different("person-1", "person-3", true);
        book.link_people("person-1", "person-3").unwrap();
        assert_eq!(book.different, [] as [(String, String); 0]);
    }

    #[test]
    fn an_address_of_somebody_else_never_joins_two_different_people() {
        let mut book = mia_twice();
        book.attach("person-2", Reach::Email, "home@example.com")
            .unwrap();
        assert_eq!(
            book.who_has(Reach::Email, " Home@Example.com ")
                .map(Person::title)
                .as_deref(),
            Some("Dad")
        );
        assert!(book.who_has(Reach::Email, "not an address").is_none());
        book.set_different("person-1", "person-2", true);
        let before = book.clone();
        let refused = book
            .attach("person-1", Reach::Email, "home@example.com")
            .unwrap_err();
        assert!(
            refused.contains("Dad") && refused.contains("different people"),
            "{refused}"
        );
        assert_eq!(book, before);

        // Otherwise it joins them, and the address goes back to who had it.
        book.set_different("person-1", "person-2", false);
        let before = book.people.clone();
        assert_eq!(
            book.attach("person-1", Reach::Email, "home@example.com")
                .unwrap(),
            "person-1"
        );
        assert_eq!(book.people.len(), 2);
        book.separate("person-2").unwrap();
        assert_eq!(book.people, before);
    }

    #[test]
    fn a_message_for_a_joined_card_goes_to_the_number_it_came_with() {
        let mut book = mia_twice();
        book.link_people("person-1", "person-3").unwrap();
        let to = |id: &str| {
            book.messaging_address(id, ChannelKind::WhatsApp)
                .map(|(to, _)| to)
        };
        assert_eq!(to("person-3").unwrap(), "447700900333@s.whatsapp.net");
        // Which number of the whole person to use is a question, never a guess.
        assert!(to("person-1").is_err());
        book.separate("person-3").unwrap();
        let (to, label) = book
            .messaging_address("person-1", ChannelKind::WhatsApp)
            .unwrap();
        assert_eq!(
            (to.as_str(), label.as_str()),
            ("447700900111@s.whatsapp.net", "Mia Ito")
        );
    }

    #[test]
    fn joined_and_different_people_are_saved_and_older_books_still_load() {
        let old =
            r#"{"people":[{"id":"person-1","name":"Sam","handles":[]}],"next_id":1,"note":null}"#;
        let mut book: PeopleBook = serde_json::from_str(old).expect("a book saved before this");
        assert!(book.joined.is_empty() && book.different.is_empty());
        assert_eq!(
            serde_json::to_string(&book).unwrap(),
            old,
            "nothing is added until there is something to keep"
        );
        for (number, name) in [("+447700900111", "Sam R"), ("+447700900222", "Ada")] {
            book.observe_handle(Reach::WhatsApp, number, name);
        }
        book.link_people("person-1", "person-2").unwrap();
        book.set_different("person-1", "person-3", true);
        let json = serde_json::to_string(&book).unwrap();
        let mut again: PeopleBook = serde_json::from_str(&json).unwrap();
        assert_eq!(again, book);
        assert!(
            again.separate("person-2").is_some(),
            "undo outlives a restart"
        );
    }

    #[test]
    fn a_failed_sync_is_forgotten_once_whatsapp_answers() {
        let mut book = book_with_sam();
        book.note_pull_failed();
        assert!(book.pull_failed());
        assert!(book.note_pull_worked());
        assert!(!book.pull_failed() && !book.note_pull_worked());
        let mut empty = PeopleBook::default();
        empty.note_empty_sync();
        assert!(!empty.note_pull_worked());
        assert!(empty.note.is_some(), "why the list is empty is still true");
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
    fn a_removed_whatsapp_number_leaves_the_other_channels() {
        let mut book = book_with_sam();
        book.attach("person-1", Reach::Email, "sam@example.com")
            .unwrap();
        book.apply_synced(&SyncedContact {
            name: String::new(),
            phone: "+447700900111".into(),
            removed: true,
        });
        assert_eq!(book.people[0].channel_labels(), ["Email"]);
        book.note_pull_failed();
        assert!(book.note.as_deref().unwrap().contains("already saved"));
        assert_eq!(book.people.len(), 1);
    }

    /// 7.4: a replayed address book must report "nothing changed" exactly
    /// when the book is equal to what it was, so no copy is needed to tell.
    #[test]
    fn applying_a_synced_contact_says_whether_the_book_changed() {
        let sam = |name: &str, phone: &str, removed: bool| SyncedContact {
            name: name.into(),
            phone: phone.into(),
            removed,
        };
        let mut book = PeopleBook::default();
        let steps = [
            (sam("Sam Rivera", "+447700900111", false), true),
            (sam("Sam Rivera", "+447700900111", false), false),
            (sam("Sam R", "+44 7700 900111", false), false),
            (sam("", "+447700900222", false), true),
            (sam("Ada", "+447700900222", false), true),
            (sam("Ada", "+447700900222", false), false),
            (sam("", "not a number", false), false),
            (sam("", "+447700900333", true), false),
            (sam("", "+447700900222", true), true),
            (sam("", "+447700900222", true), false),
        ];
        for (contact, expected) in steps {
            let before = book.clone();
            let changed = book.apply_synced_changed(&contact);
            assert_eq!(changed, book != before, "{contact:?}");
            assert_eq!(changed, expected, "{contact:?}");
        }
        // A waiting note is cleared by a contact that is already here.
        book.note_pull_failed();
        assert!(book.apply_synced_changed(&sam("Sam Rivera", "+447700900111", false)));
        assert!(book.note.is_none());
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
    fn lookup_searches_every_saved_person_and_keeps_the_id() {
        let mut book = PeopleBook::default();
        book.observe_handle(Reach::WhatsApp, "+447700900111", "Dad");
        book.observe_handle(Reach::WhatsApp, "+447700900222", "Aiden Hall");
        match book.lookup("my dad") {
            Lookup::One { id, name, .. } => {
                assert_eq!(id, "person-1");
                assert_eq!(name, "Dad");
            }
            other => panic!("dad should be the one match, got {other:?}"),
        }
        match book.lookup("Hall") {
            Lookup::One { name, .. } => assert_eq!(name, "Aiden Hall"),
            other => panic!("a last name should find the person, got {other:?}"),
        }
        match book.lookup("") {
            Lookup::Ask { count } => assert_eq!(count, 2),
            other => panic!("an empty question lists nobody, got {other:?}"),
        }
        book.observe_handle(Reach::WhatsApp, "+447700900333", "Dad Smith");
        // The card saved as exactly "Dad" is who "dad" means; "Dad Smith" only contains it.
        assert!(matches!(book.lookup("dad"), Lookup::One { id, .. } if id == "person-1"));
        match book.lookup("da") {
            Lookup::Many {
                total,
                people,
                searched,
            } => {
                assert_eq!(searched, 3);
                assert_eq!(total, 2);
                assert_eq!(people.len(), 2);
            }
            other => panic!("both cards containing da must be shown, got {other:?}"),
        }
        match book.lookup("nobody-here") {
            Lookup::None { searched } => assert_eq!(searched, 3),
            other => panic!("a missing name says how many were searched, got {other:?}"),
        }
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

    fn only(lookup: Lookup) -> (String, String, Vec<String>, Vec<String>) {
        match lookup {
            Lookup::One {
                id,
                name,
                phones,
                emails,
                ..
            } => (id, name, phones, emails),
            other => panic!("expected one person, got {other:?}"),
        }
    }

    #[test]
    fn a_card_saved_as_exactly_dad_wins_over_cards_that_contain_dad() {
        let mut book = PeopleBook::default();
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900111", "Dad Barney New 2025"));
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900222", "Dad"));

        let (id, name, phones, emails) = only(book.lookup("Dad"));
        assert_eq!(name, "Dad");
        assert_eq!(phones, ["+447700900222"]);
        assert_eq!(emails, Vec::<String>::new());
        assert_eq!(book.resolve_name("dad"), NameMatch::One(id.clone()));
        for asked in ["my dad", "  DAD ", "father", "Papa", "my father"] {
            assert_eq!(only(book.lookup(asked)).0, id, "{asked}");
        }
        assert_eq!(
            only(book.lookup("Dad Barney New 2025")).2,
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
    fn emoji_and_punctuation_do_not_stop_an_exact_name_and_emails_are_returned() {
        let mut book = PeopleBook::default();
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900333", "Mum ❤️"));
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900444", "Mum's friend Jo"));
        assert_eq!(only(book.lookup("mum")).2, ["+447700900333"]);
        assert_eq!(only(book.lookup("my mom")).2, ["+447700900333"]);
        assert!(book.observe_handle(Reach::Email, "Jo@Example.com", "Jo Bloggs"));
        let (_, _, phones, emails) = only(book.lookup("jo bloggs"));
        assert_eq!(emails, ["jo@example.com"]);
        assert_eq!(phones, Vec::<String>::new());
    }

    #[test]
    fn an_ambiguous_name_lists_every_candidate_with_its_number() {
        let mut book = PeopleBook::default();
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900111", "Dad Barney"));
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900222", "Dad Smith"));
        let Lookup::Many { people, .. } = book.lookup("dad") else {
            panic!("two cards contain dad and neither is exactly Dad");
        };
        assert_eq!(people.len(), 2);
        assert_eq!(people[0].phones, ["+447700900111"]);
        assert_eq!(people[1].phones, ["+447700900222"]);
        assert_eq!(book.resolve_name("dad"), NameMatch::Many);

        // Two cards saved under exactly the same name are still never collapsed.
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900555", "Dad"));
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900666", "dad"));
        assert!(matches!(book.lookup("Dad"), Lookup::Many { total: 2, .. }));
    }

    #[test]
    fn an_empty_leftover_card_does_not_make_a_reachable_namesake_ambiguous() {
        let mut book = PeopleBook::default();
        assert!(book.observe_handle(Reach::WhatsApp, "+66626937026", "Nit Noy Thai Ting"));
        let leftover = book.people[0].id.clone();
        assert!(book.drop_reach(&leftover, Reach::WhatsApp));
        assert!(book.observe_handle(Reach::WhatsApp, "+66626937099", "Nit Noy Thai Ting"));
        assert_eq!(book.people.len(), 2);
        assert_eq!(only(book.lookup("Nit Noy")).2, ["+66626937099"]);
        assert!(matches!(book.resolve_name("nit noy"), NameMatch::One(_)));
    }

    #[test]
    fn a_family_word_only_stands_in_when_the_word_finds_nobody() {
        let mut book = PeopleBook::default();
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900111", "Papa Kevin"));
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900222", "Father Ted"));
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900444", "Pablo Pastor"));
        assert!(matches!(book.lookup("dad"), Lookup::Many { total: 2, .. }));
        assert!(book.observe_handle(Reach::WhatsApp, "+447700900333", "Dad"));
        assert_eq!(only(book.lookup("dad")).2, ["+447700900333"]);
        assert!(matches!(book.lookup("uncle"), Lookup::None { .. }));
    }
}
