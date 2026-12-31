//! What a chat says while the AI does not answer, and when a reply ends before its time.

use super::WorkspaceState;
use super::workflow_lines::is_a_reply;
use crate::chat_history::ChatThread;
use crate::schedules::ScheduleEvent;
use crate::workflow_builder::BUILD_IT;
use crate::{AgUiEvent, AgUiWidget, ChatMessage, Event, MessageRole};

/// True for whatever ended a reply, so it needs to know nothing about that.
const ENDED: &str = "The AI stopped before it was finished, or didn’t answer. \
    Your message is kept. Try again, or choose another model.";

const CLOSED: &str = "Note: Sovra was closed before this reply was finished. \
    Your message is kept. Ask Sovra to go on, or ask again.";
/// A later question goes to the AI with the words of the chat, and without the steps. Told only
/// to go on, it could do again what was done.
const CLOSED_AFTER_STEPS: &str = "Note: Sovra was closed before this reply was finished. \
    Your message is kept. The steps above show what was done and what was not finished. \
    The AI doesn’t see them again: read them first, then say what is left to do.";
/// Nothing says why: the reply was stopped, or Sovra was closed.
const NO_ANSWER: &str = "Note: Sovra has no answer saved for this message. \
    It may have been closed before one came. Ask again if you still need it.";

/// The person pressed Stop before anything came.
const STOPPED: &str = "Note: You stopped this before an answer came. \
    Your message is kept. Ask again if you still need it.";
const BUILD_STOPPED: &str = "Note: You stopped this. \
    The plan above says how far it got, and you can go on from there.";

/// The same where the reply was building the workflow of a plan. The card of that plan says
/// what is there and how to go on, also after Sovra was closed, so it is the one place to go
/// on from: the same words sent again build nothing.
const BUILD_ENDED: &str = "The AI stopped before it was finished, or didn’t answer. \
    The plan above says how far it got, and you can go on from there. \
    If this happens again, choose another model.";
const FROM_THE_PLAN: &str = "The plan above says how far it got, and you can go on from there.";
const BUILD_CLOSED: &str = "Note: Sovra was closed before this reply was finished. \
    The plan above says how far it got, and you can go on from there.";
const BUILD_NO_ANSWER: &str = "Note: Sovra has no answer saved for this message. \
    The plan above says how far it got, and you can go on from there.";

/// Tells the person that a reply ended early. Sovra puts what it knows into words of its own.
/// What came from the parts below arrives as `model.unavailable: …`, which helps whoever is
/// asked for help, and nobody else: plain words go before it.
pub(super) fn note(message: &str) -> String {
    with_the_technical(message, ENDED).unwrap_or_else(|| format!("Note: {message}"))
}

/// [`note`], for a reply that was building a workflow.
fn note_of_a_build(message: &str) -> String {
    with_the_technical(message, BUILD_ENDED)
        .unwrap_or_else(|| format!("Note: {message} {FROM_THE_PLAN}"))
}

/// `ended`, and after it the `message` when that is a technical one.
fn with_the_technical(message: &str, ended: &str) -> Option<String> {
    let from = match technical(message)? {
        "model" => "From the AI’s service",
        _ => "Technical message",
    };
    Some(format!("Note: {ended}\n\n{from}: {message}"))
}

/// Whether the reply to the last message was building the workflow of this chat's plan. The
/// card says where its plan stands, in the chat on screen as on the disk.
fn was_building(messages: &[ChatMessage]) -> bool {
    let sent_on = messages
        .iter()
        .rfind(|message| message.role == MessageRole::User)
        .is_some_and(|message| message.text == BUILD_IT);
    messages
        .iter()
        .rev()
        .flat_map(|message| message.widgets.iter().rev())
        .find_map(|widget| match widget {
            AgUiWidget::WorkflowPlan(card) => Some(card.standing.was_being_built(sent_on)),
            _ => None,
        })
        .unwrap_or(false)
}

/// The part that failed, when `message` begins as `part.kind: `.
fn technical(message: &str) -> Option<&str> {
    let (part, kind) = message.split_once(": ")?.0.split_once('.')?;
    let code =
        |word: &str| !word.is_empty() && word.chars().all(|c| c.is_ascii_lowercase() || c == '_');
    (code(part) && code(kind)).then_some(part)
}

