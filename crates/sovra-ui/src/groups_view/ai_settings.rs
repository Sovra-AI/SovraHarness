//! Tab 3 — **AI & Settings**: Ask Group Memories, memory privacy toggles, Shared AI
//! Compute & Training toggles, plus a collapsed-by-default **Advanced** accordion
//! (Custom Relay, Signed Audit History, and Leave Group).

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, button::ButtonVariants as _, h_flex,
    input::Input, v_flex,
};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
    prelude::FluentBuilder as _,
};
use sovra_core::group::{
    FederatedSettings, GroupCommand, Reachability, WorkSettings, check_relay, relay_summary,
};

use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::model_connection_editor::field;
use crate::models_view::{ModelsView, caption};

use super::{heading, send, switch_row, value, words};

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
        let ask_button = if ask_disabled {
            design::button("groups-ask", ask_label, cx).disabled(true)
        } else {
            design::primary_button("groups-ask", ask_label, cx)
        };
        let mut ask_card = v_flex()
            .id("groups-federated")
            .test_support()
            .w_full()
            .gap(t.space.small)
            .p(t.space.medium)
            .sovra_surface(Surface::Subtle, cx)
            .child(heading("Ask group memories", cx))
            .child(words(
                "Questions go only to computers that have answering turned on. Everything else stays private on each device.",
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.groups_form.ask)
                                .id("groups-ask-input")
                                .aria_label("Ask your group's memories"),
                        ),
                    )
                    .child(ask_button.on_click(cx.listener(|view, _, _, cx| {
                        view.submit_ask_group(cx);
                    }))),
            );
        if let Some((question, answers)) = &self.groups.answers
            && self.groups_form.asking.is_none()
        {
            let mut list = v_flex()
                .id("groups-answers")
                .test_support()
                .w_full()
                .gap(t.space.compact)
                .p(t.space.compact)
                .sovra_surface(Surface::Matte, cx)
                .child(caption(format!("Results for “{question}”"), cx));
            if answers.is_empty() {
                list = list.child(words("No answers came back from online members.", cx));
            }
            for (index, answer) in answers.iter().enumerate() {
                list = list.child(
                    v_flex()
                        .id(("groups-answer", index))
                        .test_support()
                        .child(
                            div()
                                .whitespace_normal()
                                .sovra_text(TextRole::Body, cx)
                                .child(answer.statement.clone()),
                        )
                        .child(caption(
                            format!("{} · {}", answer.from, answer.computer),
                            cx,
                        )),
                );
            }
            ask_card = ask_card.child(list);
        }
        if !self.groups.recent_asks.is_empty() {
            let mut log = v_flex()
                .id("groups-asked-log")
                .test_support()
                .w_full()
                .gap(t.space.hair)
                .child(caption("Recent questions asked to this computer", cx));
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
                log = log.child(
                    caption(line.clone(), cx)
                        .id(("groups-asked", index))
                        .aria_label(line)
                        .test_support()
                        .whitespace_normal(),
                );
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
                "Ask this group from my chats",
                "Only for chats that use this group: your question goes to its computers that answer questions. All other chats ask nobody here.",
                federated.ask,
                design::button(
                    "groups-federated-ask",
                    if federated.ask { "Turn off" } else { "Turn on" },
                    cx,
                )
                .small()
                .accessibility_label(format!(
                    "Ask this group from my chats: {}. {}",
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
                    .role(gpui_kit::Role::Note)
                    .aria_label(headline.clone())
                    .child(caption(headline, cx))
            });
        if let Some(line) = summary.fleet_line() {
            card = card.child(
                div()
                    .id("groups-audit-fleet")
                    .test_support()
                    .role(gpui_kit::Role::Note)
                    .aria_label(line.clone())
                    .child(caption(line, cx)),
            );
        }
        if let Some(witnesses) = summary.witness_line() {
            card = card.child(
                div()
                    .id("groups-audit-witnesses")
                    .test_support()
                    .role(gpui_kit::Role::Note)
                    .aria_label(witnesses.clone())
                    .child(caption(witnesses, cx)),
            );
        }
        for (index, line) in summary.recent.iter().enumerate() {
            card = card.child(
                div()
                    .id(("groups-audit-line", index))
                    .test_support()
                    .role(gpui_kit::Role::Note)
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
