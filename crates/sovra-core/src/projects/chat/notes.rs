//! Explicit note and meeting commands. Keep the original body intact, including
//! line breaks, casing, and any text that looks like a different chat command.
use crate::projects::{Project, ProjectMeeting, ProjectSource, SourceKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoteRequest {
    List,
    Read(String),
    New { title: String, text: String },
    Append { title: String, text: String },
    CreateMeeting { title: String, text: String },
    ReadMeeting(String),
    AddToMeeting { title: String, text: String },
    Link { note: String, meeting: String },
    Actions(String),
    Hint(&'static str),
}

const MEETING_NOTE: &str = "Name the meeting and include the note. Try “Add note to meeting Weekly: The quote is approved”.";
const APPEND: &str = "Try “Append to note Budget: Delivery is included”.";
const LINK: &str =
    "Try “Link note Budget to meeting Weekly” to copy the current note into the meeting.";

/// Match complete command words without changing Unicode text or its byte offsets.
pub(super) fn after<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    let rest = &text[prefix.len()..];
    (head.eq_ignore_ascii_case(prefix)
        && (rest.is_empty() || rest.starts_with(':') || rest.starts_with(char::is_whitespace)))
    .then(|| rest.trim_start())
}

pub(super) fn after_any<'a>(text: &'a str, commands: &[&str]) -> Option<&'a str> {
    commands.iter().find_map(|s| after(text, s))
}

fn named_body(rest: &str) -> Option<(&str, &str)> {
    let (title, body) = rest.split_once([':', '\n'])?;
    let title = title.trim();
    let body = body.trim();
    (!title.is_empty() && !body.is_empty()).then_some((title, body))
}

fn name(text: &str) -> String {
    text.trim_start_matches(':').trim().to_owned()
}

pub fn note_request(text: &str) -> Option<NoteRequest> {
    use NoteRequest as Request;
    let raw = text.trim();
    let raw = after(raw, "please").unwrap_or(raw);
    if [
        "show notes",
        "show project notes",
        "list project notes",
        "list notes",
        "show my notes",
        "what notes are there",
    ]
    .iter()
    .any(|s| {
        raw.trim_end_matches(['?', '!', '.'])
            .eq_ignore_ascii_case(s)
    }) {
        return Some(Request::List);
    }
    if let Some(title) = after_any(raw, &["read note", "show note", "open note"]) {
        return Some(if title.is_empty() {
            Request::List
        } else {
            Request::Read(name(title))
        });
    }
    if let Some(title) = after_any(
        raw,
        &[
            "show meeting notes for",
            "show notes for meeting",
            "show meeting",
            "read meeting",
        ],
    ) {
        return (!title.eq_ignore_ascii_case("notes") && !title.is_empty())
            .then(|| Request::ReadMeeting(name(title)));
    }
    if let Some(title) = after_any(
        raw,
        &[
            "add actions from meeting",
            "add tasks from meeting",
            "create cards from meeting",
        ],
    ) {
        return Some(Request::Actions(name(title)));
    }
    if let Some(rest) = after_any(raw, &["link note", "attach note", "copy note"]) {
        let Some(at) = rest.to_ascii_lowercase().rfind(" to meeting ") else {
            return Some(Request::Hint(LINK));
        };
        let note = rest[..at].trim();
        let meeting = rest[at + " to meeting ".len()..].trim();
        return Some(if note.is_empty() || meeting.is_empty() {
            Request::Hint(LINK)
        } else {
            Request::Link {
                note: note.into(),
                meeting: meeting.into(),
            }
        });
    }
    if let Some(rest) = after_any(raw, &["append to note", "add to note"]) {
        return Some(match named_body(rest) {
            Some((title, text)) => Request::Append {
                title: title.into(),
                text: text.into(),
            },
            None => Request::Hint(APPEND),
        });
    }
    if let Some(rest) = after_any(
        raw,
        &[
            "append to meeting",
            "add to meeting",
            "add meeting note",
            "add meeting notes",
        ],
    ) {
        return Some(meeting_note(rest));
    }
    let rest = after_any(
        raw,
        &["add", "create", "make", "write", "save", "take", "start"],
    );
    let noun = rest.map_or(raw, |s| after(s, "a").unwrap_or(s));
    let new = after(noun, "new");
    let noun = new.unwrap_or(noun);
    if rest.is_none()
        && new.is_none()
        && !raw
            .get(..5)
            .is_some_and(|s| s.eq_ignore_ascii_case("note:"))
    {
        return None;
    }
    if let Some(rest) = after(noun, "meeting") {
        let rest = rest.strip_prefix(':').unwrap_or(rest).trim_start();
        let (title, text) = rest.split_once([':', '\n']).unwrap_or((rest, ""));
        return Some(Request::CreateMeeting {
            title: title.trim().into(),
            text: text.trim().into(),
        });
    }
    let rest = after_any(noun, &["project note", "note", "project notes", "notes"])?;
    if let Some(meeting) = after_any(
        rest,
        &[
            "to meeting",
            "for meeting",
            "to the meeting",
            "for the meeting",
            "in meeting",
        ],
    ) {
        return Some(meeting_note(meeting));
    }
    // A colon at the start introduces plain text. A colon after a name
    // introduces a titled note. Keep later colons, including times.
    let (title, text) = if let Some(body) = rest.strip_prefix(':') {
        ("", body.trim())
    } else if let Some((title, body)) = rest.split_once(':')
        && !title.contains('\n')
        && !title.ends_with(|c: char| c.is_ascii_digit())
    {
        (title.trim(), body.trim())
    } else {
        ("", rest)
    };
    Some(Request::New {
        title: title.into(),
        text: text.into(),
    })
}

