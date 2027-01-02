//! Several agents on one job: the goal they share as a heading over them, what each
//! is changing right now, and one message written once for as many of them as the
//! person ticks.
//!
//! Who can be written to, what happens to each agent and what to warn about are
//! worked out in `sovra_core::code::feature`; this file only draws them and sends
//! what the person chose.

use super::agents::caption;
use super::*;
use gpui_kit::component::checkbox::Checkbox;
use sovra_core::code::board;
use sovra_core::code::feature::{self, Reached, Recipient, RecipientGroup};

/// Files named on a card as being changed before "and N more".
const MAX_CHANGING: usize = 3;

/// The goal that stands over a group of agents.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct GoalHead {
    /// The feature's id, or `none` for the agents started without a goal.
    id: String,
    /// What the heading says.
    words: String,
}

impl GoalHead {
    /// The heading over the sessions without a goal.
    pub(super) fn others() -> Self {
        Self {
            id: "none".to_owned(),
            words: feature::NO_FEATURE_HEADING.to_owned(),
        }
    }

    /// Whether this is a goal, and not the heading over the agents without one.
    pub(super) fn has_goal(&self) -> bool {
        self.id != "none"
    }
}

/// Agents under one heading. No heading when no agent has a goal: the page then
/// looks as it always did.
pub(super) type GoalSection<'a> = (Option<GoalHead>, Vec<&'a SessionRow>);