/// What goes between `written` and a note after it: the AI can stop in the middle of a word,
/// or of a piece of code that the note would become a line of.
pub(crate) fn before_note(written: &str) -> &'static str {
    let fences = written
        .lines()
        .filter(|line| line.trim_start().starts_with("```"))
        .count();
    match (written.trim().is_empty(), fences % 2) {
        (true, _) => "",
        (false, 0) if written.ends_with("\n\n") => "",
        (false, 0) => "\n\n",
        (false, _) => "\n```\n\n",
    }
}

/// Whether a reply has begun and has nothing in it that a person can read.
fn is_empty(reply: &ChatMessage) -> bool {
    reply.text.trim().is_empty() && reply.widgets.is_empty() && reply.attachments.is_empty()
}

/// Puts right a chat from the disk that was saved in the middle of a reply. Nothing asks again
/// by itself: a step that was done could be done twice, and only the person can tell whether
/// that matters.
pub(super) fn close_what_was_left(thread: &mut ChatThread) {
    let goes_on = |widget: &AgUiWidget| match widget {
        AgUiWidget::WorkLog(work) => !work.finished,
        AgUiWidget::TeamActivity(team) => !team.finished,
        AgUiWidget::ResearchBoard(board) => !board.finished,
        _ => false,
    };
    let messages = &mut thread.messages;
    let asked = messages
        .iter()
        .rposition(|message| message.role == MessageRole::User);
    // What a workflow wrote beside it is no part of the reply: its run may still go on.
    let reply: Vec<&ChatMessage> = messages[asked.map_or(0, |at| at + 1)..]
        .iter()
        .filter(|message| is_a_reply(message))
        .collect();
    let widgets = || reply.iter().flat_map(|message| &message.widgets);
    let left = widgets().any(goes_on);
    let steps = widgets().any(|widget| {
        matches!(widget, AgUiWidget::WorkLog(work) if goes_on(widget) && work.total_steps() > 0)
    });
    // Begun, and saved with nothing in it. Where not even that is there, the chat ends with
    // the message, and shows by itself that nobody answered.
    let nothing = !reply.is_empty() && reply.iter().all(|message| is_empty(message));
    let said = match (left, steps, nothing) {
        (true, _, _) if was_building(messages) => BUILD_CLOSED,
        (true, true, _) => CLOSED_AFTER_STEPS,
        (true, false, _) => CLOSED,
        (false, _, true) if was_building(messages) => BUILD_NO_ANSWER,
        (false, _, true) => NO_ANSWER,
        (false, _, false) => {
            super::stop_unfinished_boards(messages);
            return;
        }
    };
    super::stop_unfinished_boards(messages);
    // The note ends the reply it is about, and is one of its own where a team replied.
    let last = messages
        .iter_mut()
        .rev()
        .take_while(|message| message.role != MessageRole::User)
        .find(|message| is_a_reply(message))
        .filter(|reply| reply.speaker.is_none());
    if let Some(last) = last {
        last.text.push_str(before_note(&last.text));
        last.text.push_str(said);
    } else if let Some(last) = messages.last() {
        let id = format!("closed-after-{}", last.id);
        messages.push(ChatMessage::assistant(id, said, "Just now", Vec::new()));
    }
}

impl WorkspaceState {
    /// Ends the reply on screen with a note, in a paragraph of its own.
    pub(super) fn append_note(&mut self, message: &str) {
        let before = self
            .open_reply()
            .map_or("", |reply| before_note(&reply.text));
        let note = if was_building(&self.messages) {
            note_of_a_build(message)
        } else {
            note(message)
        };
        self.append_or_extend_assistant(&format!("{before}{note}"));
    }

    /// Says that the person stopped the reply on screen, where nothing of it is there to show
    /// that. A reply that has begun shows by itself how far it got.
    pub(super) fn note_a_stop(&mut self) {
        let asked = self
            .messages
            .iter()
            .rposition(|message| message.role == MessageRole::User);
        let Some(asked) = asked.filter(|_| self.is_generating) else {
            return;
        };
        if self.messages[asked + 1..]
            .iter()
            .filter(|message| is_a_reply(message))
            .all(is_empty)
        {
            let said = if was_building(&self.messages) {
                BUILD_STOPPED
            } else {
                STOPPED
            };
            self.append_or_extend_assistant(said);
        }
    }

