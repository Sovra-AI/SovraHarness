//! A message somebody typed and has not sent, and the buttons that fill the same box.
//!
//! **Try the example** and its like put words into the message box. What waits there is
//! somebody's work, so a button never writes over it. A shortcut without words of its own
//! takes the message along, as **Try in chat** does. An example cannot, so it waits, and a
//! line over the box asks which of the two the person wants.

use crate::design::{self, SovraStyled as _, TextRole};
use crate::shell::Shell;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::{Sizable as _, h_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _,
};
use sovra_core::chat_group::{ChatFor, FromGroup};
use sovra_core::skills::on_one_line;
use sovra_core::teams::TeamRoom;

/// What a phone is told when a button would need an answer that only the box shows.
pub(crate) const FINISH_YOURS_FIRST: &str =
    "Send or clear the draft in Chat on your computer first.";

/// Said when words that can be one group's were to go to a chat of another. They stay.
const NOT_FOR_THAT_CHAT: &str = "These words can hold what a group shared, and the new chat \
    would be for another group, so they were not sent. Write what you want in your own words.";

/// The words of a button that wait for an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Offered {
    /// The conversation whose box they are for.
    pub(crate) conversation: String,
    pub(crate) words: String,
    /// They are for Sovra itself, whoever this chat was with.
    pub(crate) ordinary_room: bool,
}

/// What a person wrote in `draft`, without the name of a shortcut in front: choosing
/// another shortcut takes the place of that name, and of nothing else.
pub(crate) fn written(draft: &str) -> &str {
    let draft = draft.trim();
    let Some(tail) = draft.strip_prefix('/') else {
        return draft;
    };
    let end = tail.find(char::is_whitespace).unwrap_or(tail.len());
    // A folder such as /home/sam is no shortcut. A lone / is the start of one.
    if end == 0 || sovra_core::skills::valid_name(&tail[..end].to_ascii_lowercase()) {
        tail[end..].trim()
    } else {
        draft
    }
}

/// Whether putting `words` in the place of `draft` would throw away something written.
pub(crate) fn would_lose(draft: &str, words: &str) -> bool {
    let written = written(draft);
    !written.is_empty() && !words.contains(written)
}

/// The line over a message box that asks what to do with `words`. A `short` window has
/// room for one line of it, and the whole is still read out.
pub(crate) fn question(
    id: &'static str,
    words: &str,
    short: bool,
    keep: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    replace: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let t = design::tokens(cx);
    let quoted = crate::phone_words::quoted(words);
    let asks: SharedString = format!(
        "Your message is still here, and it has not been sent. Put “{quoted}” in its place?"
    )
    .into();
    let shown = if short {
        format!("Replace it with “{quoted}”?").into()
    } else {
        asks.clone()
    };
    h_flex()
        .id(id)
        .test_support()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(if short { t.space.hair } else { t.space.compact })
        .child(
            // Said when it appears: nothing else on the page has changed.
            design::announced(
                div()
                    .id((id, 0_usize))
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(asks),
            )
            .min_w_0()
            .sovra_text(TextRole::Caption, cx)
            .map(|line| {
                if short {
                    line.w_full().truncate()
                } else {
                    line.whitespace_normal()
                }
            })
            .child(shown),
        )
        .child(
            design::button((id, 1_usize), "Keep my message", cx)
                .small()
                .on_click(keep),
        )
        .child(
            design::button((id, 2_usize), "Replace it", cx)
                .small()
                .ghost()
                .accessibility_label("Replace my message")
                .on_click(replace),
        )
        .into_any_element()
}

impl Shell {
    /// What the open chat's message box holds, drawn already or on the next frame.
    pub(crate) fn draft_in_the_box(&self, cx: &App) -> String {
        self.pending_composer_text
            .clone()
            .unwrap_or_else(|| self.composer_input.read(cx).value().to_string())
    }

    /// Notes that somebody else or the AI wrote `words`, which Sovra just put into the
    /// open chat's message box: a message that still holds them was not typed.
    pub(crate) fn put_not_typed(&mut self, words: Vec<String>) {
        let words =
            (words.into_iter().map(|words| on_one_line(&words))).filter(|words| !words.is_empty());
        self.not_typed
            .entry(self.state.session_id.clone())
            .or_default()
            .extend(words);
    }

