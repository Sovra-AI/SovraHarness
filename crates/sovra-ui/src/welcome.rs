//! The empty chat: Sovra speaks first. The bird says one thing it can really do, or
//! what is waiting for the person, in a speech bubble. **Try it** and the starters under
//! it only fill the message box; nothing here sends, and nothing changes by itself.
//!
//! What is said, and in which order, is `sovra_core::tips`.

use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::{button::ButtonVariants as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled, TestSupportExt as _, Window, div,
};
use sovra_core::NavTab;
use sovra_core::models::ChromeKey;
use sovra_core::tips::{self, PutOff, Tip, TipButton, Waiting};

use crate::design::{self, FitsPane as _, SovraStyled as _, TextRole};
use crate::shell::{Shell, logo, wall_time};

/// Which tip is on, and what the person did with it.
#[derive(Debug, Default)]
pub(crate) struct Hello {
    /// The place among the tips. It starts at the number of saved conversations, so Sovra
    /// does not open on the first tip each time, and is kept here from then on: a chat
    /// that comes in from a phone does not change what is being read.
    place: Option<usize>,
    /// How often **Something else** was pressed in this chat, and when last. The bird moves
    /// then, and only then: not when the person comes back from another page.
    asked: usize,
    asked_at: Option<Instant>,
    /// What the person will answer later. They hear tips in this chat until something new
    /// waits for them.
    later: PutOff,
    /// It has waited long enough for what it does not know yet, and says what it can.
    waited: bool,
}

/// How long the first words may stay out of sight after the start. What they depend on is
/// here much sooner, unless something is wrong with it.
pub(crate) const FIRST_WORDS_WAIT: Duration = Duration::from_secs(1);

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
    fn ask(&mut self) {
        self.asked += 1;
        self.asked_at = Some(Instant::now());
    }

    /// Whether a movement of this length, which began with the last press, is still going on.
    fn moves(&self, length: Duration) -> bool {
        self.asked_at.is_some_and(|at| at.elapsed() < length)
    }

    /// The saved conversations are here. Only the first time counts.
    pub(crate) fn begin(&mut self, conversations: usize) {
        self.place.get_or_insert(conversations);
    }
}

impl Shell {
    /// `None` for a guest, who gave no name.
    fn first_name(&self) -> Option<&str> {
        let guest = self
            .state
            .auth
            .session()
            .is_some_and(sovra_core::auth::AuthSession::is_guest);
        self.state
            .user
            .full_name
            .split_whitespace()
            .next()
            .filter(|_| !guest)
    }

    /// A new chat starts on the next tip, also when an untouched one is used again.
    pub(crate) fn greet_anew(&mut self, cx: &App) {
        self.hello = Hello {
            place: Some(self.next_place(cx)),
            waited: self.hello.waited,
            ..Hello::default()
        };
    }

    /// The empty chat now says what it can. Everything is drawn again only where that is seen.
    pub(crate) fn stop_waiting_for_first_words(&mut self, cx: &mut Context<Self>) {
        let seen = self.state.active_tab == NavTab::Chat && !self.knows_what_to_say();
        self.hello.waited = true;
        if seen {
            self.refresh(cx);
        }
    }

    /// Whether Sovra knows what to say: the hour for the greeting, the saved chats for the
    /// tip, and the AI for whether a tip helps at all. Before that, right after the start,
    /// other words would stand here for a moment and change while they are read.
    fn knows_what_to_say(&self) -> bool {
        let state = &self.state;
        self.hello.waited
            || (state.models_loaded && state.local_zone.is_some() && self.hello.place.is_some())
    }

    fn tip(&self, cx: &App) -> Option<Tip> {
        tips::tip(self.hello.place.unwrap_or_default(), |tip| {
            self.may_offer(tip, cx)
        })
    }