    /// Counts how often Sovra has asked again since the message, or since the last sign of an
    /// answer.
    pub(super) fn count_tries(&mut self, event: &Event) {
        if event.session_id().is_some_and(|id| id != self.session_id) {
            return;
        }
        if matches!(event, Event::AgentReconnecting { .. }) {
            if self.is_generating {
                self.tries_unanswered = self.tries_unanswered.saturating_add(1);
            }
        } else if matches!(
            event,
            Event::AgentResponseStarted { .. }
                | Event::AgentChunk { .. }
                | Event::AgentThinkingChunk { .. }
                | Event::AgUiSurface { .. }
                | Event::AgUi { .. }
                | Event::AgentCompleted { .. }
                | Event::AgentError { .. }
                | Event::Stopped
        ) {
            self.tries_unanswered = 0;
        }
    }

    /// Stop is the last word on a reply until the next one begins. A message begins one, and so
    /// does work that nobody typed for.
    pub(super) fn next_reply_begins(&mut self, event: &Event) {
        let (Event::Schedule(ScheduleEvent::Fired { session_id, .. })
        | Event::AgentResponseStarted { session_id, .. }
        | Event::AgUi {
            session_id,
            event: AgUiEvent::RunStarted { .. },
        }) = event
        else {
            return;
        };
        self.stopped_replies.remove(session_id);
    }

    /// Whether the wait is long enough to say that nothing has come yet. One try that fails is
    /// over in about two seconds, and says nothing about the next.
    pub fn is_trying_again(&self) -> bool {
        self.tries_unanswered > 1
    }
}

#[cfg(test)]
mod tests {
    use super::super::WorkspaceState;
    use super::{CLOSED_AFTER_STEPS, NO_ANSWER, STOPPED};
    use crate::work::{StepCall, WorkActivity};
    use crate::workflow_builder::{
        BUILD_IT, BuildReply, Plan, PlanCard, PlanEvent, PlanId, PlanStanding,
    };
    use crate::workflow_chat::is_workflow_line;
    use crate::workflow_runs::{StartAnswer, WorkflowEvent};
    use crate::workflows::{RunId, WorkflowId};
    use crate::{AgUiEvent, AgUiWidget, Event, LiveActivity};

    const RAW: &str =
        "model.unavailable: Scripted test AI stream was interrupted: error decoding response body";
    const PLAIN: &str = "Note: The AI stopped before it was finished, or didn’t answer. \
        Your message is kept. Try again, or choose another model.";

    fn asked() -> (WorkspaceState, String) {
        let mut state = WorkspaceState::new(1);
        state.submit_prompt("Count my invoices");
        let session = state.session_id.clone();
        (state, session)
    }

    /// What the chat shows after the AI wrote `before` and then failed with `message`.
    fn failed(before: &str, message: &str) -> String {
        let (mut state, session_id) = asked();
        state.apply_event(&Event::AgentChunk {
            session_id: session_id.clone(),
            text: before.into(),
        });
        state.apply_event(&Event::AgentError {
            session_id,
            message: message.into(),
        });
        assert!(!state.is_generating);
        assert_eq!(state.messages[0].text, "Count my invoices");
        state.messages.last().unwrap().text.clone()
    }

    #[test]
    fn a_failure_is_said_in_plain_words_and_never_inside_a_word() {
        let said = format!("{PLAIN}\n\nFrom the AI’s service: {RAW}");
        assert_eq!(failed("", RAW), said);
        assert_eq!(failed("Now the st", RAW), format!("Now the st\n\n{said}"));
        assert_eq!(failed("Done.\n\n", RAW), format!("Done.\n\n{said}"));
        // Half a piece of code, with a whole one before it.
        let code = "```sh\nls\n```\nThen:\n```sh\nls | w";
        assert_eq!(failed(code, RAW), format!("{code}\n```\n\n{said}"));
    }

    #[test]
    fn what_did_not_come_from_the_service_is_not_said_to() {
        assert_eq!(
            failed("Now the st", "session.internal: no such session"),
            format!(
                "Now the st\n\n{PLAIN}\n\nTechnical message: session.internal: no such session"
            )
        );
        // Sovra knew what was wrong and said so.
        for known in [
            "Connect a model in Models to read your files.",
            "OpenRouter didn\x27t accept your key. Check it: https://example.com",
            "The AI stopped responding. Increase the connection timeout or try again.",
        ] {
            assert_eq!(failed("Now", known), format!("Now\n\nNote: {known}"));
        }
    }

