//! Plain-language picture of how Sovra remembers: what it notes, where that is
//! kept, how to change it, how it is found, and one made-up example.
//!
//! The example is a fixed picture of the memory model in [`crate::memory`]:
//! a record is an episode, a belief is a fact (a "detail" on screen), the names
//! are entities, history is supersession (never a delete), and finding a detail
//! uses words with optional meaning search. Nothing here reads a clock, a store,
//! or the network.

/// One thing a person wants to know about remembering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuideTopic {
    pub kind: GuideKind,
    pub heading: &'static str,
    pub body: &'static str,
}

/// What a topic is about, which also says what a person can do about it there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuideKind {
    /// What Sovra keeps from chats and folders.
    Notes,
    /// Where it is kept, and what leaves the computer.
    Kept,
    /// Correcting and removing.
    InCharge,
}

/// Where a step sits in the life of one memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoryBeat {
    /// Someone said or did something.
    Happened,
    /// That event was kept unchanged.
    RecordKept,
    /// A separate statement became what Sovra believes now.
    CurrentBelief,
    /// A later statement took the place of the earlier one.
    Replacement,
    /// The earlier statement remains, marked as history.
    HistoryKept,
}

/// One step of the worked example, in reading order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoryStep {
    pub beat: StoryBeat,
    pub heading: &'static str,
    pub body: &'static str,
}

/// Whether a belief is what Sovra holds now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeliefStanding {
    /// Sovra holds this statement now.
    Current,
    /// A newer statement took its place. The old one was kept.
    History,
}

impl BeliefStanding {
    /// Visible name for this standing. Everyday words only.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Current => "True now",
            Self::History => "Kept as history",
        }
    }
}

/// One belief in the example, including who or what it is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BeliefPicture {
    pub statement: &'static str,
    /// People or things this belief is about.
    pub about: &'static [&'static str],
    pub standing: BeliefStanding,
    /// The earlier statement this one replaced, when it replaced one.
    pub replaces: Option<&'static str>,
}

/// How finding a memory works, in everyday words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchPicture {
    pub heading: &'static str,
    pub summary: &'static str,
}

/// One moment Sovra records for a belief. Shown only after the reader asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeNote {
    pub heading: &'static str,
    pub body: &'static str,
}

/// The whole teaching picture. Built from fixed data; safe to draw with no store open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryExplanation {
    pub title: &'static str,
    pub lead: &'static str,
    pub topics: &'static [GuideTopic],
    /// Points that few people look for, shown only after the reader asks.
    pub finer: &'static [&'static str],
    /// Said over the example, so that nobody takes it for their own details.
    pub example_notice: &'static str,
    pub steps: &'static [StoryStep],
    pub beliefs: &'static [BeliefPicture],
    pub search: SearchPicture,
    pub times: &'static [TimeNote],
}

impl MemoryExplanation {
    /// Beliefs Sovra holds now. History is excluded.
    pub fn current_beliefs(&self) -> impl Iterator<Item = &BeliefPicture> {
        self.beliefs
            .iter()
            .filter(|belief| belief.standing == BeliefStanding::Current)
    }
}