    fn next_place(&self, cx: &App) -> usize {
        self.tip(cx).map_or(0, tips::place_after)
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
    fn may_offer(&self, tip: Tip, cx: &App) -> bool {
        let on = tip
            .skills()
            .iter()
            .all(|name| self.skills.find(name).is_some_and(|skill| skill.enabled));
        on && match tip {
            Tip::Remember => {
                let models = self.models();
                let preferences = &models.read(cx).state.preferences;
                preferences.agent_settings.memory_enabled
            }
            Tip::Research => {
                let models = self.models();
                let preferences = &models.read(cx).state.preferences;
                preferences.agent_settings.web_search_enabled
            }
            Tip::Phone => self.state.remote_control.phones.is_empty(),
            Tip::Folder => self.file_index.state.roots.is_empty(),
            _ => true,
        }
    }

    fn says(&self, cx: &App) -> Option<Says> {
        let language = &self.state.language;
        if let Some(waiting) = tips::waiting(
            &self.state.code.board,
            &self.state.workflow_runs.questions,
            &self.hello.later,
        ) && let Some(words) = waiting.words(language)
        {
            return Some(Says::Waiting(waiting, words));
        }
        let (says, draft) = self.tip(cx)?.words(language)?;
        Some(Says::Tip(says, draft))
    }

    fn open_what_waits(&mut self, waiting: &Waiting, window: &mut Window, cx: &mut Context<Self>) {
        match waiting {
            Waiting::Session { id, .. } => self.open_coding_agent(id, cx),
            Waiting::Sessions(_) => {
                // They were counted in every project, so every project is shown.
                let shown = self.state.code.all_projects();
                self.select_tab(NavTab::Code, cx);
                self.code_view.update(cx, |view, cx| {
                    if !shown {
                        view.show_all_projects(window, cx);
                    }
                    view.show_agents(cx);
                });
            }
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
    } else if let Some((greeting, says)) = shell.greeting().zip(shell.says(cx)) {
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
        .child(
            block
                .flex_shrink_0()
                .when(!shell.knows_what_to_say(), |block| block.opacity(0.)),
        )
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
/// languages the tips are not written in. Without a name "Good morning" reads better, where
/// there is one.
fn question(shell: &Shell, cx: &Context<Shell>) -> impl IntoElement + use<> {
    let ask = |name| design::chrome(cx, ChromeKey::ChatWelcomeTitle).replace("{name}", name);
    let title = match shell.first_name() {
        Some(name) => ask(name),
        None => shell
            .greeting()
            .unwrap_or_else(|| ask(design::chrome(cx, ChromeKey::ChatWelcomeGuest))),
    };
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
        // The bird stands at the bubble's small corner. In a row that wraps upwards, the
        // start is at the bottom.
        .items_start()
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
        .id("chat-bird")
        .test_support()
        .flex_shrink_0()
        .relative()
        .child(logo("chat-welcome-logo", t.layout.logo_hero));
    if !shell.hello.moves(t.motion.hop) {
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
                design::speech_button("chat-waiting-open", answer, true, cx).on_click(cx.listener(
                    move |shell, _, window, cx| {
                        shell.open_what_waits(&waiting, window, cx);
                    },
                )),
                design::speech_button("chat-waiting-later", label(TipButton::Later), false, cx)
                    .on_click(cx.listener(|shell, _, _, cx| {
                        shell.hello.later = PutOff::all(
                            &shell.state.code.board,
                            &shell.state.workflow_runs.questions,
                        );
                        shell.hello.ask();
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
                    shell.return_to_message_box(window, cx);
                })),
            design::speech_button("chat-tip-next", label(TipButton::SomethingElse), false, cx)
                .icon(IconName::RefreshCw)
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.hello.place = Some(shell.next_place(cx));
                    shell.hello.ask();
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
    let said = if shell.hello.moves(t.motion.enter) {
        let rise = t.motion.enter_distance;
        said.relative()
            .with_animation(
                ("chat-tip-in", shell.hello.asked),
                Animation::new(t.motion.enter),
                move |said, gone| said.opacity(gone).top(rise * (1. - gone)),
            )
            .into_any_element()
    } else {
        said.into_any_element()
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
                        shell.return_to_message_box(window, cx);
                    }))
            },
        ))
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AppContext as _, Entity, Focusable as _, TestAppContext, WindowHandle, px, size,
    };
    use sovra_core::code::question::QuestionPrompt;
    use sovra_core::code::{CodeCommand, CodeEvent, CodeSessionSummary, PermissionMode};
    use sovra_core::models::{SetupStage, UiLanguage};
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
            surface: sovra_core::code::Surface::Transcript,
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
            change: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>),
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

        /// Sessions, each with a question for the person.
        fn asks(&self, sessions: &[&str], cx: &mut TestAppContext) {
            self.change(cx, |shell, _, _| {
                let loaded = CodeEvent::Loaded {
                    sessions: sessions
                        .iter()
                        .map(|id| session(id, &format!("The {id} quotes")))
                        .collect(),
                    sandboxed: false,
                };
                let mut events = vec![loaded];
                for id in sessions {
                    events.push(CodeEvent::TurnStarted {
                        session_id: (*id).into(),
                        prompt: "Compare the quotes".into(),
                    });
                    events.push(CodeEvent::Question {
                        session_id: (*id).into(),
                        call_id: format!("ask-{id}"),
                        questions: Some(vec![QuestionPrompt {
                            header: "Quotes".into(),
                            question: "Which one is it for?".into(),
                            options: Vec::new(),
                            multiple: false,
                        }]),
                    });
                }
                for event in events {
                    let _ = shell.state.apply_event(&sovra_core::Event::Code(event));
                }
            });
        }

        /// What the runtime was asked to do since the last time this was called.
        fn told(&self) -> Vec<Command> {
            std::iter::from_fn(|| self.commands.try_recv().ok()).collect()
        }

        /// Whether anything was sent to an AI.
        fn sent(&self) -> bool {
            self.told()
                .iter()
                .any(|command| matches!(command, Command::RunPrompt { .. }))
        }
    }

    #[gpui_kit::test]
    fn the_first_words_wait_until_nothing_will_change_them(cx: &mut TestAppContext) {
        let started = home(cx);
        let ready = |home: &Home, cx: &mut TestAppContext| {
            home.shell
                .read_with(cx, |shell, _| shell.knows_what_to_say())
        };
        started.change(cx, |shell, _, _| {
            shell.state.models_loaded = true;
            shell.hello.begin(2);
        });
        assert!(!ready(&started, cx), "the greeting still needs the hour");
        started.change(cx, |shell, _, _| {
            shell.state.local_zone = Some(sovra_core::LocalZone::utc());
        });
        assert!(ready(&started, cx));

        // Something is wrong and part of it never comes: Sovra says what it can.
        started.change(cx, |shell, _, _| shell.state.local_zone = None);
        assert!(!ready(&started, cx));
        cx.executor().advance_clock(FIRST_WORDS_WAIT);
        cx.run_until_parked();
        assert!(ready(&started, cx));
        started.change(cx, |shell, _, cx| shell.greet_anew(cx));
        assert!(ready(&started, cx), "it waits at the start only");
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
        cx.update_window(home.window.into(), |_, window, cx| {
            let input = home.shell.read(cx).composer_input.clone();
            let ready = input.read(cx).focus_handle(cx).is_focused(window);
            assert!(ready, "the person can go on writing");
        })
        .unwrap();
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
        home.change(cx, |shell, _, cx| {
            for tip in Tip::ALL {
                assert!(shell.may_offer(tip, cx), "{tip:?}");
            }
            let mut skills = shell.skills.skills().to_vec();
            for skill in &mut skills {
                // A text at a set time needs the timer as well as the messenger.
                if ["table", "scheduler"].contains(&skill.name.as_str()) {
                    skill.enabled = false;
                }
            }
            shell.skills = sovra_core::skills::SkillCatalog::new(skills).unwrap();
            for off in [Tip::Quotes, Tip::Schedule, Tip::Message] {
                assert!(!shell.may_offer(off, cx), "{off:?}");
            }
            assert!(shell.may_offer(Tip::Letter, cx));
            assert!(shell.may_offer(Tip::Remember, cx));
            shell.models().update(cx, |models, _| {
                models.state.preferences.agent_settings.memory_enabled = false;
            });
            assert!(!shell.may_offer(Tip::Remember, cx), "nothing is remembered");
        });
    }

    #[gpui_kit::test]
    fn what_waits_for_the_person_is_said_first(cx: &mut TestAppContext) {
        let home = home(cx);
        let tip = home.said(cx);
        home.asks(&["kitchen"], cx);
        let waiting = home.said(cx);
        assert_eq!(waiting, "The kitchen quotes has a question for you.");
        home.click("chat-waiting-later", cx);
        assert_eq!(home.said(cx), tip, "later means the tips come back");
        // In the next chat it is still waiting, so it is said again.
        home.change(cx, Shell::start_new_chat);
        assert_eq!(home.said(cx), waiting);
        home.click("chat-waiting-open", cx);
        home.shell.read_with(cx, |shell, _| {
            assert_eq!(shell.state.active_tab, NavTab::Code);
        });
        let told = home.told();
        assert!(told.iter().any(|command| matches!(
            command,
            Command::Code(CodeCommand::Resume { session_id }) if session_id == "kitchen"
        )));
    }

    #[gpui_kit::test]
    fn several_that_wait_are_shown_together_from_every_project(cx: &mut TestAppContext) {
        let home = home(cx);
        home.asks(&["kitchen", "garden"], cx);
        assert_eq!(home.said(cx), "2 sessions need an answer from you.");
        home.click("chat-waiting-open", cx);
        let everything = home
            .told()
            .iter()
            .any(|command| matches!(command, Command::Code(CodeCommand::ShowAllProjects)));
        assert!(everything, "they were counted in every project");
        cx.update_window(home.window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("code-agents-title").visible());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn a_guest_is_greeted_without_a_name(cx: &mut TestAppContext) {
        let home = home(cx);
        let greeting = |cx: &mut TestAppContext| {
            home.shell
                .read_with(cx, |shell, _| shell.greeting().expect("English has one"))
        };
        home.change(cx, |shell, _, _| {
            shell.state.user.full_name = "Ada Lovelace".into();
        });
        assert!(greeting(cx).ends_with(", Ada"));
        home.change(cx, |shell, _, _| {
            let guest = sovra_core::auth::AuthSession::guest(sovra_core::Timestamp(1));
            shell.state.user.full_name = guest.full_name.clone();
            shell.state.auth.phase = sovra_core::auth::AuthPhase::SignedIn(guest);
        });
        assert!(!greeting(cx).contains(','), "{}", greeting(cx));
        // Also while no AI is chosen, where a person with a name is asked by it.
        home.change(cx, |shell, _, _| {
            shell.state.models_loaded = true;
            shell.state.has_active_llm = false;
            shell.state.setup_stage = SetupStage::NeedsModelSelection {
                connected_service: "Ollama".into(),
                key_preview: None,
            };
        });
        let hello = greeting(cx);
        cx.update_window(home.window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("chat-first-step").visible());
            let title = window.find("chat-welcome-title");
            assert_eq!(title.label(), Some(hello.as_str()));
        })
        .unwrap();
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
