//! Bounded text-only working context. Saved UI actions and reasoning are never replayed.

use crate::{ChatMessage, MessageRole, teams::TranscriptLine};

pub const MAX_CONTEXT_MESSAGES: usize = 24;
pub const MAX_CONTEXT_TEXT_BYTES: usize = 24 * 1024;
const MAX_MESSAGE_BYTES: usize = 8 * 1024;
const SHORTENED: &str = "\n[Earlier message shortened]";
/// Older messages leave the context this many at a time. An AI goes on from what it
/// has already read, so a start that moved with every message would make it read the
/// whole excerpt again each time. The smaller steps are for a few long messages.
const STEPS: [usize; 3] = [8, 4, 2];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextMessage {
    pub role: MessageRole,
    pub text: String,
    pub speaker: Option<String>,
    pub source: Option<crate::EpisodeId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationInput {
    pub id: String,
    pub text: String,
    pub source: Option<crate::EpisodeId>,
    pub occurred_at: Option<crate::Timestamp>,
}

/// Constructed from saved visible messages, never tools, widgets, attachments or thinking.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConversationContext {
    messages: Vec<ContextMessage>,
    shortened: bool,
    expected_project: Option<String>,
    current: Option<ConversationInput>,
}
impl ConversationContext {
    /// The latest user message is the new request and is sent separately.
    pub fn before_current_turn(messages: &[ChatMessage]) -> Self {
        messages
            .iter()
            .rposition(|message| message.role == MessageRole::User)
            .map_or_else(Self::default, |end| {
                let message = &messages[end];
                let mut context = Self::from_messages(&messages[..end]);
                context.current = Some(ConversationInput {
                    id: message.id.clone(),
                    text: message.text.clone(),
                    source: message.source.clone(),
                    occurred_at: message.occurred_at,
                });
                context
            })
    }
    /// A UI hint can only narrow access. The runtime still checks membership.
    #[must_use]
    pub fn in_project(mut self, project: Option<&crate::projects::Project>) -> Self {
        self.expected_project = project.map(|p| p.id.clone());
        self
    }
    pub fn expected_project(&self) -> Option<&str> {
        self.expected_project.as_deref()
    }

