//! What a chat says while the AI does not answer, and when a reply ends before its time.

use super::WorkspaceState;
use crate::Event;

/// True for whatever ended a reply, so it needs to know nothing about that.
const ENDED: &str = "The AI stopped before it was finished, or didn’t answer. \
    Your message is kept. Try again, or choose another model.";

/// Tells the person that a reply ended early. Sovra puts what it knows into words of its own.
/// What came from the parts below arrives as `model.unavailable: …`, which helps whoever is
/// asked for help, and nobody else: plain words go before it.
pub(super) fn note(message: &str) -> String {
    match technical(message) {
        Some("model") => format!("Note: {ENDED}\n\nFrom the AI’s service: {message}"),
        Some(_) => format!("Note: {ENDED}\n\nTechnical message: {message}"),
        None => format!("Note: {message}"),
    }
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
fn before_note(written: &str) -> &'static str {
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

impl WorkspaceState {
    /// Ends the reply on screen with a note, in a paragraph of its own.
    pub(super) fn append_note(&mut self, message: &str) {
        let before = self
            .open_reply()
            .map_or("", |reply| before_note(&reply.text));
        self.append_or_extend_assistant(&format!("{before}{}", note(message)));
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

    /// Whether the wait is long enough to say that nothing has come yet. One try that fails is
    /// over in about two seconds, and says nothing about the next.
    pub fn is_trying_again(&self) -> bool {
        self.tries_unanswered > 1
    }
}

#[cfg(test)]
mod tests {
    use super::super::WorkspaceState;
    use crate::{AgUiEvent, Event};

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
}
