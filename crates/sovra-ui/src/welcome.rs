//! The empty chat: Sovra speaks first. The bird says one thing it can really do, or
//! what is waiting for the person, in a speech bubble. **Try it** and the starters under
//! it only fill the message box; nothing here sends, and nothing changes by itself.
//!
//! What is said, and in which order, is `sovra_core::tips`.

use gpui_kit::assets::IconName;
use gpui_kit::component::{button::ButtonVariants as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled, TestSupportExt as _, div,
};
use sovra_core::NavTab;
use sovra_core::models::ChromeKey;
use sovra_core::tips::{self, Tip, TipButton, Waiting};

use crate::design::{self, FitsPane as _, SovraStyled as _, TextRole};
use crate::shell::{Shell, logo, wall_time};

/// Which tip is on, and what the person did with it.
#[derive(Debug, Default)]
pub(crate) struct Hello {
    /// Whose turn it is among the tips. It starts at the number of saved conversations,
    /// so Sovra does not open on the first tip each time, and is counted here from then
    /// on: a chat that comes in from a phone does not change what is being read.
    turn: Option<usize>,
    /// How often **Something else** was pressed in this chat. The bird moves then, and
    /// only then.
    asked: usize,
    /// The person will answer what waits later, and hears tips in this chat until then.
    later: bool,
}

/// Starters for people who don't know what to ask an AI yet.
const STARTERS: [(ChromeKey, ChromeKey, IconName); 4] = [
    (
        ChromeKey::ChatStarterPlan,
        ChromeKey::ChatStarterPlanDraft,
        IconName::Calendar,
    ),
    (
        ChromeKey::ChatStarterEmail,
        ChromeKey::ChatStarterEmailDraft,
        IconName::Mail,
    ),
    (
        ChromeKey::ChatStarterSummarize,
        ChromeKey::ChatStarterSummarizeDraft,
        IconName::FileText,
    ),
    // One of the tips says this, so it stands here only where there are none.
    (
        ChromeKey::ChatStarterUnderstand,
        ChromeKey::ChatStarterUnderstandDraft,
        IconName::Info,
    ),
];

/// What is in the bubble.
enum Says {
    Waiting(Waiting, String),
    Tip(&'static str, &'static str),
}

impl Hello {
    /// The saved conversations are here. Only the first time counts.
    pub(crate) fn begin(&mut self, conversations: usize) {
        self.turn.get_or_insert(conversations);
    }

    /// A new chat starts on the next tip, also when an untouched one is used again.
    pub(crate) fn greet_anew(&mut self) {
        *self = Self {
            turn: Some(self.next_turn()),
            ..Self::default()
        };
    }

    fn next_turn(&self) -> usize {
        self.turn.unwrap_or_default().wrapping_add(1)
    }
}

impl Shell {
    fn first_name(&self) -> Option<&str> {
        self.state.user.full_name.split_whitespace().next()
    }

    fn greeting(&self) -> Option<String> {
        // Only the runtime knows this computer's time zone, and nothing is guessed.
        let hour = self
            .state
            .local_zone
            .as_ref()
            .map(|zone| zone.local(wall_time()).hour());
        tips::greeting(&self.state.language, hour, self.first_name())
    }

    /// Only what works here and now, and what the person does not do already.
    fn may_offer(&self, tip: Tip) -> bool {
        let on = tip
            .skill()
            .is_none_or(|name| self.skills.find(name).is_some_and(|skill| skill.enabled));
        on && match tip {
            Tip::Phone => self.state.remote_control.phones.is_empty(),
            Tip::Folder => self.file_index.state.roots.is_empty(),
            _ => true,
        }
    }

    fn says(&self) -> Option<Says> {
        let language = &self.state.language;
        if !self.hello.later
            && let Some(waiting) =
                tips::waiting(&self.state.code.board, &self.state.workflow_runs.questions)
            && let Some(words) = waiting.words(language)
        {
            return Some(Says::Waiting(waiting, words));
        }
        let (says, draft) = tips::tip(self.hello.turn.unwrap_or_default(), |tip| {
            self.may_offer(tip)
        })?
        .words(language)?;
        Some(Says::Tip(says, draft))
    }