/// One row of panes on the Agents page, with the goal to draw above it.
pub(super) type GoalRow<'s, 'c, T> = (Option<&'s GoalHead>, &'c [(&'c SessionRow, T)]);

/// The **Message several agents** panel's own state: nothing here is saved.
pub(super) struct Several {
    open: bool,
    message: Entity<TextareaState>,
    /// The project whose agents are listed; `None` follows the open agent.
    project: Option<String>,
    /// Boxes the person ticked or cleared themselves, by agent.
    choices: BTreeMap<String, bool>,
    /// A message is on its way and Sovra has not said yet who got it: Send is
    /// locked so one press is one message.
    waiting: bool,
    /// The words that are on their way. Sovra's answer is known by them, not by
    /// the lock: something else going wrong meanwhile unlocks Send, and the answer
    /// must still be shown so nobody sends the same words twice.
    pending: Option<String>,
    /// The words Sovra last answered for. An agent that was being stopped gets its
    /// share afterwards, and what became of it is added to the same answer.
    answered: Option<String>,
    /// Everything Sovra said about those words, sending again to the agents they
    /// missed included: who has them, for the answer and for the next message.
    told: Vec<Reached>,
    /// Who got the last message, until the panel is closed, the person writes
    /// or ticks something else, or sends again.
    result: Option<Vec<Reached>>,
    /// The last message reached everyone: empty the box on the next frame.
    clear: bool,
}

impl Several {
    pub(super) fn new(window: &mut Window, cx: &mut Context<CodeView>) -> Self {
        Self {
            open: false,
            message: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder("The address field is now called “street”…")
                    // One line at rest, so the pill it stands in is as high as
                    // the drawing's.
                    .auto_grow(1, 8)
            }),
            project: None,
            choices: BTreeMap::new(),
            waiting: false,
            pending: None,
            answered: None,
            told: Vec::new(),
            result: None,
            clear: false,
        }
    }

    pub(super) fn events(&self, cx: &mut Context<CodeView>) -> Subscription {
        // The Send button, and whether the last answer still stands, count on
        // what is typed.
        cx.subscribe(&self.message, |_, _, _: &InputEvent, cx| cx.notify())
    }

    /// Sovra could not do something: Send works again. A message on its way may
    /// still be answered, and that answer is still shown.
    pub(super) fn failed(&mut self) {
        self.waiting = false;
    }

    /// The person changed who gets the message: how the last one went is not
    /// about this choice.
    fn choose(&mut self, session_id: String, ticked: bool) {
        self.choices.insert(session_id, ticked);
        self.result = None;
    }
}

/// What the panel lists: the projects that have agents, the one shown, and its
/// agents with what a message would do to each.
struct Listed {
    projects: Vec<String>,
    project: Option<String>,
    recipients: Vec<Recipient>,
}

/// What a press that ticks a whole group says to a screen reader.
fn tick_label(all: bool, whom: &str) -> String {
    if all {
        format!("Untick {whom}")
    } else {
        format!("Tick {whom}")
    }
}

/// `Agent 2 · Add upload · Claude`.
fn recipient_name(recipient: &Recipient) -> String {
    match recipient.number {
        Some(number) => format!(
            "Session {number} · {} · {}",
            recipient.title, recipient.helper
        ),
        None => format!("{} · {}", recipient.title, recipient.helper),
    }
}

/// `src/app.rs, src/main.rs and 2 more`.
fn named(paths: &[&str], most: usize) -> String {
    let mut named = paths
        .iter()
        .take(most)
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    if paths.len() > most {
        named = format!("{named} and {} more", paths.len() - most);
    }
    named
}

impl CodeView {
    /// Opens **Message several agents** on the Agents page with `words` in its box:
    /// the button there, and `/tell-agents the words`. Nothing is sent until the
    /// person has seen who gets it and pressed Send.
    pub(crate) fn tell_several_with(
        &mut self,
        words: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Sovra may have answered while the panel was closed. That answer is shown
        // now, and words that reached everyone are taken out of the box: left
        // there they would look unsent and be sent a second time.
        if std::mem::take(&mut self.several.clear) {
            self.several
                .message
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        if self.several.result.is_none() {
            self.several.choices.clear();
        }
        if !words.trim().is_empty() {
            self.several.message.update(cx, |input, cx| {
                input.set_value(words.trim().to_owned(), window, cx);
            });
            self.several.result = None;
            self.several.choices.clear();
        }
        self.several.open = true;
        self.several.project = None;
        if self.page != Page::Agents {
            self.show_agents(cx);
        }
        self.several
            .message
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
        cx.notify();
    }

    /// Closes the panel. What was typed stays in its box for next time.
    fn close_several(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.several.open = false;
        self.several.result = None;
        match self.attended_pane() {
            Some(pane) => pane.focus(window, cx),
            None => self.focus.focus(window, cx),
        }
        cx.notify();
    }

    fn listed(&self, cx: &App) -> Listed {
        let Some(shell) = self.shell.upgrade() else {
            return Listed {
                projects: Vec::new(),
                project: None,
                recipients: Vec::new(),
            };
        };
        let code = &shell.read(cx).state.code;
        let mut projects: Vec<String> = Vec::new();
        for card in code.board.by_number() {
            if !projects.contains(&card.project) {
                projects.push(card.project.clone());
            }
        }
        // The project in front: the page shows no other project's agents.
        let open = code.current_project().and_then(|here| {
            projects
                .iter()
                .find(|project| sovra_core::code::projects::same(project, &here))
                .cloned()
        });
        let project = [self.several.project.clone(), open]
            .into_iter()
            .flatten()
            .find(|project| projects.contains(project))
            .or_else(|| projects.first().cloned());
        let recipients = project
            .as_ref()
            .map(|project| feature::recipients(&code.board, &code.sessions, project))
            .unwrap_or_default();
        Listed {
            projects,
            project,
            recipients,
        }
    }

    /// Nobody is ticked for the person: only what they chose counts.
    fn ticked(&self, recipient: &Recipient) -> bool {
        self.several
            .choices
            .get(&recipient.session_id)
            .copied()
            .unwrap_or(false)
    }

    fn send_several(&mut self, cx: &mut Context<Self>) {
        if self.several.waiting {
            return;
        }
        let ids: Vec<String> = self
            .listed(cx)
            .recipients
            .iter()
            .filter(|recipient| self.ticked(recipient))
            .map(|recipient| recipient.session_id.clone())
            .collect();
        let message = self.several.message.read(cx).value().trim().to_owned();
        let Ok(session_ids) = feature::check(&ids, &message) else {
            return;
        };
        self.several.waiting = true;
        self.several.pending = Some(message.clone());
        self.several.result = None;
        self.dispatch(
            CodeCommand::TellAgents {
                session_ids,
                message,
            },
            cx,
        );
    }

    /// Sovra said what became of `message` for each agent.
    pub(super) fn agents_told(
        &mut self,
        message: &str,
        reached: &[Reached],
        cx: &mut Context<Self>,
    ) {
        let several = &mut self.several;
        let same = several.answered.as_deref() == Some(message);
        let ours = several.pending.as_deref() == Some(message);
        if !ours && !same {
            // An answer about other words is nobody's answer here.
            return;
        }
        if !same {
            several.told.clear();
        }
        // Sending again to the agents it missed, or an agent that was being
        // stopped getting its share afterwards: their lines replace the old ones.
        for one in reached {
            match several
                .told
                .iter_mut()
                .find(|known| known.session_id == one.session_id)
            {
                Some(known) => *known = one.clone(),
                None => several.told.push(one.clone()),
            }
        }
        several.answered = Some(message.to_owned());
        let everyone = several.told.iter().all(|one| one.result.is_ok());
        if ours {
            several.pending = None;
            several.waiting = false;
            // Once everyone has the words they leave the box. Until then sending
            // again goes only to the agents they missed.
            several.clear = everyone;
            for one in &several.told {
                several
                    .choices
                    .insert(one.session_id.clone(), everyone || one.result.is_err());
            }
            several.result = Some(several.told.clone());
        } else if let Some(result) = &mut several.result {
            result.clone_from(&several.told);
            for one in reached.iter().filter(|one| one.result.is_err()) {
                several.choices.insert(one.session_id.clone(), true);
            }
        }
        cx.notify();
    }

    /// The Agents page's way in. Offered once there is more than one agent.
    pub(super) fn tell_several_button(
        &self,
        agents: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        (agents > 1).then(|| {
            let label = "Message several sessions…";
            let compact = self.width_class == design::WidthClass::Compact;
            design::button("code-agents-tell", if compact { "" } else { label }, cx)
                .accessibility_label(label)
                .icon(IconName::Send)
                .tooltip(if cfg!(target_os = "macos") {
                    "Write something once and choose which sessions get it (Cmd+Shift+B)"
                } else {
                    "Write something once and choose which sessions get it (Ctrl+Shift+B)"
                })
                .selected(self.several.open)
                .on_click(cx.listener(|view, _, window, cx| {
                    if view.several.open {
                        view.close_several(window, cx);
                    } else {
                        view.tell_several_with("", window, cx);
                    }
                }))
                .into_any_element()
        })
    }

    /// The panel itself, at the top of the Agents page while it is open.
    pub(super) fn tell_several_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.several.open {
            return None;
        }
        let t = design::tokens(cx);
        if std::mem::take(&mut self.several.clear) {
            self.several
                .message
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        let listed = self.listed(cx);
        let chosen: Vec<&Recipient> = listed
            .recipients
            .iter()
            .filter(|recipient| self.ticked(recipient))
            .collect();
        let ids: Vec<String> = chosen
            .iter()
            .map(|recipient| recipient.session_id.clone())
            .collect();
        let typed = self.several.message.read(cx).value().trim().to_owned();
        // New words are a new message: how the last one went is not about them.
        // The words it missed, left in the box to send again, still are.
        if !typed.is_empty() && self.several.answered.as_deref() != Some(typed.as_str()) {
            self.several.result = None;
        }
        let missing = feature::check(&ids, &typed).err();
        let warnings = feature::warnings(chosen.iter().copied());
        let send_label = feature::send_label(chosen.len());
        // Who gets the words, beside them: how many sessions, the one by its
        // name, or that none is chosen yet.
        let to = match chosen.as_slice() {
            // Quiet, not a problem: the panel opens like this.
            [] => design::message_chip(
                "code-tell-to",
                design::ChipKind::To,
                None,
                "No sessions chosen yet",
                cx,
            ),
            [one] => design::message_chip(
                "code-tell-to",
                design::ChipKind::To,
                Some("To"),
                match one.number {
                    Some(number) => format!("#{number} {}", one.title),
                    None => one.title.clone(),
                },
                cx,
            ),
            many => design::message_chip(
                "code-tell-to",
                design::ChipKind::To,
                Some("To"),
                format!("{} sessions", many.len()),
                cx,
            ),
        };
        let explained = "Each session reads this as a message from you, and still asks before a step exactly as it did before. Plain words only: a / or ! command belongs in one session's own box. What is typed or attached in a session's own box stays there.";
        let mut panel = v_flex()
            .id("code-tell")
            .test_support()
            .role(Role::Group)
            .aria_label("Message several sessions")
            // Esc is Code's own key for stepping back: here it closes the panel.
            .on_action(cx.listener(|view, _: &ClosePanel, window, cx| {
                view.close_several(window, cx);
            }))
            .w_full()
            // The drawing's column.
            .max_w(t.cockpit.column_width)
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .rounded(t.radius.card)
            .sovra_surface(Surface::Subtle, cx)
            .child(
                div()
                    .id("code-tell-title")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label("Message several sessions")
                    .whitespace_normal()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child("Message several sessions"),
            )
            .child(
                caption(explained, cx)
                    .id("code-tell-explained")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(explained),
            )
            .child(talk_rows::pill(
                "code-tell-box",
                self.several
                    .message
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window),
                to,
                div()
                    .id("code-tell-message")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .child(
                        Textarea::new(&self.several.message)
                            .aria_label("What the sessions should know")
                            // The pill is the box: the words have no edge of
                            // their own.
                            .appearance(false)
                            .bordered(false)
                            .w_full(),
                    ),
                // Sending is the last step, under the sessions and what is
                // said about them: the words are written first, then who gets
                // them is ticked and read.
                None,
                cx,
            ));
        if listed.projects.len() > 1 {
            let mut choice = h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.compact)
                .child(
                    div()
                        .flex_shrink_0()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child("Sessions in"),
                );
            for (index, project) in listed.projects.iter().enumerate() {
                let shown = listed.project.as_ref() == Some(project);
                let name = board::folder_name(project).to_owned();
                let project = project.clone();
                choice = choice.child(
                    design::button(format!("code-tell-project-{index}"), name.clone(), cx)
                        .small()
                        .ghost()
                        .selected(shown)
                        .toggled(shown)
                        .accessibility_label(format!("Show the sessions in {name}"))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.several.project = Some(project.clone());
                            view.several.choices.clear();
                            view.several.result = None;
                            view.several.answered = None;
                            view.several.told.clear();
                            cx.notify();
                        })),
                );
            }
            panel = panel.child(choice);
        }
        if listed.recipients.is_empty() {
            let none = "There are no sessions to write to yet. Start one with New session.";
            panel = panel.child(
                caption(none, cx)
                    .id("code-tell-none")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(none),
            );
        }
        panel = panel.children(self.everyone_working(&listed.recipients, cx));
        let groups = feature::recipient_groups(&listed.recipients);
        if groups.is_empty() {
            for recipient in &listed.recipients {
                panel = panel.child(self.recipient_row(recipient, cx));
            }
        }
        for group in &groups {
            panel = panel.child(self.recipient_heading(group, cx));
            for recipient in &group.recipients {
                panel = panel.child(self.recipient_row(recipient, cx));
            }
        }
        panel = panel.children(warnings.into_iter().enumerate().map(|(index, warning)| {
            div()
                .id(("code-tell-warning", index))
                .test_support()
                .role(Role::Alert)
                .aria_label(warning.clone())
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .text_color(cx.theme().warning)
                .child(warning)
        }));
        let sent = self.several.result.is_some();
        // Why Send is not available, once nothing else already says how it went.
        let reason = missing
            .clone()
            .filter(|_| !sent && !self.several.waiting && !listed.recipients.is_empty());
        panel = panel
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button("code-tell-send", send_label, cx)
                            .icon(IconName::Send)
                            .tooltip("Nothing is sent until you press this")
                            .disabled(missing.is_some() || self.several.waiting)
                            .on_click(cx.listener(|view, _, _, cx| view.send_several(cx))),
                    )
                    .child(
                        design::button(
                            "code-tell-cancel",
                            if sent { "Close" } else { "Cancel" },
                            cx,
                        )
                        .ghost()
                        .tooltip("Close this. What you typed is kept (Esc)")
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.close_several(window, cx);
                        })),
                    ),
            )
            .children(reason.map(|reason| {
                caption(reason.clone(), cx)
                    .id("code-tell-reason")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(reason)
            }))
            .children(self.several.waiting.then(|| {
                caption("Sending…", cx)
                    .id("code-tell-sending")
                    .test_support()
                    .role(Role::Status)
                    .aria_label("Sending…")
            }));
        if let Some(reached) = self.several.result.clone() {
            panel = panel.child(Self::several_result(&reached, &listed.recipients, cx));
        }
        Some(panel.into_any_element())
    }

    /// **Everyone working in this project**: ticks every agent that is working or
    /// waiting for the person, or clears them when all of them are ticked. Not
    /// offered while no agent is at work.
    fn everyone_working(
        &self,
        recipients: &[Recipient],
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let working: Vec<&Recipient> = recipients.iter().filter(|one| one.working).collect();
        if working.is_empty() {
            return None;
        }
        let all = working.iter().all(|one| self.ticked(one));
        let ids: Vec<String> = working.iter().map(|one| one.session_id.clone()).collect();
        Some(
            design::button("code-tell-working", "Everyone working in this project", cx)
                .small()
                .ghost()
                .selected(all)
                .toggled(all)
                .accessibility_label(tick_label(all, "every session working in this project"))
                .on_click(cx.listener(move |view, _, _, cx| {
                    for id in &ids {
                        view.several.choose(id.clone(), !all);
                    }
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    /// The heading over a group of recipients. A goal's heading has **Everyone on
    /// this goal**, which ticks all of its agents (or clears them when all are).
    fn recipient_heading(&self, group: &RecipientGroup<'_>, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let heading = group.heading();
        let key = group
            .feature
            .map_or_else(|| "none".to_owned(), |feature| feature.id.clone());
        let everyone = group.feature.map(|feature| {
            let all = group
                .recipients
                .iter()
                .all(|recipient| self.ticked(recipient));
            let ids: Vec<String> = group
                .recipients
                .iter()
                .map(|recipient| recipient.session_id.clone())
                .collect();
            design::button(
                format!("code-tell-goal-all-{key}"),
                "Everyone on this goal",
                cx,
            )
            .small()
            .ghost()
            .selected(all)
            .toggled(all)
            .accessibility_label(tick_label(
                all,
                &format!("every session on the goal {}", feature.heading()),
            ))
            .on_click(cx.listener(move |view, _, _, cx| {
                for id in &ids {
                    view.several.choose(id.clone(), !all);
                }
                cx.notify();
            }))
        });
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .pt(t.space.compact)
            .child(
                div()
                    .id(gpui_kit::SharedString::from(format!(
                        "code-tell-goal-{key}"
                    )))
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(heading.clone())
                    .flex_1()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(heading),
            )
            .children(everyone)
            .into_any_element()
    }

    /// One agent a message can go to: its tick box, who it is, and what the message
    /// would do to it.
    fn recipient_row(&self, recipient: &Recipient, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let ticked = self.ticked(recipient);
        let name = recipient_name(recipient);
        let effect = recipient.reach.label().to_owned();
        // Said beside the agent as soon as it is ticked, so nobody sends to it
        // without having read that.
        let free = (ticked && recipient.changes_without_asking).then(|| {
            caption(feature::CHANGES_WITHOUT_ASKING, cx)
                .id(gpui_kit::SharedString::from(format!(
                    "code-tell-free-{}",
                    recipient.session_id
                )))
                .test_support()
                .role(Role::Note)
                .aria_label(feature::CHANGES_WITHOUT_ASKING)
                .text_color(cx.theme().warning)
        });
        let id = recipient.session_id.clone();
        let text_id = recipient.session_id.clone();
        h_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.small)
            .child(
                div().flex_shrink_0().pt(t.space.hair).child(
                    Checkbox::new(gpui_kit::SharedString::from(format!(
                        "code-tell-agent-{}",
                        recipient.session_id
                    )))
                    .cursor_pointer()
                    .accessibility_label(if recipient.changes_without_asking {
                        format!(
                            "Send to {name}. {effect}. {}",
                            feature::CHANGES_WITHOUT_ASKING
                        )
                    } else {
                        format!("Send to {name}. {effect}")
                    })
                    .checked(ticked)
                    .on_click(cx.listener(
                        move |view, checked: &bool, _, cx| {
                            view.several.choose(id.clone(), *checked);
                            cx.notify();
                        },
                    )),
                ),
            )
            .child(
                // The words tick the box too: a bigger thing to press than the box.
                v_flex()
                    .id(gpui_kit::SharedString::from(format!(
                        "code-tell-who-{}",
                        recipient.session_id
                    )))
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .cursor_pointer()
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.several.choose(text_id.clone(), !ticked);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Body, cx)
                            .child(name),
                    )
                    .child(
                        caption(effect.clone(), cx)
                            .id(gpui_kit::SharedString::from(format!(
                                "code-tell-reach-{}",
                                recipient.session_id
                            )))
                            .test_support()
                            .role(Role::Note)
                            .aria_label(effect),
                    )
                    .children(free),
            )
            .into_any_element()
    }

    /// Who got the message and who did not, each agent on its own line.
    fn several_result(reached: &[Reached], recipients: &[Recipient], cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        let summary = feature::summary(reached);
        let mut result = v_flex().w_full().min_w_0().gap(t.space.hair).child(
            div()
                .id("code-tell-result")
                .test_support()
                .role(Role::Status)
                .aria_label(summary.clone())
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Body, cx)
                .child(summary),
        );
        for one in reached {
            let name = recipients
                .iter()
                .find(|recipient| recipient.session_id == one.session_id)
                .map_or_else(|| "A session".to_owned(), recipient_name);
            let line = match &one.result {
                Ok(reach) => format!("{name}: {}", reach.outcome()),
                Err(why) => format!("{name}: Not sent. {why}"),
            };
            let line = caption(line.clone(), cx)
                .id(gpui_kit::SharedString::from(format!(
                    "code-tell-outcome-{}",
                    one.session_id
                )))
                .test_support()
                .role(Role::Note)
                .aria_label(line);
            result = result.child(if one.result.is_err() {
                line.text_color(cx.theme().danger)
            } else {
                line
            });
        }
        result.into_any_element()
    }

    /// `rows` under the goals their agents share, the goals in the order of their
    /// first agent's number and the agents without one last. The rows keep the order
    /// they came in.
    pub(super) fn goal_sections<'a>(
        &self,
        rows: &[&'a SessionRow],
        cx: &App,
    ) -> Vec<GoalSection<'a>> {
        let mut sections: Vec<GoalSection<'a>> = Vec::new();
        let mut placed: BTreeSet<&str> = BTreeSet::new();
        if let Some(shell) = self.shell.upgrade() {
            let code = &shell.read(cx).state.code;
            if code.all_projects() {
                for project in code.project_entries() {
                    let inside: Vec<_> = rows
                        .iter()
                        .copied()
                        .filter(|row| row.project == project.folder)
                        .collect();
                    if !inside.is_empty() {
                        sections.push((
                            Some(GoalHead {
                                words: project.heading(),
                                id: format!("project-{}", project.folder),
                            }),
                            inside,
                        ));
                    }
                }
                return sections;
            }
            let groups = feature::groups(&code.board);
            if groups.iter().any(|group| group.feature.is_some()) {
                for group in &groups {
                    let inside: Vec<&'a SessionRow> = rows
                        .iter()
                        .copied()
                        .filter(|row| group.agents.iter().any(|card| card.id == row.id))
                        .collect();
                    if inside.is_empty() {
                        continue;
                    }
                    placed.extend(inside.iter().map(|row| row.id.as_str()));
                    let head = GoalHead {
                        id: group
                            .feature
                            .map_or_else(|| "none".to_owned(), |feature| feature.id.clone()),
                        words: match group.feature {
                            Some(_) => format!("Goal: {}", group.heading()),
                            None => group.heading(),
                        },
                    };
                    sections.push((Some(head), inside));
                }
            }
        }
        // Whatever no goal claimed is never left out. With no goals at all this is
        // every row, under no heading.
        let rest: Vec<&'a SessionRow> = rows
            .iter()
            .copied()
            .filter(|row| !placed.contains(row.id.as_str()))
            .collect();
        if !rest.is_empty() {
            match sections.last_mut() {
                Some((Some(head), inside)) if head.id == "none" => inside.extend(rest),
                Some(_) => sections.push((
                    Some(GoalHead {
                        id: "none".to_owned(),
                        words: feature::NO_FEATURE_HEADING.to_owned(),
                    }),
                    rest,
                )),
                None => sections.push((None, rest)),
            }
        }
        sections
    }

    /// On an agent's card: the files it is changing right now, and who else is
    /// changing one of its files in the very same folder.
    pub(super) fn changing_note(&self, session_id: &str, cx: &App) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let shell = self.shell.upgrade()?;
        let board = &shell.read(cx).state.code.board;
        let card = board.get(session_id)?;
        let changing: Vec<&str> = card.changing().into_iter().collect();
        let held = board.held_by_another(
            session_id,
            card.files
                .iter()
                .map(String::as_str)
                .chain(changing.iter().copied()),
        );
        if changing.is_empty() && held.is_none() {
            return None;
        }
        let now = (!changing.is_empty())
            .then(|| format!("Changing now: {}", named(&changing, MAX_CHANGING)));
        let clash = held.map(|held| {
            let who = match held.number {
                Some(number) => format!("Session {number} “{}” ({})", held.title, held.helper),
                None => format!("“{}” ({})", held.title, held.helper),
            };
            format!(
                "{who} is changing {} right now, in this same folder.",
                held.path
            )
        });
        Some(
            v_flex()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .gap(t.space.hair)
                .children(now.map(|now| {
                    caption(now.clone(), cx)
                        .id(gpui_kit::SharedString::from(format!(
                            "code-agent-changing-{session_id}"
                        )))
                        .test_support()
                        .role(Role::Note)
                        .aria_label(now)
                        // One line: the names are few, a long path is cut short.
                        .whitespace_nowrap()
                        .truncate()
                }))
                .children(clash.map(|clash| {
                    caption(clash.clone(), cx)
                        .id(gpui_kit::SharedString::from(format!(
                            "code-agent-clash-{session_id}"
                        )))
                        .test_support()
                        .role(Role::Note)
                        .aria_label(clash)
                        .text_color(cx.theme().warning)
                }))
                .into_any_element(),
        )
    }
}

