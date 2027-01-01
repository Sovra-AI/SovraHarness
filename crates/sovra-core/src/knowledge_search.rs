//! What a search of Knowledge shows a person: everything that was found, the
//! best match first, each in the group they know it by. The desktop page and a
//! paired phone both use this, so they give the same answers in the same order.
//! Pure.

use crate::{
    EpisodeId, PeopleBook, Person, Timestamp,
    file_index::{PassageRef, content_terms},
    knowledge_analysis::{Citation, Exploration},
    people::Reach,
    text_search::Needle,
};

/// Most people one search shows. More are found on **People**.
const PEOPLE: usize = 6;
/// Most characters of wording one result carries.
pub const WORDS: usize = 600;

/// Where something a person finds belongs, in the order the choices stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FoundGroup {
    AboutYou,
    Files,
    People,
    Projects,
    SavedWork,
}

impl FoundGroup {
    pub const ALL: [Self; 5] = [
        Self::AboutYou,
        Self::Files,
        Self::People,
        Self::Projects,
        Self::SavedWork,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Self::AboutYou => "About you",
            Self::Files => "Files",
            Self::People => "People",
            Self::Projects => "Projects",
            Self::SavedWork => "Saved work",
        }
    }
}

/// What a press on something found leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FoundAt {
    /// The record a saved detail came from.
    Record(EpisodeId),
    File(PassageRef),
    Person(String),
    Project(String),
    SavedWork { id: String, updated: Timestamp },
}

/// One thing that was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub group: FoundGroup,
    pub title: String,
    /// Where it is, in a few words. Never empty.
    pub place: String,
    /// The wording that matches, from the line where it does.
    pub words: String,
    pub at: FoundAt,
    /// Which reading of the search this is; a person has none.
    pub reading: Option<usize>,
}

/// Everything a search found. What holds more of the words that were asked for
/// comes first, a name or title before running text. Things that hold equally
/// many keep the order the search gave them, one group after the other in turn,
/// so that what was found by its meaning alone is not pushed to the end.
pub fn found(query: &str, report: &Exploration, people: &PeopleBook) -> Vec<Found> {
    let words = Words::of(query);
    let mut ranked: Vec<(u32, usize, Found)> = Vec::new();
    let mut seen = std::collections::BTreeMap::<FoundGroup, usize>::new();
    let readings = report
        .readings
        .iter()
        .enumerate()
        .map(|(index, reading)| from_reading(index, &reading.excerpt, &words));
    let people = people
        .search(query)
        .into_iter()
        .filter(|_| !query.trim().is_empty())
        .take(PEOPLE)
        .map(from_person);
    for found in readings.chain(people) {
        let turn = seen.entry(found.group).or_default();
        let score = words.score(&found);
        ranked.push((score, *turn, found));
        *turn += 1;
    }
    ranked.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(a.1.cmp(&b.1))
            .then(a.2.group.cmp(&b.2.group))
    });
    ranked.into_iter().map(|(_, _, found)| found).collect()
}

fn from_reading(
    index: usize,
    excerpt: &crate::knowledge_analysis::Excerpt,
    words: &Words,
) -> Found {
    let wording = words.around(&excerpt.wording);
    let (group, title, place, at) = match &excerpt.citation {
        // "Your statement" says nothing about what was found; its words do.
        Citation::User { source_id, .. } => (
            FoundGroup::AboutYou,
            first_line(&wording),
            FoundGroup::AboutYou.title().to_owned(),
            FoundAt::Record(source_id.clone()),
        ),
        Citation::File { reference, .. } => {
            let path = excerpt.title.replace('\\', "/");
            let (folder, name) = path.rsplit_once('/').unwrap_or(("", &path));
            (
                FoundGroup::Files,
                name.to_owned(),
                if folder.is_empty() {
                    FoundGroup::Files.title().to_owned()
                } else {
                    folder.to_owned()
                },
                FoundAt::File(reference.clone()),
            )
        }
        Citation::Project { id, .. } => (
            FoundGroup::Projects,
            excerpt.title.clone(),
            FoundGroup::Projects.title().to_owned(),
            FoundAt::Project(id.clone()),
        ),
        Citation::Artifact { id, updated } => (
            FoundGroup::SavedWork,
            excerpt.title.clone(),
            FoundGroup::SavedWork.title().to_owned(),
            FoundAt::SavedWork {
                id: id.clone(),
                updated: *updated,
            },
        ),
    };
    Found {
        group,
        title,
        place,
        words: wording,
        at,
        reading: Some(index),
    }
}

fn from_person(person: &Person) -> Found {
    let ways: Vec<String> = [Reach::Phone, Reach::WhatsApp, Reach::Telegram, Reach::Email]
        .into_iter()
        .flat_map(|reach| {
            person
                .handles
                .iter()
                .filter(move |handle| handle.reach == reach)
                .map(move |handle| format!("{} {}", reach.label(), handle.label))
        })
        .collect();
    Found {
        group: FoundGroup::People,
        title: person.title(),
        place: FoundGroup::People.title().to_owned(),
        words: ways.join(" · "),
        at: FoundAt::Person(person.id.clone()),
        reading: None,
    }
}

/// The words that were asked for, prepared once for everything found.
struct Words {
    all: Needle,
    each: Vec<Needle>,
}

impl Words {
    fn of(query: &str) -> Self {
        let query = query.trim();
        let mut each: Vec<_> = content_terms(query)
            .iter()
            .map(|term| Needle::new(term))
            .collect();
        if each.is_empty() && !query.is_empty() {
            each.push(Needle::new(query));
        }
        Self {
            all: Needle::new(query),
            each,
        }
    }

