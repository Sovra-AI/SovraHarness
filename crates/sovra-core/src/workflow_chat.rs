//! The chat a workflow writes its own lines into: which thread it is, how it
//! is made the first time, and how one of its lines is told from a person's
//! or a helper's.
//!
//! Two things must agree on this for ever: the action that writes a line
//! (`chat.say`) and the screen that opens a workflow's chat. Both call the
//! functions here, so neither can find a different thread than the other.
//!
//! Pure: no store is asked and no clock is read.

use std::fmt::Write as _;

mod by_name;
mod places;

pub use by_name::RunByName;
pub(crate) use by_name::line_of_a_press;
pub use places::{WorkflowLine, answer_line_id, chat_to_talk_in, question_line_id};

use crate::chat_history::{ChatThread, ConversationKind};
use crate::workflows::WorkflowId;
use crate::{AgUiEvent, ChatMessage, Event, MessageRole, Speaker, Timestamp};

/// What every workflow chat's id starts with, and no other chat's does.
///
/// An ordinary chat is `chat-…`, a scheduled run `sched-…`, a chat that
/// answers a messaging service `whatsapp:…` or `telegram:…`. A project's chats
/// are ordinary chats. None of them can start with this.
pub const WORKFLOW_CHAT_PREFIX: &str = "workflow-chat-";

/// What a workflow's chat is called when its workflow has no name to give it.
pub const WORKFLOW_CHAT_TITLE: &str = "Workflow";

/// Who a workflow's own lines are shown as written by.
pub const WORKFLOW_WRITER: &str = "Workflow";

/// What the writer's id of every line a workflow wrote starts with.
const WORKFLOW_WRITER_PREFIX: &str = "workflow:";

/// The id of the one chat `workflow` writes its lines into.
///
/// The same for the same workflow for ever: it is worked out from the
/// workflow's id and nothing else, under a label that is never reused for
/// anything else. A workflow's id can be any text, so the chat's id does not
/// hold it: it holds a hash of it, which is always a short, plain name.
pub fn workflow_chat_id(workflow: &WorkflowId) -> String {
    let hash = blake3::derive_key(
        "sovra workflow chat thread v1",
        workflow.as_str().as_bytes(),
    );
    let mut id = String::from(WORKFLOW_CHAT_PREFIX);
    for byte in &hash[..16] {
        // Writing into a `String` cannot fail.
        let _ = write!(id, "{byte:02x}");
    }
    id
}