    fn open_what_waits(&mut self, waiting: &Waiting, cx: &mut Context<Self>) {
        match waiting {
            Waiting::Session { id, .. } => self.open_coding_agent(id, cx),
            Waiting::Sessions(_) => self.select_tab(NavTab::Code, cx),
            Waiting::Question { key, .. } => {
                let question = self
                    .state
                    .workflow_runs
                    .questions
                    .iter()
                    .find(|question| question.key() == *key)
                    .cloned();
                if let Some(question) = question {
                    self.open_question(&question, cx);
                }
            }
        }
    }
}

/// The empty chat: what Sovra says, or the one step that is missing before it can answer.
pub(crate) fn render(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let state = &shell.state;
    if let Some(project) = state.chat_project() {
        return crate::projects_view::chat::welcome(project, cx);
    }
    let t = design::tokens(cx);
    let block =
        v_flex()
            .w_full()
            .my_auto()
            .max_w(t.chat.welcome_width)
            .gap(if shell.short_window {
                t.space.small
            } else {
                t.space.medium
            });
    // Tips and starters only help once an AI can answer them.
    let block = if let Some(step) = crate::chat_view::render_first_step(state, cx) {
        block.child(question(shell, cx)).child(step)
    } else if let Some((greeting, says)) = shell.greeting().zip(shell.says()) {
        block
            .child(greeting_line(greeting, cx))
            .child(spoken(shell, says, cx))
            // What is left of them is one of the tips.
            .child(starters(3, cx))
    } else {
        block
            .child(logo("chat-welcome-logo", t.layout.logo_hero))
            .child(question(shell, cx))
            .child(subtitle(cx))
            .child(starters(STARTERS.len(), cx))
    };
    // Scrolls inside its pane in short windows, so the composer always fits. A column, not a
    // row: a row centres what is too tall by pushing its first lines out of reach.
    v_flex()
        .id("chat-welcome")
        .w_full()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .test_support()
        .items_center()
        .child(block.flex_shrink_0())
        .into_any_element()
}

fn greeting_line(greeting: String, cx: &Context<Shell>) -> impl IntoElement + use<> {
    div()
        .id("chat-welcome-title")
        .test_support()
        .aria_label(greeting.clone())
        .w_full()
        .min_w_0()
        .sovra_text(TextRole::Item, cx)
        .text_color(design::tokens(cx).text_secondary)
        .when(design::is_rtl(cx), Styled::text_right)
        .child(greeting)
}

/// "What's on your mind, Ada?", for a person who still connects an AI and in the
/// languages the tips are not written in.
fn question(shell: &Shell, cx: &Context<Shell>) -> impl IntoElement + use<> {
    let name = shell
        .first_name()
        .unwrap_or(design::chrome(cx, ChromeKey::ChatWelcomeGuest));
    let title = design::chrome(cx, ChromeKey::ChatWelcomeTitle).replace("{name}", name);
    div()
        .id("chat-welcome-title")
        .test_support()
        .aria_label(title.clone())
        .w_full()
        .min_w_0()
        .sovra_text(TextRole::Display, cx)
        .when(design::is_rtl(cx), Styled::text_right)
        .child(title)
}

fn subtitle(cx: &Context<Shell>) -> impl IntoElement + use<> {
    let subtitle = design::chrome(cx, ChromeKey::ChatWelcomeSubtitle);
    div()
        .id("chat-welcome-subtitle")
        .test_support()
        .aria_label(subtitle)
        .w_full()
        .min_w_0()
        .sovra_text(TextRole::Body, cx)
        .text_color(design::tokens(cx).text_secondary)
        .when(design::is_rtl(cx), Styled::text_right)
        .child(subtitle)
}

