//! The group the open chat uses. It is always shown beside the message box while this
//! computer is in a group, and chosen in a list that takes the chat's place, as the
//! list of models does, so it fits the smallest window. When another group has
//! something about a question, the offer stands above the box.
//!
//! What a choice means is decided in `sovra_core::chat_group`.

use gpui_kit::component::{
    Icon, IconName, Selectable as _, Sizable as _, button::ButtonVariants as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement, Role, ScrollHandle, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div,
};
use sovra_core::WorkspaceState;
use sovra_core::chat_group::{ChatFor, FromGroup, JUST_ME, NamedGroup};
use sovra_core::group::{GroupId, GroupSummary};

use crate::design::{self, SovraStyled as _, TextRole};
use crate::remote_control_view::{decline_phone_action, is_remote_input};
use crate::shell::Shell;

/// A phone does not show which group a chat uses, so it does not change it either.
const ON_THE_COMPUTER: &str = "Choose which group this chat uses on the computer.";
const NO_GROUP: &str = "This computer isn't in a group yet. Open Groups to start one or join one.";
/// The chat was moved into the project, or another chat there was first.
const KEPT_FROM_PROJECT: &str = "This chat was set to another group than its project is for. Until you choose, it uses neither group and nothing from the project.";
/// How many groups an offer names on buttons. The list has the rest.
const OFFERED: usize = 3;

/// What Just me means here. Borrowing an AI is a choice of its own, made in Groups, and
/// a computer that has none hands the chat to the computer that lends one.
fn just_me_means(state: &WorkspaceState) -> &'static str {
    let project = state.chat_project();
    if project.and_then(FromGroup::of_project).is_some() {
        "No group's notes are used and no group is asked. What is in this project is still read."
    } else if project.is_none() && state.group_can_answer && !state.has_active_llm {
        "Nothing your groups share is used. This computer has no AI, so the group that lends you one sees your words and answers."
    } else {
        "Nothing your groups share is used, and no group is asked."
    }
}

fn means(group: &str) -> String {
    format!("This chat can use the notes and documents {group} shares.")
}

/// The open list of groups. It holds only where it is scrolled to and the keyboard.
pub(crate) struct ChatGroupPicker {
    scroll: ScrollHandle,
    focus: FocusHandle,
}

impl ChatGroupPicker {
    fn render(&self, shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
        let t = design::tokens(cx);
        let state = &shell.state;
        let current = state.chat_group().map(|group| group.group);
        let chosen = !state.chat_is_kept_from_its_project();
        let choices: Vec<NamedGroup> = state.chat_group_choices().cloned().collect();
        let status = "Whose notes can this chat use?";
        let note = match (state.chat_project(), state.chat_project_is_for()) {
            (_, Some(group)) => Some(format!(
                "This project is for {group}, so its chats can't use another group. To ask another group, start a chat outside this project."
            )),
            (Some(_), None) if choices.is_empty() => Some(format!(
                "The chats of this project stay {JUST_ME}: it came from a group that Sovra can't name or that this computer has left, or it was shared with two groups."
            )),
            (Some(project), None)
                if project.for_group.is_none() && project.shared_places.is_empty() =>
            Some(
                "A project is for one group at most. Once a chat here uses a group's notes, the project is for that group."
                    .to_owned(),
            ),
            _ => None,
        };
        let just_me = row(
            None,
            JUST_ME,
            just_me_means(state).to_owned(),
            chosen && current.is_none(),
            cx,
        );
        let groups: Vec<AnyElement> = choices
            .iter()
            .enumerate()
            .map(|(index, group)| {
                row(
                    Some((index, group.group)),
                    &group.name,
                    means(&group.name),
                    current == Some(group.group),
                    cx,
                )
            })
            .collect();
        let list = v_flex()
            .id("chat-groups")
            .test_support()
            .role(Role::RadioGroup)
            .aria_label(status)
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.hair)
            .child(just_me)
            .children(groups)
            .children(note.map(|note| said("chat-group-note", note, cx)))
            .child(said(
                "chat-group-asking",
                "Your question goes to a group's other computers only when the chat uses that group and “Ask this group from my chats” is on for it in Groups.".to_owned(),
                cx,
            ));
        v_flex()
            .id("chat-group-picker")
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .min_w_0()
            .min_h_0()
            .max_w(t.chat.column_width)
            .mx_auto()
            .p(t.space.small)
            .gap(t.space.small)
            .capture_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    shell.close_chat_groups(window, cx);
                }
            }))
            .child(
                h_flex()
                    .w_full()
                    .flex_shrink_0()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Body, cx)
                            .child(status),
                    )
                    .child(
                        design::button("chat-group-cancel", "Cancel", cx)
                            .ghost()
                            .flex_shrink_0()
                            .accessibility_label("Keep this chat as it is")
                            .on_click(cx.listener(|shell, _, window, cx| {
                                shell.close_chat_groups(window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .id("chat-group-scroll")
                    .test_support()
                    .role(Role::ScrollView)
                    .aria_label("Just me and your groups")
                    .w_full()
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(list),
            )
            .into_any_element()
    }
}

fn said(id: &'static str, words: String, cx: &Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    div()
        .id(id)
        .test_support()
        .role(Role::Note)
        .aria_label(words.clone())
        .w_full()
        .min_w_0()
        .p(t.space.small)
        .whitespace_normal()
        .sovra_text(TextRole::Caption, cx)
        .text_color(t.text_secondary)
        .child(words)
        .into_any_element()
}

/// One choice. `group` is `None` for Just me.
fn row(
    group: Option<(usize, GroupId)>,
    name: &str,
    means: String,
    current: bool,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let id = group.map_or("chat-group-just-me".to_owned(), |(index, _)| {
        format!("chat-group-{index}")
    });
    let group = group.map(|(_, group)| group);
    design::in_sight(
        design::button(id, "", cx)
            .ghost()
            .w_full()
            .h_auto()
            .flex_shrink_0()
            .py(t.space.small)
            .selected(current)
            .toggled(current)
            .accessibility_label(format!("{name}. {means}"))
            .child(
                design::row_line(cx)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().whitespace_normal().child(name.to_owned()))
                            .child(
                                div()
                                    .whitespace_normal()
                                    .sovra_text(TextRole::Caption, cx)
                                    .text_color(t.text_secondary)
                                    .child(means),
                            ),
                    )
                    .children(current.then(|| Icon::new(IconName::Check).small())),
            )
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.use_group_in_chat(group, cx);
                shell.close_chat_groups(window, cx);
            })),
    )
    .into_any_element()
}

