//! What has already happened, in one place on Knowledge.
//!
//! The words are the same report Skills and `/find-patterns` show. This view
//! does not mine, teach, or send anything.

use gpui_kit::{AnyElement, Role};
use sovra_core::NavTab;
use sovra_core::mining::{COULD_NOT_LOOK, LOOKING, NOTHING_FOUND, offer_line};
use sovra_core::skills::{SkillCommand, SkillEvent};

use super::*;
use crate::projects_view::parts;

const NOTE: &str = "Sovra can look through what you and your helpers have done since you opened it, and say what it notices: steps that go together, what keeps happening, what often fails. These are suggestions, not saved facts and not new skills. Nothing is taught to a model, and nothing leaves this computer.";
const ADDING: &str = "Adding the helper…";
const NO_OFFER: &str =
    "There is no helper to add yet. Look at what happened first. Nothing was added.";
/// For a helper that was found while looking for one word: the report then has
/// no sentence for it.
const AN_OFFER: &str =
    "A helper is ready for you to add. It is not added until you choose Add this helper.";

/// What the place was asked last, and what it shows of that.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PatternPlace {
    now: Now,
    asked: Question,
    /// The last answer. It stays until there is another one.
    answer: Option<(Question, String)>,
    /// What the offered helper will do, in the words of the report.
    offer: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Now {
    /// Nothing is being asked: what shows is the last answer, if there is one.
    #[default]
    Resting,
    Looking,
    NothingFound,
    Unavailable,
    /// The helper was not added, and why.
    NotAdded(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Question {
    /// What happened, or only what has to do with these words.
    Happened(String),
    WhichHelper,
    WhatToTeach,
    AddHelper(String),
}

impl Default for Question {
    fn default() -> Self {
        Self::Happened(String::new())
    }
}

impl Question {
    /// What the answer is called on the page.
    fn title(&self) -> &'static str {
        match self {
            Self::Happened(_) | Self::AddHelper(_) => "What Sovra noticed",
            Self::WhichHelper => "Which helper to try first",
            Self::WhatToTeach => "What is ready to teach",
        }
    }

    /// What helps when there is no answer.
    fn without_answer(&self) -> &'static str {
        match self {
            Self::Happened(words) if !words.is_empty() => {
                "Nothing that happened has to do with those words. Look at everything that happened, or try another word."
            }
            Self::Happened(_) | Self::AddHelper(_) => {
                "Sovra needs to have seen the same steps at least twice since you opened it. Use your helpers as you like, and look again before you close Sovra."
            }
            Self::WhichHelper => {
                "No helper has done better than the others yet. Use a few of them, and ask again later."
            }
            Self::WhatToTeach => {
                "Nothing you saved has worked out often enough yet. Save your work as you go, and ask again later."
            }
        }
    }

    fn command(&self) -> SkillCommand {
        match self {
            Self::Happened(query) => SkillCommand::Discover {
                query: query.clone(),
            },
            Self::WhichHelper => SkillCommand::RecommendHelper,
            Self::WhatToTeach => SkillCommand::LabelTeaching,
            Self::AddHelper(name) => SkillCommand::ConfirmHelper { name: name.clone() },
        }
    }
}

impl Shell {
    pub(crate) fn look_for_patterns(&mut self, query: &str, cx: &mut Context<Self>) {
        self.pattern_added = None;
        self.ask_pattern(Question::Happened(query.trim().to_owned()), cx);
    }

