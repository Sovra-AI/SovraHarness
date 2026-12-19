//! Every coding agent in one place: the list at the left, grouped by what the person
//! has to do, and the **Agents** page with a card for each. A step can be allowed or
//! a question answered in either, without opening the agent first.
//!
//! What an agent is doing comes from `sovra_core::code::board`; the bell and paired
//! phones read the same cards, so they always agree.

use super::*;
use sovra_core::code::board::{AgentAsk, AgentCard, AgentState};
use sovra_core::code::{CodeAnswer, inbox::QueuedMessage};

/// Cards shown under "Earlier" on the Agents page; the list at the left has them all.
const MAX_EARLIER: usize = 9;
/// Shared files named on a card before "and N more".
const MAX_SHARED: usize = 3;
/// Answers offered as buttons on a card; a longer list is answered in the agent.
const MAX_ANSWERS: usize = 4;

/// What a row of the list at the left shows.
#[derive(Clone)]
pub(super) enum RailItem {
    Header,
    Group(AgentState, usize),
    Row(Box<SessionRow>),
}

/// Whether an agent works in its own copy, and if that holds work to bring in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OwnCopy {
    No,
    BroughtIn,
    ToBringIn,
}

/// One agent as this page draws it.
#[derive(Clone)]
pub(super) struct SessionRow {
    pub(super) id: String,
    pub(super) title: String,
    pub(super) folder: String,
    pub(super) archived: bool,
    /// A turn is running.
    pub(super) running: bool,
    pub(super) state: AgentState,
    since: sovra_core::Timestamp,
    doing: String,
    asks: Vec<AgentAsk>,
    /// `my-app · feat/login · Claude`.
    place: String,
    copy: OwnCopy,
    plan: Option<(usize, usize)>,
    files: usize,
    last_words: String,
}

impl SessionRow {
    fn new(card: &AgentCard, running: bool) -> Self {
        Self {
            id: card.id.clone(),
            title: card.title.clone(),
            folder: card.folder.clone(),
            archived: card.archived,
            running,
            state: card.state,
            since: card.since,
            doing: card.doing.clone(),
            asks: card.asks.clone(),
            place: card.place(),
            copy: match (card.own_copy, card.to_bring_in) {
                (false, _) => OwnCopy::No,
                (true, false) => OwnCopy::BroughtIn,
                (true, true) => OwnCopy::ToBringIn,
            },
            plan: card.plan,
            files: card.files.len(),
            last_words: card.said_last(),
        }
    }

    /// What changes this row's height or place in the list.
    fn key(&self) -> String {
        let asks: Vec<&str> = self.asks.iter().map(AgentAsk::call_id).collect();
        format!("{}|{:?}|{}", self.id, self.state, asks.join(","))
    }
}

/// Every session: the ones on the board in its order, then the archived ones.
pub(super) fn rows(state: &CodeState) -> Vec<SessionRow> {
    let running = |id: &str| state.transcripts.get(id).is_some_and(|t| t.running);
    let shown = state.board.cards();
    let archived = state
        .sessions
        .iter()
        .filter_map(|session| state.board.get(&session.id))
        .filter(|card| card.archived);
    shown
        .into_iter()
        .chain(archived)
        .map(|card| SessionRow::new(card, running(&card.id)))
        .collect()
}

