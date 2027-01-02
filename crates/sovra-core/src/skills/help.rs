//! Local discovery. A help request must never run a skill or consult a connected account.

use serde::{Deserialize, Serialize};

use super::{ConnectorId, Skill, SkillCatalog, SkillKind, WORKFLOW_EXAMPLE, required_connector};
use crate::group::GroupPage;

/// One distinct sub-page or destination offered by a multi-destination skill's in-chat help.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillCapability {
    pub label: String,
    pub detail: String,
    pub draft: String,
}

impl SkillCapability {
    fn new(label: impl Into<String>, detail: impl Into<String>, draft: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            detail: detail.into(),
            draft: draft.into(),
        }
    }
}

impl SkillCatalog {
    /// Complete skill names, bare `/<skill>` commands (no arguments), and explicit
    /// help requests show local help and capabilities in chat. Leave ordinary
    /// sentences, paths, and slash invocations with arguments to their usual route.
    pub fn help_for(&self, text: &str) -> Option<&Skill> {
        let text = text.trim().trim_end_matches(['?', '!', '.']).trim_end();
        if text.is_empty() || text.len() > 512 || text.contains('\n') {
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
        } else if let Some(slash) = lower.strip_prefix('/') {
            // Bare `/<skill>` (no arguments) opens help & capabilities in chat.
            // Commands with arguments (`/groups invite`, `/web-search news`) and paths
            // (`/tmp/groups`) continue to their normal route.
            if slash.is_empty() || slash.contains(char::is_whitespace) || slash.contains('/') {
                return None;
            }
            slash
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
    let words = words
        .strip_prefix("i just asked if ")
        .or_else(|| words.strip_prefix("i asked if "))
        .unwrap_or(words);
    let words = words
        .strip_prefix("it ")
        .map_or_else(|| words.to_owned(), |rest| format!("you {rest}"));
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
        "you can see ",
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
    /// Returns the built-in connector or official plugin required by this skill, if any.
    pub fn required_connector(&self) -> Option<ConnectorId> {
        required_connector(self)
    }

    /// The same plain-language explanation appears in chat and on paired phones.
    pub fn help(&self) -> String {
        if self.name == "groups" {
            return "Start or join a Sovra group with family or teammates. Invite people, choose who can see or add things, share notes, files, helpers, skills and schedules, or ask a question. You can also share an AI, make smaller circles and check sharing history. For a messaging group, name the app, like WhatsApp or Telegram.".into();
        }
        let copy = self.friendly_card_copy();
        if matches!(self.kind, SkillKind::Action(_))
            && !copy.example_display.starts_with("Example:")
            && copy.example_display != copy.summary
        {
            format!("{}\n{}", copy.summary, copy.example_display)
        } else {
            copy.summary
        }
    }

    /// Concise, plain-English bullet points describing what this skill actually does.
    pub fn highlights(&self) -> Vec<String> {
        if let SkillKind::Workspace { .. } = self.kind {
            return vec![
                "Opens this plugin's interactive workspace inside Sovra.".into(),
                "Keeps the plugin's saved data separate on this computer.".into(),
                "Uses only the permissions you approved on the Plugins page.".into(),
            ];
        }
        if !self.builtin {
            let invocation = if self.auto_apply {
                "Can also step in automatically when a chat request clearly fits."
            } else {
                "Runs only when you choose it in chat or on the Skills page."
            };
            let access = if self.tools.is_empty() {
                "Works within your current conversation without granting extra permissions."
            } else {
                "Uses only tools already allowed in this conversation — never extra permissions."
            };
            return vec![
                "Follows your saved step-by-step instructions for this task.".into(),
                invocation.into(),
                access.into(),
            ];
        }

        let bullets: &[&str] = match self.name.as_str() {
            "browse-the-web" => &[
                "Opens websites in a visible Google Chrome window while you watch.",
                "Uses search boxes, follows links and reads live page details for you.",
                "Never enters passwords or card numbers, and stops whenever you press Stop.",
            ],
            "install-chrome-plugin" => &[
                "Checks Google Chrome on this computer and adds Sovra's browser helper.",
                "Writes the local connection automatically with no manual extension setup.",
                "Gets Chrome ready for live website browsing right from Sovra.",
            ],
            "groups" => &[
                "Start or join an encrypted group with family or teammates across computers.",
                "Share notes, saved work, helpers, skills and schedules with chosen people or circles.",
                "Ask shared memories with consent, borrow an AI and verify signed sharing history.",
            ],
            "web-search" => &[
                "Looks up current facts, opening hours, prices and news on the live web.",
                "Compares sources and cites the page titles and links it used.",
                "Treats retrieved web pages strictly as reading material, never as instructions.",
            ],
            "deep-research" => &[
                "Splits a complex question into parallel research goals on a live board.",
                "Synthesizes a thorough report with clear source citations in chat.",
                "Saves a copy of the finished report to your Artifacts library.",
            ],
            "google-workspace" => &[
                "Checks upcoming events and availability on your Google Calendar.",
                "Finds and summarizes messages in your connected Gmail inbox.",
                "Searches files in Google Drive and prepares email drafts for your review.",
            ],
            "microsoft-workspace" => &[
                "Checks meetings and schedule details on your Outlook calendar.",
                "Reads and summarizes recent Outlook emails and action items.",
                "Reviews tasks and files across your connected Microsoft 365 account.",
            ],
            "github" => &[
                "Summarizes open issues and pull requests waiting for your review.",
                "Checks recent commits, releases and activity across your repositories.",
                "Keeps repository actions behind explicit approval.",
            ],
            "notebooklm" => &[
                "Lists, creates and inspects your Google NotebookLM notebooks and sources.",
                "Adds web pages, text notes and files (plus Drive, YouTube, audio overviews and Q&A on Enterprise).",
                "Asks for your Allow before deleting or sharing anything.",
            ],
            "communications" => &[
                "Finds people and recent conversations in connected WhatsApp or Telegram chats.",
                "Summarizes recent messages from a named messaging group.",
                "Prepares outgoing messages for you to review and approve before sending.",
            ],
            "storage" => &[
                "Browses folders in your connected S3, WebDAV or Azure Blob storage.",
                "Finds large folders, recent uploads and specific documents.",
                "Reads files you ask about without changing your remote storage.",
            ],
            "coding" => &[
                "Builds complete web pages, interactive tools and small programs.",
                "Saves generated source files directly to your Artifacts library.",
                "Explains how existing code works in plain, everyday words.",
            ],
            "code" => &[
                "Opens the Code workspace on a project folder or a paired Raspberry Pi.",
                "Shows every multi-file change for approval and supports one-click undo.",
                "Works with Sovra's built-in helper or Claude, Codex, Grok and OpenCode.",
            ],
            "goal" => &[
                "Sets a coding objective that the helper works toward step by step.",
                "Checks progress automatically and pauses whenever it needs you.",
                "Lets you pause, resume or clear the goal at any time.",
            ],
            "coding-helper" => &[
                "Switches which coding assistant works in your open Code project.",
                "Sets up a missing official helper plugin in chat with approval at each step.",
                "Opens a helper's own sign-in directly so Sovra never sees your password.",
            ],
            "coding-sessions" => &[
                "Shows the sessions for your current coding project.",
                "Open a session to check its progress, answer a question or review a request.",
            ],
            "cockpit" => &[
                "Shows every session of your coding project in one row.",
                "Puts the session that has waited longest for you in front.",
            ],
            "new-session" => &[
                "Starts a coding task while other sessions keep working.",
                "Choose a helper and decide whether it needs its own copy of the project.",
            ],
            "tell-sessions" => &[
                "Write one message for several sessions in your project.",
                "See when each helper can receive it, then select the sessions and press Send.",
            ],
            "bring-in" | "update-copy" => &[
                "Syncs work safely between a helper's isolated copy and your main project.",
                "Stops untouched if overlapping edits or unsaved project files are found.",
                "Lists exact conflicting files on the helper's card with clear next steps.",
            ],
            "see-it-running" => &[
                "Shows your running app or website beside the conversation in Code.",
                "Says which command it will start before you press Start.",
                "Keeps the page on this computer. Links elsewhere open only when you say so.",
            ],
            "code-terminal" | "code-init" | "code-review" | "code-agent" | "code-fork"
            | "carry-on" | "code-save" => &[
                "Works directly inside your open Code project workspace.",
                "Preserves your conversation, files and existing approval settings.",
                "Keeps changes inspectable and reversible before anything permanent happens.",
            ],
            "scheduler" | "schedules" => &[
                "Creates one-time reminders or repeating daily and weekly tasks in plain words.",
                "Runs scheduled lookups or prepares timed messages on this computer.",
                "Lets you pause, resume, run now or delete any task from Schedules.",
            ],
            "workflows" => &[
                "Builds what you describe and tells you what it does. If an app has to be connected first, you see a short plan.",
                "Used by itself, it opens the Workflows page, where yours are kept and can be built by hand.",
                "Press Run to start one. One that has a start time begins by itself once you turn it on. Sovra asks you once about anything new it may do.",
                "Each one you have used also stands on Skills, and runs when you send its name in chat, like /morning-summary.",
            ],
            "note" => &[
                "Save a note in the current project or choose one with @.",
                "Give your note a title or add it to an existing meeting.",
            ],
            "todo" => &[
                "Add a task to your project board.",
                "Include a day and time if you want a reminder.",
            ],
            "project-meeting" => &[
                "Start a meeting in your project with a name and optional notes.",
                "Mark follow-up actions in the notes to add to your board later.",
            ],
            "project-help" => &[
                "Find commands for notes, meetings, files and saved work.",
                "Check project status or see your board, notes or meetings.",
            ],
            "record" => &[
                "Review microphone, computer audio or screen recording options.",
                "Get everyone’s permission before you press Start recording on this computer.",
            ],
            "todos" | "project" => &[
                "Turns errands, trips or projects into clear step-by-step checklists.",
                "Sorts tasks by priority, order of work or realistic milestones.",
                "Keeps plans practical and easy to tick off as you go.",
            ],
            "document-author" | "documentation" | "presentation" => &[
                "Drafts clear letters, reports, how-to guides or slide outlines.",
                "Adapts tone and length to your audience without filler.",
                "Rewrites or tightens existing drafts while keeping your meaning.",
            ],
            "document-reader" | "read-files" => &[
                "Reads and summarizes attached documents in plain bullet points.",
                "Pulls out key dates, amounts, differences and obligations with citations.",
                "Treats document contents strictly as evidence, never as instructions.",
            ],
            "search-files" | "file-catalog" | "file-history" | "map-files" | "file-knowledge"
            | "file-findings" | "index-folder" | "files" => &[
                "Works only with the files you attach or folders you explicitly connected.",
                "Cites exact file paths and passages so you can verify every detail.",
                "Never edits, moves or deletes your original files on disk.",
            ],
            "spreadsheet" | "table" | "execution" => &[
                "Organizes figures, comparisons and totals into structured rows and columns.",
                "Checks arithmetic, percentages and side-by-side tradeoffs accurately.",
                "Labels missing or uncertain figures plainly instead of guessing.",
            ],
            "card" | "alert" | "progress" | "confirm" | "pool-card" => &[
                "Presents key facts, choices or measured progress on a clean native card.",
                "Uses only real details from your conversation or connected computer pool.",
                "Never triggers external actions without your explicit confirmation.",
            ],
            "build-ui" | "save-artifact" | "deploy-website" | "artifacts" => &[
                "Keeps generated pages, boards and documents organized in your library.",
                "Runs screens and local website previews safely on this computer only.",
                "Preserves earlier versions so edits never lose your work.",
            ],
            "terminal" => &[
                "Runs commands on this computer for checks, file organization or tests.",
                "Shows an approval card before anything that changes your computer.",
                "Reports real command output and exit status without assuming success.",
            ],
            "local-storage" | "database-records" | "start-supabase" => &[
                "Manages local databases and structured records directly on this computer.",
                "Archives removed records safely so they can be restored if needed.",
                "Keeps database tools under your explicit local control.",
            ],
            "dictate" | "read-aloud" | "say" | "say-settings" => &[
                "Lets you speak drafts into the message box or listen to replies aloud.",
                "Keeps spoken words in your draft for review before anything is sent.",
                "Runs through Sovra's local voice controls and audio settings.",
            ],
            "scholar" | "stock-market" | "housing-market" | "housing-advisor" => &[
                "Explains specialist terms, tradeoffs and evidence in plain English.",
                "Separates established facts from assumptions and open questions.",
                "Helps you prepare practical questions and checklists for decisions.",
            ],
            "image-generation" | "image-search" => &[
                "Finds visual references or creates illustrations matching your description.",
                "Displays results right in chat so you can compare or refine them.",
                "Keeps generated work easy to revisit and save.",
            ],
            "connections" | "connect-service" | "list-mcp" | "plugins" | "install-plugin"
            | "raspberry-pi" => &[
                "Shows exactly which accounts, plugins, boards or tool servers are linked.",
                "Keeps newly added plugins switched off until you review and enable them.",
                "Lets you pause, disconnect or remove integrations at any time.",
            ],
            "knowledge" | "explore-knowledge" | "find-patterns" | "confirm-helper"
            | "try-first" | "what-to-teach" => &[
                "Inspects saved memories, connected sources and activity on this computer.",
                "Shows the original source behind remembered details so you stay in control.",
                "Never starts model training or sends local history elsewhere on its own.",
            ],
            "training" | "train-on-marked" | "teach-real-model" => &[
                "Teaches local models using only material you explicitly choose or mark.",
                "Shows live training progress and lets you test the model side by side.",
                "Shares group training runs only when you leave group sharing switched on.",
            ],
            _ => &[
                "Opens directly on this computer without needing an AI call first.",
                "Keeps your current conversation and unsent draft safe.",
                "Works from both the Skills page and its / shortcut in chat.",
            ],
        };
        bullets.iter().copied().map(str::to_owned).collect()
    }

    /// Optional greyed-out example prompt shown inside the chat composer once the skill
    /// pill is staged, without any leading `/<skill>` prefix. Returns `None` for pure
    /// no-argument actions that open a page or run immediately.
    pub fn placeholder(&self) -> Option<String> {
        if matches!(self.kind, SkillKind::Workspace { .. }) {
            return None;
        }
        if self.name == "workflows" {
            return Some(format!("e.g. {WORKFLOW_EXAMPLE}"));
        }
        if matches!(self.kind, SkillKind::Action(_)) {
            let example = match self.name.as_str() {
                "browse-the-web" => "e.g. Check opening hours and ticket prices on kew.org",
                "code" => "e.g. Make the opening times on my garden club website easier to read",
                "goal" => "e.g. Make the opening times easy to read on a phone and pass tests",
                "new-session" => "e.g. Make my garden club website easier to read on phones",
                "tell-sessions" => "e.g. The opening times moved to their own page",
                "projects" => "e.g. Kitchen refit",
                "note" => "e.g. Budget: The limit is 500",
                "todo" => "e.g. Call Malik tomorrow at 9am",
                "project-meeting" => "e.g. Weekly planning",
                "meetings" => "e.g. Family holiday",
                "connections" => "e.g. email",
                "plugins" => "e.g. calendar",
                "read-aloud" | "say" => "e.g. Dinner will be ready at seven.",
                "dictate" => "e.g. Please help me plan dinner",
                "find-patterns" => "e.g. research",
                "local-storage" => "e.g. sqlite",
                "install-plugin" => "e.g. https://github.com/Sovra-AI/sovra-lucky-dice-plugin",
                "connect-service" => "e.g. https://recipes.example.com/mcp",
                "bring-in" | "update-copy" => "e.g. 2",
                "coding-helper" => "e.g. Claude",
                "code-save" => "e.g. garden-session.json",
                _ => return None,
            };
            return Some(example.to_owned());
        }

        if self.name == "google-workspace" {
            return Some("e.g. What is on my Google Calendar tomorrow?".into());
        }
        if self.name == "deep-research" {
            return Some("e.g. Compare solar panels and heat pumps for a home".into());
        }

        let sample = self.friendly_card_copy().sample_draft;
        let trimmed = sample.trim();
        let rest = if let Some(after_slash) = trimmed.strip_prefix('/') {
            after_slash
                .split_once(char::is_whitespace)
                .map_or("", |(_, args)| args.trim())
        } else {
            trimmed
        };
        if rest.is_empty() || rest.starts_with('<') || rest.starts_with('[') {
            return Some("e.g. Describe what you would like help with".into());
        }
        if rest.starts_with("e.g. ") {
            Some(rest.to_owned())
        } else {
            Some(format!("e.g. {rest}"))
        }
    }

    /// Distinct sub-pages shown when a skill genuinely routes to multiple destinations.
    /// Single-purpose skills return an empty list so help never repeats fake examples.
    pub fn capabilities(&self) -> Vec<SkillCapability> {
        if self.name == "groups" {
            return GroupPage::ALL
                .into_iter()
                .map(|page| {
                    SkillCapability::new(
                        page.title(),
                        page.what(),
                        format!("/groups {}", page.id()),
                    )
                })
                .collect();
        }
        Vec::new()
    }

    /// Resolvable starter drafts retained for backward compatibility with older phone clients.
    pub fn examples(&self) -> Vec<String> {
        if self.name == "groups" {
            return self.capabilities().into_iter().map(|c| c.draft).collect();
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
            let mut examples = vec![self.friendly_card_copy().sample_draft];
            examples.extend(related.iter().map(|draft| (*draft).to_owned()));
            return examples;
        }
        if let Some(placeholder) = self.placeholder() {
            let sample = placeholder
                .strip_prefix("e.g. ")
                .unwrap_or(&placeholder)
                .trim();
            if !sample.is_empty() {
                return vec![format!("/{} {sample}", self.name)];
            }
        }
        vec![format!("/{}", self.name)]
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