/// Which group this chat uses, and the way to change it. Nothing for a computer that
/// is in no group.
pub(crate) fn chip(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    if shell.state.chat_groups.mine().is_empty() {
        return None;
    }
    let t = design::tokens(cx);
    let state = &shell.state;
    // The chip of the message box: a quiet word, then the name that counts.
    let (lead, shown, spoken) = if let Some(group) = state.chat_group() {
        let name = &group.name;
        (
            Some("Uses"),
            name.clone(),
            format!("{} Press to change", means(name)),
        )
    } else if state.chat_is_kept_from_its_project() {
        let choose = match state.chat_project_is_for() {
            Some(group) => format!("Choose {group} or {JUST_ME}"),
            None => format!("Choose {JUST_ME}"),
        };
        let spoken = format!("{choose}. {KEPT_FROM_PROJECT}");
        (None, choose, spoken)
    } else {
        (
            None,
            JUST_ME.to_owned(),
            format!(
                "{JUST_ME}. {} Press to choose a group",
                just_me_means(state)
            ),
        )
    };
    Some(
        design::message_chip_button(
            "chat-group-chip",
            design::ChipKind::To,
            lead,
            shown,
            shell.chat_group_picker.is_some(),
            cx,
        )
        .accessibility_label(spoken.clone())
        .tooltip(spoken)
        .when(shell.short_window, |chip| {
            chip.h(t.layout.compact_control_height)
                .min_h(t.layout.compact_control_height)
        })
        .on_click(cx.listener(|shell, _, window, cx| shell.choose_chat_group(window, cx)))
        .into_any_element(),
    )
}

/// A line that stands above the message box, with its buttons after it. It is said when it
/// appears: nothing else on the page has changed.
fn above_the_box(
    id: &'static str,
    words_id: &'static str,
    said: String,
    short: bool,
    cx: &Context<Shell>,
) -> impl ParentElement + IntoElement + use<> {
    let t = design::tokens(cx);
    let words = div()
        .id(words_id)
        .test_support()
        .role(Role::Status)
        .aria_label(said.clone());
    h_flex()
        .id(id)
        .test_support()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(if short { t.space.hair } else { t.space.compact })
        .child(
            design::announced(words)
                .min_w_0()
                .sovra_text(TextRole::Caption, cx)
                .map(|line| {
                    if short {
                        line.w_full().truncate()
                    } else {
                        line.whitespace_normal()
                    }
                })
                .child(said),
        )
}

/// Above the message box: why the group of this chat was not asked, or the offer of one.
pub(crate) fn notice(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let Some(why) = shell.state.group_not_asked() else {
        return offer(shell, cx);
    };
    let close = design::button("chat-group-not-asked-close", "Close", cx)
        .small()
        .ghost()
        .accessibility_label("Close this note")
        .on_click(cx.listener(|shell, _, window, cx| {
            shell.state.close_group_not_asked();
            shell.return_to_message_box(window, cx);
            shell.refresh(cx);
        }));
    let (id, words_id) = ("chat-group-not-asked", "chat-group-not-asked-words");
    let line = above_the_box(id, words_id, why, shell.short_window, cx);
    Some(line.child(close).into_any_element())
}

/// "Family has something about this", until it is answered.
fn offer(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let state = &shell.state;
    let offer = state.group_offer()?;
    let short = shell.short_window;
    let (headline, taken) = (offer.headline(), offer.taken);
    let groups = offer.groups.clone();
    let can_ask = state.question_to_ask_again().is_some();
    let said = if taken && !can_ask {
        format!("{headline} You can ask again when this answer is finished.")
    } else {
        headline
    };
    let only_one = groups.len() == 1;
    let more = groups.len() > OFFERED;
    let uses: Vec<_> = if taken {
        Vec::new()
    } else {
        groups
            .into_iter()
            .take(OFFERED)
            .enumerate()
            .map(|(index, NamedGroup { group, name })| {
                let shown = if only_one {
                    "Use it".to_owned()
                } else {
                    format!("Use {name}")
                };
                design::button(("chat-group-use", index), shown, cx)
                    .small()
                    .accessibility_label(format!("Use what {name} shares in this chat"))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.use_group_in_chat(Some(group), cx);
                        shell.return_to_message_box(window, cx);
                    }))
            })
            .collect::<Vec<_>>()
    };
    Some(
        above_the_box(
            "chat-group-offer",
            "chat-group-offer-words",
            said,
            short,
            cx,
        )
        .children(uses)
        .children((more && !taken).then(|| {
            design::button("chat-group-more", "More groups", cx)
                .small()
                .ghost()
                .on_click(cx.listener(|shell, _, window, cx| shell.choose_chat_group(window, cx)))
        }))
        .children(can_ask.then(|| {
            design::button("chat-group-ask-again", "Ask again", cx)
                .small()
                .accessibility_label("Ask the same question again with this group")
                .on_click(
                    cx.listener(|shell, _, window, cx| shell.ask_again_with_group(window, cx)),
                )
        }))
        .child(
            design::button(
                "chat-group-dismiss",
                if taken { "Close" } else { "Not now" },
                cx,
            )
            .small()
            .ghost()
            .accessibility_label(if taken {
                "Close this note"
            } else {
                "Not now. This chat stays just me"
            })
            .on_click(cx.listener(|shell, _, window, cx| {
                if decline_phone_action(ON_THE_COMPUTER, cx) {
                    return;
                }
                shell.state.dismiss_group_offer();
                shell.persist_active_thread(cx);
                shell.return_to_message_box(window, cx);
                shell.refresh(cx);
            })),
        )
        .into_any_element(),
    )
}

