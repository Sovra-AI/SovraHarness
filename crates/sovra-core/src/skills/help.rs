//! Local discovery. A help request must never run a skill or consult a connected account.

use super::{Skill, SkillCatalog, SkillKind};
use crate::group::GroupPage;

impl SkillCatalog {
    /// Only complete skill names and explicit help requests count. Leave ordinary
    /// sentences, paths and slash invocations with arguments to their usual route.
    pub fn help_for(&self, text: &str) -> Option<&Skill> {
        let text = text.trim().trim_end_matches(['?', '!', '.']).trim_end();
        if text.len() > 512 || text.contains('\n') {
            return None;
        }
        let lower = text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();
        let name = if let Some(name) = lower
            .strip_prefix("/help ")
            .or_else(|| lower.strip_prefix("help with "))
            .or_else(|| lower.strip_prefix("help "))
            .or_else(|| lower.strip_suffix(" help"))
        {
            name.trim().trim_start_matches('/')
        } else if lower.starts_with('/') {
            return None;
        } else {
            &lower
        };
        if group_discovery(name) {
            return self.find("groups");
        }
        self.find(name).or_else(|| {
            self.skills()
                .iter()
                .find(|s| s.title.eq_ignore_ascii_case(name))
        })
    }
}

pub(super) fn group_discovery(text: &str) -> bool {
    let words = text.strip_prefix("please ").unwrap_or(text);
    let words = words.replace("sovra ", "");
    let words = words.as_str();
    if matches!(
        words,
        "group"
            | "groups"
            | "groujp"
            | "groujps"
            | "grop"
            | "grops"
            | "gruop"
            | "gruops"
            | "my groups"
            | "my group"
            | "what can i do with groups"
            | "what can groups do"
            | "how do groups work"
            | "how do i use groups"
            | "how do i create a group"
            | "how do i join a group"
            | "what groups am i in"
            | "which groups am i in"
            | "what groups do i have"
            | "what are my groups"
            | "which groups can you see"
            | "what groups can you see"
    ) {
        return true;
    }

    let Some(subject) = [
        "can you see ",
        "do you see ",
        "can you find ",
        "can you access ",
        "can you show me ",
        "show me ",
        "show ",
        "list ",
        "find ",
        "where is ",
        "where are ",
    ]
    .iter()
    .find_map(|prefix| words.strip_prefix(prefix)) else {
        return false;
    };
    // A channel name can also follow a group name ("…I made on WhatsApp").
    if [
        "whatsapp",
        "whats app",
        "telegram",
        "signal",
        "facebook",
        "messenger",
        "slack",
        "discord",
        "teams",
        "email",
        "messages",
        "group chat",
        "imessage",
        "wechat",
    ]
    .iter()
    .any(|channel| subject.contains(channel))
    {
        return false;
    }
    let subject = ["all ", "a ", "the ", "my ", "our ", "any ", "new "]
        .into_iter()
        .fold(subject, |s, prefix| s.strip_prefix(prefix).unwrap_or(s));
    if matches!(
        subject,
        "group" | "groups" | "groups here" | "groups on this computer"
    ) {
        return true;
    }
    let Some(rest) = subject
        .strip_prefix("group ")
        .or_else(|| subject.strip_prefix("groups "))
    else {
        return false;
    };
    let rest = rest.strip_prefix("that ").unwrap_or(rest);
    let rest = rest.replace("i just ", "i ");
    [
        "i created",
        "i creat",
        "i made",
        "i joined",
        "i started",
        "called",
        "named",
    ]
    .iter()
    .any(|phrase| {
        rest == *phrase
            || rest
                .strip_prefix(phrase)
                .is_some_and(|tail| tail.starts_with(' '))
    })
}

impl Skill {
    /// The same plain-language explanation appears in chat and on paired phones.
    pub fn help(&self) -> String {
        if self.name == "groups" {
            return "Start or join a Sovra group with family or teammates. Invite people, choose who can see or add things, share notes, files, helpers, skills and schedules, or ask a question. You can also share an AI, make smaller circles and check sharing history. For a messaging group, name the app, like WhatsApp or Telegram.".into();
        }
        let copy = self.friendly_card_copy();
        if matches!(self.kind, SkillKind::Action(_))
            && !copy.example_display.starts_with("Example:")
        {
            format!("{}\n{}", copy.summary, copy.example_display)
        } else {
            copy.summary
        }
    }

