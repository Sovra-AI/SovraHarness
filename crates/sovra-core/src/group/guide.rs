//! The Groups page explained in plain words: what a group is for, the steps to get
//! one going, the pages inside it, and what a new group still has to do. Pure data
//! and rules, so the wording and the "what's next" list are unit-tested here; the
//! UI only lays them out.

use serde::{Deserialize, Serialize};

use super::session::GroupsView;

/// One thing a group lets people do, for the "What is a group?" card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Benefit {
    pub icon: &'static str,
    pub title: &'static str,
    pub example: &'static str,
}

/// The first sentence anyone reads about groups.
pub const WHAT_IS_A_GROUP: &str = "A group links you with people you trust, like your family or a small team at work, so you can pass notes, lists and questions to each other privately.";

/// Why it is safe, said once and plainly.
pub const PRIVACY_PROMISE: &str = "Private: nothing is shared until you press Share. What you share goes straight from your computer to theirs, locked so only your group can read it. It is not kept by Sovra or anyone else.";

pub const BENEFITS: [Benefit; 4] = [
    Benefit {
        icon: "📝",
        title: "Share notes",
        example: "Tell everyone something once, like “Grandad's birthday is 4 June”. When they ask Sovra in a chat, it knows.",
    },
    Benefit {
        icon: "📄",
        title: "Share letters and lists",
        example: "Send a shopping list, a letter or a recipe to everyone at once.",
    },
    Benefit {
        icon: "🔎",
        title: "Ask each other",
        example: "Ask “Who is our plumber?” and get an answer from the details your family allows.",
    },
    Benefit {
        icon: "💻",
        title: "Borrow an AI",
        example: "An old laptop that isn't set up with an AI can use the one on another family computer.",
    },
];

/// How a group comes together, in order.
pub const HOW_IT_WORKS: [&str; 3] = [
    "One person starts the group on their computer.",
    "They invite everyone else, wherever they are: with a link sent by email or message, or, when you're sitting together, with six numbers on the screen.",
    "Each person chooses what to share. Nothing is shared until you press Share.",
];

/// The three top-level tabs inside a group view; legacy [`GroupPage`] values map
/// cleanly into these three tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GroupTab {
    Shared,
    People,
    AiSettings,
}

impl GroupTab {
    pub const ALL: [Self; 3] = [Self::Shared, Self::People, Self::AiSettings];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Shared => "shared",
            Self::People => "people",
            Self::AiSettings => "ai-settings",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Shared => "Shared",
            Self::People => "People",
            Self::AiSettings => "AI & Settings",
        }
    }

    pub const fn default_page(self) -> GroupPage {
        match self {
            Self::Shared => GroupPage::Notes,
            Self::People => GroupPage::People,
            Self::AiSettings => GroupPage::BorrowAi,
        }
    }
}

/// The pages inside a group, in the order the page lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GroupPage {
    People,
    Invite,
    Notes,
    Helpers,
    Ask,
    Answers,
    BorrowAi,
    Departments,
    History,
}

impl GroupPage {
    pub const fn tab(self) -> GroupTab {
        match self {
            Self::Notes | Self::Helpers => GroupTab::Shared,
            Self::People | Self::Invite | Self::Departments => GroupTab::People,
            Self::Ask | Self::Answers | Self::BorrowAi | Self::History => GroupTab::AiSettings,
        }
    }
    pub const ALL: [Self; 9] = [
        Self::Invite,
        Self::Notes,
        Self::Ask,
        Self::Answers,
        Self::People,
        Self::Helpers,
        Self::BorrowAi,
        Self::Departments,
        Self::History,
    ];

    /// The four pages a family uses every day are always shown; the rest wait
    /// behind "More" so the first choice is never a wall of buttons.
    pub const fn is_everyday(self) -> bool {
        matches!(self, Self::Invite | Self::Notes | Self::Ask | Self::People)
    }

