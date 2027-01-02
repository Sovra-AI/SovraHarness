//! Whose words a message holds that the person did not type. An AI writes what stands on
//! a button, and it can have read a group's notes for it. So the message gets the mark of
//! the answer that the button stands under: it goes only where that answer may go, and is
//! not remembered as something the person said.

use super::WorkspaceState;
use crate::agui::{AgUiWidget, ChatMessage, MessageRole, UiComponent};
use crate::chat_group::{ChatFor, FromGroup};
use crate::remote_control::activity::place_name;
use crate::skills::{on_one_line, without_shortcuts};

/// Where words come from that the person sends and did not type.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Pressed {
    /// From this chat. Its answers say which one wrote them.
    #[default]
    InTheChat,
    /// From a task, a screen or a workflow, which has this mark itself.
    Of(Option<FromGroup>),
}

impl WorkspaceState {
    /// Says where the words come from that a press sends from now on. Gives back what held
    /// before, to be put back once they are sent.
    pub fn pressing(&mut self, pressed: Pressed) -> Pressed {
        std::mem::replace(&mut self.pressed, pressed)
    }

    /// Keeps the mark for a message that waits.
    pub(super) fn queue_pressed(&mut self, prompt: &str) {
        if let Pressed::Of(from) = self.pressed {
            let waiting = (self.session_id.clone(), prompt.to_owned());
            let kept = self.queued_pressed.entry(waiting).or_default();
            *kept = from.or(*kept);
        }
    }

    /// What waits in the open chat is not sent after all, and goes back to the person.
    pub(super) fn stop_pressed(&mut self) {
        let here = |(chat, _): &(String, String)| chat == &self.session_id;
        let stopped = (self.queued_pressed.iter())
            .filter(|(waiting, _)| here(waiting))
            .filter_map(|(waiting, from)| Some((waiting.clone(), (*from)?)));
        self.stopped_pressed.extend(stopped);
        self.queued_pressed.retain(|waiting, _| !here(waiting));
    }

    /// Notes that words with the mark `from` were put into the open chat's message box, by
    /// a screen or from the box of another chat. A message that still holds them has that
    /// mark too.
    pub fn put_in_the_box(&mut self, words: &str, from: Option<FromGroup>) {
        let Some(from) = from else { return };
        let here = (self.session_id.clone(), words.to_owned());
        let of_both = match self.stopped_pressed.get(&here) {
            Some(before) => from.and(*before),
            None => Some(from),
        };
        let of_both = of_both.unwrap_or_else(|| FromGroup::unknown(&self.session_id));
        self.stopped_pressed.insert(here, of_both);
    }

    /// The mark of `words` that are on their way out of the open chat's message box, for
    /// [`Self::put_in_the_box`] in the chat they go to. What the person types has none.
    pub fn mark_of_sent(&self, words: &str) -> Option<FromGroup> {
        match self.pressed {
            Pressed::Of(from) => from,
            Pressed::InTheChat if self.person_types => None,
            Pressed::InTheChat => self.words_pressed_here(words),
        }
    }

    /// Whether words with the mark `from` may go to a new chat with this `choice`, in the
    /// project `id` if there is one. What one group shared never goes to a project or a
    /// chat that is for another.
    pub fn new_chat_takes_words_of(
        &self,
        id: Option<&str>,
        choice: ChatFor,
        from: Option<FromGroup>,
    ) -> bool {
        let project = id.and_then(|id| self.projects.book.get(id));
        let of_project = project.and_then(FromGroup::of_project);
        let chosen = match choice {
            ChatFor::Group(group) => Some(group),
            ChatFor::Unchosen | ChatFor::JustMe => None,
        };
        let mut groups = of_project.map(|of| of.group).into_iter().chain(chosen);
        from.is_none_or(|from| groups.all(|group| group == from.group))
    }

    /// Where the words come from of the message that begins a turn.
    pub(super) fn turn_is_pressed(&mut self, prompt: &str) -> Pressed {
        let queued = (self.queued_pressed).remove(&(self.session_id.clone(), prompt.to_owned()));
        queued.map_or(self.pressed, Pressed::Of)
    }