/// The goal over its agents: on the Agents page (`agents`) and in the list (`list`).
pub(super) fn goal_heading(place: &'static str, head: &GoalHead, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    let role = if place == "list" {
        TextRole::Caption
    } else {
        TextRole::SectionTitle
    };
    let heading = div()
        .id(gpui_kit::SharedString::from(format!(
            "code-{place}-goal-{}",
            head.id
        )))
        .test_support()
        .role(Role::Heading)
        .aria_label(head.words.clone())
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .whitespace_normal()
        .sovra_text(role, cx)
        .child(head.words.clone());
    if place == "list" {
        heading
            .px(t.space.small)
            .pt(t.space.small)
            .pb(t.space.hair)
            .text_color(t.text_secondary)
            .into_any_element()
    } else {
        heading.into_any_element()
    }
}

/// Every row with the heading to draw above it: the first of each goal has one.
pub(super) fn goal_firsts<'s, 'a>(
    sections: &'s [GoalSection<'a>],
) -> Vec<(Option<&'s GoalHead>, &'a SessionRow)> {
    sections
        .iter()
        .flat_map(|(head, rows)| {
            rows.iter()
                .enumerate()
                .map(move |(index, row)| (head.as_ref().filter(|_| index == 0), *row))
        })
        .collect()
}