    pub(crate) fn confirm_offered_helper(&mut self, name: &str, cx: &mut Context<Self>) {
        // Skills Try and `/confirm-helper` arrive with no extra words. They add
        // the same helper the Knowledge button is showing.
        let typed = name.trim();
        let chosen = if typed.is_empty() {
            self.pattern_offer.clone().unwrap_or_default()
        } else {
            typed.to_owned()
        };
        if chosen.is_empty() {
            self.pattern_place.now = Now::NotAdded(NO_OFFER.to_owned());
            NO_OFFER.clone_into(&mut self.skill_library.notice);
            self.skill_menu.notice = Some(NO_OFFER.to_owned());
            cx.notify();
            return;
        }
        let question = Question::AddHelper(chosen);
        let sent = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Skills(question.command()));
        self.pattern_place.asked = question;
        self.pattern_place.now = Now::Looking;
        if sent.is_err() {
            self.pattern_place.now = Now::Unavailable;
            COULD_NOT_LOOK.clone_into(&mut self.skill_library.notice);
            self.skill_menu.notice = Some(COULD_NOT_LOOK.to_owned());
        }
        cx.notify();
    }

    pub(crate) fn ask_which_helper(&mut self, cx: &mut Context<Self>) {
        self.ask_pattern(Question::WhichHelper, cx);
    }

    pub(crate) fn ask_what_to_teach(&mut self, cx: &mut Context<Self>) {
        self.ask_pattern(Question::WhatToTeach, cx);
    }

    fn ask_pattern(&mut self, question: Question, cx: &mut Context<Self>) {
        let sent = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Skills(question.command()));
        self.pattern_place.asked = question;
        if sent.is_ok() {
            self.pattern_place.now = Now::Looking;
            LOOKING.clone_into(&mut self.skill_library.notice);
            self.say_taken(LOOKING, cx);
        } else {
            self.pattern_place.now = Now::Unavailable;
            COULD_NOT_LOOK.clone_into(&mut self.skill_library.notice);
            self.skill_menu.notice = Some(COULD_NOT_LOOK.to_owned());
        }
        cx.notify();
    }

    /// The same question once more, after it could not be answered.
    fn ask_pattern_again(&mut self, cx: &mut Context<Self>) {
        match self.pattern_place.asked.clone() {
            Question::AddHelper(name) => self.confirm_offered_helper(&name, cx),
            question => self.ask_pattern(question, cx),
        }
    }

    /// The runtime's answer to what was asked last.
    pub(crate) fn pattern_answered(&mut self, message: &str, offer: Option<&str>) {
        let place = &mut self.pattern_place;
        if matches!(place.asked, Question::AddHelper(_)) {
            // A helper that is added is told as saved. Words say why it was not.
            place.now = Now::NotAdded(message.to_owned());
            return;
        }
        if message == COULD_NOT_LOOK {
            place.now = Now::Unavailable;
            return;
        }
        // Only a look at what happened says whether there is a helper to add.
        // The other questions never do, and must not take the offer away.
        if matches!(place.asked, Question::Happened(_)) {
            self.pattern_offer = offer.map(str::to_owned);
            place.offer = offer_line(message).map(str::to_owned);
        }
        if message == NOTHING_FOUND {
            place.now = Now::NothingFound;
            place.answer = None;
        } else {
            place.now = Now::Resting;
            place.answer = Some((place.asked.clone(), message.to_owned()));
        }
    }

    /// Whether the offered helper was added, as the skills say it.
    pub(crate) fn pattern_helper_heard(&mut self, event: &SkillEvent) {
        let adding = matches!(
            (&self.pattern_place.asked, &self.pattern_place.now),
            (Question::AddHelper(_), Now::Looking)
        );
        if let SkillEvent::Saved(skill) = event
            && self.pattern_offer.as_deref() == Some(skill.name.as_str())
        {
            self.pattern_offer = None;
            self.pattern_place.offer = None;
            self.pattern_place.now = Now::Resting;
            self.pattern_added = Some(format!(
                "You added {}. It is a helper now. Nothing was taught to a model, and nothing left this computer.",
                skill.title
            ));
        } else if let SkillEvent::Error(why) = event
            && adding
        {
            self.pattern_place.now = Now::NotAdded(why.clone());
        }
    }
}

