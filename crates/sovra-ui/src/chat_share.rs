//! "Share with group" on a chat message: one press sends a reply, or something
//! the person wrote, to a group they are in, without leaving the chat. With one
//! group the button names it; with several it opens a choice. What is sent, a
//! note or a document, is decided in `sovra_core::group::share_from_chat`.

use std::collections::{HashMap, VecDeque};

use gpui_kit::component::{ActiveTheme as _, Sizable as _, button::ButtonVariants as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};
use sovra_core::Command;
use sovra_core::chat_group::{FromGroup, ShareTo, Who};
use sovra_core::group::{GroupCommand, GroupEvent, GroupId, GroupSummary, share_from_chat};

use crate::design;
use crate::group_share_sheet::ShareItem;
use crate::models_view::caption;
use crate::shell::Shell;

/// What the chat knows about sharing with groups.
#[derive(Default)]
pub(crate) struct ChatShare {
    /// The groups to offer, the one on the Groups page first.
    groups: Vec<GroupSummary>,
    /// The message whose choice of groups is open.
    choosing: Option<String>,
    /// Messages being shared and the group each was sent to, oldest first,
    /// until that group says it is saved. A group answers in the order asked.
    waiting: VecDeque<(String, GroupId)>,
    /// Messages already shared, and the group each went to.
    shared: HashMap<String, String>,
    /// The message that could not be shared, the group it was for when it was
    /// sent, and why.
    failed: Option<(String, Option<GroupId>, String)>,
}

impl ChatShare {
    /// The groups to offer, after the Groups page has taken a group event in.
    pub(crate) fn set_groups(&mut self, groups: Vec<GroupSummary>) {
        self.groups = groups;
    }

    /// Follows how a share ended.
    pub(crate) fn apply(&mut self, event: &GroupEvent) {
        match event {
            GroupEvent::Shared {
                group, group_name, ..
            } => {
                // The events name the group but not what was shared, so the
                // oldest message waiting on that group is the one answered.
                // A share from another page to another group changes nothing.
                if let Some(place) = self.waiting.iter().position(|(_, to)| to == group) {
                    if let Some((message, _)) = self.waiting.remove(place) {
                        self.shared.insert(message, group_name.clone());
                    }
                } else if let Some((message, Some(to), _)) = &self.failed
                    && to == group
                {
                    // A problem from something else was taken for this share's
                    // answer; the share itself went through after all.
                    self.shared.insert(message.clone(), group_name.clone());
                    self.failed = None;
                }
            }
            GroupEvent::Problem(problem) => {
                if let Some((message, group)) = self.waiting.pop_front() {
                    self.failed = Some((message, Some(group), problem.message().to_owned()));
                }
            }
            _ => {}
        }
    }

    fn is_waiting(&self, message: &str) -> bool {
        self.waiting.iter().any(|(waiting, _)| waiting == message)
    }

    /// The share control for one message, or `None` when there is no group to
    /// share with or nothing to share.
    ///
    /// The buttons hold only the message's id: its words are read when one is
    /// pressed, so nothing is copied while the row is drawn.
    pub(crate) fn control(
        &self,
        message: &str,
        has_text: bool,
        index: usize,
        cx: &Context<Shell>,
    ) -> Option<AnyElement> {
        if self.groups.is_empty() || !has_text {
            return None;
        }
        let t = design::tokens(cx);
        let row = h_flex()
            .id(("share-message-row", index))
            .test_support()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.compact);
        if let Some(group) = self.shared.get(message) {
            return Some(
                row.child(
                    caption(format!("✓ Shared with {group}"), cx)
                        .id(("share-message-done", index))
                        .aria_label(format!("Shared with {group}"))
                        .test_support(),
                )
                .into_any_element(),
            );
        }
        if self.is_waiting(message) {
            return Some(row.child(caption("Sharing…", cx)).into_any_element());
        }
        let send = |group: GroupId| {
            let message = message.to_owned();
            cx.listener(move |shell: &mut Shell, _, window, cx| {
                shell.share_message_with_group(group, &message, window, cx);
            })
        };
        let sheet_message = message.to_owned();
        let mut row = match self.groups.as_slice() {
            [only] => row.child(
                design::button(
                    ("share-message", index),
                    format!("Share with {}", only.name),
                    cx,
                )
                .ghost()
                .xsmall()
                .px(t.space.compact)
                .accessibility_label(format!("Share this with your group {}", only.name))
                .tooltip("Everyone in the group gets it, and their Sovra can use it")
                .on_click(send(only.group))
                .map(design::in_sight),
            ),
            groups => {
                let choosing = self.choosing.as_deref() == Some(message);
                let toggled = message.to_owned();
                let row = row.child(
                    design::button(("share-message", index), "Share with a group", cx)
                        .ghost()
                        .xsmall()
                        .px(t.space.compact)
                        .accessibility_label("Share this with one of your groups")
                        .on_click(cx.listener(move |shell: &mut Shell, _, _, cx| {
                            let share = &mut shell.chat.share;
                            share.choosing = if share.choosing.as_deref() == Some(&toggled) {
                                None
                            } else {
                                Some(toggled.clone())
                            };
                            cx.notify();
                        }))
                        .map(design::in_sight),
                );
                if choosing {
                    row.children(groups.iter().enumerate().map(|(place, group)| {
                        design::button(
                            ("share-message-to", index * 100 + place),
                            format!("🏠 {}", group.name),
                            cx,
                        )
                        .xsmall()
                        .accessibility_label(format!("Share this with {}", group.name))
                        .on_click(send(group.group))
                        .map(design::in_sight)
                    }))
                } else {
                    row
                }
            }
        };
        row = row.child(
            design::button(("share-message-sheet", index), "Share…", cx)
                .ghost()
                .xsmall()
                .px(t.space.compact)
                .accessibility_label("Choose group, circle, or person to share this message with")
                .on_click(cx.listener(move |shell: &mut Shell, _, window, cx| {
                    if let Some(text) =
                        crate::chat_view::message_words(&shell.state, &sheet_message)
                    {
                        let item = ShareItem::ChatMessage {
                            message_id: sheet_message.clone(),
                            text,
                            as_document: false,
                            from: shell.mark_of_message(&sheet_message),
                        };
                        shell.open_share_sheet(item, window, cx);
                    }
                })),
        );
        if let Some((failed, _, why)) = &self.failed
            && failed == message
        {
            row = row.child(
                caption(format!("Couldn't share: {why}"), cx)
                    .id(("share-message-failed", index))
                    .aria_label(format!("Couldn't share: {why}"))
                    .test_support()
                    .text_color(cx.theme().danger),
            );
        }
        Some(row.into_any_element())
    }
}