    /// Full, editable drafts. A single-purpose button gets related next steps
    /// instead of invented arguments that the action would ignore.
    pub fn examples(&self) -> Vec<String> {
        if self.name == "groups" {
            return GroupPage::ALL
                .into_iter()
                .map(|page| format!("/groups {}", page.id()))
                .collect();
        }
        if let SkillKind::Workspace { .. } = self.kind {
            return vec![
                format!("/{}", self.name),
                format!("/plugins {}", self.title),
            ];
        }
        let mut first = self.friendly_card_copy().sample_draft.trim().to_owned();
        if !first.starts_with('/') {
            first = format!("/{} {first}", self.name);
        }
        if self.kind == SkillKind::Procedure {
            if !self.builtin && !self.metadata.contains_key(super::EXAMPLE_METADATA_KEY) {
                first = format!("/{} Walk me through a simple example.", self.name);
            }
            let second = match self.name.as_str() {
                "web-search" => "Find the opening hours for the Louvre in Paris.",
                "communications" => "Find my most recent WhatsApp chat with Sam.",
                "coding" => "Build a weekly meal planner with a shopping list.",
                "deep-research" => "Compare train and air travel for a trip from London to Paris.",
                "scheduler" => "Remind me to water the plants every Saturday at 9 am.",
                "todos" => "Make a packing list for a weekend away.",
                "document-author" => "Draft a short invitation to our neighbourhood picnic.",
                "document-reader" | "read-files" => {
                    "Pull out the deadlines and amounts from this document."
                }
                "presentation" => "Outline a five-minute talk about growing herbs.",
                "spreadsheet" => "Make a table of shared holiday expenses.",
                "table" => "Compare taking the bus, cycling and walking to work.",
                "card" => "Put our next meeting's time, place and agenda on one card.",
                "alert" => "Highlight the next bill due from this list.",
                "progress" => "Show my packing progress. I packed three of five bags.",
                "confirm" => "Ask me to choose between Saturday and Sunday.",
                "pool-card" => "Show the progress of my current training job.",
                "scholar" => "Explain the study's conclusions and limitations in plain words.",
                "execution" => "Split a dinner bill of 84 between four people.",
                "project" => "Plan a house move over three weekends.",
                "documentation" => "Write instructions for watering my plants while I am away.",
                "image-generation" => "Draw a cheerful birthday card with sunflowers.",
                "image-search" => "Find pictures of drought-resistant garden plants.",
                "google-workspace" => "What is on my Google Calendar tomorrow?",
                "microsoft-workspace" => "Find my next meeting in Outlook.",
                "storage" => "List the largest photo folders in my online storage.",
                "github" => "Summarize open issues assigned to me.",
                "stock-market" => "Explain the difference between a share and a fund.",
                "housing-market" => "Compare flats and houses for a first-time buyer.",
                "housing-advisor" => "Explain what costs to budget for when moving.",
                "terminal" => "Show me which folder I am in.",
                "build-ui" => "Make a weekly chore checklist for my family.",
                "save-artifact" => "Save the last reply as a document.",
                "database-records" => "Show my most recently added records.",
                "search-files" | "file-catalog" => "Find PDF receipts from last month.",
                "file-history" => "What changed in my lease since the last copy?",
                "map-files" | "file-knowledge" | "file-findings" => {
                    "Find connections between my invoices and suppliers."
                }
                "deploy-website" => "Run my portfolio site locally for review.",
                _ => "Ask me what you need to get started.",
            };
            let second = format!("/{} {second}", self.name);
            if first == second || !first.contains(char::is_whitespace) {
                first = format!("/{} Walk me through a simple example.", self.name);
            }
            return vec![first, second];
        }
        let related: &[&str] = match self.name.as_str() {
            "note" => &[
                "/note Delivery is included",
                "/note to meeting Weekly: Call Malik on Friday",
            ],
            "todo" => &[
                "/todo Review the quote",
                "/todo Check delivery tomorrow at 2pm",
            ],
            "project-meeting" => &[
                "/project-meeting Planning",
                "/project-meeting Review: Action: Check the quote",
            ],
            "project-help" => &[
                "/project-help status",
                "/project-help board",
                "/project-help notes",
                "/project-help meetings",
            ],
            "record" => &["/record computer audio", "/record screen"],
            _ => &[],
        };
        if !related.is_empty() {
            let mut examples = vec![first];
            examples.extend(related.iter().map(|draft| (*draft).to_owned()));
            return examples;
        }
        let next = match self.name.as_str() {
            "meetings" => "/meetings Family holiday",
            "projects" => "/projects Family holiday",
            "code" => "/code Add a contact page to my website.",
            "goal" => "/goal Fix the failing tests and check the result.",
            "coding-helper" => "/coding-helper Sovra",
            "new-session" => "/new-session Check the website on small screens.",
            "tell-sessions" => "/tell-sessions Please keep the existing colours.",
            "update-copy" => "/update-copy 1",
            "bring-in" => "/bring-in 1",
            "code-init" | "code-review" | "code-agent" | "coding-sessions" | "code-terminal"
            | "code-fork" | "carry-on" | "code-save" | "raspberry-pi" => "/code",
            "training" => "/train-on-marked",
            "train-on-marked" | "teach-real-model" => "/training",
            "files" | "index-folder" => "/read-files Summarize this document.",
            "knowledge" | "explore-knowledge" | "confirm-helper" | "try-first"
            | "what-to-teach" => "/find-patterns recipes",
            "find-patterns" => "/find-patterns shopping",
            "dictate" => "/dictate Dear Sam,",
            "read-aloud" => "/read-aloud Welcome home!",
            "connections" => "/connections photos",
            "list-mcp" => "/list-mcp",
            "connect-service" => "/connections",
            "plugins" => "/plugins calendar",
            "install-plugin" => "/plugins",
            "local-storage" => "/local-storage mysql",
            "start-supabase" => "/local-storage",
            "browse-the-web" => "/browse-the-web Look up visitor information on nasa.gov.",
            "schedules" => "/scheduler Remind me to call Sam tomorrow morning.",
            "team" => "/new",
            "new" => "/team",
            "models" => "/agents",
            "agents" | "settings" => "/models",
            "notifications" => "/update",
            "install-chrome-plugin" => "/plugins Chrome",
            "group-roles" => "/groups invite",
            "own-relay" => "/groups history",
            "decisions" => "/packs",
            "outside-parties" | "plans" | "record-language" | "pieces-of-work" | "packs" => {
                "/decisions"
            }
            "artifacts" => "/save-artifact Save the last reply as a document.",
            "share-memory" | "share-helper" | "share-artifact" => "/groups notes",
            "help" => "/groups",
            _ if matches!(self.kind, SkillKind::Action(super::SkillAction::Groups(_))) => {
                "/groups people"
            }
            _ => "/settings",
        };
        vec![first, next.into()]
    }
}