    #[test]
    fn a_team_that_fails_says_it_the_same_way() {
        let (mut state, session_id) = asked();
        state.apply_event(&Event::AgUi {
            session_id,
            event: AgUiEvent::RunError {
                message: RAW.into(),
            },
        });
        assert_eq!(
            state.messages.last().unwrap().text,
            format!("{PLAIN}\n\nFrom the AI’s service: {RAW}")
        );
    }

    #[test]
    fn it_counts_the_tries_of_the_running_turn_of_its_own_chat() {
        let (mut state, first) = asked();
        let retry = Event::AgentReconnecting {
            session_id: first.clone(),
        };
        state.apply_event(&retry);
        assert!(!state.is_trying_again(), "the first is over in two seconds");
        state.apply_event(&retry);
        assert!(state.is_trying_again());

        // Another chat waits for itself.
        state.start_new_chat();
        assert!(!state.is_trying_again());
        state.submit_prompt("And the letters");
        state.apply_event(&retry);
        assert!(!state.is_trying_again());
        assert!(state.select_thread(&first));
        assert!(state.is_trying_again());

        // It answers, stops answering, and is stopped.
        state.apply_event(&Event::AgentChunk {
            session_id: first,
            text: "You have".into(),
        });
        assert!(!state.is_trying_again());
        state.apply_event(&retry);
        state.apply_event(&retry);
        assert!(state.is_trying_again());
        state.interrupt_generation();
        assert!(!state.is_trying_again());
        state.apply_event(&retry);
        state.apply_event(&retry);
        assert!(!state.is_trying_again(), "a late notice after Stop");
        state.submit_prompt("Once more");
        assert!(!state.is_trying_again());
    }

    #[test]
    fn a_stop_before_the_first_word_is_said_in_the_chat() {
        let chunk = |state: &WorkspaceState, text: &str| Event::AgentChunk {
            session_id: state.session_id.clone(),
            text: text.into(),
        };
        let mut state = WorkspaceState::new(0);
        state.submit_prompt("Read my letters");
        state.interrupt_generation();
        assert_eq!(state.messages.len(), 2);
        assert_eq!(state.messages[1].text, STOPPED);
        assert_eq!(state.active_thread().unwrap().messages, state.messages);
        // Stop is the last word: nothing that was on its way is written after it.
        state.apply_event(&chunk(&state, "You have"));
        assert_eq!(state.messages[1].text, STOPPED);
        // Pressed again it says nothing more, and the next answer is one of its own.
        state.interrupt_generation();
        assert_eq!(state.messages.len(), 2);
        state.submit_prompt("Read my letters");
        state.apply_event(&chunk(&state, "You have"));
        assert_eq!(state.messages.len(), 4);
        assert_eq!(state.messages[3].text, "You have");
        // A reply that has begun shows how far it got.
        state.interrupt_generation();
        assert_eq!(state.messages[3].text, "You have");
        assert_eq!(state.messages.len(), 4);
    }

    /// The record of a reply that has done one step and is in the middle of the next.
    fn working(session_id: &str) -> Event {
        let mut work = WorkActivity::default();
        for id in ["one", "two"] {
            work.start(StepCall {
                id,
                helper: "",
                helper_name: "",
                tool: "read_web_page",
                args: &serde_json::json!({"url": "https://example.com"}),
                asks_helper: None,
                title: None,
                at_ms: 0,
            });
        }
        work.finish_step("one", true, 2_000);
        Event::AgUi {
            session_id: session_id.into(),
            event: AgUiEvent::ActivitySnapshot {
                message_id: "work".into(),
                activity: LiveActivity::Work(work),
            },
        }
    }

    fn log(state: &WorkspaceState) -> &WorkActivity {
        let widgets = &state.messages.last().unwrap().widgets;
        let [AgUiWidget::WorkLog(work)] = widgets.as_slice() else {
            panic!("one record of steps, and not {widgets:?}");
        };
        work
    }

