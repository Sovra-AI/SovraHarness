//! The top of the page: how many details there are and whether Sovra is
//! learning now, the box to tell it something, and the switch that stops it
//! noting more.

use super::*;
use gpui_kit::component::switch::Switch;
use sovra_core::MemoryNote;

use crate::design::FitsPane as _;

impl MemoryView {
    /// Turned off, or not known yet: what it says follows from the settings,
    /// which are there before the first word about the session.
    pub(super) fn remembering(&self, cx: &Context<Self>) -> bool {
        self.models
            .read(cx)
            .state
            .preferences
            .agent_settings
            .memory_enabled
    }

    /// Changes one of the settings that belong to remembering.
    fn set_up(
        &mut self,
        change: impl FnOnce(&mut sovra_core::models::AgentSettings),
        cx: &mut Context<Self>,
    ) {
        self.models.update(cx, |models, cx| {
            let mut settings = models.state.preferences.agent_settings.clone();
            change(&mut settings);
            models.save_agent_settings(settings, cx);
        });
        cx.notify();
    }

    pub(super) fn settings_ready(&self, cx: &Context<Self>) -> bool {
        self.models.read(cx).state.loaded
    }

    pub(super) fn show_models(&self, cx: &mut Context<Self>) {
        self.models
            .update(cx, |_, cx| cx.emit(crate::models_view::ShowModels));
    }

    /// How much is saved, in one sentence; nothing before it is known.
    fn amount(&self) -> Option<String> {
        let current = self.list.page.overview.as_ref()?.current;
        Some(match current {
            0 => "Nothing is saved about you yet.".into(),
            1 => "1 detail is saved about you.".into(),
            count => format!(
                "{} details are saved about you.",
                sovra_core::file_index::ontology::group_digits(
                    u64::try_from(count).unwrap_or(u64::MAX)
                )
            ),
        })
    }