/// The bird and its bubble: side by side where both fit, and the bird under the
/// bubble's small corner where they do not.
fn spoken(shell: &Shell, says: Says, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap_reverse()
        .items_end()
        .gap(t.space.medium)
        .when(design::is_rtl(cx), Styled::flex_row_reverse)
        .child(bird(shell, cx))
        .child(bubble(shell, says, cx))
}

/// The bird hops once when it says something else. It rests otherwise: an empty chat may
/// stay open all day.
fn bird(shell: &Shell, cx: &Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let bird = div()
        .flex_shrink_0()
        .relative()
        .child(logo("chat-welcome-logo", t.layout.logo_hero));
    if shell.hello.asked == 0 || t.motion.hop.is_zero() {
        return bird.into_any_element();
    }
    let height = t.motion.hop_height;
    bird.with_animation(
        ("chat-bird-hop", shell.hello.asked),
        Animation::new(t.motion.hop),
        move |bird, gone| bird.top(-height * (gone * std::f32::consts::PI).sin()),
    )
    .into_any_element()
}

fn bubble(shell: &Shell, says: Says, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let language = shell.state.language.clone();
    let label = |button: TipButton| button.label(&language);
    let short = shell.short_window;
    let (words, first, second) = match says {
        Says::Waiting(waiting, words) => {
            let answer = label(if matches!(waiting, Waiting::Sessions(_)) {
                TipButton::SeeThem
            } else {
                TipButton::Answer
            });
            (
                words,
                design::speech_button("chat-waiting-open", answer, true, cx).on_click(
                    cx.listener(move |shell, _, _, cx| shell.open_what_waits(&waiting, cx)),
                ),
                design::speech_button("chat-waiting-later", label(TipButton::Later), false, cx)
                    .on_click(cx.listener(|shell, _, _, cx| {
                        shell.hello.later = true;
                        shell.hello.asked += 1;
                        cx.notify();
                    })),
            )
        }
        Says::Tip(says, draft) => (
            says.to_owned(),
            design::speech_button("chat-tip-try", label(TipButton::TryIt), true, cx)
                .accessibility_label(format!("{}: {says}", label(TipButton::TryIt)))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    // What Sovra can do is for Sovra, whoever this chat was set up with.
                    shell.offer_words_to_sovra(draft, window, cx);
                })),
            design::speech_button("chat-tip-next", label(TipButton::SomethingElse), false, cx)
                .icon(IconName::RefreshCw)
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.hello.turn = Some(shell.hello.next_turn());
                    shell.hello.asked += 1;
                    cx.notify();
                })),
        ),
    };
    let said = div()
        .id("chat-welcome-tip")
        .test_support()
        .aria_label(words.clone())
        .w_full()
        .min_w_0()
        .sovra_text(
            if short {
                TextRole::Title
            } else {
                TextRole::Speech
            },
            cx,
        )
        .when(design::is_rtl(cx), Styled::text_right)
        .child(words);
    let said = if shell.hello.asked == 0 || t.motion.enter.is_zero() {
        said.into_any_element()
    } else {
        let rise = t.motion.enter_distance;
        said.relative()
            .with_animation(
                ("chat-tip-in", shell.hello.asked),
                Animation::new(t.motion.enter),
                move |said, gone| said.opacity(gone).top(rise * (1. - gone)),
            )
            .into_any_element()
    };
    v_flex()
        .id("chat-welcome-bubble")
        .test_support()
        .prefer_width(t.layout.speech_width)
        .gap(if short { t.space.small } else { t.space.medium })
        .p(if short { t.space.medium } else { t.space.large })
        .bg(t.speech)
        .text_color(t.speech_foreground)
        .rounded(t.radius.panel)
        .map(|bubble| {
            if design::is_rtl(cx) {
                bubble.rounded_br(t.radius.small)
            } else {
                bubble.rounded_bl(t.radius.small)
            }
        })
        .child(said)
        .child(
            h_flex()
                .flex_wrap()
                .gap(t.space.compact)
                .when(design::is_rtl(cx), Styled::flex_row_reverse)
                .child(first)
                .child(second),
        )
}

