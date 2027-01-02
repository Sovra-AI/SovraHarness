//! **What may Family ask about?** — the saved details Sovra may answer one group
//! with — and the row on **AI & Settings** that leads there. Nothing is ticked until
//! its person ticks it, and every detail is shown in the words the other person reads.

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, button::ButtonVariants as _,
    checkbox::Checkbox, h_flex, input::Input, v_flex,
};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
    prelude::FluentBuilder as _,
};
use sovra_core::MemoryCursor;
use sovra_core::group::{AnswerChoice, FederatedSettings, GroupCommand, GroupTab};

use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::models_view::{ModelsView, caption};
use crate::remote_control_view::decline_phone_action;

use super::{heading, send, sent, switch_row, value, words};

/// A phone shows neither which group this list is for nor what a tick gives away.
const ON_THE_COMPUTER: &str = "Choose what this group may ask about on the computer.";

impl ModelsView {
    /// Every request here names the group on screen, so that a choice made for one
    /// group can never land in another that is shown a moment later.
    fn for_this_group(&self, command: GroupCommand) -> Option<GroupCommand> {
        Some(GroupCommand::In {
            group: self.groups.group.as_ref()?.group,
            command: Box::new(command),
        })
    }

    fn send_to_this_group(&self, command: GroupCommand, cx: &mut Context<Self>) {
        if let Some(command) = self.for_this_group(command) {
            send(command, cx);
        }
    }

    pub(super) fn open_answer_details(&mut self, cx: &mut Context<Self>) {
        self.groups_form.tab = Some(GroupTab::AiSettings);
        self.groups_form.answers_open = true;
        self.groups_form.answers_focus = true;
        self.groups.answer_choices = None;
        self.list_answer_details(None, cx);
    }

    pub(super) fn close_answer_details(&mut self, cx: &mut Context<Self>) {
        self.groups_form.answers_open = false;
        self.groups_form.answers_waiting = false;
        self.groups_form.answers_focus = false;
        cx.notify();
    }

    /// Asks for the details with the typed words in them, from the top or going on.
    pub(super) fn list_answer_details(
        &mut self,
        after: Option<MemoryCursor>,
        cx: &mut Context<Self>,
    ) {
        if !self.groups_form.answers_open {
            return;
        }
        let search = value(&self.groups_form.answers_search, cx);
        let command = self.for_this_group(GroupCommand::ListAnswerChoices { search, after });
        self.groups_form.answers_waiting = command.is_some_and(|command| sent(command, cx));
        cx.notify();
    }