/// Whether `thread_id` is the id of some workflow's own chat.
///
/// This is the mark of a workflow's chat. The thread type marks a scheduled
/// chat with its kind, and has no third kind: a new one would change how
/// every saved chat is written and read. The id already says it, to every
/// build that can read a chat at all.
pub fn is_workflow_chat(thread_id: &str) -> bool {
    thread_id
        .strip_prefix(WORKFLOW_CHAT_PREFIX)
        .is_some_and(|hex| {
            hex.len() == 32
                && hex
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
}

/// The chat of `workflow` as it is the first time something is written into
/// it: empty, called what the workflow is called, and made at `created_at`.
///
/// Like a scheduled run's chat it is one nobody typed into first, so it is
/// listed with those and not among the person's own chats. It belongs to no
/// schedule. [`is_workflow_chat`] tells it from a scheduled run's.
pub fn workflow_chat_thread(
    workflow: &WorkflowId,
    title: &str,
    created_at: Timestamp,
) -> ChatThread {
    let title = title.trim();
    ChatThread {
        title: if title.is_empty() {
            WORKFLOW_CHAT_TITLE.to_owned()
        } else {
            title.to_owned()
        },
        kind: ConversationKind::Scheduled,
        ..ChatThread::new(workflow_chat_id(workflow), created_at)
    }
}

/// One line written by `workflow` into its own chat.
///
/// `line_id` is the line's own id inside the chat. A caller that makes it
/// from the key of what it is doing can add the same line twice and have it
/// there once.
///
/// The line is told apart by who it names as its writer
/// ([`is_workflow_line`]): it is not the person's (its role is the
/// assistant's side of the chat, never the user's), and it is not a helper's
/// answer (a helper's line names a team member or nobody, never a workflow).
pub fn workflow_chat_line(
    workflow: &WorkflowId,
    line_id: impl Into<String>,
    text: impl Into<String>,
    at: Timestamp,
) -> ChatMessage {
    let mut line = ChatMessage::assistant(line_id, text, "Just now", Vec::new());
    WORKFLOW_WRITER.clone_into(&mut line.author);
    line.occurred_at = Some(at);
    line.speaker = Some(Speaker {
        member_id: format!("{WORKFLOW_WRITER_PREFIX}{}", workflow_chat_id(workflow)),
        name: WORKFLOW_WRITER.to_owned(),
        icon: "⚙️".to_owned(),
        role: WORKFLOW_WRITER.to_owned(),
    });
    line
}

/// What a step says, for a chat: every line of it stays a line of its own.
///
/// A chat is shown as Markdown, on the phones too, and that joins lines which follow each
/// other into one. So each such line ends with Markdown's own mark for "a new line begins
/// here", two spaces. Code keeps every letter.
pub fn lines_stay_apart(text: &str) -> String {
    let mut apart = String::with_capacity(text.len() + 16);
    let mut in_code = false;
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let fence = ["```", "~~~"]
            .iter()
            .any(|fence| line.trim_start().starts_with(fence));
        in_code ^= fence;
        apart.push_str(line);
        if let Some(next) = lines.peek() {
            let joined = !in_code && !fence && !line.trim().is_empty() && !next.trim().is_empty();
            if joined && !line.ends_with("  ") {
                apart.push_str("  ");
            }
            apart.push('\n');
        }
    }
    apart
}

/// Whether `line` was written by a workflow, and not by the person or by a
/// helper.
///
/// A renderer asks this of each line of a thread: when it is true the line is
/// shown as "written by this workflow". The answer is carried by the line
/// itself (`speaker.member_id` starts with `workflow:`), so it holds for a
/// line read back from a saved chat on any computer.
pub fn is_workflow_line(line: &ChatMessage) -> bool {
    line.role == MessageRole::Assistant
        && line
            .speaker
            .as_ref()
            .is_some_and(|speaker| speaker.member_id.starts_with(WORKFLOW_WRITER_PREFIX))
}

/// The events that show a window that is open a line a workflow has just
/// written, in the order they are sent. No event is made for this: a line
/// nobody typed for already reaches a window through these, as a helper's
/// line in a team chat does.
///
/// `before` is the chat as it was saved before the line was added, or as
/// [`workflow_chat_thread`] makes it when the line is its first.
///
/// 1. `ChatHistoryLoaded` with `before` makes the chat known to a window that
///    has never heard of it. A window that already holds the chat ignores it.
/// 2. The AG-UI events of one short run then add the line under its own id,
///    written by its own speaker, to the chat whether or not it is the one on
///    screen, and fold it into the window's copy of the thread. The window's
///    next save of that thread therefore holds the line.
///
/// These are sent once, for a line that was added. Sending them again for a
/// line the window already holds would write its words a second time into
/// the same line.
pub fn workflow_line_events(before: ChatThread, line: &ChatMessage) -> Vec<Event> {
    let session = before.id.clone();
    let run = format!("workflow-say:{}", line.id);
    let in_chat = |event: AgUiEvent| Event::AgUi {
        session_id: session.clone(),
        event,
    };
    let mut events = vec![
        Event::ChatHistoryLoaded {
            threads: vec![before],
        },
        // A chat that is not on screen keeps what arrives only while a run
        // is going in it.
        in_chat(AgUiEvent::RunStarted {
            run_id: run.clone(),
        }),
    ];
    if let Some(speaker) = &line.speaker {
        events.push(in_chat(AgUiEvent::SubagentStarted {
            subagent_run_id: run.clone(),
            name: speaker.name.clone(),
            description: speaker.role.clone(),
            speaker: speaker.clone(),
        }));
    }
    events.extend([
        in_chat(AgUiEvent::TextMessageStart {
            message_id: line.id.clone(),
            subagent_run_id: line.speaker.as_ref().map(|_| run.clone()),
        }),
        in_chat(AgUiEvent::TextMessageContent {
            message_id: line.id.clone(),
            delta: line.text.clone(),
        }),
        in_chat(AgUiEvent::TextMessageEnd {
            message_id: line.id.clone(),
        }),
        in_chat(AgUiEvent::RunFinished { run_id: run }),
    ]);
    events
}

/// What is saved when a window saves `snapshot` of a workflow's chat that is
/// already saved as `stored`.
///
/// A window saves the whole thread as it sees it. If it has not yet seen a
/// line the workflow wrote, saving its copy as it is would drop that line.
/// So every line a workflow wrote that is in `stored` and not in `snapshot`
/// is kept, at its place among the lines around it. A line a workflow wrote
/// that is in both is kept as it was stored: a window cannot change one.
/// Everything else, the person's lines and a helper's, the title, the pin, is
/// taken from `snapshot` as it is.
pub fn keep_workflow_lines(stored: &ChatThread, mut snapshot: ChatThread) -> ChatThread {
    let written: Vec<(usize, &ChatMessage)> = stored
        .messages
        .iter()
        .enumerate()
        // The line about a run that was started by name is written by the
        // window, which alone knows how it reads now.
        .filter(|(_, line)| is_workflow_line(line) && RunByName::of(line).is_none())
        .collect();
    if written.is_empty() {
        return snapshot;
    }
    let mut merged: Vec<ChatMessage> = snapshot
        .messages
        .drain(..)
        .map(|line| {
            written
                .iter()
                .find(|(_, kept)| kept.id == line.id)
                .map_or(line, |(_, kept)| (*kept).clone())
        })
        .collect();
    let mut put_back = false;
    for (index, kept) in written {
        if merged.iter().any(|line| line.id == kept.id) {
            continue;
        }
        // Directly after the nearest line before it in the stored chat that
        // the result holds, so the stored order is the order kept.
        let at = stored.messages[..index]
            .iter()
            .rev()
            .find_map(|earlier| merged.iter().position(|line| line.id == earlier.id))
            .map_or(0, |position| position + 1);
        merged.insert(at, kept.clone());
        put_back = true;
    }
    snapshot.messages = merged;
    if put_back {
        // The chat is as new as its newest line, and its preview is that line.
        snapshot.refresh_summary(snapshot.updated_at.max(stored.updated_at));
    }
    snapshot
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat_history::ChatHistoryFilter;
    use crate::connections::{telegram_session_id, whatsapp_session_id};

    fn workflow(id: &str) -> WorkflowId {
        WorkflowId::from(id)
    }

    #[test]
    fn a_workflows_chat_id_is_the_same_for_ever_and_its_own() {
        let id = workflow_chat_id(&workflow("tidy-invoices"));
        // Pinned: a saved chat is found again by exactly this, so it may
        // never change for a workflow that already has a chat.
        assert_eq!(id, "workflow-chat-70107336e11b04c6da234afdc863d49a");
        assert_eq!(workflow_chat_id(&workflow("tidy-invoices")), id);
        // Another workflow has another chat, however alike the two ids are.
        for other in [
            "tidy-invoices ",
            "Tidy-invoices",
            "tidy-invoice",
            "",
            "tidy-invoices\n",
        ] {
            assert_ne!(workflow_chat_id(&workflow(other)), id, "{other:?}");
        }
        // Whatever a workflow's id holds, its chat's id is a short plain name
        // that holds none of it.
        for odd in [
            "../../etc",
            "a".repeat(1024).as_str(),
            "id with spaces\tand\nbreaks",
            "🧾",
        ] {
            let id = workflow_chat_id(&workflow(odd));
            assert_eq!(id.len(), WORKFLOW_CHAT_PREFIX.len() + 32, "{odd:?}");
            assert!(is_workflow_chat(&id), "{odd:?}");
            assert!(id.is_ascii());
        }
    }

    #[test]
    fn no_other_kind_of_chat_can_have_a_workflow_chats_id() {
        let workspace = crate::WorkspaceState::new(7);
        let ordinary = workspace.threads[0].id.clone();
        // An ordinary chat (and so a project's chat, which is one), a
        // scheduled run's chat as the schedule book names it, and a chat
        // that answers a messaging service.
        let others = [
            ordinary.as_str(),
            "chat-00000000000000000000000000000007-12",
            "sched-3-at-1798189200000",
            "sched-3-now-1798189200000",
            &whatsapp_session_id("123@s.whatsapp.net"),
            &telegram_session_id("42"),
            "session-claude-1",
            "",
            "workflow-chat-",
            "workflow-chat-5c0f0f9b2e1e7c04a2b7f4d3c9e8a61",
            "workflow-chat-5c0f0f9b2e1e7c04a2b7f4d3c9e8a6111",
            "workflow-chat-5C0F0F9B2E1E7C04A2B7F4D3C9E8A611",
            "workflow-chat-zz0f0f9b2e1e7c04a2b7f4d3c9e8a611",
            " workflow-chat-5c0f0f9b2e1e7c04a2b7f4d3c9e8a611",
        ];
        for other in others {
            assert!(!is_workflow_chat(other), "{other:?}");
        }
        assert!(ordinary.starts_with("chat-"));
        // None of the others' beginnings is the beginning of a workflow's.
        for start in ["chat-", "sched-", "whatsapp:", "telegram:", "session-"] {
            assert!(!WORKFLOW_CHAT_PREFIX.starts_with(start), "{start}");
            assert!(!start.starts_with(WORKFLOW_CHAT_PREFIX), "{start}");
        }
    }

    #[test]
    fn the_chat_is_made_empty_under_the_workflows_name_and_listed_with_scheduled_ones() {
        let tidy = workflow("tidy-invoices");
        let thread = workflow_chat_thread(&tidy, "  Tidy invoices ", Timestamp(7));
        // The very thread the id rule names.
        assert_eq!(thread.id, workflow_chat_id(&tidy));
        assert!(is_workflow_chat(&thread.id));
        assert_eq!(thread.title, "Tidy invoices");
        assert_eq!(thread.kind, ConversationKind::Scheduled);
        assert_eq!(thread.schedule_id, None);
        assert_eq!(thread.messages, [] as [ChatMessage; 0]);
        assert_eq!(
            (thread.created_at, thread.updated_at),
            (Timestamp(7), Timestamp(7))
        );
        assert!(!thread.pinned && thread.is_active());
        assert!(thread.matches(ChatHistoryFilter::Scheduled, ""));
        assert!(!thread.matches(ChatHistoryFilter::Chats, ""));
        // Nobody typed into it, and it is still never taken for a draft
        // nobody used, which would be cleared away.
        assert!(!thread.is_untouched_draft());
        // A workflow with no name still has a chat a person can find.
        assert_eq!(
            workflow_chat_thread(&tidy, " \n", Timestamp(1)).title,
            WORKFLOW_CHAT_TITLE
        );
        // It survives being saved and read back.
        let saved = serde_json::to_string(&thread).unwrap();
        assert_eq!(serde_json::from_str::<ChatThread>(&saved).unwrap(), thread);
    }

    /// Regression, seen live: three tasks, each on a line of its own, stood in the chat as
    /// one sentence.
    #[test]
    fn each_line_a_workflow_says_stays_a_line_of_its_own() {
        assert_eq!(
            lines_stay_apart("Send the invoice\nBook the plumber\nWater the plants"),
            "Send the invoice  \nBook the plumber  \nWater the plants"
        );
        for as_it_is in [
            "",
            "One line",
            "One part\n\nAnother part",
            "Marked already  \nand so left alone",
            "```\nlet a = 1;\nlet b = 2;\n```\n\nThat was code",
        ] {
            assert_eq!(lines_stay_apart(as_it_is), as_it_is);
        }
    }

    #[test]
    fn a_workflows_line_is_told_from_the_persons_and_from_a_helpers() {
        let tidy = workflow("tidy-invoices");
        let line = workflow_chat_line(&tidy, "line-1", "Found 3 invoices", Timestamp(9));
        assert_eq!(line.id, "line-1");
        assert_eq!(line.text, "Found 3 invoices");
        assert_eq!(line.role, MessageRole::Assistant);
        assert_eq!(line.author, WORKFLOW_WRITER);
        assert_eq!(line.occurred_at, Some(Timestamp(9)));
        let speaker = line.speaker.as_ref().unwrap();
        assert_eq!(
            speaker.member_id,
            format!("workflow:{}", workflow_chat_id(&tidy))
        );
        assert_eq!(speaker.name, "Workflow");
        assert!(is_workflow_line(&line));
        // Still so after it was saved and read back.
        let saved = serde_json::to_string(&line).unwrap();
        assert!(is_workflow_line(&serde_json::from_str(&saved).unwrap()));

        // What the person typed.
        assert!(!is_workflow_line(&ChatMessage::user("u", "hello", "now")));
        // Sovra's own helper answering.
        let helper = ChatMessage::assistant("a", "hello", "now", Vec::new());
        assert!(!is_workflow_line(&helper));
        // A team member, and a connected service.
        for member in ["writer", "service:Court records", "Workflow", "workflows:x"] {
            let mut by_member = helper.clone();
            by_member.speaker = Some(Speaker {
                member_id: member.to_owned(),
                name: "Workflow".to_owned(),
                icon: String::new(),
                role: String::new(),
            });
            assert!(!is_workflow_line(&by_member), "{member}");
        }
        // A line typed by a person cannot pass for a workflow's by naming one.
        let mut typed = ChatMessage::user("u", "hello", "now");
        typed.speaker.clone_from(&line.speaker);
        assert!(!is_workflow_line(&typed));
    }

    /// The window's own state, sent the events a line makes.
    fn show(window: &mut crate::WorkspaceState, before: ChatThread, line: &ChatMessage) {
        for event in workflow_line_events(before, line) {
            assert_eq!(window.apply_event(&event), None);
        }
    }

    fn texts(thread: &ChatThread) -> Vec<(&str, bool)> {
        thread
            .messages
            .iter()
            .map(|line| (line.text.as_str(), is_workflow_line(line)))
            .collect()
    }

    fn chat_in<'a>(window: &'a crate::WorkspaceState, workflow: &WorkflowId) -> &'a ChatThread {
        let id = workflow_chat_id(workflow);
        window
            .threads
            .iter()
            .find(|thread| thread.id == id)
            .expect("the window holds the workflow's chat")
    }

    #[test]
    fn a_line_reaches_an_open_window_that_has_never_heard_of_the_chat() {
        let tidy = workflow("tidy-invoices");
        let mut window = crate::WorkspaceState::new_at(1, Timestamp(100));
        let on_screen = window.session_id.clone();
        let before = workflow_chat_thread(&tidy, "Tidy invoices", Timestamp(100));
        let first = workflow_chat_line(&tidy, "line-1", "Found 3 invoices", Timestamp(100));
        show(&mut window, before.clone(), &first);

        // The chat is there, with the line under its own id and marked as
        // the workflow's. The chat on screen is untouched and nothing is left
        // looking as if a helper were still answering.
        let chat = chat_in(&window, &tidy);
        assert_eq!(chat.title, "Tidy invoices");
        assert_eq!(texts(chat), [("Found 3 invoices", true)]);
        assert_eq!(chat.messages[0].id, "line-1");
        assert_eq!(chat.messages[0].author, WORKFLOW_WRITER);
        assert_eq!(chat.last_message_preview, "Found 3 invoices");
        assert_eq!(window.session_id, on_screen);
        assert_eq!(window.messages, [] as [ChatMessage; 0]);
        assert!(!window.is_generating);

        // A second line, to the chat the window now holds: `before` is
        // ignored, and the line is added after the first.
        let mut stored = before;
        stored.messages.push(first);
        let second = workflow_chat_line(&tidy, "line-2", "Moved them to Paid", Timestamp(200));
        show(&mut window, stored, &second);
        assert_eq!(
            texts(chat_in(&window, &tidy)),
            [("Found 3 invoices", true), ("Moved them to Paid", true)]
        );
        // Opened, the chat shows both and is not waiting for anything.
        assert!(window.select_thread(&workflow_chat_id(&tidy)));
        assert_eq!(window.messages.len(), 2);
        assert!(!window.is_generating);
    }

    #[test]
    fn a_line_reaches_the_chat_while_it_is_on_screen_and_beside_what_a_person_wrote() {
        let tidy = workflow("tidy-invoices");
        let mut window = crate::WorkspaceState::new_at(1, Timestamp(100));
        // The window loaded the chat earlier, with something a person asked.
        let mut saved = workflow_chat_thread(&tidy, "Tidy invoices", Timestamp(50));
        saved
            .messages
            .push(ChatMessage::user("user-1", "What did you move?", "Earlier"));
        window.apply_event(&Event::ChatHistoryLoaded {
            threads: vec![saved.clone()],
        });
        assert!(window.select_thread(&saved.id));

        let line = workflow_chat_line(&tidy, "line-1", "Three invoices", Timestamp(100));
        show(&mut window, saved.clone(), &line);
        // On screen at once, and in the copy of the thread the window saves.
        let shown: Vec<(&str, bool)> = window
            .messages
            .iter()
            .map(|line| (line.text.as_str(), is_workflow_line(line)))
            .collect();
        assert_eq!(
            shown,
            [("What did you move?", false), ("Three invoices", true)]
        );
        assert_eq!(texts(chat_in(&window, &tidy)), shown);
        assert!(!window.is_generating);

        // What the window then saves, laid over what is stored, holds the
        // line once.
        let mut stored = saved;
        stored.messages.push(line);
        let kept = keep_workflow_lines(&stored, chat_in(&window, &tidy).clone());
        assert_eq!(
            texts(&kept),
            [("What did you move?", false), ("Three invoices", true)]
        );
        // And as it was stored: the window's copy does not replace it.
        assert_eq!(kept.messages[1], stored.messages[1]);
    }

    #[test]
    fn a_chat_the_person_deleted_in_the_window_is_not_brought_back_by_a_line() {
        let tidy = workflow("tidy-invoices");
        let mut window = crate::WorkspaceState::new_at(1, Timestamp(100));
        let mut saved = workflow_chat_thread(&tidy, "Tidy invoices", Timestamp(50));
        saved.messages.push(workflow_chat_line(
            &tidy,
            "line-1",
            "Earlier",
            Timestamp(50),
        ));
        window.apply_event(&Event::ChatHistoryLoaded {
            threads: vec![saved.clone()],
        });
        assert!(window.delete_thread(&saved.id));
        let fresh = workflow_chat_thread(&tidy, "Tidy invoices", Timestamp(100));
        let line = workflow_chat_line(&tidy, "line-2", "Later", Timestamp(100));
        show(&mut window, fresh, &line);
        let chat = chat_in(&window, &tidy);
        assert!(!chat.is_active());
        assert_eq!(texts(chat), [("Earlier", true)]);
    }

    #[test]
    fn a_window_that_saves_an_older_copy_does_not_drop_what_a_workflow_wrote() {
        let tidy = workflow("tidy-invoices");
        let said = |id: &str, text: &str| workflow_chat_line(&tidy, id, text, Timestamp(9));
        let typed = |id: &str, text: &str| ChatMessage::user(id, text, "now");
        let answered = |id: &str, text: &str| ChatMessage::assistant(id, text, "now", Vec::new());
        let chat = |lines: Vec<ChatMessage>, updated: i64| {
            let mut thread = workflow_chat_thread(&tidy, "Tidy invoices", Timestamp(1));
            thread.messages = lines;
            thread.refresh_summary(Timestamp(updated));
            thread
        };

        // Stored: a question, the workflow's line, an answer, another line.
        let stored = chat(
            vec![
                typed("u1", "What did you move?"),
                said("w1", "Three invoices"),
                answered("a1", "It moved three."),
                said("w2", "And one more"),
            ],
            40,
        );
        // The window never saw either line. It has renamed and pinned the
        // chat, reworded nothing, and the person has typed one thing more.
        let mut older = chat(
            vec![
                typed("u1", "What did you move?"),
                answered("a1", "It moved three."),
                typed("u2", "Thanks"),
            ],
            30,
        );
        older.title = "Renamed by me".to_owned();
        older.pinned = true;
        let kept = keep_workflow_lines(&stored, older.clone());
        assert_eq!(
            texts(&kept),
            [
                ("What did you move?", false),
                ("Three invoices", true),
                ("It moved three.", false),
                ("And one more", true),
                ("Thanks", false),
            ]
        );
        // What the person made of the chat is the window's to say.
        assert_eq!(kept.title, "Renamed by me");
        assert!(kept.pinned);
        // The chat is as new as the newest thing in it.
        assert_eq!(kept.updated_at, Timestamp(40));
        // Laid over again, nothing more changes: a line is never there twice.
        assert_eq!(keep_workflow_lines(&stored, kept.clone()), kept);

        // An empty copy still keeps both lines, in their order.
        let empty = chat(Vec::new(), 5);
        assert_eq!(
            texts(&keep_workflow_lines(&stored, empty)),
            [("Three invoices", true), ("And one more", true)]
        );
        // A person's or a helper's line that the window no longer has is the
        // window's to drop: only a workflow's lines are held on to.
        let without_the_answer = chat(vec![typed("u1", "What did you move?")], 50);
        let kept = keep_workflow_lines(&stored, without_the_answer);
        assert_eq!(
            texts(&kept),
            [
                ("What did you move?", false),
                ("Three invoices", true),
                ("And one more", true)
            ]
        );
        assert_eq!(kept.updated_at, Timestamp(50));
        // A copy that already holds everything is saved exactly as it is.
        assert_eq!(keep_workflow_lines(&stored, stored.clone()), stored);
        // A chat no workflow has written in is saved exactly as it is too.
        let untouched = chat(vec![typed("u1", "Hello")], 3);
        assert_eq!(keep_workflow_lines(&untouched, older.clone()), older);
    }
}