    /// What `words`, which a press in the open chat sends, can hold of a group. They are
    /// looked for where they stand: the latest answer with such a button, or what the
    /// person is asking again. Words that stand nowhere, because they were put together
    /// from a card, can be of every answer here.
    pub(super) fn words_pressed_here(&self, words: &str) -> Option<FromGroup> {
        let words = words.trim();
        // The box may have changed where a line ends.
        let held = on_one_line(words);
        let stopped = (self.stopped_pressed.iter())
            .filter(|((chat, stopped), _)| {
                chat == &self.session_id && held.contains(&on_one_line(stopped))
            })
            .map(|(_, from)| *from);
        self.of_all(stopped.chain(self.words_of_an_answer(words)))
    }

    fn words_of_an_answer(&self, words: &str) -> Option<FromGroup> {
        let marked = |message: &ChatMessage| message.from_group().is_some();
        if !self.messages.iter().any(marked) {
            return None;
        }
        let stands_in = |message: &ChatMessage| match message.role {
            // A chat from before this was written down does not say who wrote them.
            MessageRole::User => {
                (message.typed || message.words_from().is_some()) && message.text.trim() == words
            }
            MessageRole::Assistant => message.widgets.iter().any(|card| sends(card, words)),
        };
        if let Some(at) = self.messages.iter().rposition(stands_in) {
            return self.from_group_at(at);
        }
        self.of_all((0..self.messages.len()).filter_map(|at| self.from_group_at(at)))
    }

    /// The mark of words that can hold what each of `marks` stands for.
    fn of_all(&self, mut marks: impl Iterator<Item = FromGroup>) -> Option<FromGroup> {
        let first = marks.next()?;
        // Of two groups it is nobody's, so no group's turn is given them.
        let all = marks.try_fold(first, FromGroup::and);
        Some(all.unwrap_or_else(|| FromGroup::unknown(&self.session_id)))
    }
}

/// Whether a button of `card` sends `words` as the person's message.
fn sends(card: &AgUiWidget, words: &str) -> bool {
    match card {
        AgUiWidget::Components { components, .. } => {
            components.iter().any(|part| part_sends(part, words))
        }
        AgUiWidget::ClarifyChips { chips, .. } => {
            chips.iter().any(|chip| chip.message().trim() == words)
        }
        AgUiWidget::Pool(pool) => without_shortcuts(pool.action()).trim() == words,
        AgUiWidget::ScreenQuestions(form) => form.sends(words),
        AgUiWidget::WorkflowPlan(_) => words == crate::workflow_builder::BUILD_IT,
        AgUiWidget::GpioDiagram { .. }
        | AgUiWidget::RaspberryPi { .. }
        | AgUiWidget::BuildProgress { .. }
        | AgUiWidget::SurfaceCard { .. }
        | AgUiWidget::TeamActivity(_)
        | AgUiWidget::ResearchBoard(_)
        | AgUiWidget::CodeWriting { .. }
        | AgUiWidget::WorkLog(_)
        | AgUiWidget::ArtifactSaved { .. }
        | AgUiWidget::MediaItem(_)
        | AgUiWidget::CodeOffer(_)
        | AgUiWidget::ConnectorSetup(_)
        | AgUiWidget::WorkflowRun(_) => false,
    }
}

fn part_sends(part: &UiComponent, words: &str) -> bool {
    match part {
        UiComponent::Button {
            label, action_id, ..
        } => {
            let shown = if label.trim().is_empty() {
                action_id
            } else {
                label
            };
            without_shortcuts(shown).trim() == words
        }
        UiComponent::Places { places } => places.iter().any(|place| {
            // A phone has the name cut to size.
            place_name(place) == words
                || [&place.name, &place.question()]
                    .into_iter()
                    .any(|sent| without_shortcuts(sent).trim() == words)
        }),
        UiComponent::Card { children, .. }
        | UiComponent::Row(children)
        | UiComponent::Column(children) => children.iter().any(|part| part_sends(part, words)),
        UiComponent::Text { .. }
        | UiComponent::Table { .. }
        | UiComponent::Code(_)
        | UiComponent::Badge(_)
        | UiComponent::Alert { .. }
        | UiComponent::Progress { .. }
        | UiComponent::Divider
        | UiComponent::Image { .. }
        | UiComponent::Chart { .. } => false,
    }
}

#[cfg(test)]
mod tests;
