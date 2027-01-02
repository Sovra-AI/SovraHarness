//! What a chat passes on to Code. A coding session can use the notes of the group that its
//! folder is for, and the folder is chosen after the words are passed on. So whatever can
//! hold a group's words stays in the chat. What the person typed is theirs and goes along.

use super::WorkspaceState;
use crate::agui::{AgUiWidget, ChatMessage, MessageRole};
use crate::code::entry::{
    CodeOffer, EARLIER_MESSAGES, NewProject, shortcut_project, starting_nothing,
};

/// The last messages of a chat, oldest first, as far as Code may have them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EarlierWords {
    pub messages: Vec<String>,
    /// One of them stays in the chat, because it can hold a group's words.
    pub left_out: bool,
}

impl WorkspaceState {
    /// What was said here before the message that is sent now. A Pi card counts as naming
    /// its board.
    pub fn earlier_for_code(&self) -> EarlierWords {
        let first = self.messages.len().saturating_sub(EARLIER_MESSAGES);
        let all = first..self.messages.len();
        let asked = all.len();
        let messages: Vec<String> = all
            .filter(|at| self.from_group_at(*at).is_none())
            .map(|at| self.in_words(at))
            .collect();
        EarlierWords {
            left_out: messages.len() < asked,
            messages,
        }
    }

    fn in_words(&self, at: usize) -> String {
        let message = &self.messages[at];
        let boards = message.widgets.iter().filter_map(|widget| {
            let AgUiWidget::RaspberryPi { board_id, .. } = widget else {
                return None;
            };
            crate::raspberry_pi::board(board_id).map(|board| board.name)
        });
        std::iter::once(message.text.as_str())
            .chain(boards)
            .collect::<Vec<_>>()
            .join(". ")
    }

    /// `words` of this chat for Code. `None` when they can hold a group's: nobody `typed`
    /// them, and they are of an answer that does.
    pub fn words_for_code(&self, words: &str, typed: bool) -> Option<String> {
        if typed {
            return Some(words.to_owned());
        }
        (self.words_pressed_here(words).is_none()).then(|| starting_nothing(words))
    }

    /// What **Open in Code** starts. The AI wrote the offer, so under an answer for a group
    /// the project begins with the person's own question, and with the board on the card.
    pub fn project_offered(&self, offer: &CodeOffer) -> NewProject {
        let offered = offer.project();
        let holds = |card: &AgUiWidget| matches!(card, AgUiWidget::CodeOffer(one) if one == offer);
        let answer = (self.messages.iter()).rposition(|message| message.widgets.iter().any(holds));
        let from = answer.map_or_else(
            || self.words_pressed_here(&offer.request),
            |at| self.from_group_at(at),
        );
        if offered.request.is_none() || from.is_none() {
            return offered;
        }
        let asked = answer.map_or(self.messages.as_slice(), |at| &self.messages[..at]);
        let question = asked
            .iter()
            .rfind(|message| message.role == MessageRole::User)
            .filter(|message| message.words_from().is_none());
        let (text, typed) = question.map_or(("", true), |one| (one.text.as_str(), one.typed));
        let own = shortcut_project(text, &[]);
        let request = (own.request).map(|words| {
            if typed {
                words
            } else {
                starting_nothing(&words)
            }
        });
        NewProject {
            left_out: !text.contains(offer.request.trim()),
            ..NewProject::new(request, offered.device.or(own.device))
        }
    }

    /// The request that the code the chat shows was written for, and not simply the newest
    /// message: they may have asked something else since.
    pub fn request_of_shown_code(&self) -> Option<&ChatMessage> {
        let wrote = |card: &AgUiWidget| matches!(card, AgUiWidget::CodeWriting { .. });
        let answer =
            (self.messages.iter()).rposition(|message| message.widgets.iter().any(wrote))?;
        (self.messages[..answer].iter())
            .rfind(|message| message.role == MessageRole::User)
            .filter(|message| !message.text.trim().is_empty())
    }

    /// What **Continue in Code** starts with [`Self::request_of_shown_code`].
    pub fn project_of_shown_code(&self) -> Option<NewProject> {
        let request = self.request_of_shown_code()?;
        if request.words_from().is_some() {
            return Some(NewProject {
                left_out: true,
                ..NewProject::new(None, None)
            });
        }
        let words = if request.typed {
            request.text.clone()
        } else {
            starting_nothing(&request.text)
        };
        Some(NewProject::new(Some(words), None))
    }
}

#[cfg(test)]
mod tests;
