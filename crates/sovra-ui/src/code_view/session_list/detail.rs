//! A conversation stays inside Agents. Switching helpers changes the recipient,
//! never the draft. The runtime advertises which deliveries are available.
use super::*;
use sovra_core::code::terminal_agents::{Conversation, Provider};

// Match the runtime’s session identity, including the folder. A provider
// restarting with a reused process id must not inherit someone else’s draft.
type Recipient = (String, Provider, String, Option<String>);

fn recipient(agent: &Agent) -> Recipient {
    (
        agent.id.clone(),
        agent.provider,
        agent.folder.clone(),
        agent.session_id.clone(),
    )
}

const TEAM_PAGE: usize = 12;
const RECENT: usize = 3;

#[derive(Default)]
pub(super) struct View {
    drafts: BTreeMap<Recipient, Draft>,
    team: bool,
    limit: usize,
    details: bool,
    history: bool,
    scroll: gpui_kit::ScrollHandle,
}

struct Draft {
    input: Entity<TextareaState>,
    _events: Subscription,
    submitted: Option<String>,
    prior: Option<String>,
}

impl Draft {
    fn new(window: &mut Window, cx: &mut Context<CodeView>) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Write a message…")
                .auto_grow(2, 6)
        });
        let events = cx.subscribe(&input, |_, _, _: &InputEvent, cx| cx.notify());
        Self {
            input,
            _events: events,
            submitted: None,
            prior: None,
        }
    }

    fn receive(
        &mut self,
        conversation: &Conversation,
        window: &mut Window,
        cx: &mut Context<CodeView>,
    ) {
        // A refresh can carry an old receipt. Only a fresh acknowledgement of
        // this send may clear the box, and only if the draft is still intact.
        if conversation.sending {
            self.prior = None;
        } else if self.submitted.is_some() && conversation.delivered != self.prior {
            let sent = self.submitted.take();
            if sent == conversation.delivered
                && sent.as_deref() == Some(self.input.read(cx).value().trim())
            {
                self.input
                    .update(cx, |input, cx| input.set_value("", window, cx));
            }
        }
        self.prior.clone_from(&conversation.delivered);
    }
}