/// Quiet beside what Sovra says: a picture and a few words, with no box around them.
fn starters(count: usize, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    h_flex()
        .flex_wrap()
        .gap(t.space.compact)
        .when(design::is_rtl(cx), Styled::flex_row_reverse)
        .children(STARTERS.into_iter().take(count).enumerate().map(
            |(index, (label, draft, icon))| {
                design::button(("chat-starter", index), design::chrome(cx, label), cx)
                    .ghost()
                    .icon(icon)
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.offer_words(design::chrome(cx, draft), window, cx);
                    }))
            },
        ))
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle, px, size};
    use sovra_core::code::question::QuestionPrompt;
    use sovra_core::code::{CodeEvent, CodeSessionSummary, PermissionMode};
    use sovra_core::models::UiLanguage;
    use sovra_core::{Command, NavTab};
    use sovra_runtime::Client;

    use super::*;

    fn session(id: &str, title: &str) -> CodeSessionSummary {
        CodeSessionSummary {
            feature: None,
            last_active: None,
            number: None,
            thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
            engine: None,
            agent: None,
            id: id.into(),
            title: title.into(),
            folder: "/projects/kitchen".into(),
            mode: PermissionMode::Manual,
            model: None,
            draft: String::new(),
            archived: false,
            device: None,
            language: None,
            worktree_root: None,
            project: None,
        }
    }

    struct Home {
        window: WindowHandle<Root>,
        shell: Entity<Shell>,
        commands: async_channel::Receiver<Command>,
        _events: async_channel::Sender<sovra_core::Event>,
    }

    fn home(cx: &mut TestAppContext) -> Home {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1100.), px(720.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        Home {
            window,
            shell: shell.expect("the shell was made"),
            commands,
            _events: events,
        }
    }

    impl Home {
        fn said(&self, cx: &mut TestAppContext) -> String {
            cx.update_window(self.window.into(), |_, window, cx| {
                window.render_frame(cx);
                let said = window.find("chat-welcome-tip");
                assert!(said.visible());
                said.label().expect("the bubble is read out").to_owned()
            })
            .unwrap()
        }

        fn click(&self, id: &'static str, cx: &mut TestAppContext) {
            cx.update_window(self.window.into(), |_, window, cx| {
                window.render_frame(cx);
                window.click(id, cx);
            })
            .unwrap();
            cx.run_until_parked();
        }

        fn box_holds(&self, cx: &mut TestAppContext) -> String {
            self.shell.read_with(cx, |shell, cx| {
                shell.composer_input.read(cx).value().to_string()
            })
        }

        fn change(
            &self,
            cx: &mut TestAppContext,
            change: impl FnOnce(&mut Shell, &mut gpui_kit::Window, &mut Context<Shell>),
        ) {
            cx.update_window(self.window.into(), |_, window, cx| {
                self.shell.update(cx, |shell, cx| {
                    change(shell, window, cx);
                    shell.refresh(cx);
                });
            })
            .unwrap();
            cx.run_until_parked();
        }

        /// Whether anything was sent to an AI.
        fn sent(&self) -> bool {
            std::iter::from_fn(|| self.commands.try_recv().ok())
                .any(|command| matches!(command, Command::RunPrompt { .. }))
        }
    }

    #[gpui_kit::test]
    fn something_else_says_another_thing_and_changes_nothing_besides(cx: &mut TestAppContext) {
        let home = home(cx);
        let mut heard = std::collections::BTreeSet::new();
        for _ in 0..Tip::ALL.len() {
            assert!(
                heard.insert(home.said(cx)),
                "nothing is said twice in a round"
            );
            home.click("chat-tip-next", cx);
        }
        assert!(heard.contains(&home.said(cx)), "and then it starts over");
        assert_eq!(home.box_holds(cx), "");
        assert!(!home.sent());
    }

    #[gpui_kit::test]
    fn try_it_fills_the_box_and_never_sends(cx: &mut TestAppContext) {
        let home = home(cx);
        let said = home.said(cx);
        let (_, draft) = Tip::ALL
            .iter()
            .filter_map(|tip| tip.words(&UiLanguage::english()))
            .find(|(says, _)| *says == said)
            .expect("what was said is one of the tips");
        home.click("chat-tip-try", cx);
        assert_eq!(home.box_holds(cx), draft);
        assert!(!home.sent());
        // The bird makes way for what the person is about to write.
        cx.update_window(home.window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("chat-welcome").is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn each_new_chat_starts_on_the_next_tip(cx: &mut TestAppContext) {
        let home = home(cx);
        let first = home.said(cx);
        // The same untouched chat is used again, and still something new is said.
        home.change(cx, Shell::start_new_chat);
        let second = home.said(cx);
        home.change(cx, Shell::start_new_chat);
        let third = home.said(cx);
        assert!(first != second && second != third && first != third);
    }

    #[gpui_kit::test]
    fn a_skill_that_is_off_is_not_offered(cx: &mut TestAppContext) {
        let home = home(cx);
        home.change(cx, |shell, _, _| {
            for tip in Tip::ALL {
                assert!(shell.may_offer(tip), "{tip:?}");
            }
            let mut skills = shell.skills.skills().to_vec();
            for skill in &mut skills {
                if skill.name == "table" {
                    skill.enabled = false;
                }
            }
            shell.skills = sovra_core::skills::SkillCatalog::new(skills).unwrap();
            assert!(!shell.may_offer(Tip::Quotes));
            assert!(shell.may_offer(Tip::Letter));
        });
    }

    #[gpui_kit::test]
    fn what_waits_for_the_person_is_said_first(cx: &mut TestAppContext) {
        let home = home(cx);
        let tip = home.said(cx);
        home.change(cx, |shell, _, _| {
            for event in [
                CodeEvent::Loaded {
                    sessions: vec![session("kitchen", "Kitchen quotes")],
                    sandboxed: false,
                },
                CodeEvent::TurnStarted {
                    session_id: "kitchen".into(),
                    prompt: "Compare the quotes".into(),
                },
                CodeEvent::Question {
                    session_id: "kitchen".into(),
                    call_id: "q1".into(),
                    questions: Some(vec![QuestionPrompt {
                        header: "Quotes".into(),
                        question: "Which kitchen is it for?".into(),
                        options: Vec::new(),
                        multiple: false,
                    }]),
                },
            ] {
                let _ = shell.state.apply_event(&sovra_core::Event::Code(event));
            }
        });
        let waiting = home.said(cx);
        assert_eq!(waiting, "Kitchen quotes has a question for you.");
        home.click("chat-waiting-later", cx);
        assert_eq!(home.said(cx), tip, "later means the tips come back");
        // In the next chat it is still waiting, so it is said again.
        home.change(cx, Shell::start_new_chat);
        assert_eq!(home.said(cx), waiting);
        home.click("chat-waiting-open", cx);
        home.shell.read_with(cx, |shell, _| {
            assert_eq!(shell.state.active_tab, NavTab::Code);
        });
        assert!(!home.sent());
    }

    #[gpui_kit::test]
    fn a_language_without_tips_keeps_its_own_words(cx: &mut TestAppContext) {
        let home = home(cx);
        home.change(cx, |shell, _, cx| {
            let french = UiLanguage::from_tag("fr");
            design::set_ui_language(french.clone(), cx);
            shell.state.language = french;
        });
        cx.update_window(home.window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("chat-welcome-tip").is_none());
            assert!(window.find("chat-welcome-subtitle").visible());
            for starter in 0..STARTERS.len() {
                assert!(window.find(("chat-starter", starter)).visible());
            }
        })
        .unwrap();
    }
}