impl Shell {
    /// Shares the chat message `message` with `group`: its words are looked up
    /// now, as the reader sees them (without the hidden memory references). One that was
    /// written with what not everyone there has seen opens the sheet, which says so.
    pub(crate) fn share_message_with_group(
        &mut self,
        group: GroupId,
        message: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(text) = crate::chat_view::message_words(&self.state, message) else {
            return;
        };
        let from = self.mark_of_message(message);
        let to = ShareTo {
            group,
            who: Who::Everyone,
        };
        if !to.have_seen(from) {
            self.chat.share.choosing = None;
            let item = ShareItem::ChatMessage {
                message_id: message.to_owned(),
                as_document: matches!(
                    share_from_chat(&text, message),
                    GroupCommand::ShareArtifact { .. }
                ),
                text,
                from,
            };
            self.share_sheet.open_for(item, Some(to), window, cx);
            return;
        }
        self.share_with_group(group, message, &text, cx);
    }

    /// What the message can hold of a group.
    fn mark_of_message(&self, message: &str) -> Option<FromGroup> {
        let index = (self.state.messages.iter()).rposition(|known| known.id == message)?;
        self.state.from_group_at(index)
    }

    /// Sends one chat message to `group` and waits to hear it was saved there.
    pub(crate) fn share_with_group(
        &mut self,
        group: GroupId,
        message: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let share = &mut self.chat.share;
        share.choosing = None;
        // Already on its way: a second press must not share it twice.
        if share.is_waiting(message) {
            cx.notify();
            return;
        }
        let command = GroupCommand::In {
            group,
            command: Box::new(share_from_chat(text, message)),
        };
        let sent = cx
            .global::<crate::RuntimeClient>()
            .0
            .send(Command::Group(command))
            .is_ok();
        let share = &mut self.chat.share;
        if sent {
            share.waiting.push_back((message.to_owned(), group));
            if share
                .failed
                .as_ref()
                .is_some_and(|(failed, ..)| failed == message)
            {
                share.failed = None;
            }
        } else {
            share.failed = Some((
                message.to_owned(),
                None,
                "Sovra is busy. Try again in a moment.".to_owned(),
            ));
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::group::GroupProblem;

    const GROUP_A: GroupId = GroupId([1; 32]);
    const GROUP_B: GroupId = GroupId([2; 32]);
    const GROUP_C: GroupId = GroupId([3; 32]);

    fn shared(group: GroupId, name: &str) -> GroupEvent {
        GroupEvent::Shared {
            group,
            group_name: name.to_owned(),
            request_id: None,
        }
    }

    /// Regression (10.31): one slot matched every answer to the newest share.
    #[test]
    fn two_shares_in_flight_are_each_answered_by_their_own_group() {
        let (family, work) = (GROUP_A, GROUP_B);
        let mut share = ChatShare::default();
        share.waiting.push_back(("a".into(), family));
        share.waiting.push_back(("b".into(), work));
        share.waiting.push_back(("c".into(), family));

        // A share from another page, to a group nothing here waits on.
        share.apply(&shared(GROUP_C, "Elsewhere"));
        assert_eq!(share.shared.len(), 0);
        assert_eq!(share.waiting.len(), 3);

        share.apply(&shared(work, "Work"));
        assert_eq!(share.shared.get("b").map(String::as_str), Some("Work"));
        assert!(share.is_waiting("a") && share.is_waiting("c"));

        // The same group answers in the order it was asked.
        share.apply(&shared(family, "Family"));
        assert_eq!(share.shared.get("a").map(String::as_str), Some("Family"));
        assert!(share.is_waiting("c"));
        share.apply(&shared(family, "Family"));
        assert_eq!(share.shared.get("c").map(String::as_str), Some("Family"));
        assert_eq!(share.waiting.len(), 0);
    }

    #[test]
    fn a_share_that_lands_after_an_unrelated_problem_is_shown_as_shared() {
        let mut share = ChatShare::default();
        share.waiting.push_back(("a".into(), GROUP_A));
        share.apply(&GroupEvent::Problem(GroupProblem::Unreachable));
        assert!(matches!(&share.failed, Some((message, Some(_), _)) if message == "a"));
        // Another group's answer does not clear it; its own group's does.
        share.apply(&shared(GROUP_B, "Work"));
        assert!(share.failed.is_some());
        share.apply(&shared(GROUP_A, "Family"));
        assert_eq!(share.failed, None);
        assert_eq!(share.shared.get("a").map(String::as_str), Some("Family"));
    }
}