impl CodeView {
    pub(super) fn session_detail(
        &mut self,
        group: &family::Family<'_>,
        agent: &Agent,
        snapshot: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.terminals.reveal.take().is_some() {
            let detail = &mut self.overview.detail;
            detail
                .drafts
                .retain(|_, draft| !draft.input.read(cx).value().is_empty());
            detail.scroll = gpui_kit::ScrollHandle::new();
            detail.limit = TEAM_PAGE;
            detail.details = false;
            detail.team = false;
            detail.history = false;
        }
        let t = design::tokens(cx);
        let row = Session::external(agent);
        let mut nav = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.small)
            .child(
                design::button("code-session-back", "Back to sessions", cx)
                    .icon(IconName::ArrowLeft)
                    .small()
                    .on_click(cx.listener(|view, _, _, cx| {
                        if !crate::remote_control_view::is_remote_input(cx) {
                            view.close_terminal_agent(cx);
                            cx.notify();
                        }
                    })),
            );
        if group.members.len() > 1 {
            let waiting = group
                .members
                .iter()
                .filter(|a| a.needs_input() && a.id != agent.id)
                .count();
            let count = group.members.len();
            let label = if waiting > 0 {
                format!("Agents ({count}) · {waiting} waiting")
            } else {
                format!("Agents ({count})")
            };
            nav = nav.child(
                design::button("code-session-team", label, cx)
                    .small()
                    .selected(self.overview.detail.team)
                    .toggled(self.overview.detail.team)
                    .on_click(cx.listener(|view, _, _, cx| {
                        if !crate::remote_control_view::is_remote_input(cx) {
                            view.overview.detail.team = !view.overview.detail.team;
                            cx.notify();
                        }
                    })),
            );
        }
        if agent
            .conversation
            .as_deref()
            .is_some_and(|c| c.send_label.is_some() && !c.sending)
        {
            let key = recipient(agent);
            nav = nav.child(
                design::button("code-private-session-write", "Message", cx)
                    .small()
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if !crate::remote_control_view::is_remote_input(cx)
                            && let Some(draft) = view.overview.detail.drafts.get(&key)
                        {
                            view.overview.detail.scroll.scroll_to_bottom();
                            draft.input.read(cx).focus_handle(cx).focus(window, cx);
                            cx.notify();
                        }
                    })),
            );
        }
        if agent.approvals.is_empty() {
            nav = nav.child(
                design::button("code-session-info", "Details", cx)
                    .small()
                    .ghost()
                    .selected(self.overview.detail.details)
                    .toggled(self.overview.detail.details)
                    .on_click(cx.listener(|view, _, _, cx| {
                        if !crate::remote_control_view::is_remote_input(cx) {
                            view.overview.detail.details = !view.overview.detail.details;
                            cx.notify();
                        }
                    })),
            );
        }
        let mut body = v_flex()
            .id(gpui_kit::SharedString::from(format!(
                "code-private-session-{}",
                agent.id
            )))
            .test_support()
            .role(Role::Group)
            .aria_label("Session details")
            .w_full()
            .min_w_0()
            .max_w(t.layout.reading_width)
            .mx_auto()
            .flex_shrink_0()
            .p(t.space.medium)
            .gap(t.space.small)
            .child(nav);
        if self.overview.detail.team && group.members.len() > 1 {
            body = body.child(self.session_team(group, agent, cx));
        }
        if !group.unlinked && group.root.id != agent.id {
            let id = group.root.id.clone();
            body = body.child(
                design::button("code-session-parent", "Open main session", cx)
                    .small()
                    .ghost()
                    .on_click(cx.listener(move |view, _, _, cx| view.open_terminal_agent(&id, cx))),
            );
        }
        body = body
            .child(
                div()
                    .id("code-private-session-title")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(row.title.clone())
                    .w_full()
                    .min_w_0()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .whitespace_normal()
                    .child(row.title.clone()),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.small)
                    .child(state_icon(row.state, cx))
                    .child(div().min_w_0().flex_1().child(caption(
                        format!("{} · {}", row.status, row.context(snapshot)),
                        cx,
                    ))),
            );
        if !row.description.is_empty() && row.description != row.title {
            body = body.child(div().w_full().whitespace_normal().child(row.description));
        }
        if self.overview.detail.details || !agent.approvals.is_empty() {
            body = body
                .child(caption(format!("Folder · {}", visible(&agent.folder)), cx))
                .child(self.external_details(agent, snapshot, cx));
        }
        if let Some(conversation) = agent.conversation.as_deref() {
            body = body
                .child(self.session_messages(conversation, cx))
                .child(self.session_composer(agent, conversation, window, cx));
        } else {
            body = body.child(caption("Loading conversation…", cx));
        }
        v_flex()
            .id("code-agents")
            .test_support()
            .role(Role::Group)
            .aria_label("Session")
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.overview.detail.scroll)
            .child(body)
            .into_any_element()
    }

    fn session_team(
        &self,
        group: &family::Family<'_>,
        agent: &Agent,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let mut members = group.members.clone();
        members.sort_by_key(|a| {
            (
                a.approvals.is_empty(),
                !a.needs_input(),
                a.id != group.root.id,
                a.saved,
            )
        });
        let mut list = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .sovra_surface(Surface::Matte, cx)
            .rounded(t.radius.card)
            .p(t.space.small);
        if group.unlinked {
            list = list.child(caption(
                "These helpers don’t identify their main session.",
                cx,
            ));
        }
        let limit = self.overview.detail.limit;
        for member in members.iter().take(limit) {
            let row = Session::external(member);
            let selected = agent.id == member.id;
            let id = member.id.clone();
            let title = if !group.unlinked && member.id == group.root.id {
                format!("Main · {}", row.title)
            } else {
                row.title
            };
            list = list.child(
                design::button(format!("code-private-session-member-{id}"), "", cx)
                    .ghost()
                    .w_full()
                    .min_w_0()
                    .h_auto()
                    .p(t.space.small)
                    .selected(selected)
                    .toggled(selected)
                    .accessibility_label(format!("{title}. {}", row.status))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap(t.space.small)
                            .child(state_icon(row.state, cx))
                            .child(div().flex_1().min_w_0().truncate().child(title))
                            .child(div().sovra_text(TextRole::Caption, cx).child(row.status)),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if !selected {
                            view.open_terminal_agent(&id, cx);
                        }
                    })),
            );
        }
        if members.len() > limit {
            list = list.child(
                design::button(
                    "code-session-more-agents",
                    format!("Show more · {} remaining", members.len() - limit),
                    cx,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    if !crate::remote_control_view::is_remote_input(cx) {
                        view.overview.detail.limit += TEAM_PAGE;
                        cx.notify();
                    }
                })),
            );
        }
        list.into_any_element()
    }

    fn session_messages(&self, conversation: &Conversation, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let mut messages = v_flex().w_full().min_w_0().gap(t.space.small);
        if conversation.entries.is_empty() {
            return messages
                .child(caption("No messages to show yet.", cx))
                .into_any_element();
        }
        let history = self.overview.detail.history;
        let earlier = conversation.entries.len().saturating_sub(RECENT);
        if earlier > 0 {
            let label = if history {
                "Show recent messages".to_owned()
            } else if earlier == 1 {
                "Show 1 earlier message".to_owned()
            } else {
                format!("Show {earlier} earlier messages")
            };
            messages = messages.child(
                design::button("code-session-history", label, cx)
                    .small()
                    .ghost()
                    .on_click(cx.listener(|view, _, _, cx| {
                        if !crate::remote_control_view::is_remote_input(cx) {
                            view.overview.detail.history = !view.overview.detail.history;
                            cx.notify();
                        }
                    })),
            );
        }
        for (index, entry) in
            conversation
                .entries
                .iter()
                .enumerate()
                .skip(if history { 0 } else { earlier })
        {
            let role = visible(&entry.role).into_owned();
            let text = visible(&entry.text).into_owned();
            messages = messages.child(
                v_flex()
                    .id(gpui_kit::SharedString::from(format!(
                        "code-private-session-message-{index}"
                    )))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(format!("{role}. {text}"))
                    .w_full()
                    .min_w_0()
                    .gap(t.space.compact)
                    .p(t.space.medium)
                    .sovra_surface(Surface::Matte, cx)
                    .rounded(t.radius.card)
                    .child(caption(role, cx))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .sovra_text(TextRole::Body, cx)
                            .whitespace_normal()
                            .child(text),
                    ),
            );
        }
        messages.into_any_element()
    }

    fn session_composer(
        &mut self,
        agent: &Agent,
        conversation: &Conversation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let mut body = v_flex().w_full().min_w_0().gap(t.space.small);
        if let Some(notice) = &conversation.notice {
            let notice = visible(notice).into_owned();
            body = body.child(
                div()
                    .id("code-private-session-notice")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(notice.clone())
                    .w_full()
                    .whitespace_normal()
                    .child(notice),
            );
        }
        if conversation.sending {
            body = body.child(caption(
                format!("Sending to {}…", agent.provider.label()),
                cx,
            ));
        }
        let help = visible(&conversation.help).into_owned();
        body = body.child(
            caption(help.clone(), cx)
                .id("code-private-session-help")
                .test_support()
                .role(Role::Note)
                .aria_label(help),
        );
        let id = agent.id.clone();
        let Some(label) = conversation.send_label.clone() else {
            return body.into_any_element();
        };
        let key = recipient(agent);
        let draft = self
            .overview
            .detail
            .drafts
            .entry(key.clone())
            .or_insert_with(|| Draft::new(window, cx));
        draft.receive(conversation, window, cx);
        let disabled = conversation.sending || draft.input.read(cx).value().trim().is_empty();
        body.child(
            div()
                .id("code-private-session-draft")
                .test_support()
                .w_full()
                .min_w_0()
                .px(t.space.medium)
                .py(t.space.small)
                .bg(t.chat.composer_background)
                .rounded(t.chat.composer_radius)
                .border_1()
                .border_color(t.chat.composer_border)
                .child(
                    Textarea::new(&draft.input)
                        .aria_label(format!("Message {}", agent.provider.label()))
                        .appearance(false)
                        .bordered(false)
                        .w_full(),
                ),
        )
        .child(
            h_flex().w_full().justify_end().child(
                design::primary_button("code-private-session-send", label, cx)
                    .disabled(disabled)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if disabled
                            || crate::remote_control_view::is_remote_input(cx)
                            || view.terminals.open.as_deref() != Some(id.as_str())
                        {
                            return;
                        }
                        if let Some(draft) = view.overview.detail.drafts.get_mut(&key) {
                            let text = draft.input.read(cx).value().trim().to_owned();
                            if !text.is_empty() {
                                draft.submitted = Some(text.clone());
                                view.send_terminal_message(&id, text, cx);
                                cx.notify();
                            }
                        }
                    })),
            ),
        )
        .into_any_element()
    }
}