pub(super) fn render(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .id("knowledge-what-happened")
        .test_support()
        .role(Role::Group)
        .aria_label("What has happened")
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .gap(t.space.large)
        .child(
            div()
                .id("knowledge-patterns-note")
                .test_support()
                .role(Role::Note)
                .aria_label(NOTE)
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(design::paragraph(NOTE)),
        )
        .child(questions(cx))
        .children(progress(shell, cx))
        .children(
            shell
                .pattern_offer
                .as_ref()
                .map(|_| offered(shell, "knowledge-offer-text", "knowledge-add-helper", cx)),
        )
        .children(added(shell, cx))
        .children(answer(shell, cx))
}

/// The one thing to do here, and two questions beside it.
fn questions(cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.small)
        .child(design::in_sight(
            design::primary_button("knowledge-look-patterns", "Look at what happened", cx)
                .on_click(cx.listener(|shell, _, _, cx| shell.look_for_patterns("", cx))),
        ))
        .child(design::in_sight(
            design::calm_button("knowledge-try-first", "Which helper should I try?", cx)
                .on_click(cx.listener(|shell, _, _, cx| shell.ask_which_helper(cx))),
        ))
        .child(design::in_sight(
            design::calm_button("knowledge-what-to-teach", "What is ready to teach?", cx)
                .on_click(cx.listener(|shell, _, _, cx| shell.ask_what_to_teach(cx))),
        ))
}

/// How the last question stands, when there is more to say than its answer.
fn progress(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let t = design::tokens(cx);
    let place = &shell.pattern_place;
    Some(match &place.now {
        Now::Resting => return None,
        Now::Looking => {
            let words = match place.asked {
                Question::AddHelper(_) => ADDING,
                Question::Happened(_) | Question::WhichHelper | Question::WhatToTeach => LOOKING,
            };
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap(t.space.small)
                .child(design::spinner(
                    Icon::new(IconName::LoaderCircle)
                        .small()
                        .text_color(t.text_secondary),
                ))
                .child(
                    design::announced(
                        div()
                            .id("knowledge-patterns-looking")
                            .test_support()
                            .role(Role::Status)
                            .aria_label(words),
                    )
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .child(words),
                )
                .into_any_element()
        }
        Now::NothingFound => v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .child(
                design::announced(
                    div()
                        .id("knowledge-patterns-empty")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(NOTHING_FOUND),
                )
                .sovra_text(TextRole::Title, cx)
                .child(NOTHING_FOUND),
            )
            .child(parts::caption(
                "knowledge-patterns-what-helps",
                place.asked.without_answer(),
                cx,
            ))
            .into_any_element(),
        Now::Unavailable => parts::problem(
            "knowledge-patterns-unavailable",
            COULD_NOT_LOOK,
            Some(
                design::in_sight(
                    design::calm_button("knowledge-patterns-again", "Try again", cx)
                        .on_click(cx.listener(|shell, _, _, cx| shell.ask_pattern_again(cx))),
                )
                .into_any_element(),
            ),
            cx,
        ),
        Now::NotAdded(why) => parts::problem("knowledge-patterns-not-added", why.clone(), None, cx),
    })
}

/// That the helper was added, and the way to where helpers are.
fn added(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let t = design::tokens(cx);
    let words = shell.pattern_added.clone()?;
    Some(
        v_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.small)
            .child(
                design::announced(
                    div()
                        .id("knowledge-patterns-added")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(words.clone()),
                )
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(design::paragraph(words)),
            )
            .child(design::in_sight(
                design::calm_button("knowledge-open-skills", "See it in Skills", cx)
                    .on_click(cx.listener(|shell, _, _, cx| shell.select_tab(NavTab::Skills, cx))),
            ))
            .into_any_element(),
    )
}