#[cfg(test)]
mod project_shortcuts {
    use super::*;
    use crate::projects::{
        NoteRequest, ProjectAction, ProjectBook, ProjectRequest, project_action,
    };

    #[test]
    fn each_example_resolves_to_a_local_project_request_or_recording_review() {
        let catalog = SkillCatalog::default();
        let project = ProjectBook::default()
            .create("one", "Test", crate::Timestamp(1))
            .unwrap();
        for name in ["note", "todo", "project-meeting", "project-help", "record"] {
            let skill = catalog.find(name).unwrap();
            assert_eq!(catalog.help_for(&format!("/help {name}")), Some(skill));
            let examples = skill.examples();
            assert!(examples.len() >= 3);
            for example in examples {
                let invocation = catalog.resolve(&example).unwrap().unwrap();
                let SkillKind::Action(action) = invocation.skill.kind else {
                    panic!("{example} is missing its action");
                };
                let command = action.project_command(invocation.arguments).unwrap();
                match name {
                    "record" => assert!(matches!(
                        project_action(&command),
                        Some(ProjectAction::Record(_))
                    )),
                    "note" => assert!(matches!(
                        project.request(&command),
                        Some(ProjectRequest::Note(
                            NoteRequest::New { .. } | NoteRequest::AddToMeeting { .. }
                        ))
                    )),
                    "project-meeting" => assert!(matches!(
                        project.request(&command),
                        Some(ProjectRequest::Note(NoteRequest::CreateMeeting { .. }))
                    )),
                    "todo" => assert!(matches!(
                        project.request(&command),
                        Some(ProjectRequest::Todo(_))
                    )),
                    _ => assert!(project.request(&command).is_some(), "{command}"),
                }
            }
        }
    }

    #[test]
    fn malformed_shortcuts_cannot_fall_through_to_chat() {
        use crate::skills::SkillAction;
        for (action, args) in [
            (SkillAction::ProjectTask, "one\ntwo"),
            (SkillAction::ProjectGuide, "archive"),
            (SkillAction::ProjectRecord, "secretly"),
            (SkillAction::ProjectRecord, "screen\nrecord microphone"),
        ] {
            assert!(action.project_command(args).is_err());
        }
    }
}