/// `2 need you · 1 working`, or `None` when nothing is going on.
pub(super) fn summary(rows: &[SessionRow]) -> Option<String> {
    let count = |state| {
        rows.iter()
            .filter(|row| !row.archived && row.state == state)
            .count()
    };
    let parts: Vec<String> = [
        (AgentState::NeedsYou, "needs you", "need you"),
        (AgentState::Stuck, "couldn't finish", "couldn't finish"),
        (AgentState::Finished, "finished", "finished"),
        (AgentState::Working, "working", "working"),
    ]
    .into_iter()
    .filter_map(|(state, one, many)| match count(state) {
        0 => None,
        1 => Some(format!("1 {one}")),
        count => Some(format!("{count} {many}")),
    })
    .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// What waits in the box's queue, as a person reads it: a message from another agent
/// is shown as that, not as the instructions wrapped around it.
pub(super) fn inbox_words(message: &QueuedMessage) -> String {
    sovra_core::code::agent_talk::shown(&message.text).unwrap_or_else(|| message.text.clone())
}

/// The mark for a state. Colour is never the only sign: the shape differs too.
fn state_icon(state: AgentState, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    let icon = |name: IconName, colour| {
        Icon::new(name)
            .small()
            .flex_shrink_0()
            .text_color(colour)
            .into_any_element()
    };
    match state {
        AgentState::NeedsYou => icon(IconName::BellRing, cx.theme().warning),
        AgentState::Stuck => icon(IconName::CircleAlert, cx.theme().danger),
        AgentState::Finished => icon(IconName::CircleCheck, cx.theme().success),
        AgentState::Working => {
            design::spinner(Icon::new(IconName::LoaderCircle).text_color(t.text_secondary))
        }
        AgentState::Quiet => icon(IconName::Circle, t.text_secondary),
    }
}

impl CodeView {
    /// Opens one agent because the person asked for it: from the bell, a computer
    /// notification, a phone or a card. It never waits behind another control.
    pub(crate) fn open_agent(&mut self, session_id: &str, cx: &mut Context<Self>) {
        self.opening = Some(session_id.to_owned());
        self.dispatch(
            CodeCommand::Resume {
                session_id: session_id.to_owned(),
            },
            cx,
        );
    }

    /// The Agents page: everything that is going on.
    pub(crate) fn show_agents(&mut self, cx: &mut Context<Self>) {
        if let Some(carried) = &mut self.carried {
            carried.send = false;
        }
        self.page = Page::Agents;
        self.panels.strip = Strip::None;
        if !self.rail_fits() {
            self.rail_open = None;
        }
        cx.notify();
    }

    /// After Code opens, its page changes or a panel opens or closes, gives the keyboard to the
    /// workspace when the control that had it is gone (the message box, a card's
    /// button, the terminal). Without this the workspace's shortcuts stop until
    /// something in it is clicked.
    pub(super) fn keep_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = Some((self.page, self.panels.strip, self.files_open));
        if self.drawn == shown {
            return;
        }
        self.drawn = shown;
        // Asked after this frame is drawn, when the window knows what the page holds.
        cx.defer_in(window, |view, window, cx| {
            if !view.focus.contains_focused(window, cx) {
                view.focus.focus(window, cx);
            }
        });
    }

    /// Whether the list may stand beside the page at this width, once what the person
    /// is looking at has its room: the list yields before the conversation is squeezed.
    pub(super) fn rail_fits(&self) -> bool {
        self.width_class.fits_detail_pane()
    }

    /// Tells Sovra the news of the agent on screen has been read. Asked once per news.
    pub(super) fn note_seen(
        &mut self,
        snapshot: &Snapshot,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.page != Page::Session || !window.is_window_active() {
            return;
        }
        let on_code = self
            .shell
            .upgrade()
            .is_some_and(|shell| shell.read(cx).state.active_tab == NavTab::Code);
        let Some(active) = snapshot.active.as_ref().filter(|_| on_code) else {
            return;
        };
        let Some(row) = snapshot
            .rows
            .iter()
            .find(|row| row.id == active.id)
            .filter(|row| matches!(row.state, AgentState::Finished | AgentState::Stuck))
        else {
            return;
        };
        let news = (row.id.clone(), row.since);
        if self.seen.as_ref() != Some(&news) {
            self.dispatch(
                CodeCommand::Seen {
                    session_id: row.id.clone(),
                },
                cx,
            );
            self.seen = Some(news);
        }
    }

    /// The list at the left: every agent, the ones that need the person first.
    pub(super) fn sessions(&mut self, snapshot: &Snapshot, cx: &mut Context<Self>) -> AnyElement {
        let query = self.search.read(cx).value().to_lowercase();
        let rows: Vec<_> = snapshot
            .rows
            .iter()
            .filter(|row| {
                row.archived == self.archived
                    && format!("{} {} {}", row.title, row.folder, row.place)
                        .to_lowercase()
                        .contains(&query)
            })
            .cloned()
            .collect();
        let empty = rows.is_empty();
        let any_archived = snapshot.rows.iter().any(|row| row.archived);
        // Headings appear once something is going on; a plain list needs none.
        let grouped = !self.archived && rows.iter().any(|row| row.state != AgentState::Quiet);
        let mut items = vec![RailItem::Header];
        let mut group = None;
        let counts = AgentState::ALL
            .map(|state| (state, rows.iter().filter(|row| row.state == state).count()));
        for row in rows {
            if grouped && group != Some(row.state) {
                group = Some(row.state);
                let count = counts
                    .iter()
                    .find(|(state, _)| *state == row.state)
                    .map_or(0, |(_, count)| *count);
                items.push(RailItem::Group(row.state, count));
            }
            items.push(RailItem::Row(Box::new(row)));
        }
        let keys: Vec<_> = items
            .iter()
            .map(|item| match item {
                RailItem::Header => format!("{any_archived}{}", self.archived),
                RailItem::Group(state, count) => format!("{state:?}{count}"),
                RailItem::Row(row) => row.key(),
            })
            .collect();
        if keys != self.shown_sessions {
            // Agents change places as they work; the reader keeps their place.
            let top = self.session_list.logical_scroll_top();
            self.session_list.reset(items.len());
            if top.item_ix < items.len() && !self.shown_sessions.is_empty() {
                self.session_list.scroll_to(top);
            }
            self.shown_sessions = keys;
        }
        let active = snapshot
            .active
            .as_ref()
            .filter(|_| self.page == Page::Session)
            .map(|session| session.id.clone());
        div()
            .id("code-session-list")
            .test_support()
            .role(Role::List)
            .aria_label(readout::PROJECTS)
            .size_full()
            .min_w_0()
            .min_h_0()
            .sovra_surface(Surface::Chrome, cx)
            .overflow_hidden()
            .child(
                list(
                    self.session_list.clone(),
                    cx.processor(move |view, index, _, cx| match items.get(index) {
                        Some(RailItem::Header) => view.session_header(empty, any_archived, cx),
                        Some(RailItem::Group(state, count)) => group_heading(*state, *count, cx),
                        Some(RailItem::Row(row)) => {
                            view.session_row(row, active.as_deref() == Some(&row.id), cx)
                        }
                        None => div().into_any_element(),
                    }),
                )
                .size_full(),
            )
            .into_any_element()
    }

    fn session_header(
        &self,
        empty: bool,
        any_archived: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let mut header = v_flex()
            .w_full()
            .min_w_0()
            .min_h_0()
            .gap(t.space.small)
            .p(t.space.small)
            .sovra_surface(Surface::Chrome, cx)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.compact)
                    .child(
                        design::button("code-all-agents", "All agents", cx)
                            .ghost()
                            .flex_1()
                            .justify_start()
                            .icon(IconName::LayoutGrid)
                            .tooltip("See what every agent is doing")
                            .selected(self.page == Page::Agents)
                            .toggled(self.page == Page::Agents)
                            .on_click(cx.listener(|view, _, _, cx| view.show_agents(cx))),
                    )
                    .child(
                        design::button("code-new", "", cx)
                            .ghost()
                            .icon(IconName::FolderPlus)
                            .accessibility_label("Start something new")
                            .tooltip("Open another folder or connect a board")
                            .selected(self.page == Page::Start)
                            .on_click(cx.listener(|view, _, _, cx| {
                                if view.page == Page::Start {
                                    // Going back is not choosing that project for a
                                    // request from chat: its words wait in the box
                                    // there and are not sent.
                                    if let Some(carried) = &mut view.carried {
                                        carried.send = false;
                                    }
                                    view.page = Page::Session;
                                } else {
                                    view.page = Page::Start;
                                }
                                // In a narrow pane the list is an overlay; the start
                                // page must take its place to be seen.
                                if !view.rail_fits() {
                                    view.rail_open = None;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        design::button("code-close-sessions", "", cx)
                            .ghost()
                            .icon(IconName::PanelLeftClose)
                            .accessibility_label("Close")
                            .tooltip("Hide this list")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.rail_open = Some(false);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex().w_full().min_w_0().gap(t.space.compact).child(
                    div().flex_1().min_w_0().child(
                        Input::new(&self.search)
                            .id("code-session-search")
                            .aria_label("Find a Code session")
                            .w_full(),
                    ),
                ),
            );
        // Only once something was put away. Both choices show at the same time, which is
        // also how a paired phone reads them.
        if self.archived || any_archived {
            let choice = |id: &'static str, label: &'static str, archived: bool| {
                design::button(id, label, cx)
                    .small()
                    .ghost()
                    .selected(self.archived == archived)
                    .toggled(self.archived == archived)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.archived = archived;
                        cx.notify();
                    }))
            };
            header = header.child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.compact)
                    .child(choice("code-recent", "Recent", false))
                    .child(choice("code-archived", "Archived", true)),
            );
        }
        if empty {
            header = header.child(
                div()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .child(if !self.search.read(cx).value().is_empty() {
                        "No matching agents."
                    } else if self.archived {
                        "Nothing is archived."
                    } else {
                        "No agents here yet."
                    }),
            );
        }
        header.into_any_element()
    }

    fn session_row(&self, row: &SessionRow, active: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let id = row.id.clone();
        let remove_id = row.id.clone();
        let line = match row.state {
            AgentState::Quiet => row.place.clone(),
            AgentState::NeedsYou
            | AgentState::Stuck
            | AgentState::Finished
            | AgentState::Working => row.doing.clone(),
        };
        let open = design::button(format!("code-session-{id}"), "", cx)
            .ghost()
            .selected(active)
            .toggled(active)
            .flex_1()
            .min_w_0()
            .h_auto()
            .min_h(t.layout.control_height)
            .px(t.space.small)
            .py(t.space.compact)
            .accessibility_label(format!(
                "{} {}{}",
                if row.archived { "Restore" } else { "Resume" },
                row.title,
                if row.running { ", working" } else { "" }
            ))
            .tooltip(format!("{} · {}", row.state.label(), row.place))
            .disabled(self.pending.is_some())
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.small)
                    .child(div().pt(t.space.hair).child(state_icon(row.state, cx)))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start()
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .sovra_text(TextRole::Body, cx)
                                    .child(row.title.clone()),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .sovra_text(TextRole::Caption, cx)
                                    .text_color(t.text_secondary)
                                    .child(line),
                            ),
                    ),
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                view.send(
                    CodeCommand::Resume {
                        session_id: id.clone(),
                    },
                    cx,
                );
            }));
        let remove = (!row.archived && row.asks.is_empty()).then(|| {
            design::button(format!("code-session-remove-{}", row.id), "", cx)
                .ghost()
                .small()
                .flex_shrink_0()
                .icon(IconName::Close)
                .accessibility_label(format!("Remove {} from the list", row.title))
                .tooltip("Remove from the list (it moves to Archived; the folder stays)")
                .disabled(self.pending.is_some())
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.send(
                        CodeCommand::Archive {
                            session_id: remove_id.clone(),
                        },
                        cx,
                    );
                }))
        });
        v_flex()
            .w_full()
            .min_w_0()
            .px(t.space.compact)
            .pb(t.space.hair)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .child(open)
                    .children(remove),
            )
            .children(
                row.asks
                    .first()
                    .map(|ask| Self::ask_actions("rail", &row.id, &row.title, ask, cx)),
            )
            .into_any_element()
    }

    /// The buttons that answer what an agent waits for. A step shows what it would do
    /// first; anything longer than a few words is answered in the agent itself.
    fn ask_actions(
        place: &'static str,
        session_id: &str,
        title: &str,
        ask: &AgentAsk,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let mut actions = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.compact)
            .px(t.space.small)
            .pb(t.space.compact);
        match ask {
            AgentAsk::Step {
                call_id, summary, ..
            } => {
                for (slug, label, answer) in [
                    ("allow", "Allow", CodeAnswer::Allow),
                    ("decline", "Decline", CodeAnswer::Decline),
                ] {
                    let (sid, cid) = (session_id.to_owned(), call_id.clone());
                    let id = format!("code-agent-{slug}-{place}-{session_id}");
                    let button = if slug == "allow" {
                        design::primary_button(id, label, cx)
                    } else {
                        design::button(id, label, cx).ghost()
                    };
                    actions = actions.child(
                        button
                            .small()
                            .accessibility_label(format!("{label}: {summary}, for {title}"))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.dispatch(
                                    CodeCommand::Answer {
                                        session_id: sid.clone(),
                                        call_id: cid.clone(),
                                        answer: answer.clone(),
                                    },
                                    cx,
                                );
                            })),
                    );
                }
            }
            AgentAsk::Question { call_id, questions } => {
                let quick = match questions.as_slice() {
                    [only] if !only.multiple && only.options.len() <= MAX_ANSWERS => Some(only),
                    _ => None,
                };
                for (index, option) in quick
                    .into_iter()
                    .flat_map(|question| question.options.iter().enumerate())
                {
                    let (sid, cid, label) =
                        (session_id.to_owned(), call_id.clone(), option.label.clone());
                    actions = actions.child(
                        design::button(
                            format!("code-agent-answer-{place}-{session_id}-{index}"),
                            option.label.clone(),
                            cx,
                        )
                        .small()
                        .tooltip(option.description.clone())
                        .accessibility_label(format!("Answer {title}: {}", option.label))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.answer_question(&sid, &cid, vec![vec![label.clone()]], cx);
                        })),
                    );
                }
                let sid = session_id.to_owned();
                actions = actions.child(
                    design::button(
                        format!("code-agent-reply-{place}-{session_id}"),
                        if quick.is_some() {
                            "Other…"
                        } else {
                            "Answer…"
                        },
                        cx,
                    )
                    .small()
                    .ghost()
                    .accessibility_label(format!("Open {title} to answer"))
                    .on_click(cx.listener(move |view, _, _, cx| view.open_agent(&sid, cx))),
                );
            }
        }
        actions.into_any_element()
    }

    /// The **Agents** page: a card for each agent, grouped by what the person has to do.
    pub(super) fn agents_page(&self, snapshot: &Snapshot, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let shown: Vec<&SessionRow> = snapshot.rows.iter().filter(|row| !row.archived).collect();
        let heading = summary(&snapshot.rows).unwrap_or_else(|| {
            if shown.is_empty() {
                "Start one and watch it work. Start as many as you like.".to_owned()
            } else {
                "Nothing is running.".to_owned()
            }
        });
        let mut page = v_flex()
            .w_full()
            .max_w(t.layout.page_width)
            .min_w_0()
            .gap(t.space.large)
            .p(t.space.large)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        v_flex()
                            .flex_1()
                            .flex_basis(t.layout.card_min_width)
                            .min_w_0()
                            .child(
                                div()
                                    .id("code-agents-title")
                                    .test_support()
                                    .role(Role::Heading)
                                    .aria_label("Agents")
                                    .sovra_text(TextRole::PageTitle, cx)
                                    .child("Agents"),
                            )
                            .child(
                                div()
                                    .id("code-agents-summary")
                                    .test_support()
                                    .role(Role::Status)
                                    .aria_label(heading.clone())
                                    .whitespace_normal()
                                    .sovra_text(TextRole::Body, cx)
                                    .text_color(t.text_secondary)
                                    .child(heading),
                            ),
                    )
                    .child(
                        design::primary_button("code-agents-new", "New agent", cx)
                            .icon(IconName::Plus)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.show_new_agent(window, cx);
                            })),
                    ),
            );
        for state in AgentState::ALL {
            let group: Vec<&&SessionRow> = shown.iter().filter(|row| row.state == state).collect();
            if group.is_empty() {
                continue;
            }
            let limit = if state == AgentState::Quiet {
                MAX_EARLIER
            } else {
                usize::MAX
            };
            let mut cards = h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_stretch()
                .gap(t.space.medium);
            for row in group.iter().take(limit) {
                cards = cards.child(self.agent_card(row, cx));
            }
            let more = group.len().saturating_sub(limit);
            page = page.child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.small)
                    .child(group_heading(state, group.len(), cx))
                    .child(cards)
                    .children((more > 0).then(|| {
                        design::button(
                            "code-agents-earlier",
                            format!("Show the other {more} in the list"),
                            cx,
                        )
                        .ghost()
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.rail_open = Some(true);
                            cx.notify();
                        }))
                    })),
            );
        }
        div()
            .id("code-agents")
            .test_support()
            .role(Role::Group)
            .aria_label("All agents")
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .child(h_flex().w_full().min_w_0().justify_center().child(page))
            .into_any_element()
    }

    fn agent_card(&self, row: &SessionRow, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let open_id = row.id.clone();
        let mut facts = Vec::new();
        if let Some((done, total)) = row.plan {
            facts.push(format!("{done} of {total} steps done"));
        }
        match row.files {
            0 => {}
            1 => facts.push("1 file changed".to_owned()),
            files => facts.push(format!("{files} files changed")),
        }
        if row.copy != OwnCopy::No {
            facts.push("In its own copy".to_owned());
        }
        facts.push(sovra_core::notifications::when(
            crate::notifications_view::now(),
            row.since,
        ));
        let words = match row.state {
            AgentState::Finished if !row.last_words.is_empty() => row.last_words.clone(),
            _ => row.doing.clone(),
        };
        let shared = self.shared_files(&row.id, cx);
        let mut card = v_flex()
            .id(gpui_kit::SharedString::from(format!(
                "code-agent-card-{}",
                row.id
            )))
            .test_support()
            .role(Role::Group)
            .aria_label(format!("{}: {}", row.title, row.state.label()))
            .flex_1()
            .flex_basis(t.layout.detail_width)
            .min_w_0()
            .max_w(t.layout.card_max_width)
            .gap(t.space.compact)
            .p(t.space.small)
            .rounded(t.radius.card)
            .border_1()
            .border_color(t.material_border)
            .sovra_surface(Surface::Subtle, cx)
            .child(
                design::button(format!("code-agent-open-{}", row.id), "", cx)
                    .ghost()
                    .w_full()
                    .justify_start()
                    .px(t.space.small)
                    .accessibility_label(format!("Open {}", row.title))
                    .tooltip("Open this agent")
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap(t.space.small)
                            .child(state_icon(row.state, cx))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .sovra_text(TextRole::SectionTitle, cx)
                                    .child(row.title.clone()),
                            ),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| view.open_agent(&open_id, cx))),
            )
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .flex_1()
                    .gap(t.space.compact)
                    .px(t.space.small)
                    .child(caption(row.place.clone(), cx))
                    .children((!words.is_empty()).then(|| {
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .line_clamp(4)
                            .sovra_text(TextRole::Body, cx)
                            .child(words)
                    }))
                    .children(shared.map(|shared| {
                        div()
                            .id(gpui_kit::SharedString::from(format!(
                                "code-agent-shared-{}",
                                row.id
                            )))
                            .test_support()
                            .role(Role::Note)
                            .aria_label(shared.clone())
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(cx.theme().warning)
                            .child(shared)
                    }))
                    .child(caption(facts.join(" · "), cx)),
            );
        for ask in row.asks.iter().take(1) {
            if let AgentAsk::Step { why: Some(why), .. } = ask {
                card = card.child(caption(why.clone(), cx).px(t.space.small));
            }
            card = card.child(Self::ask_actions("card", &row.id, &row.title, ask, cx));
        }
        if row.asks.len() > 1 {
            card = card.child(
                caption(format!("{} more after this", row.asks.len() - 1), cx).px(t.space.small),
            );
        }
        // Why its work could not be brought in, beside the button that was pressed.
        let problem = (row.copy == OwnCopy::ToBringIn)
            .then(|| self.copy_problem("card", &row.id, cx))
            .flatten();
        card.children(
            problem.map(|problem| div().w_full().min_w_0().px(t.space.small).child(problem)),
        )
        .children(self.card_actions(row, cx))
        .into_any_element()
    }

    /// What can be done with an agent from its card, besides opening it.
    fn card_actions(&self, row: &SessionRow, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let actions = h_flex().w_full().min_w_0().flex_wrap().gap(t.space.compact);
        match row.state {
            AgentState::Working => {
                let id = row.id.clone();
                Some(
                    actions
                        .child(
                            design::button(format!("code-agent-stop-{}", row.id), "Stop", cx)
                                .small()
                                .ghost()
                                .icon(IconName::Square)
                                .accessibility_label(format!("Stop {}", row.title))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.dispatch(
                                        CodeCommand::Stop {
                                            session_id: id.clone(),
                                        },
                                        cx,
                                    );
                                })),
                        )
                        .into_any_element(),
                )
            }
            AgentState::NeedsYou => None,
            AgentState::Finished | AgentState::Stuck | AgentState::Quiet => {
                let id = row.id.clone();
                let bring = (row.copy == OwnCopy::ToBringIn)
                    .then(|| Self::bring_in_button("card", &row.id, &row.title, cx));
                Some(
                    actions
                        .children(bring)
                        .child(
                            design::button(format!("code-agent-archive-{}", row.id), "Archive", cx)
                                .small()
                                .ghost()
                                .accessibility_label(format!("Archive {}", row.title))
                                .tooltip("Put it away. Its work and conversation stay.")
                                .disabled(self.pending.is_some())
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.send(
                                        CodeCommand::Archive {
                                            session_id: id.clone(),
                                        },
                                        cx,
                                    );
                                })),
                        )
                        .into_any_element(),
                )
            }
        }
    }

    /// Puts a copy's work into the project it was copied from.
    pub(super) fn bring_in_button(
        place: &'static str,
        session_id: &str,
        title: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = session_id.to_owned();
        design::button(
            format!("code-bring-in-{place}-{session_id}"),
            "Bring into project",
            cx,
        )
        .small()
        .icon(IconName::GitMerge)
        .accessibility_label(format!("Bring the changes of {title} into the project"))
        .tooltip("Adds this copy's changes to the project itself. If they don't fit together, nothing is changed and you are told.")
        .on_click(cx.listener(move |view, _, _, cx| {
            view.dispatch(
                CodeCommand::BringIn {
                    session_id: id.clone(),
                },
                cx,
            );
        }))
        .into_any_element()
    }

    /// Under an open conversation: what to do with a finished copy, and who else
    /// changed the same files.
    pub(super) fn copy_note(&self, session_id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let shell = self.shell.upgrade()?;
        // This one agent's row only: the whole list is not rebuilt to find it.
        let row = {
            let code = &shell.read(cx).state.code;
            let running = code.transcripts.get(session_id).is_some_and(|t| t.running);
            SessionRow::new(code.board.get(session_id)?, running)
        };
        let shared = self.shared_files(session_id, cx);
        let ready = row.copy == OwnCopy::ToBringIn && !row.running;
        if !ready && shared.is_none() {
            return None;
        }
        Some(
            v_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.compact)
                .children(shared.map(|shared| {
                    caption(shared.clone(), cx)
                        .id("code-shared-files")
                        .test_support()
                        .role(Role::Note)
                        .aria_label(shared)
                        .text_color(cx.theme().warning)
                }))
                .children(ready.then(|| {
                    caption(
                        "This agent worked in its own copy. The project itself has not changed yet.",
                        cx,
                    )
                }))
                .children(ready.then(|| self.copy_problem("open", session_id, cx)).flatten())
                .children(ready.then(|| Self::bring_in_button("open", session_id, &row.title, cx)))
                .into_any_element(),
        )
    }

    /// What git last refused for this copy, such as "the project has a merge that
    /// isn't finished". Shown where **Bring into project** is, so pressing it never
    /// seems to do nothing; the same words are under More, with the git controls.
    fn copy_problem(&self, place: &'static str, session_id: &str, cx: &App) -> Option<AnyElement> {
        let shell = self.shell.upgrade()?;
        let error = shell
            .read(cx)
            .state
            .code
            .git
            .get(session_id)?
            .error
            .clone()?;
        Some(
            caption(error.clone(), cx)
                .id(gpui_kit::SharedString::from(format!(
                    "code-bring-in-problem-{place}-{session_id}"
                )))
                .test_support()
                .role(Role::Alert)
                .aria_label(error)
                .text_color(cx.theme().danger)
                .into_any_element(),
        )
    }

    /// `"Fix login" also changed src/auth.rs.`, so clashes are known early.
    pub(super) fn shared_files(&self, session_id: &str, cx: &App) -> Option<String> {
        let shell = self.shell.upgrade()?;
        let shared = shell.read(cx).state.code.board.overlaps(session_id);
        let (_, first) = shared.first()?;
        let one_agent = shared.iter().all(|(_, title)| title == first);
        let mut paths: Vec<&str> = shared.iter().map(|(path, _)| path.as_str()).collect();
        paths.sort_unstable();
        paths.dedup();
        let mut named = paths
            .iter()
            .take(MAX_SHARED)
            .copied()
            .collect::<Vec<_>>()
            .join(", ");
        if paths.len() > MAX_SHARED {
            named = format!("{named} and {} more", paths.len() - MAX_SHARED);
        }
        Some(if one_agent {
            format!("“{first}” also changed {named}.")
        } else {
            format!("Other agents also changed {named}.")
        })
    }
}

fn caption(text: impl Into<gpui_kit::SharedString>, cx: &App) -> gpui_kit::Div {
    div()
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Caption, cx)
        .text_color(design::tokens(cx).text_secondary)
        .child(text.into())
}

fn group_heading(state: AgentState, count: usize, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    let label = format!("{} · {count}", state.label());
    div()
        .id(gpui_kit::SharedString::from(format!(
            "code-agents-group-{}",
            match state {
                AgentState::NeedsYou => "needs-you",
                AgentState::Stuck => "stuck",
                AgentState::Finished => "finished",
                AgentState::Working => "working",
                AgentState::Quiet => "earlier",
            }
        )))
        .test_support()
        .role(Role::Heading)
        .aria_label(label.clone())
        .w_full()
        .min_w_0()
        .px(t.space.small)
        .pt(t.space.small)
        .pb(t.space.hair)
        .sovra_text(TextRole::Caption, cx)
        .text_color(t.text_secondary)
        .child(label)
        .into_any_element()
}