    pub fn from_messages(messages: &[ChatMessage]) -> Self {
        Self::bounded(messages.iter().map(|message| {
            (
                message.role,
                message.text.as_str(),
                message
                    .speaker
                    .as_ref()
                    .map(|speaker| speaker.name.as_str()),
                message.source.as_ref(),
            )
        }))
    }
    pub fn from_team(history: &[TranscriptLine]) -> Self {
        Self::bounded(history.iter().map(|line| {
            (
                if line.speaker == "User" {
                    MessageRole::User
                } else {
                    MessageRole::Assistant
                },
                line.text.as_str(),
                Some(line.speaker.as_str()),
                line.source.as_ref(),
            )
        }))
    }
    fn bounded<'a>(
        messages: impl DoubleEndedIterator<
            Item = (
                MessageRole,
                &'a str,
                Option<&'a str>,
                Option<&'a crate::EpisodeId>,
            ),
        > + Clone,
    ) -> Self {
        let said = messages.filter(|(_, text, _, _)| !text.trim().is_empty());
        let total = said.clone().count();
        let mut result = Self::default();
        let mut bytes = 0;
        for (role, text, speaker, source) in said.rev() {
            // A message is cut at its own limit, never to fill the last of the space:
            // that cut would fall somewhere else after every new message.
            if result.messages.len() == MAX_CONTEXT_MESSAGES
                || text.len().min(MAX_MESSAGE_BYTES) > MAX_CONTEXT_TEXT_BYTES - bytes
            {
                result.shortened = true;
                break;
            }
            let text = if text.len() > MAX_MESSAGE_BYTES {
                let mut end = MAX_MESSAGE_BYTES - SHORTENED.len();
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                result.shortened = true;
                format!("{}{SHORTENED}", &text[..end])
            } else {
                text.to_owned()
            };
            let speaker = speaker.map(|speaker| {
                let mut end = speaker.len().min(128);
                while !speaker.is_char_boundary(end) {
                    end -= 1;
                }
                speaker[..end].to_owned()
            });
            bytes += text.len();
            result.messages.push(ContextMessage {
                role,
                text,
                speaker,
                source: source.cloned(),
            });
        }
        result.messages.reverse();
        let first = total - result.messages.len();
        if first > 0 {
            let kept = result.messages.len();
            let leave = STEPS
                .into_iter()
                .map(|step| first.next_multiple_of(step) - first)
                .find(|leave| leave * 3 <= kept)
                .unwrap_or(0);
            result.messages.drain(..leave);
        }
        result
    }
    pub fn messages(&self) -> &[ContextMessage] {
        &self.messages
    }
    pub fn current(&self) -> Option<&ConversationInput> {
        self.current.as_ref()
    }
    pub fn shortened(&self) -> bool {
        self.shortened
    }
    pub fn team_history(&self) -> Vec<TranscriptLine> {
        let mut history: Vec<_> = self
            .messages
            .iter()
            .map(|message| TranscriptLine {
                speaker: match message.role {
                    MessageRole::User => "User".into(),
                    MessageRole::Assistant => {
                        message.speaker.clone().unwrap_or_else(|| "Sovra".into())
                    }
                },
                text: message.text.clone(),
                source: message.source.clone(),
            })
            .collect();
        if self.shortened {
            history.insert(
                0,
                TranscriptLine {
                    source: None,
                    speaker: "Sovra".into(),
                    text: "[Older conversation omitted or shortened.]".into(),
                },
            );
        }
        history
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_history_retains_source_ids_and_current_input_stays_exact() {
        let mut old = ChatMessage::assistant("helper", "茶".repeat(9000), "", vec![]);
        old.source = Some(crate::EpisodeId("episode:helper".into()));
        let mut current = ChatMessage::user("current", "/team Help me", "");
        current.occurred_at = Some(crate::Timestamp(123));
        current.source = Some(crate::EpisodeId("episode:user".into()));
        let context = ConversationContext::before_current_turn(&[old, current.clone()]);
        assert!(context.shortened());
        assert_eq!(
            context.messages()[0].source,
            Some(crate::EpisodeId("episode:helper".into()))
        );
        assert_eq!(
            context.current(),
            Some(&ConversationInput {
                id: current.id,
                text: current.text,
                source: current.source,
                occurred_at: current.occurred_at
            })
        );
        let history = context.team_history();
        assert!(history[0].text.contains("omitted"));
        assert_eq!(history[1].source, context.messages()[0].source);
    }
    #[test]
    fn restored_context_preserves_roles_without_replaying_private_or_interactive_state() {
        let mut assistant = ChatMessage::assistant(
            "a",
            "Done",
            "",
            vec![crate::default_personal_ai_build_widget()],
        );
        assistant.thinking = "private scratch work".into();
        let messages = vec![
            ChatMessage::user("u", "Use Rust", ""),
            assistant,
            ChatMessage::user("new", "Continue", ""),
        ];
        let context = ConversationContext::before_current_turn(&messages);
        assert_eq!(context.messages().len(), 2);
        assert_eq!(context.messages()[0].role, MessageRole::User);
        assert_eq!(context.messages()[1].role, MessageRole::Assistant);
        assert_eq!(context.messages()[1].text, "Done");
        assert!(!context.shortened());
        assert_eq!(context.team_history()[1].speaker, "Sovra");
        assert_eq!(
            ConversationContext::before_current_turn(&messages[1..2]),
            ConversationContext::default()
        );
    }
    #[test]
    fn large_unicode_history_keeps_a_bounded_recent_excerpt_with_explicit_omissions() {
        let messages = (0..100)
            .map(|i| ChatMessage::user(format!("u{i}"), format!("{i}:{}", "茶".repeat(9000)), ""))
            .collect::<Vec<_>>();
        let context = ConversationContext::from_messages(&messages);
        assert!(context.shortened());
        assert!(context.messages().len() <= MAX_CONTEXT_MESSAGES);
        assert!(
            context
                .messages()
                .iter()
                .map(|message| message.text.len())
                .sum::<usize>()
                <= MAX_CONTEXT_TEXT_BYTES
        );
        assert!(context.messages().last().unwrap().text.starts_with("99:"));
        assert!(context.messages().last().unwrap().text.ends_with(SHORTENED));
        let history = (0..50)
            .map(|i| TranscriptLine {
                source: None,
                speaker: "Helper".into(),
                text: format!("reply {i}"),
            })
            .collect::<Vec<_>>();
        let context = ConversationContext::from_team(&history);
        assert!((17..=MAX_CONTEXT_MESSAGES).contains(&context.messages().len()));
        assert_eq!(context.team_history().last().unwrap().text, "reply 49");
        assert!(context.shortened());
    }

    /// Regression: once a chat was longer than the context, its start moved with every
    /// exchange, and the AI read all of the earlier messages again each time.
    #[test]
    fn a_long_chat_starts_at_the_same_message_for_several_turns() {
        let chat = |exchanges: usize, words: usize| {
            let messages = (0..exchanges)
                .flat_map(|n| {
                    [
                        ChatMessage::user(format!("u{n}"), format!("question {n}"), ""),
                        ChatMessage::assistant(
                            format!("a{n}"),
                            format!("answer {n} {}", "word ".repeat(words)),
                            "",
                            vec![],
                        ),
                    ]
                })
                .collect::<Vec<_>>();
            ConversationContext::from_messages(&messages)
        };
        for (words, most) in [(1, 6), (400, 11)] {
            let mut starts = Vec::new();
            for exchanges in 20..40 {
                let context = chat(exchanges, words);
                assert!(context.messages().len() <= MAX_CONTEXT_MESSAGES);
                assert_eq!(
                    context.messages().last().unwrap().text.split(' ').nth(1),
                    Some((exchanges - 1).to_string().as_str())
                );
                starts.push(context.messages()[0].text.clone());
            }
            starts.dedup();
            assert!(starts.len() <= most, "{words} words: {starts:?}");
        }
        assert!(!chat(12, 1).shortened(), "a short chat is sent whole");
        assert_eq!(chat(12, 1).messages().len(), 24);
    }
}
