//! What has already happened, in one place on Knowledge.
//!
//! The words are the same report Skills and `/find-patterns` show. This view
//! does not mine, teach, or send anything.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _,
};
use gpui_kit::{TestSupportExt as _, div};
use sovra_core::Command;
use sovra_core::mining::{COULD_NOT_LOOK, LOOKING, NOTHING_FOUND};
use sovra_core::skills::SkillCommand;

use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, TextRole};
use crate::shell::Shell;

/// How the Knowledge place looks while someone asks what happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PatternPlace {
    Empty,
    Looking,
    Found(String),
    Unavailable,
}

impl Shell {
    pub(crate) fn look_for_patterns(&mut self, query: &str, cx: &mut Context<Self>) {
        self.pattern_added = None;
        self.dispatch_pattern(
            SkillCommand::Discover {
                query: query.trim().to_owned(),
            },
            cx,
        );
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
            self.pattern_place = PatternPlace::Found(
                "Choose Add this helper in Knowledge. Nothing was added.".into(),
            );
            self.skill_library.notice = self.pattern_message().into();
            self.skill_menu.notice = Some(self.skill_library.notice.clone());
            cx.notify();
            return;
        }
        let sent =
            cx.global::<RuntimeClient>()
                .0
                .send(Command::Skills(SkillCommand::ConfirmHelper {
                    name: chosen,
                }));
        if sent.is_err() {
            self.pattern_place = PatternPlace::Unavailable;
            self.skill_library.notice = COULD_NOT_LOOK.into();
            self.skill_menu.notice = Some(COULD_NOT_LOOK.into());
        }
        cx.notify();
    }

    pub(crate) fn ask_which_helper(&mut self, cx: &mut Context<Self>) {
        self.dispatch_pattern(SkillCommand::RecommendHelper, cx);
    }

    pub(crate) fn ask_what_to_teach(&mut self, cx: &mut Context<Self>) {
        self.dispatch_pattern(SkillCommand::LabelTeaching, cx);
    }

    fn dispatch_pattern(&mut self, command: SkillCommand, cx: &mut Context<Self>) {
        let sent = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Skills(command));
        if sent.is_ok() {
            self.pattern_place = PatternPlace::Looking;
            LOOKING.clone_into(&mut self.skill_library.notice);
            self.say_taken(LOOKING, cx);
        } else {
            self.pattern_place = PatternPlace::Unavailable;
            COULD_NOT_LOOK.clone_into(&mut self.skill_library.notice);
            self.skill_menu.notice = Some(COULD_NOT_LOOK.to_owned());
        }
        cx.notify();
    }

    fn pattern_message(&self) -> &str {
        match &self.pattern_place {
            PatternPlace::Empty => NOTHING_FOUND,
            PatternPlace::Looking => LOOKING,
            PatternPlace::Found(message) => message.as_str(),
            PatternPlace::Unavailable => COULD_NOT_LOOK,
        }
    }
}

pub(crate) fn render(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement {
    let t = design::tokens(cx);
    let (status_id, status_text) = match &shell.pattern_place {
        PatternPlace::Empty => ("knowledge-patterns-empty", NOTHING_FOUND.to_owned()),
        PatternPlace::Looking => ("knowledge-patterns-looking", LOOKING.to_owned()),
        PatternPlace::Found(message) => ("knowledge-patterns-found", message.clone()),
        PatternPlace::Unavailable => ("knowledge-patterns-unavailable", COULD_NOT_LOOK.to_owned()),
    };
    let offer = shell.pattern_offer.clone();
    v_flex()
        .id("knowledge-what-happened")
        .test_support()
        .w_full()
        .max_w(t.layout.reading_width)
        .min_w_0()
        .flex_shrink_0()
        .gap(t.space.small)
        .py(t.space.small)
        .child(
            div()
                .sovra_text(TextRole::SectionTitle, cx)
                .child("What has happened"),
        )
        .child(
            div()
                .id("knowledge-patterns-note")
                .test_support()
                .aria_label("These are suggestions, not saved facts and not new skills.")
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child("These are suggestions, not saved facts and not new skills. Nothing is taught to a model, and nothing leaves this computer."),
        )
        .child(
            design::primary_button("knowledge-look-patterns", "Look at what happened", cx)
                .on_click(cx.listener(|shell, _, _, cx| shell.look_for_patterns("", cx))),
        )
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.small)
                .child(
                    design::button("knowledge-try-first", "Which helper should I try?", cx).on_click(
                        cx.listener(|shell, _, _, cx| shell.ask_which_helper(cx)),
                    ),
                )
                .child(
                    design::button("knowledge-what-to-teach", "What is ready to teach?", cx)
                        .on_click(cx.listener(|shell, _, _, cx| shell.ask_what_to_teach(cx))),
                )
                .children(offer.map(|name| {
                    design::button("knowledge-add-helper", "Add this helper", cx).on_click(
                        cx.listener(move |shell, _, _, cx| {
                            shell.confirm_offered_helper(&name, cx);
                        }),
                    )
                })),
        )
        .child(
            div()
                .id(status_id)
                .test_support()
                .aria_label(status_text.clone())
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(status_text),
        )
        .children(shell.pattern_added.clone().map(|added| {
            div()
                .id("knowledge-patterns-added")
                .test_support()
                .aria_label(added.clone())
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .child(added)
        }))
}

/// The helper that was offered, with the press that adds it: one of the things
/// that wait for a person's yes or no.
pub(super) fn offer(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let words = shell.pattern_message().to_owned();
    v_flex()
        .id("knowledge-waiting-helper")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .child(
            div()
                .id("knowledge-waiting-helper-text")
                .test_support()
                .role(gpui_kit::Role::Note)
                .aria_label(words.clone())
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(design::paragraph(words)),
        )
        .children(shell.pattern_offer.clone().map(|name| {
            design::calm_button("knowledge-waiting-add-helper", "Add this helper", cx)
                .self_start()
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.confirm_offered_helper(&name, cx);
                }))
        }))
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
                assert!(shell.pattern_message().contains("Nothing was added"));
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