    /// The person described a task, saw its plan and pressed **Build it**. The reply to that
    /// has begun, and the plan stands where `standing` says.
    fn building(standing: PlanStanding) -> (WorkspaceState, String) {
        let (mut state, session_id) = asked();
        let plan = PlanId::new("p");
        let told = |standing| {
            Event::WorkflowPlan(PlanEvent {
                session_id: session_id.clone(),
                plan: plan.clone(),
                standing,
                assumptions: None,
            })
        };
        let lines = Plan::checked(&["Look", "Count", "Tell you"].map(str::to_owned), &[]).unwrap();
        state.apply_event(&told(PlanStanding::Waiting));
        state.apply_event(&Event::AgUiSurface {
            session_id: session_id.clone(),
            widget: AgUiWidget::WorkflowPlan(PlanCard::new(plan.clone(), lines)),
        });
        state.apply_event(&Event::AgentCompleted {
            session_id: session_id.clone(),
        });
        state.apply_event(&told(PlanStanding::Approved));
        assert_eq!(state.messages.last().unwrap().text, BUILD_IT);
        state.apply_event(&told(standing));
        (state, session_id)
    }

    fn made(reply: BuildReply) -> PlanStanding {
        PlanStanding::Built {
            workflow: WorkflowId::from("w"),
            reply,
        }
    }

    const FROM_THE_PLAN: &str = "The plan above says how far it got, and you can go on from there.";

    /// The card of the plan says what is there and how to go on. The note leads to it, and
    /// never asks for another way beside it: the same words sent again build nothing.
    #[test]
    fn a_build_that_was_cut_off_leads_to_its_plan_and_to_nothing_else() {
        for standing in [PlanStanding::Approved, made(BuildReply::Going)] {
            for (message, said) in [
                (
                    RAW,
                    format!(
                        "Note: The AI stopped before it was finished, or didn\u{2019}t answer. \
                         {FROM_THE_PLAN} If this happens again, choose another model.\n\n\
                         From the AI\u{2019}s service: {RAW}"
                    ),
                ),
                (
                    "The AI stopped responding.",
                    format!("Note: The AI stopped responding. {FROM_THE_PLAN}"),
                ),
            ] {
                let (mut state, session_id) = building(standing.clone());
                state.apply_event(&Event::AgentChunk {
                    session_id: session_id.clone(),
                    text: "I am at it".into(),
                });
                state.apply_event(&Event::AgentError {
                    session_id,
                    message: message.into(),
                });
                let last = &state.messages.last().unwrap().text;
                assert_eq!(*last, format!("I am at it\n\n{said}"), "{standing:?}");
            }

            // Sovra was closed instead.
            let (mut state, session_id) = building(standing.clone());
            state.apply_event(&working(&session_id));
            assert_eq!(
                opened_again(&state).messages.last().unwrap().text,
                format!("Note: Sovra was closed before this reply was finished. {FROM_THE_PLAN}"),
                "{standing:?}"
            );
            // Before the first word.
            let (mut state, session_id) = building(standing.clone());
            state.apply_event(&Event::AgentResponseStarted {
                session_id,
                model: crate::ResponseModel {
                    route: None,
                    model_id: "m".into(),
                    name: "A model".into(),
                    provider: "Somebody".into(),
                },
            });
            assert_eq!(
                opened_again(&state).messages.last().unwrap().text,
                format!("Note: Sovra has no answer saved for this message. {FROM_THE_PLAN}"),
                "{standing:?}"
            );
        }
    }

    #[test]
    fn a_reply_about_something_else_is_not_sent_to_the_plan() {
        // The workflow is finished, or its building broke off before.
        for standing in [
            PlanStanding::Approved,
            made(BuildReply::Ended),
            made(BuildReply::BrokeOff),
        ] {
            let (mut state, session_id) = building(standing.clone());
            state.apply_event(&Event::AgentCompleted {
                session_id: session_id.clone(),
            });
            state.submit_prompt("What is the weather?");
            let mut closed = state.clone();
            state.apply_event(&Event::AgentError {
                session_id: session_id.clone(),
                message: RAW.into(),
            });
            assert_eq!(
                state.messages.last().unwrap().text,
                format!("{PLAIN}\n\nFrom the AI’s service: {RAW}"),
                "{standing:?}"
            );
            closed.apply_event(&working(&session_id));
            let again = opened_again(&closed);
            assert!(
                again
                    .messages
                    .last()
                    .unwrap()
                    .text
                    .ends_with("then say what is left to do."),
                "{standing:?}"
            );
        }
    }