    fn score(&self, found: &Found) -> u32 {
        if self.each.is_empty() {
            return 0;
        }
        let part = |needle: &Needle, title: u32, words: u32| {
            if needle.found_in(&found.title) {
                title
            } else if needle.found_in(&found.words) {
                words
            } else {
                0
            }
        };
        self.each.iter().map(|one| part(one, 3, 2)).sum::<u32>() + part(&self.all, 2, 1)
    }

    /// Wording from the first line that holds one of the words on, so what was
    /// asked for is seen without reading everything before it.
    fn around(&self, wording: &str) -> String {
        let lines: Vec<&str> = wording.lines().collect();
        let holds = |line: &&str| self.each.iter().any(|needle| needle.found_in(line));
        let from = if self.each.is_empty() {
            0
        } else {
            lines.iter().position(holds).unwrap_or(0)
        };
        let rest = lines[from.min(lines.len())..].join("\n");
        let rest = rest.trim();
        let mut shown: String = rest.chars().take(WORDS).collect();
        if shown.len() < rest.len() {
            shown.push('…');
        }
        shown
    }
}

fn first_line(wording: &str) -> String {
    const LONG: usize = 120;
    let line = wording
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("Something you said");
    let mut shown: String = line.chars().take(LONG).collect();
    if shown.len() < line.len() {
        shown.push('…');
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        knowledge_analysis::{AnalysisOptions, Excerpt},
        people::Handle,
    };

    fn file(path: &str, wording: &str) -> Excerpt {
        Excerpt {
            mask: None,
            citation: Citation::File {
                reference: PassageRef {
                    root_id: "root".into(),
                    file_id: path.into(),
                    version_id: "v".into(),
                    ordinal: 0,
                },
                observed: 1,
            },
            title: path.into(),
            provenance: "Indexed file · lines 1–2".into(),
            wording: wording.into(),
            first_line: 1,
        }
    }

    fn said(id: &str, wording: &str) -> Excerpt {
        Excerpt {
            mask: None,
            citation: Citation::User {
                source_id: EpisodeId(id.into()),
                citation: String::new(),
                recorded: Timestamp(1),
            },
            title: "Your statement".into(),
            provenance: "Your message".into(),
            wording: wording.into(),
            first_line: 1,
        }
    }

    fn report(excerpts: Vec<Excerpt>) -> Exploration {
        Exploration::from_excerpts(
            excerpts,
            &AnalysisOptions::default(),
            &crate::LocalZone::utc(),
            vec![],
        )
        .unwrap()
    }

    fn book(names: &[&str]) -> PeopleBook {
        PeopleBook {
            people: names
                .iter()
                .enumerate()
                .map(|(index, name)| Person {
                    id: format!("person-{index}"),
                    name: (*name).into(),
                    handles: vec![Handle {
                        reach: Reach::WhatsApp,
                        key: format!("44{index}"),
                        label: format!("+44 {index}"),
                    }],
                })
                .collect(),
            ..PeopleBook::default()
        }
    }

    #[test]
    fn the_best_match_comes_first_whatever_group_it_is_in() {
        let report = report(vec![
            file("notes/shopping.txt", "milk\nbread"),
            file("notes/plans.txt", "a present for Mia"),
            said("episode:1", "Mia's birthday is 4 May"),
        ]);
        let found = found("Mia birthday", &report, &book(&["Mia Ito", "Sam"]));
        let titles: Vec<_> = found.iter().map(|one| one.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Mia's birthday is 4 May",
                "plans.txt",
                "shopping.txt"
            ],
            "what holds both words, then one, then none"
        );
        assert_eq!(found[0].group, FoundGroup::AboutYou);
        assert_eq!(found[0].reading, Some(2));
    }

    #[test]
    fn a_person_is_found_by_name_and_says_how_to_reach_them() {
        let found = found("mia", &report(vec![]), &book(&["Mia Ito", "Sam"]));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].group, FoundGroup::People);
        assert_eq!(found[0].words, "WhatsApp +44 0");
        assert_eq!(found[0].at, FoundAt::Person("person-0".into()));
        assert_eq!(found[0].reading, None);
    }

    #[test]
    fn an_empty_search_finds_nobody() {
        assert!(found("  ", &report(vec![]), &book(&["Mia Ito"])).is_empty());
    }

    #[test]
    fn a_file_is_named_by_its_name_and_its_folder_says_where() {
        let report = report(vec![
            file("trips/2026/train.pdf", "one\ntwo\nThe receipt is 40 euros\nfour"),
            file("receipt.txt", "paid"),
        ]);
        let found = found("receipt", &report, &PeopleBook::default());
        assert_eq!(found[0].title, "receipt.txt");
        assert_eq!(found[0].place, "Files");
        assert_eq!(found[1].title, "train.pdf");
        assert_eq!(found[1].place, "trips/2026");
        assert!(
            found[1].words.starts_with("The receipt is 40 euros"),
            "the wording starts where the word is: {}",
            found[1].words
        );
    }

    #[test]
    fn long_wording_is_cut_between_letters_and_says_so() {
        let report = report(vec![said("episode:1", &"茶".repeat(WORDS + 5))]);
        let found = found("tea", &report, &PeopleBook::default());
        assert_eq!(found[0].words.chars().count(), WORDS + 1);
        assert!(found[0].words.ends_with('…'));
        assert!(found[0].title.ends_with('…'));
    }

    #[test]
    fn what_was_found_by_meaning_alone_takes_turns() {
        let report = report(vec![
            file("a.txt", "one"),
            file("b.txt", "two"),
            said("episode:1", "three"),
        ]);
        let groups: Vec<_> = found("holiday", &report, &PeopleBook::default())
            .iter()
            .map(|one| one.group)
            .collect();
        assert_eq!(
            groups,
            [FoundGroup::AboutYou, FoundGroup::Files, FoundGroup::Files]
        );
    }
}