    /// Stable id for controls and tests.
    pub const fn id(self) -> &'static str {
        match self {
            Self::People => "people",
            Self::Invite => "invite",
            Self::Notes => "notes",
            Self::Helpers => "helpers",
            Self::Ask => "ask",
            Self::Answers => "answers",
            Self::BorrowAi => "borrow-ai",
            Self::Departments => "departments",
            Self::History => "history",
        }
    }

    pub const fn icon(self) -> &'static str {
        match self {
            Self::People => "👥",
            Self::Invite => "✉️",
            Self::Notes => "📝",
            Self::Helpers => "🤝",
            Self::Ask => "🔎",
            Self::Answers => "✅",
            Self::BorrowAi => "💻",
            Self::Departments => "🏢",
            Self::History => "📜",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::People => "People",
            Self::Invite => "Invite someone",
            Self::Notes => "Shared notes",
            Self::Helpers => "Shared helpers",
            Self::Ask => "Ask the group",
            Self::Answers => "What they may ask about",
            Self::BorrowAi => "Borrow an AI",
            Self::Departments => "Smaller circles",
            Self::History => "History",
        }
    }

    /// One sentence: what this page is for.
    pub const fn what(self) -> &'static str {
        match self {
            Self::People => "Everyone in your group, and the computers they use.",
            Self::Invite => {
                "Bring a new person into the group, or add another of your own computers."
            }
            Self::Notes => {
                "Tell your group something once. When anyone asks Sovra in a chat, it will know, and say it came from you."
            }
            Self::Helpers => {
                "Ready-made helpers, skills and reminders that people in your group made and shared with you."
            }
            Self::Ask => {
                "Ask a question and get answers from the saved details people in your group allow."
            }
            Self::Answers => {
                "Choose which saved details Sovra may use when your group asks this computer a question."
            }
            Self::BorrowAi => {
                "A computer that isn't set up with an AI can use the AI on another computer in your group."
            }
            Self::Departments => {
                "A smaller circle inside your group, like “Grandchildren”, or “Legal” at work. A note shared with a circle only reaches the people in it. Most families don't need one."
            }
            Self::History => {
                "A list of everything this computer has shared, so you can always look back."
            }
        }
    }

    /// Numbered steps: how to use this page.
    pub const fn how(self) -> &'static [&'static str] {
        match self {
            Self::People => &[
                "Each person can have more than one computer, like a laptop and a desktop.",
                "An admin is someone in charge: they can invite and remove people. Make a second admin so the group is never stuck if a computer is lost.",
                "An admin chooses what each person can do under their name: Member, Viewer (can read, can't add), Contributor (can add, can't read) or Admin.",
                "To leave the group, press Leave this group at the bottom.",
            ],
            Self::Invite => &[
                "Type their name, choose what they can do, and press Create invite link. The link is copied for you.",
                "Paste it into an email or a message and send it to them. (Right-click and choose Paste, or press Ctrl and V.) They can be anywhere: the link works over the internet for 7 days.",
                "They need Sovra on their computer. Once it is installed, they open Groups, choose Join a group, and paste the link.",
                "Have Sovra open on this computer when they join. If it's off, another admin's computer can let them in. Otherwise theirs keeps trying and joins as soon as one of you is back.",
                "Sitting next to them? Press They're sitting next to me instead, and read out the six numbers.",
            ],
            Self::Notes => &[
                "Type something useful, like “The dentist is Dr Patel, 01234 567890”.",
                "Choose who should see it: everyone, or just one person.",
                "Press Share. Now when anyone asks Sovra in a chat, it can answer with your note and say it came from you.",
                "Something wrong in a note? Press Correct under it and write the right words. Everyone then sees the corrected note.",
            ],
            Self::Helpers => &[
                "A helper is a ready-made assistant for one kind of job, like planning meals. Read what it says first.",
                "Press Use this helper, Use this skill or Add to my schedules to get your own copy.",
                "To share one of yours, open the Team or Schedules page and press Share with my group.",
            ],
            Self::Ask => &[
                "Type a question, like “Who is our plumber?”, and press Ask my group.",
                "The people who allow it get your question looked up in the saved details they ticked for your group, and short answers come back with their name on.",
                "Your computer answers others only if you turn on Answer questions from my group, and only with the details you tick.",
            ],
            Self::Answers => &[
                "Press Choose details next to Answer questions from my group.",
                "Tick what this group may ask about. Each detail is shown in the words the other person would read.",
                "Turn on Answer questions from my group. Sovra answers with the ticked details and nothing else.",
                "If you correct a detail later, tick its new words. Until then it is not answered with.",
            ],
            Self::BorrowAi => &[
                "On the computer that has an AI, turn on Lend this computer's AI.",
                "On the computer without one, turn on Borrow an AI when this computer has none.",
                "Then just chat as usual. Only the words of the chat are sent. Any AI costs come from the computer that lends it.",
            ],
            Self::Departments => &[
                "An admin types a name for the circle and taps the people who belong.",
                "Press Save circle.",
                "When sharing a note, choose Just and the circle's name to keep it inside that circle.",
            ],
            Self::History => &[
                "Every share and every answer this computer gave is listed here, newest first.",
                "If anything in this list were ever changed behind your back, you would see a warning.",
                "You don't need to do anything here. It's for peace of mind.",
            ],
        }
    }
}