fn meeting_note(rest: &str) -> NoteRequest {
    match named_body(rest) {
        Some((title, text)) => NoteRequest::AddToMeeting {
            title: title.into(),
            text: text.into(),
        },
        None => NoteRequest::Hint(MEETING_NOTE),
    }
}

impl Project {
    /// Match titles exactly. Refuse collisions even if only one copy is on.
    pub fn chat_note(&self, title: &str) -> Result<&ProjectSource, &'static str> {
        let name = title.to_lowercase();
        let mut matches = self.sources.iter().filter(|source| {
            source.kind == SourceKind::Note && source.label().to_lowercase() == name
        });
        let source = matches.next().ok_or(
            "I couldn’t find that note in this project. Try “Show notes” and use the full title.",
        )?;
        if matches.next().is_some() {
            return Err("More than one note has that name. Open the one you want in Projects.");
        }
        if !source.on {
            return Err("That note is switched off. Turn it on in Projects before using it here.");
        }
        Ok(source)
    }

    pub fn chat_meeting(&self, title: &str) -> Result<Option<&ProjectMeeting>, &'static str> {
        if title.trim().is_empty() {
            return Err("Give the meeting a title. Try “New meeting Weekly” or “Show meetings”.");
        }
        let name = title.to_lowercase();
        let mut found = self
            .meetings
            .iter()
            .filter(|m| m.title.to_lowercase() == name);
        let first = found.next();
        if found.next().is_some() {
            return Err(
                "More than one meeting has that name. Open Meetings and give each one a different title.",
            );
        }
        Ok(first)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Timestamp;
    use crate::projects::{MeetingDraft, ProjectBook, ProjectRequest, note_title};

    #[test]
    fn pasted_notes_use_words_instead_of_markdown_and_chat_ids() {
        let text =
            "## 1. msg-user-3\n\nFind the PDFs in ADGM\n\n## 2. msg-user-5\nAction: Call Malik";
        assert_eq!(note_title(text), "Find the PDFs in ADGM");
        assert_eq!(note_title("# Budget\nMonday"), "Budget");
        let legacy = ProjectSource {
            path: "## 1. msg-user-3 find the pdfs.md".into(),
            kind: SourceKind::Note,
            on: true,
            shared: false,
        };
        assert_eq!(legacy.label(), "find the pdfs");
        assert_eq!(
            legacy.path.to_str(),
            Some("## 1. msg-user-3 find the pdfs.md")
        );
        let mut book = ProjectBook::default();
        let project = book.create("test", "Test", Timestamp(1)).unwrap();
        for start in ["add notes", "new notes", "save project notes", "add note:"] {
            assert_eq!(
                project.request(&format!("{start}\n{text}")),
                Some(ProjectRequest::Note(NoteRequest::New {
                    title: String::new(),
                    text: text.into(),
                }))
            );
        }
    }

    #[test]
    fn new_notes_keep_their_content_and_use_full_command_words() {
        for (prompt, title, body) in [
            ("add new note", "", ""),
            ("please Add a new note: Call at 10:30", "", "Call at 10:30"),
            (
                "Create note Budget: Balance: £14\n- Renew",
                "Budget",
                "Balance: £14\n- Renew",
            ),
            ("add new note Réviser à 11:35", "", "Réviser à 11:35"),
            (
                "New note: Review\nAction: Call Malik",
                "",
                "Review\nAction: Call Malik",
            ),
        ] {
            assert_eq!(
                note_request(prompt),
                Some(NoteRequest::New {
                    title: title.into(),
                    text: body.into()
                }),
                "{prompt}"
            );
        }
        for other in [
            "Explain how to add a note",
            "Don't add a note",
            "Show notebook",
            "new notebook",
            "What happened in the meeting?",
            "Show meetings",
            "add task: Write a note",
        ] {
            assert!(note_request(other).is_none(), "{other}");
        }
        let mut book = ProjectBook::default();
        let p = book.create("test", "Test", Timestamp(1)).unwrap();
        let body = "a".repeat(2048);
        assert_eq!(
            p.request(&format!("add note: {body}")),
            Some(ProjectRequest::Note(NoteRequest::New {
                title: String::new(),
                text: body
            }))
        );
    }

    #[test]
    fn copying_a_note_and_extracting_actions_are_separate_requests() {
        assert_eq!(
            note_request("create meeting: Weekly"),
            Some(NoteRequest::CreateMeeting {
                title: "Weekly".into(),
                text: String::new()
            })
        );
        assert_eq!(
            note_request("add note to meeting Weekly: Action: Call Malik"),
            Some(NoteRequest::AddToMeeting {
                title: "Weekly".into(),
                text: "Action: Call Malik".into()
            })
        );
        assert_eq!(
            note_request("Link note May Budget to meeting Weekly Review"),
            Some(NoteRequest::Link {
                note: "May Budget".into(),
                meeting: "Weekly Review".into()
            })
        );
        assert_eq!(
            note_request("add actions from meeting Weekly"),
            Some(NoteRequest::Actions("Weekly".into()))
        );
        assert_eq!(
            note_request("append to note Budget: £200"),
            Some(NoteRequest::Append {
                title: "Budget".into(),
                text: "£200".into()
            })
        );
        assert!(matches!(
            note_request("add note to meeting Weekly"),
            Some(NoteRequest::Hint(_))
        ));
    }

    #[test]
    fn names_cannot_bypass_disabled_sources_or_pick_an_ambiguous_meeting() {
        let mut book = ProjectBook::default();
        let mut p = book.create("test", "Test", Timestamp(1)).unwrap();
        p.sources.push(ProjectSource {
            path: "Budget.md".into(),
            kind: SourceKind::Note,
            on: false,
            shared: false,
        });
        assert!(p.chat_note("budget").is_err());
        p.sources[0].on = true;
        assert_eq!(p.chat_note("budget").unwrap().label(), "Budget");
        p.sources.push(ProjectSource {
            path: "budget.md".into(),
            kind: SourceKind::Note,
            on: false,
            shared: false,
        });
        assert!(p.chat_note("Budget").is_err());
        for id in ["one", "two"] {
            p = book
                .save_meeting(
                    "test",
                    MeetingDraft {
                        id: id.into(),
                        revision: 0,
                        title: "Weekly".into(),
                        notes: String::new(),
                        add_actions: false,
                        board_id: None,
                    },
                    Timestamp(2),
                )
                .unwrap();
        }
        assert!(p.chat_meeting("WEEKLY").is_err());
        assert!(p.chat_meeting("Other").unwrap().is_none());
    }
}