impl Shell {
    /// What stands in the chat's place: a list to choose from, or the chat itself.
    pub(crate) fn chat_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(picker) = &self.chat_model_picker {
            picker.render(self, cx).into_any_element()
        } else if let Some(picker) = &self.chat_group_picker {
            picker.render(self, cx)
        } else {
            crate::chat_view::render_chat_column(self, cx).into_any_element()
        }
    }

    /// Takes the groups this computer is in now. Gives back the chats to save, which
    /// were for a group it left.
    pub(crate) fn take_my_groups(&mut self, groups: &[GroupSummary]) -> Vec<String> {
        self.state.set_my_groups(
            groups
                .iter()
                .map(|group| NamedGroup {
                    group: group.group,
                    name: group.name.clone(),
                })
                .collect(),
        )
    }

    /// Opens the list of groups over the chat.
    pub(crate) fn choose_chat_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if decline_phone_action(ON_THE_COMPUTER, cx) {
            return;
        }
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        self.chat_model_picker = None;
        self.chat_group_picker = Some(ChatGroupPicker {
            scroll: ScrollHandle::new(),
            focus,
        });
        cx.notify();
    }

    fn close_chat_groups(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chat_group_picker = None;
        self.return_to_message_box(window, cx);
        cx.notify();
    }

    /// Sets the group the open chat uses and keeps it with the chat. `None` is Just me.
    fn use_group_in_chat(&mut self, group: Option<GroupId>, cx: &mut Context<Self>) {
        if decline_phone_action(ON_THE_COMPUTER, cx) || !self.state.choose_chat_group(group) {
            return;
        }
        self.persist_active_thread(cx);
        self.refresh(cx);
    }

    /// Sends the question the offer was about once more. It is a new message: the first
    /// answer stays where it is, and nothing is asked again without this press.
    fn ask_again_with_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if decline_phone_action(ON_THE_COMPUTER, cx) {
            return;
        }
        if let Some(question) = self.state.question_to_ask_again() {
            self.send_prompt_text(&question, window, cx);
            self.return_to_message_box(window, cx);
        }
    }

    /// `/chat-group`, and its button on Skills: the list for the open chat, or the
    /// named choice at once.
    pub(crate) fn chat_group_shortcut(
        &mut self,
        words: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if is_remote_input(cx) {
            decline_phone_action(ON_THE_COMPUTER, cx);
            return;
        }
        self.clear_composer(window, cx);
        if !self.state.showing_chat() {
            let open = self.state.session_id.clone();
            self.select_thread(&open, cx);
        }
        self.show_message_box(cx);
        let said = if self.state.chat_groups.mine().is_empty() {
            Some(NO_GROUP.to_owned())
        } else if words.trim().is_empty() {
            self.choose_chat_group(window, cx);
            None
        } else if let Some(choice) = self.state.chat_group_called(words) {
            let group = match choice {
                ChatFor::Group(group) => Some(group),
                ChatFor::JustMe | ChatFor::Unchosen => None,
            };
            self.use_group_in_chat(group, cx);
            Some(self.state.chat_group().map_or_else(
                || format!("This chat is {JUST_ME}. {}", just_me_means(&self.state)),
                |group| means(&group.name),
            ))
        } else {
            self.choose_chat_group(window, cx);
            None
        };
        if let Some(said) = said {
            self.say_taken(said, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use async_channel::{Receiver, Sender};
    use gpui_kit::component::{Root, Theme, ThemeMode};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AppContext as _, Bounds, Entity, Pixels, ScrollDelta, TestAppContext, Window, WindowHandle,
        point, px, size,
    };
    use sovra_core::chat_group::{ChatFor, ChatGroupEvent};
    use sovra_core::group::{GroupEvent, GroupId, GroupSummary, Role};
    use sovra_core::{Command, Event, NavTab};
    use sovra_runtime::Client;

    use crate::design;
    use crate::shell::Shell;

    const FAMILY: GroupId = GroupId([1; 32]);
    const WORK: GroupId = GroupId([2; 32]);
    const QUESTION: &str = "When is the boiler serviced?";

    struct Desk {
        shell: Entity<Shell>,
        window: WindowHandle<Root>,
        commands: Receiver<Command>,
        events: Sender<Event>,
    }

    fn in_groups(names: &[(GroupId, &str)]) -> Event {
        Event::Group(Box::new(GroupEvent::Memberships(
            names
                .iter()
                .map(|(group, name)| GroupSummary {
                    group: *group,
                    name: (*name).into(),
                    people: 2,
                    you: "Dad".into(),
                    shown: *group == FAMILY,
                    new: 0,
                    role: Role::Admin,
                    can_share: true,
                    can_borrow_ai: false,
                    online_peers: 0,
                    total_peers: 1,
                    circles: Vec::new(),
                    others: Vec::new(),
                })
                .collect(),
        )))
    }

    impl Desk {
        fn open(width: f32, height: f32, cx: &mut TestAppContext) -> Self {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| crate::init(client, cx));
            let mut held = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| Shell::new(0, window, cx));
                held = Some(shell.clone());
                Root::new(shell, window, cx)
            });
            Self {
                shell: held.expect("the shell was built"),
                window,
                commands,
                events,
            }
        }

        fn in_two_groups(width: f32, height: f32, cx: &mut TestAppContext) -> Self {
            let desk = Self::open(width, height, cx);
            desk.tell(in_groups(&[(FAMILY, "Family"), (WORK, "Work")]), cx);
            desk
        }

        fn tell(&self, event: Event, cx: &mut TestAppContext) {
            self.events.send_blocking(event).expect("the shell listens");
            cx.run_until_parked();
            // Events that come close together are taken in at once, a frame later.
            (cx.executor()).advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
        }

        fn act<T>(
            &self,
            cx: &mut TestAppContext,
            act: impl FnOnce(&mut Window, &mut gpui_kit::App) -> T,
        ) -> T {
            let done = cx
                .update_window(self.window.into(), |_, window, cx| {
                    window.render_frame(cx);
                    let done = act(window, cx);
                    window.render_frame(cx);
                    done
                })
                .expect("the window is open");
            cx.run_until_parked();
            done
        }

        fn click(&self, id: impl Into<gpui_kit::ElementId>, cx: &mut TestAppContext) {
            let id = id.into();
            self.act(cx, |window, cx| window.click(id, cx));
        }

        /// The words of a part of the window, or `None` when it is not there.
        fn label(&self, id: &'static str, cx: &mut TestAppContext) -> Option<String> {
            self.act(cx, |window, _| {
                window
                    .try_find(id)
                    .map(|part| part.label().unwrap_or_default().to_string())
            })
        }

        fn send(&self, words: &str, cx: &mut TestAppContext) {
            let shell = self.shell.clone();
            self.act(cx, |window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.fill_composer_draft(words, window, cx);
                    shell.submit_composer(window, cx);
                });
            });
        }

        /// What the last message said the chat is for, and the chats saved since the last look.
        fn sent(&self) -> (Option<ChatFor>, Vec<ChatFor>) {
            let (mut asked, mut saved) = (None, Vec::new());
            while let Ok(command) = self.commands.try_recv() {
                match command {
                    Command::RunPrompt { context, .. } => {
                        asked = context.map(|context| context.chat_for());
                    }
                    Command::SaveChatThread { thread } => saved.push(thread.chat_for),
                    _ => {}
                }
            }
            (asked, saved)
        }

        fn found(&self, groups: &[GroupId], cx: &mut TestAppContext) {
            let (session_id, message) = self.act(cx, |_, cx| {
                let state = &self.shell.read(cx).state;
                let last = state.messages.iter().rfind(|one| one.text == QUESTION);
                (state.session_id.clone(), last.map(|one| one.id.clone()))
            });
            let groups = groups.to_vec();
            self.tell(
                Event::ChatGroup(ChatGroupEvent::Found {
                    session_id,
                    message,
                    groups,
                }),
                cx,
            );
        }

        /// The latest question was not sent to the computers of `group`.
        fn not_asked(&self, group: GroupId, cx: &mut TestAppContext) {
            let (session_id, message) = self.act(cx, |_, cx| {
                let state = &self.shell.read(cx).state;
                let last =
                    (state.messages.iter()).rfind(|one| one.role == sovra_core::MessageRole::User);
                (state.session_id.clone(), last.map(|one| one.id.clone()))
            });
            self.tell(
                Event::ChatGroup(ChatGroupEvent::NotAsked {
                    session_id,
                    message,
                    group,
                }),
                cx,
            );
        }

        fn answered(&self, cx: &mut TestAppContext) {
            let session_id = self.act(cx, |_, cx| self.shell.read(cx).state.session_id.clone());
            self.tell(
                Event::AgentChunk {
                    session_id: session_id.clone(),
                    text: "I don't know.".into(),
                },
                cx,
            );
            self.tell(Event::AgentCompleted { session_id }, cx);
        }
    }

    #[gpui_kit::test]
    fn the_choice_is_seen_made_kept_with_its_chat_and_taken_back(cx: &mut TestAppContext) {
        let desk = Desk::open(1280., 820., cx);
        assert_eq!(desk.label("chat-group-chip", cx), None, "in no group");
        desk.tell(in_groups(&[(FAMILY, "Family"), (WORK, "Work")]), cx);
        let chip =
            |cx: &mut TestAppContext| desk.label("chat-group-chip", cx).expect("always there");
        assert!(chip(cx).starts_with("Just me."), "{}", chip(cx));
        desk.send(QUESTION, cx);
        assert_eq!(desk.sent().0, Some(ChatFor::Unchosen));
        desk.answered(cx);

        desk.click("chat-group-chip", cx);
        let says =
            |id: &'static str, cx: &mut TestAppContext| desk.label(id, cx).unwrap_or_default();
        assert!(says("chat-group-just-me", cx).starts_with("Just me."));
        assert!(says("chat-group-0", cx).starts_with("Family."));
        assert!(says("chat-group-1", cx).starts_with("Work."));
        desk.click("chat-group-0", cx);
        assert!(chip(cx).contains("Family"), "{}", chip(cx));
        assert!(
            desk.sent().1.contains(&ChatFor::Group(FAMILY)),
            "the choice is saved with the chat at once"
        );
        desk.send(QUESTION, cx);
        assert_eq!(desk.sent().0, Some(ChatFor::Group(FAMILY)));
        desk.answered(cx);

        // Another chat starts as Just me, and this one is still for Family.
        let family = desk.act(cx, |_, cx| desk.shell.read(cx).state.session_id.clone());
        desk.click("chat-new-btn", cx);
        assert!(chip(cx).starts_with("Just me."), "{}", chip(cx));
        desk.act(cx, |_, cx| {
            desk.shell
                .update(cx, |shell, cx| shell.select_thread(&family, cx));
        });
        assert!(chip(cx).contains("Family"), "{}", chip(cx));

        desk.click("chat-group-chip", cx);
        desk.click("chat-group-just-me", cx);
        assert!(chip(cx).starts_with("Just me."), "{}", chip(cx));
        desk.sent();
        desk.send(QUESTION, cx);
        assert_eq!(desk.sent().0, Some(ChatFor::JustMe));
    }

    #[gpui_kit::test]
    fn leaving_a_group_makes_its_chats_just_me_and_saves_them(cx: &mut TestAppContext) {
        let desk = Desk::in_two_groups(1280., 820., cx);
        desk.send(QUESTION, cx);
        desk.answered(cx);
        desk.click("chat-group-chip", cx);
        desk.click("chat-group-0", cx);
        desk.sent();
        desk.tell(in_groups(&[(WORK, "Work")]), cx);
        let chip = desk.label("chat-group-chip", cx).unwrap_or_default();
        assert!(chip.starts_with("Just me."), "{chip}");
        assert_eq!(desk.sent().1, [ChatFor::Unchosen]);
        desk.tell(in_groups(&[]), cx);
        assert_eq!(desk.label("chat-group-chip", cx), None);
    }

    /// One task that an AI wrote in a chat for Family, and two that are for no group.
    fn with_tasks(desk: &Desk, cx: &mut TestAppContext) {
        let zone = sovra_core::LocalZone::utc();
        let at = sovra_core::Timestamp(1);
        let mut book = sovra_core::ScheduleBook::default();
        for (name, asks) in [
            ("Boiler", "Say: on 12 March"),
            ("Plants", "Water them"),
            ("Bills", "List them"),
        ] {
            sovra_core::create_in_book(&mut book, name, "every day at 9", asks, None, at, &zone)
                .expect("a daily task");
        }
        let boiler = (book.schedules.iter_mut()).find(|item| item.name == "Boiler");
        boiler.expect("the first task").from_group = Some(sovra_core::chat_group::FromGroup {
            group: FAMILY,
            seen_by: sovra_core::chat_group::SeenBy::Everyone,
        });
        desk.tell(
            Event::Schedule(sovra_core::snapshot_event(&book, &zone)),
            cx,
        );
    }

    /// The row of a task on the Schedules page, scrolled to: what it says about a new
    /// chat, and the name of its button.
    fn row(desk: &Desk, task: &str, cx: &mut TestAppContext) -> (usize, Option<String>, String) {
        desk.act(cx, |window, cx| {
            desk.shell
                .update(cx, |shell, cx| shell.select_tab(NavTab::Schedules, cx));
            window.render_frame(cx);
            let tasks = &desk.shell.read(cx).state.schedules;
            let index = (tasks.iter().position(|item| item.name == task)).expect("listed");
            for _ in 0..3 {
                let pane = window.find("sovra-schedules-view").bounds();
                let button = window.find(("schedule-run", index)).bounds();
                let delta = pane.center().y - button.center().y;
                let delta = ScrollDelta::Pixels(point(px(0.), delta));
                window.scroll("sovra-schedules-view", delta, cx);
                window.render_frame(cx);
            }
            let label = |id: (&'static str, usize)| {
                (window.try_find(id)).map(|part| part.label().unwrap_or_default().to_string())
            };
            let button = label(("schedule-run", index)).expect("it can run in a chat");
            (index, label(("schedule-new-chat", index)), button)
        })
    }

    #[gpui_kit::test]
    fn run_in_chat_says_and_opens_a_new_chat_where_the_open_one_is_not_the_place(
        cx: &mut TestAppContext,
    ) {
        for (width, height, scale) in [(1280., 820., 100), (640., 420., 200), (2560., 1440., 100)] {
            let desk = Desk::in_two_groups(width, height, cx);
            cx.update(|cx| {
                design::set_interface_scale(
                    sovra_core::models::InterfaceScale::from_percent(scale),
                    cx,
                );
            });
            with_tasks(&desk, cx);
            let session = |cx: &mut TestAppContext| {
                desk.act(cx, |_, cx| desk.shell.read(cx).state.session_id.clone())
            };
            // Just me: an ordinary task is asked there, as ever.
            let (plants, new_chat, button) = row(&desk, "Plants", cx);
            assert_eq!(
                (new_chat, button.as_str()),
                (None, "Run schedule now in chat")
            );
            let open = session(cx);
            desk.click(("schedule-run", plants), cx);
            assert_eq!(
                (session(cx), desk.sent().0),
                (open.clone(), Some(ChatFor::Unchosen))
            );
            desk.answered(cx);

            // The same chat is for Work now. Its words stay where they were typed.
            desk.act(cx, |window, cx| {
                desk.shell.update(cx, |shell, cx| {
                    assert!(shell.state.choose_chat_group(Some(WORK)));
                    shell.fill_composer_draft("half a question", window, cx);
                });
            });
            assert!(
                row(&desk, "Plants", cx).1.is_some(),
                "not in Work's chat either"
            );
            let (boiler, new_chat, button) = row(&desk, "Boiler", cx);
            let says = new_chat.expect("it says what happens");
            assert!(says.contains("a new chat for Family"), "{says}");
            assert_eq!(button, "Run schedule now in a new chat");
            desk.act(cx, |window, _| {
                let bounds = window.find(("schedule-new-chat", boiler)).bounds();
                assert!(
                    bounds.left() >= px(0.) && bounds.right() <= px(width),
                    "{bounds:?}"
                );
            });
            desk.sent();
            desk.click(("schedule-run", boiler), cx);
            let family = session(cx);
            assert_ne!(family, open);
            assert_eq!(desk.sent().0, Some(ChatFor::Group(FAMILY)));
            desk.act(cx, |_, cx| {
                let state = &desk.shell.read(cx).state;
                assert_eq!(state.active_tab, NavTab::Chat);
                assert_eq!(
                    state.chat_group().map(|group| group.name.as_str()),
                    Some("Family")
                );
                let before = state.threads.iter().find(|thread| thread.id == open);
                let before = before.expect("the chat for Work is still there");
                assert_eq!(before.chat_for, ChatFor::Group(WORK));
                assert!(!format!("{:?}", before.messages).contains("12 March"));
            });
            desk.answered(cx);
            desk.act(cx, |window, cx| {
                desk.shell
                    .update(cx, |shell, cx| shell.select_thread(&open, cx));
                window.render_frame(cx);
                let typed = desk.shell.read(cx).composer_input.read(cx).value();
                assert_eq!(typed.as_ref(), "half a question");
            });

            // An empty chat that was set to Work is not used either.
            desk.act(cx, |window, cx| {
                desk.shell.update(cx, |shell, cx| {
                    shell.open_empty_chat(window, cx);
                    assert!(shell.state.choose_chat_group(Some(WORK)));
                });
            });
            let empty = session(cx);
            desk.sent();
            let (bills, ..) = row(&desk, "Bills", cx);
            desk.click(("schedule-run", bills), cx);
            assert_ne!(session(cx), empty);
            assert_eq!(desk.sent().0, Some(ChatFor::Unchosen));
        }
    }

    /// An empty chat is in no list, so what was typed there must come back by itself.
    #[gpui_kit::test]
    fn a_task_leaves_an_empty_chat_with_half_a_question_alone(cx: &mut TestAppContext) {
        let desk = Desk::in_two_groups(1280., 820., cx);
        with_tasks(&desk, cx);
        let open = |cx: &mut TestAppContext| {
            desk.act(cx, |window, cx| {
                window.render_frame(cx);
                let shell = desk.shell.read(cx);
                let typed = shell.composer_input.read(cx).value().to_string();
                (shell.state.session_id.clone(), typed)
            })
        };
        let (empty, _) = open(cx);
        desk.act(cx, |window, cx| {
            desk.shell.update(cx, |shell, cx| {
                shell.fill_composer_draft("half a question", window, cx);
            });
        });
        // Twice: the second task is run from the chat of the first.
        let mut chats = vec![empty.clone()];
        for task in ["Boiler", "Bills"] {
            desk.sent();
            let (index, new_chat, _) = row(&desk, task, cx);
            assert!(
                new_chat.is_some(),
                "{task}: it says that it opens a new chat"
            );
            desk.click(("schedule-run", index), cx);
            let (chat, typed) = open(cx);
            assert!(!chats.contains(&chat), "{task} has a chat of its own");
            assert_eq!(typed, "");
            chats.push(chat);
            desk.answered(cx);
        }
        desk.act(cx, |_, cx| {
            let shell = desk.shell.read(cx);
            let before = (shell.state.threads.iter()).find(|thread| thread.id == empty);
            let before = before.expect("still there");
            assert!(before.is_untouched_draft());
            assert_eq!(before.chat_for, ChatFor::Unchosen, "not for Family");
            assert_eq!(shell.draft_of(&empty), Some("half a question"));
        });
        desk.click("chat-new-btn", cx);
        assert_eq!(open(cx), (empty.clone(), "half a question".to_owned()));
        // From there New chat starts afresh, as it always did.
        desk.click("chat-new-btn", cx);
        assert_eq!(open(cx), (empty, String::new()));
    }

    /// A project is for one group at most. The choice says so, offers only that group,
    /// and says what a chat that was set to another one reads.
    #[gpui_kit::test]
    fn the_chats_of_a_project_offer_only_its_group_and_say_why(cx: &mut TestAppContext) {
        let desk = Desk::in_two_groups(1280., 820., cx);
        desk.send(QUESTION, cx);
        desk.answered(cx);
        let chat = desk.act(cx, |_, cx| desk.shell.read(cx).state.session_id.clone());
        let at = sovra_core::Timestamp(1);
        let mut book = sovra_core::projects::ProjectBook::default();
        book.create("house", "House", at).expect("created");
        book.add_chat("house", &chat, at).expect("added");
        let projects = |book: &sovra_core::projects::ProjectBook, cx: &mut TestAppContext| {
            desk.act(cx, |_, cx| {
                desk.shell.update(cx, |shell, cx| {
                    shell.state.projects.book = book.clone();
                    cx.notify();
                });
            });
        };
        let note = |cx: &mut TestAppContext| {
            desk.click("chat-group-chip", cx);
            let note = desk.label("chat-group-note", cx).unwrap_or_default();
            let rows = ["chat-group-0", "chat-group-1"].map(|id| desk.label(id, cx));
            desk.act(cx, |window, cx| window.press("escape", cx));
            (note, rows.map(|row| row.is_some()))
        };
        let chip = |cx: &mut TestAppContext| desk.label("chat-group-chip", cx).unwrap_or_default();

        projects(&book, cx);
        let (said, offered) = note(cx);
        assert!(said.contains("one group at most"), "{said}");
        assert_eq!(offered, [true, true]);

        // The chat is set to Work, and another chat made the project Family's.
        desk.click("chat-group-chip", cx);
        desk.click("chat-group-1", cx);
        assert!(chip(cx).contains("Work"), "{}", chip(cx));
        (book.set_for_group("house", FAMILY, at)).expect("Family's");
        projects(&book, cx);
        let choose = chip(cx);
        assert!(choose.starts_with("Choose Family or Just me."), "{choose}");
        assert!(choose.contains("nothing from the project"), "{choose}");
        let (said, offered) = note(cx);
        assert!(said.starts_with("This project is for Family"), "{said}");
        assert_eq!(offered, [true, false], "only Family is offered");

        desk.click("chat-group-chip", cx);
        desk.click("chat-group-just-me", cx);
        assert!(chip(cx).contains("What is in this project is still read"));
    }

    #[gpui_kit::test]
    fn an_offer_is_taken_and_the_question_asked_again(cx: &mut TestAppContext) {
        let desk = Desk::in_two_groups(1280., 820., cx);
        desk.send(QUESTION, cx);
        desk.sent();
        desk.found(&[FAMILY], cx);
        assert_eq!(
            desk.label("chat-group-offer-words", cx).as_deref(),
            Some("Family has something about this.")
        );
        assert_eq!(desk.sent().0, None, "an offer sends nothing");
        desk.click(("chat-group-use", 0_usize), cx);
        let words = desk.label("chat-group-offer-words", cx).unwrap_or_default();
        assert!(
            words.starts_with("This chat now uses what Family shares."),
            "{words}"
        );
        // The first answer is still being written: nothing is asked twice by mistake.
        assert_eq!(desk.label("chat-group-ask-again", cx), None);
        assert_eq!(desk.sent().0, None);
        desk.answered(cx);
        desk.click("chat-group-ask-again", cx);
        assert_eq!(desk.sent().0, Some(ChatFor::Group(FAMILY)));
        assert_eq!(desk.label("chat-group-offer", cx), None);
        let asked = desk.act(cx, |_, cx| {
            let state = &desk.shell.read(cx).state;
            (state.messages.iter())
                .filter(|message| message.text == QUESTION)
                .count()
        });
        assert_eq!(asked, 2);
    }

    #[gpui_kit::test]
    fn the_person_is_told_when_the_group_was_not_asked(cx: &mut TestAppContext) {
        let desk = Desk::in_two_groups(1280., 820., cx);
        let said = |cx: &mut TestAppContext| desk.label("chat-group-not-asked-words", cx);
        desk.send(QUESTION, cx);
        desk.not_asked(FAMILY, cx);
        assert_eq!(
            said(cx).as_deref(),
            Some(
                "The other computers in Family were not asked. Your message can hold what not \
                 everyone there has seen."
            )
        );
        desk.answered(cx);
        assert!(said(cx).is_some(), "it stays with the answer");
        desk.click("chat-group-not-asked-close", cx);
        assert_eq!(said(cx), None);
        // It is about one question, and about one chat.
        desk.not_asked(FAMILY, cx);
        desk.click("chat-new-btn", cx);
        assert_eq!(said(cx), None);
        desk.send(QUESTION, cx);
        desk.not_asked(FAMILY, cx);
        desk.answered(cx);
        desk.send("And the car?", cx);
        assert_eq!(said(cx), None);
    }

    #[gpui_kit::test]
    fn several_groups_are_named_and_not_now_holds_for_the_chat(cx: &mut TestAppContext) {
        let desk = Desk::in_two_groups(1280., 820., cx);
        desk.send(QUESTION, cx);
        desk.found(&[WORK, FAMILY], cx);
        assert_eq!(
            desk.label("chat-group-offer-words", cx).as_deref(),
            Some("Work and Family have something about this.")
        );
        desk.click(("chat-group-use", 1_usize), cx);
        let chip = desk.label("chat-group-chip", cx).unwrap_or_default();
        assert!(chip.contains("Family"), "{chip}");

        desk.click("chat-new-btn", cx);
        desk.send(QUESTION, cx);
        desk.found(&[WORK], cx);
        desk.click("chat-group-dismiss", cx);
        assert_eq!(desk.label("chat-group-offer", cx), None);
        desk.answered(cx);
        desk.sent();
        desk.send(QUESTION, cx);
        assert_eq!(desk.sent().0, Some(ChatFor::JustMe));
        desk.found(&[WORK], cx);
        assert_eq!(desk.label("chat-group-offer", cx), None, "it does not nag");
    }

    /// A phone shows neither the choice nor what it means, so it does not change it, and a
    /// message from it does not go to the group chosen here.
    #[gpui_kit::test]
    fn a_phone_neither_chooses_a_group_nor_uses_the_one_chosen_here(cx: &mut TestAppContext) {
        let desk = Desk::in_two_groups(1280., 820., cx);
        desk.click("chat-group-chip", cx);
        desk.click("chat-group-0", cx);
        let by_phone = |on: bool, cx: &mut TestAppContext| {
            cx.update(|cx| crate::remote_control_view::set_remote_input(on, cx));
        };
        by_phone(true, cx);
        desk.click("chat-group-chip", cx);
        assert_eq!(desk.label("chat-group-just-me", cx), None);
        by_phone(true, cx);
        desk.send(QUESTION, cx);
        assert_eq!(desk.sent().0, Some(ChatFor::Unchosen));
        by_phone(false, cx);
        desk.answered(cx);
        desk.sent();
        desk.send(QUESTION, cx);
        assert_eq!(desk.sent().0, Some(ChatFor::Group(FAMILY)));
    }

    #[gpui_kit::test]
    fn the_shortcut_opens_the_list_or_takes_the_named_choice(cx: &mut TestAppContext) {
        let desk = Desk::open(1280., 820., cx);
        // By itself it says what it is for, as every shortcut does, with a button to start.
        let pressed = |cx: &mut TestAppContext| {
            desk.send("/chat-group", cx);
            assert!(desk.label("chat-skill-help", cx).is_some());
            desk.click("help-open-action", cx);
        };
        pressed(cx);
        let said = desk
            .label("skill-command-notice", cx)
            .expect("it says why not");
        assert!(said.contains("isn't in a group yet"), "{said}");
        desk.tell(in_groups(&[(FAMILY, "Family"), (WORK, "Work")]), cx);
        desk.send("/chat-group family", cx);
        let chip = desk.label("chat-group-chip", cx).unwrap_or_default();
        assert!(chip.contains("Family"), "{chip}");
        desk.send("/chat-group just me", cx);
        let chip = desk.label("chat-group-chip", cx).unwrap_or_default();
        assert!(chip.starts_with("Just me."), "{chip}");
        // A name nobody has, and no name: the list, and nothing is changed.
        for named in [true, false] {
            if named {
                desk.send("/use-group the neighbours", cx);
            } else {
                pressed(cx);
            }
            assert!(desk.label("chat-group-picker", cx).is_some(), "{named}");
            desk.click("chat-group-cancel", cx);
            let chip = desk.label("chat-group-chip", cx).unwrap_or_default();
            assert!(chip.starts_with("Just me."), "{chip}");
        }
        assert_eq!(desk.sent().0, None, "a shortcut is no question for the AI");

        // From the Skills page: it opens the chat, and a message that waits there stays.
        desk.act(cx, |window, cx| {
            desk.shell.update(cx, |shell, cx| {
                shell.fill_composer_draft("Dear Sam", window, cx);
                shell.select_tab(NavTab::Skills, cx);
                shell.press_skill_action(
                    sovra_core::skills::SkillAction::ChatGroup,
                    "",
                    window,
                    cx,
                );
            });
        });
        assert!(desk.label("chat-group-picker", cx).is_some());
        desk.act(cx, |_, cx| {
            let shell = desk.shell.read(cx);
            assert_eq!(shell.state.active_tab, NavTab::Chat);
            assert_eq!(shell.draft_in_the_box(cx), "Dear Sam");
        });
    }

    #[gpui_kit::test]
    fn the_choice_and_the_offer_fit_every_window_and_work_by_keyboard(cx: &mut TestAppContext) {
        let inside = |part: Bounds<Pixels>, width: f32, height: f32| {
            part.left() >= px(-1.)
                && part.top() >= px(-1.)
                && part.right() <= px(width + 1.)
                && part.bottom() <= px(height + 1.)
                && part.size.height > px(0.)
                && part.size.width > px(0.)
        };
        for (width, height, scale, mode) in [
            (640., 420., 100, ThemeMode::Dark),
            (640., 420., 200, ThemeMode::Light),
            (1280., 820., 200, ThemeMode::Dark),
            (2560., 1440., 100, ThemeMode::Light),
        ] {
            let at = format!("{width}x{height} at {scale}% in {mode:?}");
            let desk = Desk::open(width, height, cx);
            cx.update(|cx| {
                let scale = sovra_core::models::InterfaceScale::from_percent(scale);
                design::set_interface_scale(scale, cx);
                Theme::change(mode, None, cx);
            });
            desk.tell(
                in_groups(&[
                    (FAMILY, "The Barney-Whitfield family and friends"),
                    (WORK, "Work"),
                ]),
                cx,
            );
            let fits = |part: gpui_kit::ElementId, cx: &mut TestAppContext| {
                let bounds = desk.act(cx, |window, _| {
                    window.try_find(part.clone()).map(|part| part.bounds())
                });
                let bounds = bounds.unwrap_or_else(|| panic!("{part:?} is missing at {at}"));
                assert!(
                    inside(bounds, width, height),
                    "{part:?} at {at}: {bounds:?}"
                );
            };
            let always = [
                "chat-group-chip",
                "chat-composer-input",
                "composer-send-btn",
            ];
            for part in always {
                fits(part.into(), cx);
            }
            desk.send(QUESTION, cx);
            desk.found(&[FAMILY, WORK], cx);
            // Something longer is being written by now, and can still be sent.
            desk.act(cx, |window, cx| {
                desk.shell.update(cx, |shell, cx| {
                    shell.fill_composer_draft(
                        "Dear Sam, about Friday: shall we all meet at the lake, and who brings the tent, the bread and something to drink?",
                        window,
                        cx,
                    );
                });
            });
            for part in always {
                fits(part.into(), cx);
            }
            fits("chat-group-offer-words".into(), cx);
            fits(("chat-group-use", 0_usize).into(), cx);
            fits(("chat-group-use", 1_usize).into(), cx);
            fits("chat-group-dismiss".into(), cx);

            // Tab comes to every button, and Enter presses it.
            let press = |part: gpui_kit::ElementId, cx: &mut TestAppContext| {
                desk.act(cx, |window, cx| {
                    let mut stops = 0;
                    while window.find(part.clone()).focused() != Some(true) {
                        window.press("tab", cx);
                        window.render_frame(cx);
                        stops += 1;
                        assert!(stops < 120, "Tab does not reach {part:?} at {at}");
                    }
                });
                desk.act(cx, |window, cx| window.press("enter", cx));
            };
            press(("chat-group-use", 1_usize).into(), cx);
            let chip = desk.label("chat-group-chip", cx).unwrap_or_default();
            assert!(chip.contains("Work"), "{chip} at {at}");
            desk.answered(cx);
            for part in always {
                fits(part.into(), cx);
            }
            fits("chat-group-ask-again".into(), cx);
            fits("chat-group-dismiss".into(), cx);

            // Why a group was not asked stands there until it is closed.
            desk.not_asked(WORK, cx);
            for part in always.into_iter().chain(["chat-group-not-asked-words"]) {
                fits(part.into(), cx);
            }
            press("chat-group-not-asked-close".into(), cx);
            assert_eq!(desk.label("chat-group-not-asked", cx), None, "{at}");

            // The list takes the chat's place, and Escape gives it back as it was.
            press("chat-group-chip".into(), cx);
            fits("chat-group-scroll".into(), cx);
            fits("chat-group-cancel".into(), cx);
            fits("chat-group-just-me".into(), cx);
            desk.act(cx, |window, cx| window.press("escape", cx));
            assert_eq!(desk.label("chat-group-picker", cx), None, "{at}");
            press("chat-group-chip".into(), cx);
            press("chat-group-just-me".into(), cx);
            let chip = desk.label("chat-group-chip", cx).unwrap_or_default();
            assert!(chip.starts_with("Just me."), "{chip} at {at}");

            // With a question about unsent words over the box, the choice is still seen.
            desk.act(cx, |window, cx| {
                desk.shell.update(cx, |shell, cx| {
                    shell.offer_words("/table Compare three phones by price", window, cx);
                });
            });
            for part in always.into_iter().chain(["composer-unsent"]) {
                fits(part.into(), cx);
            }
        }
    }
}