    /// Sovra as it is after it was closed and opened again, with that chat on screen.
    fn opened_again(before: &WorkspaceState) -> WorkspaceState {
        let thread = before.active_thread().unwrap();
        // As it is on the disk.
        let saved = serde_json::to_string(thread).unwrap();
        let mut state = WorkspaceState::new(7);
        state.apply_event(&Event::ChatHistoryLoaded {
            threads: vec![serde_json::from_str(&saved).unwrap()],
        });
        state.select_thread(&thread.id);
        state
    }

    #[test]
    fn stop_closes_the_record_of_steps_and_a_late_word_does_not_open_it() {
        let (mut state, session) = asked();
        state.apply_event(&working(&session));
        assert!(!log(&state).finished);
        state.interrupt_generation();
        let closed = log(&state).clone();
        assert_eq!(
            closed.status,
            "Stopped after 1 step in 2.0s · 1 not finished"
        );
        assert!(closed.finished && closed.stopped);
        // Whether it did its work cannot be told, so it is not said that it did not.
        assert!(closed.steps[1].was_cut_off() && !closed.steps[0].was_cut_off());
        assert_eq!(state.active_thread().unwrap().messages, state.messages);

        state.apply_event(&working(&session));
        assert_eq!(
            log(&state),
            &closed,
            "it was on its way when Stop was pressed"
        );
        state.submit_prompt("Again");
        state.apply_event(&working(&session));
        assert!(!log(&state).finished, "the next one goes on");
    }

    /// The chat on the disk was replaced by what came after the lock, without the question.
    #[test]
    fn a_reply_that_goes_on_while_sovra_is_locked_does_not_begin_the_chat_anew() {
        use crate::vault::VaultEvent;
        let (mut state, session_id) = asked();
        state.apply_event(&working(&session_id));
        let saved = state.active_thread().unwrap().clone();
        state.apply_event(&Event::Vault(VaultEvent::Locked));
        assert!(state.threads.is_empty() && state.messages.is_empty());
        let words = Event::AgentChunk {
            session_id: session_id.clone(),
            text: "the rest of it".into(),
        };
        state.apply_event(&words);
        state.apply_event(&working(&session_id));
        state.apply_event(&Event::AgentError {
            session_id: session_id.clone(),
            message: RAW.into(),
        });
        state.apply_event(&Event::AgentCompleted { session_id });
        assert!(state.threads.is_empty() && state.messages.is_empty());
        state.apply_event(&Event::Vault(VaultEvent::Unlocked));
        state.apply_event(&Event::ChatHistoryLoaded {
            threads: vec![saved],
        });
        assert_eq!(state.messages[0].text, "Count my invoices");
        assert!(log(&state).finished, "nothing goes on in it");
        assert_eq!(state.active_thread().unwrap().messages, state.messages);
    }

    #[test]
    fn every_reply_that_goes_is_ended_on_show_or_not() {
        let (mut state, first) = asked();
        state.apply_event(&working(&first));
        state.start_new_chat();
        state.submit_prompt("Write to Ada");
        let second = state.session_id.clone();
        state.apply_event(&Event::AgentChunk {
            session_id: second.clone(),
            text: "Dear Ada".into(),
        });
        state.start_new_chat();
        state.select_thread(&second);
        assert_eq!(
            state.interrupt_every_reply(),
            [first.clone(), second.clone()]
        );
        let saved = |id: &str| {
            let thread = state.threads.iter().find(|thread| thread.id == id);
            thread.unwrap().messages.clone()
        };
        assert_eq!(saved(&second).last().unwrap().text, "Dear Ada");
        assert_eq!(saved(&first)[0].text, "Count my invoices");
        let stopped = |widget: &AgUiWidget| match widget {
            AgUiWidget::WorkLog(work) => work.finished && work.stopped,
            _ => false,
        };
        assert!(
            saved(&first)
                .iter()
                .any(|message| message.widgets.iter().any(stopped))
        );
        assert!(!state.is_generating);
        assert_eq!(state.session_id, second, "the open chat stays open");
        assert_eq!(state.interrupt_every_reply(), Vec::<String>::new());
    }