/// The last answer, one thing that was noticed after the other. The helper it
/// offers has a place of its own over it.
fn answer(shell: &Shell, cx: &Context<Shell>) -> Option<AnyElement> {
    let t = design::tokens(cx);
    let (question, message) = shell.pattern_place.answer.as_ref()?;
    let offer = offer_line(message);
    Some(
        v_flex()
            .id("knowledge-patterns-found")
            .test_support()
            .role(Role::Note)
            .aria_label(message.clone())
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(
                div()
                    .sovra_text(TextRole::Title, cx)
                    .child(question.title()),
            )
            .children(
                message
                    .lines()
                    .filter(|line| Some(*line) != offer)
                    .map(|line| {
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Body, cx)
                            .child(design::paragraph(line.to_owned()))
                    }),
            )
            .into_any_element(),
    )
}

/// What the offered helper will do, with the press that adds it.
fn offered(
    shell: &Shell,
    text: &'static str,
    press: &'static str,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let words = shell
        .pattern_place
        .offer
        .clone()
        .unwrap_or_else(|| AN_OFFER.to_owned());
    v_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.small)
        .child(
            div()
                .id(text)
                .test_support()
                .role(Role::Note)
                .aria_label(words.clone())
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(design::paragraph(words)),
        )
        .children(shell.pattern_offer.clone().map(|name| {
            design::in_sight(design::calm_button(press, "Add this helper", cx).on_click(
                cx.listener(move |shell, _, _, cx| {
                    shell.confirm_offered_helper(&name, cx);
                }),
            ))
        }))
        .into_any_element()
}

/// The helper that was offered, with the press that adds it: one of the things
/// that wait for a person's yes or no.
pub(super) fn offer(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    v_flex()
        .id("knowledge-waiting-helper")
        .test_support()
        .w_full()
        .min_w_0()
        .child(offered(
            shell,
            "knowledge-waiting-helper-text",
            "knowledge-waiting-add-helper",
            cx,
        ))
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::Root;
    use gpui_kit::{AppContext as _, TestAppContext, px, size};
    use sovra_core::skills::{SkillAction, SkillEvent};
    use sovra_core::{Command, Event, NavTab};
    use sovra_runtime::Client;

    fn settle(cx: &mut TestAppContext) {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn confirm_from_skills_uses_the_offered_helper(cx: &mut TestAppContext) {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut held = None;
        let window = cx.open_window(size(px(640.), px(420.)), |window, cx| {
            let shell = cx.new(|cx| {
                let mut shell = crate::Shell::new(0, window, cx);
                shell.select_tab(NavTab::Knowledge, cx);
                shell
            });
            held = Some(shell.clone());
            Root::new(shell, window, cx)
        });
        let shell = held.expect("shell");
        events
            .send_blocking(Event::Skills(SkillEvent::Found {
                message: "A helper is ready for you to add: Help with research, then report. It is not added until you choose Add this helper.".into(),
                offer: Some("helper-research-report".into()),
            }))
            .unwrap();
        settle(cx);
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.run_skill_action(SkillAction::ConfirmHelper, "", window, cx);
            });
        })
        .unwrap();
        let sent = std::iter::from_fn(|| commands.try_recv().ok()).any(|command| {
            matches!(
                command,
                Command::Skills(sovra_core::skills::SkillCommand::ConfirmHelper { name })
                    if name == "helper-research-report"
            )
        });
        assert!(sent, "empty confirm must send the offered helper");

        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.pattern_offer = None;
                shell.run_skill_action(SkillAction::ConfirmHelper, "", window, cx);
                assert!(matches!(
                    &shell.pattern_place.now,
                    super::Now::NotAdded(why) if why.contains("Nothing was added")
                ));
            });
        })
        .unwrap();
        let extra = std::iter::from_fn(|| commands.try_recv().ok()).any(|command| {
            matches!(
                command,
                Command::Skills(sovra_core::skills::SkillCommand::ConfirmHelper { .. })
            )
        });
        assert!(!extra, "nothing is added when no helper is offered");
    }
}