    /// **Answer questions from my group**, with what it may answer and the way there.
    pub(super) fn render_answer_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let on = self.groups.federated.answer;
        let nothing_yet = on
            && self
                .groups
                .answer_ready
                .is_some_and(|ready| ready.details == 0 && !ready.paused);
        let choose = if nothing_yet {
            design::primary_button("groups-answer-choose", "Choose details", cx)
        } else {
            design::button("groups-answer-choose", "Choose details", cx)
        };
        let turn = if on { "Turn off" } else { "Turn on" };
        switch_row(
            "Answer questions from my group",
            self.groups.answer_line(),
            on,
            h_flex()
                .flex_wrap()
                .gap(t.space.compact)
                .child(
                    choose
                        .small()
                        .accessibility_label(self.answers_title())
                        .on_click(cx.listener(|view, _, _, cx| view.open_answer_details(cx))),
                )
                .child(
                    design::button("groups-federated-answer", turn, cx)
                        .small()
                        .accessibility_label(format!(
                            "Answer questions from my group: {}. {turn}",
                            if on { "on" } else { "off" },
                        ))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.switch_answering(!on, cx);
                        })),
                ),
            cx,
        )
    }

    fn switch_answering(&mut self, on: bool, cx: &mut Context<Self>) {
        let settings = FederatedSettings {
            answer: on,
            ..self.groups.federated.clone()
        };
        self.send_to_this_group(GroupCommand::SetFederated(settings), cx);
    }

    fn group_name(&self) -> String {
        self.groups
            .group
            .as_ref()
            .map_or_else(|| "your group".to_owned(), |group| group.name.clone())
    }

    fn answers_title(&self) -> String {
        format!("What may {} ask about?", self.group_name())
    }

    /// Said once, on every tab, to someone whose computer used to answer with
    /// everything and now answers with nothing until they choose.
    pub(super) fn render_answer_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.groups_form.answers_open {
            return None;
        }
        let notice = self.groups.answer_notice()?;
        let t = design::tokens(cx);
        Some(
            v_flex()
                .id("groups-answer-notice")
                .role(gpui_kit::Role::Status)
                .aria_label(notice.clone())
                .test_support()
                .w_full()
                .gap(t.space.small)
                .p(t.space.compact)
                .sovra_surface(Surface::Subtle, cx)
                .border_1()
                .border_color(cx.theme().primary)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Body, cx)
                        .child(notice),
                )
                .child(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .gap(t.space.compact)
                        .child(
                            design::primary_button(
                                "groups-answer-notice-choose",
                                "Choose details",
                                cx,
                            )
                            .small()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.send_to_this_group(GroupCommand::AnswerNoticeRead, cx);
                                view.open_answer_details(cx);
                            })),
                        )
                        .child(
                            design::button("groups-answer-notice-later", "Not now", cx)
                                .ghost()
                                .small()
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.send_to_this_group(GroupCommand::AnswerNoticeRead, cx);
                                })),
                        ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_answer_details(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let name = self.group_name();
        let line = self.groups.answer_line();
        let ticked_some = self
            .groups
            .answer_ready
            .is_some_and(|ready| ready.details > 0);
        let mut page = v_flex()
            .id("groups-answer-details")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(
                h_flex().child(
                    design::button("groups-answer-back", "Back to AI & Settings", cx)
                        .ghost()
                        .small()
                        .on_click(cx.listener(|view, _, _, cx| view.close_answer_details(cx))),
                ),
            )
            .child(heading(self.answers_title(), cx))
            .child(words(
                format!(
                    "Sovra answers {name} only with the details you tick here, in the words you see here. Your ticks stay on this computer."
                ),
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(t.space.small)
                    .child(
                        caption(line.clone(), cx)
                            .id("groups-answer-count")
                            .role(gpui_kit::Role::Status)
                            .aria_label(line)
                            .test_support()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal(),
                    )
                    .when(!self.groups.federated.answer, |row| {
                        let turn_on = if ticked_some {
                            design::primary_button("groups-answer-turn-on", "Turn on answering", cx)
                        } else {
                            design::button("groups-answer-turn-on", "Turn on answering", cx)
                        };
                        row.child(
                            turn_on.small().on_click(
                                cx.listener(|view, _, _, cx| view.switch_answering(true, cx)),
                            ),
                        )
                    }),
            )
            .child(
                Input::new(&self.groups_form.answers_search)
                    .id("groups-answer-search")
                    .aria_label("Search your saved details"),
            );
        page = match &self.groups.answer_choices {
            Some(list) if list.failed => page
                .child(
                    words("Sovra couldn't open your saved details just now.", cx)
                        .id("groups-answer-failed")
                        .test_support(),
                )
                .child(
                    h_flex().child(
                        design::button("groups-answer-retry", "Try again", cx).on_click(
                            cx.listener(|view, _, _, cx| view.list_answer_details(None, cx)),
                        ),
                    ),
                ),
            Some(list) => {
                let more = list.next.clone();
                let paused = self.groups.answer_ready.is_some_and(|ready| ready.paused);
                page.children(list.choices.is_empty().then(|| {
                    let empty = if paused {
                        "Your saved details can't be used while remembering is off. Turn on “Remember things from my chats” in Settings first."
                    } else if more.is_some() {
                        "Nothing found yet. Show more looks further back."
                    } else if list.search.is_empty() {
                        "Sovra hasn't saved any details yet. Tell it something in a chat, or under Knowledge → About you, and it appears here."
                    } else {
                        "No saved detail has those words in it."
                    };
                    words(empty, cx)
                        .id("groups-answer-empty")
                        .aria_label(empty)
                        .test_support()
                }))
                .children(
                    list.choices
                        .iter()
                        .enumerate()
                        .map(|(index, choice)| self.render_answer_choice(index, choice, cx)),
                )
                .children(more.map(|after| {
                    let waiting = self.groups_form.answers_waiting;
                    h_flex().child(
                        design::button(
                            "groups-answer-more",
                            if waiting { "Looking…" } else { "Show more" },
                            cx,
                        )
                        .small()
                        .disabled(waiting)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.list_answer_details(Some(after.clone()), cx);
                        })),
                    )
                }))
            }
            None => page.child(words("Looking through your saved details…", cx)),
        };
        page.into_any_element()
    }

    fn render_answer_choice(
        &self,
        index: usize,
        choice: &AnswerChoice,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let ticked = self.groups.federated.details.contains(&choice.id);
        let note = choice.note(ticked);
        let id = choice.id.clone();
        v_flex()
            .id(("groups-answer-choice", index))
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.hair)
            .p(t.space.compact)
            .sovra_surface(Surface::Subtle, cx)
            .child(
                Checkbox::new(("groups-answer-tick", index))
                    .cursor_pointer()
                    .w_full()
                    .label(choice.said.clone())
                    .when_some(note, |tick, note| {
                        tick.accessibility_label(format!("{}. {note}", choice.said))
                    })
                    .checked(ticked)
                    // A tick can always be taken back.
                    .disabled(choice.held_back.is_some() && !ticked)
                    .on_click(cx.listener(move |view, on: &bool, _, cx| {
                        if decline_phone_action(ON_THE_COMPUTER, cx) {
                            return;
                        }
                        view.send_to_this_group(
                            GroupCommand::SetAnswerDetail {
                                id: id.clone(),
                                on: *on,
                            },
                            cx,
                        );
                    })),
            )
            .children(note.map(|note| {
                caption(note, cx)
                    .id(("groups-answer-note", index))
                    .test_support()
                    .whitespace_normal()
            }))
            .into_any_element()
    }
}