    #[test]
    fn a_failure_closes_the_record_of_steps_as_well() {
        let (mut state, session_id) = asked();
        state.apply_event(&working(&session_id));
        state.apply_event(&Event::AgentError {
            session_id,
            message: RAW.into(),
        });
        assert!(log(&state).finished && log(&state).stopped);
    }

    #[test]
    fn a_reply_that_sovra_was_closed_in_says_so() {
        let (mut state, session) = asked();
        state.apply_event(&Event::AgentChunk {
            session_id: session.clone(),
            text: "Let me look".into(),
        });
        state.apply_event(&working(&session));
        let again = opened_again(&state);
        assert!(!again.is_generating);
        assert!(log(&again).finished);
        assert_eq!(
            again.messages.last().unwrap().text,
            "Let me look\n\nNote: Sovra was closed before this reply was finished. Your message \
             is kept. The steps above show what was done and what was not finished. The AI \
             doesn’t see them again: read them first, then say what is left to do."
        );
        assert_eq!(again.messages.len(), 2);
        assert_eq!(again.messages[0], state.messages[0]);
        // Said once, however often Sovra is opened after that.
        assert_eq!(opened_again(&again).messages, again.messages);
    }

    #[test]
    fn a_reply_that_had_only_begun_says_that_none_was_saved() {
        const NONE: &str = "Note: Sovra has no answer saved for this message. It may have been \
            closed before one came. Ask again if you still need it.";
        let (mut state, session_id) = asked();
        assert_eq!(opened_again(&state).messages, state.messages);
        // The first sign of an answer makes a reply with nothing in it.
        state.apply_event(&Event::AgentResponseStarted {
            session_id: session_id.clone(),
            model: crate::ResponseModel {
                route: None,
                model_id: "m".into(),
                name: "A model".into(),
                provider: "Somebody".into(),
            },
        });
        let again = opened_again(&state);
        assert_eq!(again.messages.len(), 2);
        assert_eq!(again.messages[1].text, NONE);
        // One that was answered is left as it is.
        state.apply_event(&Event::AgentChunk {
            session_id: session_id.clone(),
            text: "You have 3.".into(),
        });
        state.apply_event(&Event::AgentCompleted { session_id });
        assert_eq!(opened_again(&state).messages, state.messages);
    }

    #[test]
    fn a_chat_that_is_left_and_opened_again_goes_on_working() {
        let (mut state, session) = asked();
        state.apply_event(&working(&session));
        let saved = state.active_thread().unwrap().clone();
        state.start_new_chat();
        // Opening a project brings the chats of it from the disk, this one too.
        state.apply_event(&Event::ChatHistoryLoaded {
            threads: vec![saved],
        });
        assert!(state.select_thread(&session));
        assert!(state.is_generating);
        assert!(!log(&state).finished);
        assert_eq!(state.messages.last().unwrap().text, "");
    }

    #[test]
    fn an_earlier_reply_left_open_is_closed_without_a_word() {
        let (mut state, session) = asked();
        state.apply_event(&working(&session));
        state.apply_event(&Event::AgentCompleted {
            session_id: session.clone(),
        });
        state.submit_prompt("And the letters");
        state.apply_event(&Event::AgentChunk {
            session_id: session.clone(),
            text: "You have 2.".into(),
        });
        state.apply_event(&Event::AgentCompleted {
            session_id: session,
        });
        let again = opened_again(&state);
        assert_eq!(again.messages.len(), 4);
        assert_eq!(again.messages[1].text, "");
        assert_eq!(again.messages[3], state.messages[3]);
        let [AgUiWidget::WorkLog(work)] = again.messages[1].widgets.as_slice() else {
            panic!("its record is still there");
        };
        assert!(work.finished);
    }

    #[test]
    fn a_team_that_sovra_was_closed_in_says_so_after_its_replies() {
        let (mut state, session_id) = asked();
        let members = crate::teams::default_team();
        let ids: Vec<String> = members.iter().take(2).map(|one| one.id.clone()).collect();
        let team = crate::teams::TeamActivity::new(1, &members, &ids);
        state.apply_event(&Event::AgUi {
            session_id,
            event: AgUiEvent::ActivitySnapshot {
                message_id: "board".into(),
                activity: LiveActivity::Team(team),
            },
        });
        state.sync_active_thread();
        let again = opened_again(&state);
        let [AgUiWidget::TeamActivity(team)] = again.messages[1].widgets.as_slice() else {
            panic!("the board is still there");
        };
        assert!(team.finished);
        assert_eq!(
            again.messages.last().unwrap().text,
            "Note: Sovra was closed before this reply was finished. Your message is kept. Ask \
             Sovra to go on, or ask again."
        );
    }