/// The shipped explanation. This is what **How remembering works** shows.
pub fn memory_explanation() -> MemoryExplanation {
    MemoryExplanation {
        title: "How remembering works",
        lead: "Sovra keeps useful details, so you do not have to tell it the same thing twice. This is what it keeps, and how you stay in charge of it.",
        topics: &[
            GuideTopic {
                kind: GuideKind::Notes,
                heading: "What Sovra notes",
                body: "While you chat, Sovra notes details that stay useful: what you like, the people who matter to you, your work and your plans. You can also tell it something yourself. It reads a folder only after you add it.",
            },
            GuideTopic {
                kind: GuideKind::Kept,
                heading: "Where it is kept",
                body: "Everything it notes is saved on this computer. To find the details in a chat, Sovra asks the AI you chose. If that AI is an online service, the words of the chat are sent there. You can switch remembering off in About you; what is already saved stays.",
            },
            GuideTopic {
                kind: GuideKind::InCharge,
                heading: "How to correct or remove something",
                body: "Open About you and choose a detail. When you correct it, your words become the new version and the earlier one is kept as history. When you remove it, Sovra stops using it. The chat it came from stays.",
            },
        ],
        finer: &[
            "Removing a detail is not the same as erasing it. Sovra stops using it and keeps it as history, and what was already sent to an online service cannot be called back.",
            "Sovra leaves out keys and passwords it recognises. It cannot recognise all of them, so it is best not to type them in a chat.",
            "In each of your chats, Sovra keeps up to 20 current details about you in mind, and looks up others when they fit the question.",
            "What is said in a project is used only in the chats of that project.",
            "Looking for the meaning of words works best in English.",
        ],
        example_notice: "This example is made up. These are not your details. Open About you to see what Sovra has saved about you.",
        steps: &[
            StoryStep {
                beat: StoryBeat::Happened,
                heading: "Something happens",
                body: "Maya tells Sovra, \"I live in Lisbon.\"",
            },
            StoryStep {
                beat: StoryBeat::RecordKept,
                heading: "Her words are kept",
                body: "Sovra keeps a record of what Maya said, just as she said it. That record does not change.",
            },
            StoryStep {
                beat: StoryBeat::CurrentBelief,
                heading: "Sovra notes a detail",
                body: "From that record, Sovra notes a separate detail: \"Maya lives in Lisbon.\" It is about Maya and Lisbon.",
            },
            StoryStep {
                beat: StoryBeat::Replacement,
                heading: "A new detail takes its place",
                body: "Later, Maya says she moved to Porto. Now the detail is: \"Maya lives in Porto.\"",
            },
            StoryStep {
                beat: StoryBeat::HistoryKept,
                heading: "The earlier one is kept",
                body: "\"Maya lives in Lisbon.\" stays as history, so you can still see what was true before.",
            },
        ],
        beliefs: &[
            BeliefPicture {
                statement: "Maya lives in Porto.",
                about: &["Maya", "Porto"],
                standing: BeliefStanding::Current,
                replaces: Some("Maya lives in Lisbon."),
            },
            BeliefPicture {
                statement: "Maya lives in Lisbon.",
                about: &["Maya", "Lisbon"],
                standing: BeliefStanding::History,
                replaces: None,
            },
        ],
        search: SearchPicture {
            heading: "How Sovra finds things",
            summary: "Sovra looks for the words you type and, by default, also for their meaning, so \"a snack\" can find a peanut allergy. This works offline, in About you and in Folders. It can still miss things, so open what it finds to see where it comes from.",
        },
        times: &[
            TimeNote {
                heading: "When Sovra wrote it down",
                body: "The moment this detail was saved.",
            },
            TimeNote {
                heading: "When it became true",
                body: "When this became the case in the world.",
            },
            TimeNote {
                heading: "When it stopped being true",
                body: "When the world changed and this stopped being the case.",
            },
            TimeNote {
                heading: "When a newer detail took its place",
                body: "From this moment the earlier detail is history, and it is still kept.",
            },
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_distinguishes_default_word_search_from_optional_meaning_search() {
        let summary = memory_explanation().search.summary;
        assert!(summary.contains("words"));
        assert!(summary.contains("offline"));
        assert!(summary.contains("meaning"));
        assert!(summary.contains("by default"));
        assert!(summary.contains("About you"));
        assert!(summary.contains("Folders"));
        assert!(summary.contains("can still miss"));
        assert!(!summary.contains("in Memories"));
    }

    /// What a beginner needs to know before they trust it: what is kept, where,
    /// what leaves the computer, and that they can change it.
    #[test]
    fn the_guide_says_what_is_kept_where_and_who_is_in_charge() {
        let story = memory_explanation();
        let topic = |kind| {
            story
                .topics
                .iter()
                .find(|topic| topic.kind == kind)
                .expect("every topic is told")
                .body
        };
        assert!(topic(GuideKind::Notes).contains("only after you add it"));
        let kept = topic(GuideKind::Kept);
        assert!(kept.contains("on this computer") && kept.contains("online service"));
        let change = topic(GuideKind::InCharge);
        assert!(change.contains("earlier one is kept as history"));
        assert!(change.contains("stops using it") && change.contains("chat it came from stays"));
        assert!(story.example_notice.contains("made up"));
        assert!(story.example_notice.contains("not your details"));
    }

    #[test]
    fn worked_example_teaches_the_memory_lifecycle() {
        let story = memory_explanation();
        let beats: Vec<StoryBeat> = story.steps.iter().map(|step| step.beat).collect();
        assert_eq!(
            beats,
            vec![
                StoryBeat::Happened,
                StoryBeat::RecordKept,
                StoryBeat::CurrentBelief,
                StoryBeat::Replacement,
                StoryBeat::HistoryKept,
            ]
        );

        let history: Vec<_> = story
            .beliefs
            .iter()
            .filter(|belief| belief.standing == BeliefStanding::History)
            .collect();
        let current: Vec<_> = story.current_beliefs().collect();
        assert_eq!(
            history.len(),
            1,
            "the example must keep the replaced belief as history"
        );
        assert_eq!(current.len(), 1, "the example must have one current belief");
        for old in &history {
            assert!(
                current
                    .iter()
                    .all(|belief| belief.statement != old.statement),
                "replaced belief is still a current belief: {}",
                old.statement
            );
            assert!(
                current
                    .iter()
                    .any(|belief| belief.replaces == Some(old.statement)),
                "no current belief replaces {}",
                old.statement
            );
            assert!(
                story.steps.iter().any(|step| {
                    step.beat == StoryBeat::HistoryKept && step.body.contains(old.statement)
                }),
                "the history step does not show the replaced belief"
            );
        }

        for belief in story.beliefs {
            assert!(
                belief.about.iter().any(|name| !name.is_empty()),
                "{} must name who or what it is about",
                belief.statement
            );
            for name in belief.about {
                assert!(
                    story.steps.iter().any(|step| step.body.contains(name)),
                    "{name} is named on a belief but missing from the story"
                );
            }
        }

        let search = story.search.summary.to_ascii_lowercase();
        assert!(
            search.contains("meaning"),
            "search must describe meaning: {}",
            story.search.summary
        );
        assert!(
            search.contains("word"),
            "search must describe the words themselves: {}",
            story.search.summary
        );

        let first_layer = first_layer_text(&story);
        for jargon in [
            "graph",
            "database",
            "ranking",
            "embedding",
            "vector",
            "bm25",
            "hnsw",
            "episode",
            "entity",
            "schema",
            "bi-temporal",
            "surreal",
            "belief",
            "memory",
            "memories",
            "fact",
        ] {
            assert!(
                !first_layer.to_ascii_lowercase().contains(jargon),
                "first layer uses jargon {jargon}: {first_layer}"
            );
        }
    }

    fn first_layer_text(story: &MemoryExplanation) -> String {
        let mut text = format!(
            "{}\n{}\n{}\n",
            story.title, story.lead, story.example_notice
        );
        for topic in story.topics {
            text.push_str(topic.heading);
            text.push('\n');
            text.push_str(topic.body);
            text.push('\n');
        }
        for step in story.steps {
            text.push_str(step.heading);
            text.push('\n');
            text.push_str(step.body);
            text.push('\n');
        }
        text.push_str(story.search.heading);
        text.push('\n');
        text.push_str(story.search.summary);
        text.push('\n');
        for belief in story.beliefs {
            text.push_str(belief.standing.label());
            text.push(' ');
            text.push_str(belief.statement);
            for name in belief.about {
                text.push(' ');
                text.push_str(name);
            }
            text.push('\n');
        }
        text
    }
}