/// One line of the "Getting started" list a new group shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstStep {
    pub title: &'static str,
    pub done: bool,
    /// The page that does it; `None` once done or when nothing needs opening.
    pub page: Option<GroupPage>,
}

/// Names only, rendered as plain text. Keep phone responses small even with
/// many memberships, and never include people, invitations or group content.
pub fn group_summary<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    use std::fmt::Write as _;
    let mut names = names.into_iter().peekable();
    if names.peek().is_none() {
        return "I can’t see any Sovra groups on this computer. Open Groups to start one or join with an invitation.".into();
    }
    let mut summary = String::from("Sovra groups on this computer");
    for name in names.by_ref().take(20) {
        let _ = write!(summary, "\n• {name}");
    }
    if names.next().is_some() {
        summary.push_str("\nOpen Groups to see the full list.");
    }
    summary
}

impl GroupsView {
    /// A live answer in chat, kept out of saved messages and model context.
    pub fn chat_summary(&self) -> String {
        if self.unavailable.is_some() {
            return "I couldn’t check this computer’s groups. Open Groups to try again.".into();
        }
        if !self.loaded && self.memberships.is_empty() {
            return "Checking this computer’s Sovra groups…".into();
        }
        let active = self
            .group
            .iter()
            .filter(|group| !self.memberships.iter().any(|m| m.group == group.group));
        group_summary(
            self.memberships
                .iter()
                .map(|m| m.name.as_str())
                .chain(active.map(|g| g.name.as_str())),
        )
    }

    /// The page shown first: an admin alone in a new group invites someone,
    /// everyone else lands on the shared notes.
    pub fn starting_page(&self) -> GroupPage {
        let alone = self.group.as_ref().is_some_and(|g| g.people.len() < 2);
        if alone && self.can_manage() {
            GroupPage::Invite
        } else {
            GroupPage::Notes
        }
    }

    /// What a group still has to do, in order. Empty outside a group, and empty
    /// once everything is done so the list goes away.
    pub fn first_steps(&self) -> Vec<FirstStep> {
        let Some(group) = &self.group else {
            return Vec::new();
        };
        let manage = self.can_manage();
        let invited = group.people.len() > 1;
        let shared =
            !self.knowledge.is_empty() || !self.artifacts.is_empty() || !self.templates.is_empty();
        let mut steps = vec![FirstStep {
            title: "Start or join a group",
            done: true,
            page: None,
        }];
        if manage {
            steps.push(step("Invite someone", invited, GroupPage::Invite));
        }
        if self.can_add() {
            steps.push(step("Share your first note", shared, GroupPage::Notes));
        }
        if manage && invited {
            steps.push(step(
                "Make a second admin",
                !group.needs_second_admin(),
                GroupPage::People,
            ));
        }
        if steps.iter().all(|step| step.done) {
            return Vec::new();
        }
        steps
    }
}

fn step(title: &'static str, done: bool, page: GroupPage) -> FirstStep {
    FirstStep {
        title,
        done,
        page: (!done).then_some(page),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_help_distinguishes_startup_empty_failure_and_a_long_list() {
        let mut view = GroupsView::default();
        assert!(view.chat_summary().contains("Checking"));
        view.loaded = true;
        assert!(view.chat_summary().contains("start one"));
        view.unavailable = Some(crate::group::GroupProblem::Other("private".into()));
        assert!(view.chat_summary().contains("try again"));
        let many = group_summary(["Garden"; 21]);
        assert_eq!(many.matches("Garden").count(), 20);
        assert!(many.contains("full list"));
    }

    #[test]
    fn every_page_says_what_it_is_and_how_to_use_it() {
        let mut ids = std::collections::BTreeSet::new();
        for page in GroupPage::ALL {
            assert!(ids.insert(page.id()), "duplicate id {}", page.id());
            assert_ne!(page.title(), "");
            assert!(page.what().ends_with('.'), "{page:?}");
            assert!(!page.how().is_empty(), "{page:?} has no steps");
            for line in page.how() {
                assert!(!line.contains("lane"), "jargon on {page:?}: {line}");
                assert!(!line.contains("federat"), "jargon on {page:?}: {line}");
            }
        }
    }

    #[test]
    fn outside_a_group_there_is_nothing_left_to_do_and_notes_come_first() {
        let view = GroupsView::default();
        assert_eq!(view.first_steps(), Vec::new());
        assert_eq!(view.starting_page(), GroupPage::Notes);
    }
}