    pub(super) fn summary(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let learning = match &self.status {
            MemoryStatus::Loading => "Looking whether Sovra takes notes while you chat…",
            MemoryStatus::Unavailable => "Sovra cannot take notes until it is opened again.",
            MemoryStatus::Paused => {
                "Remembering is off: Sovra notes nothing new and leaves these details out of its answers. They stay saved."
            }
            MemoryStatus::WaitingForModel => "Sovra does not take notes while you chat yet.",
            MemoryStatus::Ready => "Sovra takes notes while you chat.",
            MemoryStatus::Working => "Sovra is reading your last message for something to note…",
            MemoryStatus::Failed(_) => "Sovra could not read your last message.",
        };
        let sentence: SharedString = match self.amount() {
            Some(amount) => format!("{amount} {learning}"),
            None => learning.to_owned(),
        }
        .into();
        let trouble = match &self.status {
            MemoryStatus::WaitingForModel => Some(parts::problem(
                "memory-status-problem",
                "No AI is chosen to read your chats. Choose one, and Sovra can start noting what is useful.",
                Some(
                    design::in_sight(
                        Self::quiet_press("memory-choose-ai", "Choose an AI", cx)
                            .on_click(cx.listener(|view, _, _, cx| view.show_models(cx))),
                    )
                    .into_any_element(),
                ),
                cx,
            )),
            MemoryStatus::Failed(reason) => Some(parts::problem(
                "memory-status-problem",
                plain_reason(reason),
                Some(
                    design::in_sight(
                        Self::quiet_press("memory-see-trouble", "See what went wrong", cx)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.open_part(Part::Lately, window, cx);
                            })),
                    )
                    .into_any_element(),
                ),
                cx,
            )),
            MemoryStatus::Loading
            | MemoryStatus::Unavailable
            | MemoryStatus::Paused
            | MemoryStatus::Ready
            | MemoryStatus::Working => None,
        };
        v_flex()
            .id("conversation-memory-status")
            .test_support()
            .role(Role::Group)
            .aria_label("What is saved about you")
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(
                design::announced(
                    div()
                        .id("memory-working-status")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(sentence.clone()),
                )
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Title, cx)
                .child(design::paragraph(sentence)),
            )
            .children(trouble)
            .into_any_element()
    }

    pub(super) fn save_note(&mut self, cx: &mut Context<Self>) {
        if self.changes.loading {
            return;
        }
        let note = MemoryNote {
            text: self.note.read(cx).value().to_string(),
        };
        match note.validate() {
            Ok(()) => self.change(MemoryAction::Remember(note), cx),
            Err(_) if note.text.trim().is_empty() => {
                self.say_wrong(Spot::Note, "Write something first, then press Save.", cx);
            }
            Err(_) => self.say_wrong(
                Spot::Note,
                "That is too long to save as one detail. Keep it to a few sentences, or save it in parts.",
                cx,
            ),
        }
    }

    /// Always there, so that telling Sovra something is never looked for first.
    pub(super) fn note_box(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let saving = self.changes.loading && matches!(self.sent, Some(Sent::Note(_)));
        let words = if saving { "Saving…" } else { "Save" };
        // There is one press that matters most on a page. While a detail is
        // being put right, it is the one there.
        let save = if self.editing.is_some() {
            design::calm_button("memory-add-save", words, cx)
        } else {
            design::action_button("memory-add-save", words, cx)
        }
        .accessibility_label(if saving {
            "Saving this detail…"
        } else {
            "Save this detail"
        })
        .on_click(cx.listener(|view, _, _, cx| view.save_note(cx)));
        v_flex()
            .id("memory-note-form")
            .test_support()
            .role(Role::Group)
            .aria_label("Tell me something, or put me right")
            // The kit's box takes a name and no description, so the group
            // around it says this when the keyboard comes in.
            .aria_description(ENTER_SAVES)
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(parts::section_title(
                "memory-note-title",
                "Tell me something, or put me right",
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_end()
                    .gap(t.space.small)
                    .child(
                        div()
                            .id("memory-note-input")
                            .test_support()
                            .prefer_width(t.layout.card_min_width)
                            .child(
                                Textarea::new(&self.note)
                                    .aria_label("Something for Sovra to remember"),
                            ),
                    )
                    .child(design::in_sight(design::resting(
                        save,
                        self.changes.loading,
                        cx,
                    ))),
            )
            .child(parts::caption("memory-note-keys", ENTER_SAVES, cx))
            .children(self.said_at(Spot::Note, cx))
            .into_any_element()
    }

    pub(super) fn remembering_switch(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let on = self.remembering(cx);
        design::group_in_sight(
            v_flex()
                .id("memory-switch")
                .test_support()
                .tab_stop(false)
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .p(t.space.medium)
                .sovra_surface(Surface::Subtle, cx)
                .child(
                    Switch::new("knowledge-memory-toggle")
                        .label("Remember things from my chats")
                        .checked(on)
                        .disabled(!self.settings_ready(cx))
                        .on_click(cx.listener(|view, on: &bool, _, cx| {
                            let on = *on;
                            view.set_up(|settings| settings.memory_enabled = on, cx);
                        })),
                )
                .child(design::under_switch(parts::caption(
                    "knowledge-memory-where",
                    "What is noted is kept on this computer. To notice it, the AI service you chose reads your chats.",
                    cx,
                ))),
        )
        .into_any_element()
    }

    /// The saved details may be learned from in Training only when this is on.
    pub(super) fn training_mark(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let on = self
            .models
            .read(cx)
            .state
            .preferences
            .agent_settings
            .personal_train_ok;
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.hair)
            .px(t.space.small)
            .child(
                crate::widgets::train_mark::checkbox("knowledge-personal-train-ok", on)
                    .disabled(!self.settings_ready(cx))
                    .on_click(cx.listener(|view, on: &bool, _, cx| {
                        let on = *on;
                        view.set_up(|settings| settings.personal_train_ok = on, cx);
                    })),
            )
            .child(parts::caption(
                "memory-train-what",
                "Training may then learn from what is saved about you. It never does before you switch this on.",
                cx,
            ))
            .into_any_element()
    }
}