    /// [`Self::put_not_typed`] for words that can hold what the mark `from` stands for.
    pub(crate) fn put_marked(&mut self, words: &str, from: Option<FromGroup>) {
        self.state.put_in_the_box(words, from);
        self.put_not_typed(vec![words.to_owned()]);
    }

    /// Notes that `words` of the message that is being sent were just put back into the
    /// box, or into the box of the chat they are for. They are typed when the message is,
    /// and otherwise have its mark `from`.
    pub(crate) fn note_put_back(&mut self, words: &str, from: Option<FromGroup>) {
        if !self.state.person_types() {
            self.put_marked(words, from);
        }
    }

    /// Whether words with the mark `from` may go to a new chat with this `choice`, in the
    /// project `id` if there is one. Says beside the box why they may not.
    pub(crate) fn may_go_to_new_chat(
        &mut self,
        id: Option<&str>,
        choice: ChatFor,
        from: Option<FromGroup>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let may = self.state.new_chat_takes_words_of(id, choice, from);
        if !may {
            self.project_draft_notice(NOT_FOR_THAT_CHAT, window, cx);
            cx.notify();
        }
        may
    }

    /// Opens a new chat with `room`, which takes along what the message box holds. What
    /// nobody typed of it is not the person's there either.
    pub(crate) fn take_the_box_to(&mut self, room: TeamRoom, cx: &App) {
        let held = on_one_line(&self.draft_in_the_box(cx));
        let not_typed = self.not_typed.remove(&self.state.session_id);
        let marked: Vec<_> = (not_typed.into_iter().flatten())
            .filter(|words| held.contains(words.as_str()))
            .map(|words| (self.state.mark_of_sent(&words), words))
            .collect();
        self.state.open_distinct_room(room);
        for (from, words) in marked {
            self.put_marked(&words, from);
        }
    }

    /// The box of the open chat holds `now`: words that are gone from it are forgotten.
    pub(crate) fn keep_not_typed(&mut self, now: &str) {
        if let Some(words) = self.not_typed.get_mut(&self.state.session_id) {
            let now = on_one_line(now);
            words.retain(|words| now.contains(words.as_str()));
        }
    }

    /// Whether the person wrote all that the message box holds. What they put there by
    /// choosing a skill or an example of Sovra counts: they see it, and send it themselves.
    pub(crate) fn the_box_is_typed(&self, cx: &App) -> bool {
        self.is_typed(&self.composer_input.read(cx).value())
    }

    /// The same for `held`, which was taken out of the box.
    pub(crate) fn is_typed(&self, held: &str) -> bool {
        let held = on_one_line(held);
        (self.not_typed.get(&self.state.session_id))
            .is_none_or(|words| !words.iter().any(|words| held.contains(words.as_str())))
    }

    /// Fills the message box for a button, with words nobody typed: an example, or a
    /// shortcut's name. After a press on a phone they are no draft, and what the phone
    /// sends next takes their place, unless the box held somebody's words before.
    ///
    /// A message somebody typed and did not send is not written over. The words wait then,
    /// and the box asks.
    pub(crate) fn offer_words(&mut self, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.offer(words, false, window, cx);
    }

    /// [`Self::offer_words`] for words that are for Sovra itself, whoever this chat was
    /// with. The chat changes hands only when the words go into the box.
    pub(crate) fn offer_words_to_sovra(
        &mut self,
        words: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.offer(words, true, window, cx);
    }

    fn offer(
        &mut self,
        words: &str,
        ordinary_room: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.nobody_typed_the_draft(cx) && would_lose(&self.draft_in_the_box(cx), words) {
            // The answer is given at the box, which a phone does not show.
            if !crate::remote_control_view::decline_phone_action(FINISH_YOURS_FIRST, cx) {
                self.skill_menu.help = None;
                self.skill_menu.offered = Some(Offered {
                    conversation: self.state.session_id.clone(),
                    words: words.to_owned(),
                    ordinary_room,
                });
                self.show_message_box(cx);
            }
            cx.notify();
            return;
        }
        if ordinary_room {
            self.state.set_room(TeamRoom::ordinary());
        }
        self.rewrite_words(words, window, cx);
        if !self.box_is_left_alone() {
            self.show_message_box(cx);
        }
    }