/// The page's panes in rows of at most `columns`, a goal never sharing a row with
/// another: each row with the heading to draw above it. `cells` are in the order of
/// `sections`; a cell is an agent's pane or a terminal that belongs to it.
pub(super) fn goal_rows<'c, 's, T>(
    cells: &'c [(&SessionRow, T)],
    columns: usize,
    sections: &'s [GoalSection<'_>],
) -> Vec<GoalRow<'s, 'c, T>> {
    let section_of = |row: &SessionRow| {
        sections
            .iter()
            .position(|(_, rows)| rows.iter().any(|inside| inside.id == row.id))
    };
    let columns = columns.max(1);
    let mut rows = Vec::new();
    let mut start = 0;
    let mut headed = None;
    while start < cells.len() {
        let section = section_of(cells[start].0);
        let mut end = start + 1;
        while end < cells.len() && end - start < columns && section_of(cells[end].0) == section {
            end += 1;
        }
        let head = section
            .filter(|_| headed != Some(section))
            .and_then(|index| sections[index].0.as_ref());
        headed = Some(section);
        rows.push((head, &cells[start..end]));
        start = end;
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_few_files_are_named_and_the_rest_counted() {
        assert_eq!(named(&["a.rs"], 3), "a.rs");
        assert_eq!(named(&["a.rs", "b.rs", "c.rs"], 3), "a.rs, b.rs, c.rs");
        assert_eq!(
            named(&["a.rs", "b.rs", "c.rs", "d.rs", "e.rs"], 3),
            "a.rs, b.rs, c.rs and 2 more"
        );
    }
}