    /// Sends a workflow's name in the chat on screen, and the run of it begins.
    fn start_by_name(state: &mut WorkspaceState, session: &str) -> RunId {
        let (run, workflow) = (RunId::from("run-1"), WorkflowId::from("wf-1"));
        state.workflow_named_in(session, "p1".into(), workflow.clone(), "Morning".into());
        let answer = StartAnswer::Started { run: run.clone() };
        state.apply_event(&Event::Workflow(WorkflowEvent::StartAnswered {
            workflow,
            press: "p1".into(),
            answer,
        }));
        run
    }

    /// The line about a run that was started by name, which goes on after a restart.
    fn goes_on(again: &mut WorkspaceState, before: &WorkspaceState, run: &RunId) {
        let line = |state: &WorkspaceState| {
            let mut lines = state.messages.iter().filter(|line| is_workflow_line(line));
            let line = lines.next().expect("the line about the run").clone();
            assert!(lines.next().is_none(), "and only one");
            line
        };
        assert_eq!(line(again), line(before));
        assert_eq!(again.take_runs_to_follow(), std::slice::from_ref(run));
    }

    #[test]
    fn the_line_about_a_workflow_is_nobodys_unfinished_reply() {
        let (mut state, session) = asked();
        state.interrupt_generation();
        let run = start_by_name(&mut state, &session);
        let mut again = opened_again(&state);
        assert_eq!(again.messages, state.messages);
        goes_on(&mut again, &state, &run);
    }

    #[test]
    fn a_reply_beside_the_line_about_a_workflow_is_closed_and_the_line_is_not() {
        // Only begun, with the line before it.
        let (mut state, session_id) = asked();
        state.apply_event(&Event::AgentResponseStarted {
            session_id: session_id.clone(),
            model: crate::ResponseModel {
                route: None,
                model_id: "m".into(),
                name: "A model".into(),
                provider: "Somebody".into(),
            },
        });
        let run = start_by_name(&mut state, &session_id);
        let mut again = opened_again(&state);
        assert_eq!(again.messages.len(), 3);
        assert_eq!(again.messages[2].text, NO_ANSWER);
        goes_on(&mut again, &state, &run);

        // In the middle of a step.
        state.apply_event(&working(&session_id));
        let mut again = opened_again(&state);
        assert_eq!(again.messages.len(), 3);
        assert_eq!(again.messages[2].text, CLOSED_AFTER_STEPS);
        assert!(log(&again).finished);
        goes_on(&mut again, &state, &run);

        // An older chat, where the line came after a reply that was left open.
        state.messages.swap(1, 2);
        state.sync_active_thread();
        let mut again = opened_again(&state);
        assert_eq!(again.messages.len(), 3);
        assert_eq!(again.messages[1].text, CLOSED_AFTER_STEPS);
        goes_on(&mut again, &state, &run);
    }

    #[test]
    fn a_note_never_goes_to_the_answer_before() {
        let (mut state, session_id) = asked();
        state.apply_event(&Event::AgentChunk {
            session_id: session_id.clone(),
            text: "You have 3.".into(),
        });
        state.apply_event(&Event::AgentCompleted { session_id });
        state.submit_prompt("And the letters");
        // A helper of a team had begun, and nothing it wrote was saved.
        let mut begun = crate::ChatMessage::assistant("member", "", "Just now", Vec::new());
        begun.speaker = Some(crate::Speaker {
            member_id: "priya".into(),
            name: "Priya".into(),
            icon: String::new(),
            role: "Letters".into(),
        });
        state.messages.push(begun);
        state.sync_active_thread();
        let again = opened_again(&state);
        assert_eq!(again.messages[..3], state.messages[..3]);
        assert_eq!(again.messages[3].text, NO_ANSWER);
        assert_eq!(again.messages.len(), 4);
        assert_eq!(opened_again(&again).messages, again.messages);
    }
}