    /// What the open chat's box asks about.
    fn offered_here(&self) -> Option<&Offered> {
        self.skill_menu
            .offered
            .as_ref()
            .filter(|offered| offered.conversation == self.state.session_id)
    }

    /// The question over the box, for the chat that is open.
    pub(crate) fn unsent_question(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let offered = self.offered_here()?;
        Some(question(
            "composer-unsent",
            &offered.words,
            self.short_window,
            cx.listener(|shell, _, window, cx| shell.answer_the_offer(false, window, cx)),
            cx.listener(|shell, _, window, cx| shell.answer_the_offer(true, window, cx)),
            cx,
        ))
    }

    fn answer_the_offer(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(offered) = self.skill_menu.offered.take() else {
            return;
        };
        if replace && offered.conversation == self.state.session_id {
            if offered.ordinary_room {
                self.state.set_room(TeamRoom::ordinary());
            }
            let by_phone = crate::remote_control_view::is_remote_input(cx);
            self.put_words(&offered.words, by_phone, window, cx);
        }
        self.return_to_message_box(window, cx);
        cx.notify();
    }

    /// Runs a skill's action for a button. The button is not about what waits in the
    /// message box, so a message somebody typed there stays, unless it goes along as the
    /// action's own words. [`Self::run_skill_action`] is for a shortcut typed in the box,
    /// which it takes out again.
    pub(crate) fn press_skill_action(
        &mut self,
        action: sovra_core::skills::SkillAction,
        arguments: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let draft = self.draft_in_the_box(cx);
        if !self.nobody_typed_the_draft(cx) && would_lose(&draft, arguments) {
            self.draft_stays = Some(self.state.session_id.clone());
        }
        // The button says that it looks through a website, and its words are Sovra's own
        // example. So to press it is to ask for Chrome as much as to type the shortcut.
        let browses = matches!(action, sovra_core::skills::SkillAction::BrowseWeb);
        let before = browses.then(|| self.state.typing(true));
        self.run_skill_action(action, arguments, window, cx);
        if let Some(before) = before {
            self.state.typing(before);
        }
        self.draft_stays = None;
    }

    /// Whether a button is at work that must leave the open chat's box as it is.
    pub(crate) fn box_is_left_alone(&self) -> bool {
        self.draft_stays.as_deref() == Some(self.state.session_id.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::{would_lose, written};
    use crate::design;
    use crate::shell::Shell;
    use gpui_kit::component::{Root, Theme, ThemeMode};
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::{
        AppContext as _, Bounds, Entity, Pixels, TestAppContext, Window, WindowHandle, px, size,
    };
    use sovra_core::{NavTab, skills::SkillKind};
    use sovra_runtime::Client;

    const MINE: &str = "Dear Sam, about Friday";

    /// A window whose message box holds [`MINE`], typed at the computer.
    fn written_to_sam(cx: &mut TestAppContext) -> (Entity<Shell>, WindowHandle<Root>) {
        written_in(1280., 900., cx)
    }

    fn written_in(
        width: f32,
        height: f32,
        cx: &mut TestAppContext,
    ) -> (Entity<Shell>, WindowHandle<Root>) {
        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut held = None;
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let shell = cx.new(|cx| Shell::new(0, window, cx));
            held = Some(shell.clone());
            Root::new(shell, window, cx)
        });
        let shell = held.expect("the shell was built");
        act(&shell, window, cx, |shell, window, cx| {
            shell.fill_composer_draft(MINE, window, cx);
        });
        (shell, window)
    }

