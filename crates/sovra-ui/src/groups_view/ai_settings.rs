//! Tab 3 — **AI & Settings**: Ask Group Memories, memory privacy toggles, Shared AI
//! Compute & Training toggles, plus a collapsed-by-default **Advanced** accordion
//! (Custom Relay, Signed Audit History, and Leave Group).

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, button::ButtonVariants as _, h_flex,
    input::Input, v_flex,
};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
    prelude::FluentBuilder as _,
};
use sovra_core::group::{
    FederatedSettings, GroupCommand, Reachability, WorkSettings, check_relay, relay_summary,
};
use sovra_core::{Timestamp, format_relative_time};

use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::model_connection_editor::field;
use crate::models_view::{ModelsView, caption};

use super::{heading, now_millis, send, switch_row, value, words};

/// How long ago an answer was saved on the computer it came from, in words:
/// "just now", "3h ago".
fn saved_words(at: Timestamp, now: Timestamp) -> String {
    let ago = format_relative_time(at, now);
    if ago == "now" {
        "just now".to_owned()
    } else {
        format!("{ago} ago")
    }
}

impl ModelsView {
    pub(super) fn render_ai_settings_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let federated = self.groups.federated.clone();
        let federated_answer = federated.clone();
        let federated_ask = federated.clone();
        let work = self.groups.work;
        let mut root = v_flex()
            .id("groups-ai-settings")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.large);

        // Ask Group Memories
        let asking = self.groups_form.asking.is_some();
        let ask_empty = value(&self.groups_form.ask, cx).is_empty();
        let ask_disabled = asking || ask_empty;
        let ask_label = if asking { "Asking…" } else { "Ask group" };
        let ask_to = self
            .groups
            .group
            .as_ref()
            .map_or_else(|| "your group".to_owned(), |group| group.name.clone());
        // The drawing's message box: the chip that says who is asked, the
        // words, and the round arrow, in one glass pill.
        let ask_box = design::message_pill("groups-ask-box", self.groups_form.ask_focused, cx)
            .child(design::message_chip(
                "groups-ask-to",
                design::ChipKind::To,
                Some("To"),
                ask_to,
                cx,
            ))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.groups_form.ask)
                        .id("groups-ask-input")
                        .aria_label("Ask your group's memories")
                        .appearance(false)
                        .bordered(false),
                ),
            )
            .child(
                design::send_button("groups-ask", !ask_disabled, cx)
                    .accessibility_label(ask_label)
                    .tooltip(ask_label)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.submit_ask_group(cx);
                    })),
            );
        let mut ask_card = v_flex()
            .id("groups-federated")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .sovra_surface(Surface::Subtle, cx)
            .child(heading("Ask group memories", cx))
            .child(words(
                "Questions go only to computers that have answering turned on. Everything else stays private on each device.",
                cx,
            ))
            .child(ask_box)
            // The arrow cannot say it is busy, so a line under the box does.
            .children(asking.then(|| {
                design::announced(
                    div()
                        .id("groups-asking")
                        .test_support()
                        .role(Role::Status)
                        .aria_label("Asking…"),
                )
                .sovra_text(TextRole::Fine, cx)
                .text_color(t.text_secondary)
                .child("Asking…")
            }));
        if let Some((question, answers)) = &self.groups.answers
            && self.groups_form.asking.is_none()
        {
            let now = Timestamp(now_millis());
            // One exchange as the drawing has a conversation: the question in
            // the person's own bubble, each answer as a reply on the page.
            let mut list = v_flex()
                .id("groups-answers")
                .test_support()
                .role(Role::Group)
                .aria_label(format!("Answers to “{question}”"))
                .w_full()
                .min_w_0()
                .child(
                    design::own_bubble("groups-question", question.clone()).caption(
                        design::caption("groups-question-caption", "", "You to the group", cx),
                    ),
                );
            if answers.is_empty() {
                let none = "No answers came back from online members.";
                list = list.child(
                    design::event_row("groups-no-answers", design::RoundMark::Quiet, none, cx)
                        .role(Role::Note)
                        .aria_label(none),
                );
            }
            for (index, answer) in answers.iter().enumerate() {
                let rest = format!(
                    "{} · saved {}",
                    answer.computer,
                    saved_words(answer.recorded_at, now)
                );
                list = list.child(
                    design::reply_row(
                        design::logo_mark(
                            ("groups-answer-mark", index),
                            design::AvatarSize::Reply,
                            None,
                            cx,
                        ),
                        design::caption(
                            ("groups-answer-caption", index),
                            answer.from.clone(),
                            rest,
                            cx,
                        ),
                        // An answer is read in full: it wraps and is never cut.
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .child(answer.statement.clone()),
                        cx,
                    )
                    .id(("groups-answer", index))
                    .test_support(),
                );
            }
            ask_card = ask_card.child(list);
        }
        if !self.groups.recent_asks.is_empty() {
            let mut log = v_flex()
                .id("groups-asked-log")
                .test_support()
                .w_full()
                .min_w_0()
                .gap(t.space.hair)
                .child(
                    div()
                        .sovra_text(TextRole::Fine, cx)
                        .text_color(t.text_secondary)
                        .child("Recent questions asked to this computer"),
                );
            for (index, ask) in self.groups.recent_asks.iter().enumerate() {
                let line = format!(
                    "{} ({}) asked “{}” · {} {}",
                    ask.asked_by,
                    ask.computer,
                    ask.question,
                    ask.answered,
                    if ask.answered == 1 {
                        "answer"
                    } else {
                        "answers"
                    }
                );
                // The owner reads what was asked of this computer, so the
                // question wraps in full and is never cut to one line.
                let row = design::event_row(
                    ("groups-asked", index),
                    design::RoundMark::Quiet,
                    line.clone(),
                    cx,
                )
                .role(Role::Note)
                .aria_label(line);
                log = log.child(if design::is_rtl(cx) {
                    row.pr_0()
                } else {
                    row.pl_0()
                });
            }
            ask_card = ask_card.child(log);
        }
        ask_card = ask_card
            .child(switch_row(
                "Answer questions from my group",
                "Share short attributed answers from this computer's memory when asked.",
                federated.answer,
                design::button(
                    "groups-federated-answer",
                    if federated.answer {
                        "Turn off"
                    } else {
                        "Turn on"
                    },
                    cx,
                )
                .small()
                .accessibility_label(format!(
                    "Answer questions from my group: {}. {}",
                    if federated.answer { "on" } else { "off" },
                    if federated.answer {
                        "Turn off"
                    } else {
                        "Turn on"
                    }
                ))
                .on_click(cx.listener(move |_, _, _, cx| {
                    send(
                        GroupCommand::SetFederated(FederatedSettings {
                            answer: !federated_answer.answer,
                            ..federated_answer.clone()
                        }),
                        cx,
                    );
                })),
                cx,
            ))
            .child(switch_row(
                "Use group memories in my chats",
                "Let your helper query group members who allow answering.",
                federated.ask,
                design::button(
                    "groups-federated-ask",
                    if federated.ask { "Turn off" } else { "Turn on" },
                    cx,
                )
                .small()
                .accessibility_label(format!(
                    "Use group memories in my chats: {}. {}",
                    if federated.ask { "on" } else { "off" },
                    if federated.ask { "Turn off" } else { "Turn on" }
                ))
                .on_click(cx.listener(move |_, _, _, cx| {
                    send(
                        GroupCommand::SetFederated(FederatedSettings {
                            ask: !federated_ask.ask,
                            ..federated_ask.clone()
                        }),
                        cx,
                    );
                })),
                cx,
            ));
        root = root.child(ask_card);

        // Shared AI & Training
        let mut compute = v_flex()
            .id("groups-work")
            .test_support()
            .w_full()
            .gap(t.space.small)
            .child(heading("Shared AI & Training", cx))
            .child(switch_row(
                "Borrow an AI when I don't have one",
                "Send text-only chat turns to a lending computer in this group. Your personal memories and files stay local.",
                work.use_group,
                design::button(
                    "groups-work-use",
                    if work.use_group { "Turn off" } else { "Turn on" },
                    cx,
                )
                .small()
                .accessibility_label(format!(
                    "Borrow an AI when I don't have one: {}. {}",
                    if work.use_group { "on" } else { "off" },
                    if work.use_group { "Turn off" } else { "Turn on" }
                ))
                .on_click(cx.listener(move |_, _, _, cx| {
                    send(
                        GroupCommand::SetWork(WorkSettings {
                            use_group: !work.use_group,
                            ..work
                        }),
                        cx,
                    );
                })),
                cx,
            ))
            .child(switch_row(
                "Lend my AI to group members",
                "Let group members without an AI borrow yours in words only — never opens your files or memories.",
                work.help_others,
                design::button(
                    "groups-work-help",
                    if work.help_others { "Turn off" } else { "Turn on" },
                    cx,
                )
                .small()
                .accessibility_label(format!(
                    "Lend my AI to group members: {}. {}",
                    if work.help_others { "on" } else { "off" },
                    if work.help_others {
                        "Turn off"
                    } else {
                        "Turn on"
                    }
                ))
                .on_click(cx.listener(move |_, _, _, cx| {
                    send(
                        GroupCommand::SetWork(WorkSettings {
                            help_others: !work.help_others,
                            ..work
                        }),
                        cx,
                    );
                })),
                cx,
            ))
            .child(switch_row(
                "Help train group models when idle",
                "Lend idle compute to training runs started with this group. Your private text is never sent.",
                self.groups.training_help,
                design::button(
                    "groups-training-help",
                    if self.groups.training_help {
                        "Turn off"
                    } else {
                        "Turn on"
                    },
                    cx,
                )
                .small()
                .accessibility_label(format!(
                    "Help the group train: {}. {}",
                    if self.groups.training_help { "on" } else { "off" },
                    if self.groups.training_help {
                        "Turn off"
                    } else {
                        "Turn on"
                    }
                ))
                .on_click(cx.listener(|view, _, _, cx| {
                    send(
                        GroupCommand::SetTrainingHelp(!view.groups.training_help),
                        cx,
                    );
                })),
                cx,
            ));
        if !self.groups.recent_work.is_empty() {
            let mut jobs = v_flex()
                .id("groups-work-jobs")
                .test_support()
                .w_full()
                .gap(t.space.hair)
                .child(caption("Recent AI requests", cx));
            for (index, job) in self.groups.recent_work.iter().enumerate() {
                let line = format!(
                    "{} ({}) · {}",
                    job.asked_by,
                    job.computer,
                    if job.answered { "answered" } else { "declined" }
                );
                jobs = jobs.child(
                    caption(line.clone(), cx)
                        .id(("groups-work-job", index))
                        .aria_label(line)
                        .test_support()
                        .whitespace_normal(),
                );
            }
            compute = compute.child(jobs);
        }
        root = root.child(compute);

        // Collapsed-by-default Advanced accordion
        let open = self.groups_form.advanced_open;
        let mut advanced = v_flex()
            .id("groups-advanced")
            .test_support()
            .w_full()
            .gap(t.space.small)
            .pt(t.space.small)
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                h_flex().child(
                    design::button(
                        "groups-advanced-toggle",
                        if open { "Advanced ▾" } else { "Advanced ▸" },
                        cx,
                    )
                    .ghost()
                    .small()
                    .accessibility_label("Toggle advanced group settings")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.groups_form.advanced_open = !view.groups_form.advanced_open;
                        cx.notify();
                    })),
                ),
            );
        if open {
            advanced = advanced
                .child(self.render_relay_card(cx))
                .child(self.render_audit_card(cx))
                .child(self.render_leave_card(cx));
        }
        root = root.child(advanced);

        root.into_any_element()
    }

    fn render_relay_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let current = self.groups.relay.as_ref();
        let typed = value(&self.groups_form.relay, cx);
        let checked = check_relay(&typed);
        let saving = self.groups_form.relay_sent.is_some();
        let ready = !saving && matches!(&checked, Ok(Some(relay)) if Some(relay) != current);
        let mut panel = v_flex()
            .id("groups-relay")
            .test_support()
            .w_full()
            .gap(t.space.small)
            .p(t.space.compact)
            .sovra_surface(Surface::Subtle, cx)
            .child(heading("Custom relay", cx))
            .child(caption(relay_summary(current.map(String::as_str)), cx));
        if self.groups.network.reach == Reachability::SameNetworkOnly {
            panel = panel.child(
                caption(
                    "Custom relays are unavailable while this computer can only reach devices on the same Wi-Fi.",
                    cx,
                )
                .id("groups-relay-unavailable")
                .test_support()
                .whitespace_normal(),
            );
        } else {
            panel = panel
                .child(field(
                    "groups-relay-input",
                    "Relay address",
                    &self.groups_form.relay,
                    "Leave blank to use Sovra's standard relays.",
                    cx,
                ))
                .children(
                    checked
                        .as_ref()
                        .err()
                        .map(|err| caption(err.to_string(), cx).text_color(cx.theme().danger)),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(t.space.small)
                        .child(
                            design::primary_button(
                                "groups-relay-save",
                                if saving {
                                    "Saving…"
                                } else {
                                    "Use this relay"
                                },
                                cx,
                            )
                            .small()
                            .disabled(!ready)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.submit_relay(cx);
                            })),
                        )
                        .when(current.is_some(), |row| {
                            row.child(
                                design::button("groups-relay-default", "Use standard relays", cx)
                                    .ghost()
                                    .small()
                                    .disabled(saving)
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        send(
                                            GroupCommand::SetRelay {
                                                relay: String::new(),
                                            },
                                            cx,
                                        );
                                    })),
                            )
                        }),
                );
        }
        panel.into_any_element()
    }

    fn render_audit_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let summary = &self.groups.audit;
        let mut card = v_flex()
            .id("groups-audit")
            .test_support()
            .w_full()
            .gap(t.space.compact)
            .p(t.space.compact)
            .sovra_surface(Surface::Subtle, cx)
            .child(heading("Signed audit history", cx))
            .child(words(
                "A tamper-evident record of changes made in this group, checked by every computer.",
                cx,
            ))
            .child({
                let headline = summary.headline();
                div()
                    .id("groups-audit-headline")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(headline.clone())
                    .child(caption(headline, cx))
            });
        if let Some(line) = summary.fleet_line() {
            card = card.child(
                div()
                    .id("groups-audit-fleet")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(line.clone())
                    .child(caption(line, cx)),
            );
        }
        if let Some(witnesses) = summary.witness_line() {
            card = card.child(
                div()
                    .id("groups-audit-witnesses")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(witnesses.clone())
                    .child(caption(witnesses, cx)),
            );
        }
        for (index, line) in summary.recent.iter().enumerate() {
            card = card.child(
                div()
                    .id(("groups-audit-line", index))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(line.words.clone())
                    .child(caption(line.words.clone(), cx)),
            );
        }
        card.into_any_element()
    }

    fn render_leave_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let confirming = self.groups_form.confirm_leave;
        let sole_member = self
            .groups
            .group
            .as_ref()
            .is_some_and(|g| g.people.len() == 1);
        let sole_admin = self.groups.group.as_ref().is_some_and(|g| {
            self.groups.can_manage()
                && g.people
                    .values()
                    .filter(|p| p.role == sovra_core::group::Role::Admin)
                    .count()
                    == 1
        });
        let extra_warning = if sole_member {
            Some(
                "You are the only member left. Leaving means no one will be able to manage or invite people into this group.",
            )
        } else if sole_admin {
            Some(
                "You are the only admin. Promote another member before leaving if you want someone else to manage invites and roles.",
            )
        } else {
            None
        };
        v_flex()
            .id("groups-leave-card")
            .test_support()
            .w_full()
            .gap(t.space.small)
            .p(t.space.compact)
            .sovra_surface(Surface::Subtle, cx)
            .child(heading("Leave this group", cx))
            .child(words(
                "Removes this person and all of your computers from the group. Copies you saved locally stay yours.",
                cx,
            ))
            .children(extra_warning.map(|warning| {
                caption(warning, cx)
                    .id("groups-leave-warning")
                    .test_support()
                    .whitespace_normal()
                    .text_color(cx.theme().danger)
            }))
            .child(if confirming {
                h_flex()
                    .gap(t.space.small)
                    .child(
                        design::button("groups-leave-confirm", "Yes, leave group", cx)
                            .small()
                            .danger()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.groups_form.confirm_leave = false;
                                send(GroupCommand::Leave, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        design::button("groups-leave-cancel", "Cancel", cx)
                            .ghost()
                            .small()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.groups_form.confirm_leave = false;
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            } else {
                design::button("groups-leave", "Leave group", cx)
                    .small()
                    .danger()
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.groups_form.confirm_leave = true;
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .into_any_element()
    }
}