    fn act(
        shell: &Entity<Shell>,
        window: WindowHandle<Root>,
        cx: &mut TestAppContext,
        act: impl FnOnce(&mut Shell, &mut Window, &mut gpui_kit::Context<Shell>),
    ) {
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            shell.update(cx, |shell, cx| act(shell, window, cx));
            window.render_frame(cx);
        })
        .expect("the window is open");
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn the_question_fits_every_window_and_is_answered_by_keyboard(cx: &mut TestAppContext) {
        let inside = |part: Bounds<Pixels>, width: f32, height: f32| {
            part.left() >= px(-1.)
                && part.top() >= px(-1.)
                && part.right() <= px(width + 1.)
                && part.bottom() <= px(height + 1.)
                && part.size.height > px(0.)
        };
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                let (shell, window) = written_in(width, height, cx);
                cx.update(|cx| {
                    let scale = sovra_core::models::InterfaceScale::from_percent(scale);
                    design::set_interface_scale(scale, cx);
                    Theme::change(mode, None, cx);
                });
                act(&shell, window, cx, |shell, window, cx| {
                    shell.offer_words("/table Compare three phones by price", window, cx);
                });
                let at = format!("{width}x{height} at {scale}% in {mode:?}");
                act(&shell, window, cx, |_, window, _| {
                    for part in 0..3_usize {
                        let bounds = window.find(("composer-unsent", part)).bounds();
                        assert!(inside(bounds, width, height), "{part} at {at}: {bounds:?}");
                    }
                    let question = window.find("composer-unsent").bounds();
                    for part in ["chat-composer-input", "composer-send-btn"] {
                        let bounds = window.find(part).bounds();
                        assert!(
                            inside(bounds, width, height),
                            "{part} at {at}: {bounds:?} under {question:?}"
                        );
                    }
                });
                // The two answers are stops of the Tab key, and Enter presses one.
                cx.update_window(window.into(), |_, window, cx| {
                    let replaced = |cx: &gpui_kit::App| {
                        shell.read(cx).draft_in_the_box(cx).starts_with("/table")
                    };
                    let mut stops = 0;
                    while window.find(("composer-unsent", 2_usize)).focused() != Some(true) {
                        window.press("tab", cx);
                        window.render_frame(cx);
                        stops += 1;
                        assert!(stops < 80, "Tab does not reach the answer at {at}");
                    }
                    window.press("enter", cx);
                    window.render_frame(cx);
                    assert!(replaced(cx), "Enter answers at {at}");
                })
                .expect("the window is open");
            }
        }
    }

    /// Both answers leave words in the box, and a second Enter there would send them.
    #[gpui_kit::test]
    fn an_answer_pressed_twice_sends_nothing(cx: &mut TestAppContext) {
        for (answer, held) in [(1_usize, MINE), (2, "/table Compare three phones by price")] {
            let (shell, window) = written_to_sam(cx);
            act(&shell, window, cx, |shell, window, cx| {
                shell.offer_words("/table Compare three phones by price", window, cx);
            });
            cx.update_window(window.into(), |_, window, cx| {
                let mut stops = 0;
                while window.find(("composer-unsent", answer)).focused() != Some(true) {
                    window.press("tab", cx);
                    window.render_frame(cx);
                    stops += 1;
                    assert!(stops < 80, "Tab does not reach answer {answer}");
                }
            })
            .expect("the window is open");
            // What a key sets off comes when the window is done with it, so each press is
            // an update of its own.
            for _ in 0..3 {
                cx.update_window(window.into(), |_, window, cx| {
                    window.press("enter", cx);
                    window.render_frame(cx);
                })
                .expect("the window is open");
                cx.run_until_parked();
            }
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                let after = shell.read(cx);
                assert!(
                    after.state.messages.is_empty(),
                    "{:?}",
                    after.state.messages
                );
                assert_eq!(after.draft_in_the_box(cx), held);
                assert!(window.try_find("composer-unsent").is_none());
                // The next Tab is on the box, to go on writing or to send.
                window.press("tab", cx);
                window.render_frame(cx);
                assert_eq!(window.find_by_label("Message Sovra").focused(), Some(true));
            })
            .expect("the window is open");
        }
    }

    /// Every action a built-in skill's button can start, pressed while a message waits in
    /// the box. Only a new chat has another box, and the message stays in its own chat.
    #[gpui_kit::test]
    fn no_action_a_button_starts_empties_the_box(cx: &mut TestAppContext) {
        let mut pressed = 0;
        for skill in sovra_core::skills::builtin_skills() {
            let SkillKind::Action(action) = skill.kind else {
                continue;
            };
            let (shell, window) = written_to_sam(cx);
            let chat = cx.update(|cx| shell.read(cx).state.session_id.clone());
            act(&shell, window, cx, |shell, window, cx| {
                shell.press_skill_action(action, "", window, cx);
            });
            pressed += 1;
            cx.update(|cx| {
                let shell = shell.read(cx);
                let held = if shell.state.session_id == chat {
                    shell.draft_in_the_box(cx)
                } else {
                    shell.draft_of(&chat).unwrap_or_default().to_owned()
                };
                assert_eq!(held, MINE, "/{}", skill.name);
            });
        }
        assert!(pressed > 40, "only {pressed} skills start an action");
    }

    #[gpui_kit::test]
    fn asking_one_helper_takes_the_message_along(cx: &mut TestAppContext) {
        let (shell, window) = written_to_sam(cx);
        let ask = |member: &str| crate::team_view::AskTeam {
            member: Some(member.to_owned()),
            room: None,
        };
        for member in ["priya", "alex"] {
            // The second is not handed what is for the first already.
            act(&shell, window, cx, |shell, window, cx| {
                shell.select_tab(NavTab::Team, cx);
                shell.ask_team(&ask(member), window, cx);
            });
            cx.update(|cx| {
                let shell = shell.read(cx);
                assert_eq!(shell.draft_in_the_box(cx), format!("@priya {MINE}"));
                assert_eq!(shell.skill_menu.offered.is_some(), member == "alex");
            });
        }
    }

    /// Setting up a helper sends its own request as soon as its plugin is here, in the
    /// middle of whatever somebody writes. Their message is not sent, and not lost.
    #[gpui_kit::test]
    fn a_helpers_set_up_steps_past_the_message(cx: &mut TestAppContext) {
        let (shell, window) = written_to_sam(cx);
        let plugin = sovra_core::plugins::OFFICIAL_PLUGINS
            .iter()
            .find(|plugin| plugin.engine == Some("claude"))
            .expect("the Claude plugin");
        let command = plugin.command(plugin.starter());
        act(&shell, window, cx, |shell, _, cx| {
            let mut skills = sovra_core::skills::builtin_skills();
            let mut starter = skills
                .iter()
                .find(|skill| skill.kind == SkillKind::Procedure)
                .expect("a procedure")
                .clone();
            starter.name.clone_from(&command);
            starter.aliases.clear();
            skills.push(starter);
            shell.skills = sovra_core::skills::SkillCatalog::new(skills).expect("a catalogue");
            shell.set_up_helper("claude", cx);
        });
        cx.update(|cx| {
            let shell = shell.read(cx);
            assert!(shell.pending_helper_setup.is_none(), "the set-up started");
            let sent = &shell.state.messages;
            assert!(
                sent.iter().any(|message| message.text.contains(&command)),
                "{sent:?}"
            );
            assert!(
                !sent.iter().any(|message| message.text.contains(MINE)),
                "{sent:?}"
            );
            assert_eq!(shell.draft_in_the_box(cx), MINE);
        });
    }

    #[test]
    fn a_shortcuts_name_is_not_what_somebody_wrote() {
        assert_eq!(written("  Dear Sam  "), "Dear Sam");
        assert_eq!(written("/table compare two phones "), "compare two phones");
        assert_eq!(written("/table "), "");
        assert_eq!(written("/Table"), "");
        assert_eq!(written("/"), "");
        assert_eq!(
            written("/home/sam/list.txt please"),
            "/home/sam/list.txt please"
        );
        assert_eq!(written("/ملخص الصباح"), "/ملخص الصباح");
    }

    #[test]
    fn only_what_does_not_go_along_would_be_lost() {
        assert!(would_lose("Dear Sam", "/table compare two phones"));
        assert!(!would_lose("Dear Sam", "/table Dear Sam"));
        assert!(!would_lose("/write Dear Sam", "/table Dear Sam"));
        assert!(!would_lose("/write ", "/table compare two phones"));
        assert!(!would_lose("  ", "/table"));
    }
}
