//! A single native session list. Only an expanded row builds its controls.
//! The side-by-side panes keep their own drafts, scroll position and focus.
use super::*;
use agents::{caption, state_icon};
use gpui_kit::prelude::FluentBuilder as _;
use sovra_core::{
    Timestamp,
    code::{board::AgentState, terminal_agents::Agent, visible::visible},
};

const PAGE: usize = 40;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Attention,
    Live,
    Saved,
}

pub(super) struct View {
    pub(super) search: Entity<InputState>,
    pub(super) panes: bool,
    filter: Filter,
    limit: usize,
    selected: Option<String>,
    scroll: gpui_kit::ScrollHandle,
}

impl View {
    pub(super) fn new(window: &mut Window, cx: &mut Context<CodeView>) -> Self {
        Self {
            search: cx.new(|cx| {
                InputState::new(window, cx).placeholder("Find a task, helper or branch…")
            }),
            panes: false,
            filter: Filter::All,
            limit: PAGE,
            selected: None,
            scroll: gpui_kit::ScrollHandle::new(),
        }
    }

    pub(super) fn reset(&mut self) {
        self.limit = PAGE;
        self.scroll.scroll_to_item(0);
    }

    pub(super) fn clear(&mut self, window: &mut Window, cx: &mut Context<CodeView>) {
        self.filter = Filter::All;
        if !self.search.read(cx).value().is_empty() {
            self.search
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.reset();
    }
}

#[derive(Clone, Copy)]
enum Source<'a> {
    Here(&'a SessionRow),
    External(&'a Agent),
}

struct Session<'a> {
    source: Source<'a>,
    id: &'a str,
    title: String,
    provider: &'a str,
    project: &'a str,
    folder: &'a str,
    workspace: String,
    state: AgentState,
    status: String,
    description: String,
    updated: Option<Timestamp>,
    saved: bool,
}

impl<'a> Session<'a> {
    fn managed(row: &'a SessionRow) -> Self {
        let status = if row.archived {
            "Archived"
        } else if row.interruption.is_some() {
            "Interrupted"
        } else if row.state == AgentState::Quiet {
            "Idle"
        } else {
            row.state.label()
        };
        Self {
            source: Source::Here(row),
            id: &row.id,
            title: visible(&row.title).into_owned(),
            provider: &row.who,
            project: &row.project,
            folder: &row.folder,
            workspace: row.workspace.clone(),
            state: if row.interruption.is_some() && !row.archived {
                AgentState::NeedsYou
            } else {
                row.state
            },
            status: status.into(),
            description: visible(row.interruption.as_deref().unwrap_or(&row.doing)).into_owned(),
            updated: row.last_active.or((row.since.0 > 0).then_some(row.since)),
            saved: row.archived,
        }
    }

    fn external(agent: &'a Agent) -> Self {
        let state = if terminal_agents::needs_input(agent) {
            AgentState::NeedsYou
        } else {
            match agent.activity.as_deref() {
                Some("Working") if !agent.saved => AgentState::Working,
                Some("Completed") => AgentState::Finished,
                _ => AgentState::Quiet,
            }
        };
        let provider = agent.provider.label();
        let title = agent
            .title
            .as_deref()
            .or(agent.summary.as_deref())
            .map_or_else(
                || {
                    format!(
                        "{provider} · {}",
                        visible(sovra_core::code::board::folder_name(&agent.folder))
                    )
                },
                |title| visible(title).into_owned(),
            );
        let description = agent
            .summary
            .as_deref()
            .map(|s| visible(s).into_owned())
            .unwrap_or_default();
        let updated = agent
            .updated_at
            .and_then(|s| i64::try_from(s).ok())
            .filter(|s| *s > 0)
            .map(|s| Timestamp(s.saturating_mul(1000)));
        Self {
            source: Source::External(agent),
            id: &agent.id,
            title,
            provider,
            project: &agent.project,
            folder: &agent.folder,
            workspace: agent
                .branch
                .as_deref()
                .map(|branch| visible(branch).into_owned())
                .unwrap_or_default(),
            state,
            status: terminal_agents::status(agent),
            description,
            updated,
            saved: agent.saved,
        }
    }

    fn shown(&self, filter: Filter, query: &str) -> bool {
        let included = match filter {
            Filter::All => true,
            Filter::Attention => self.state == AgentState::NeedsYou,
            Filter::Saved => self.saved,
            Filter::Live => {
                !self.saved
                    && (matches!(self.source, Source::External(_))
                        || matches!(self.state, AgentState::NeedsYou | AgentState::Working))
            }
        };
        included
            && (query.is_empty()
                || [
                    self.provider,
                    self.project,
                    self.folder,
                    &self.title,
                    &self.description,
                    &self.workspace,
                    &self.status,
                ]
                .iter()
                .any(|word| word.to_lowercase().contains(query)))
    }

    fn context(&self, snapshot: &Snapshot) -> String {
        let mut parts = vec![self.provider.to_owned()];
        if matches!(snapshot.here, Some(agents::Here::All)) {
            let project = snapshot
                .projects
                .iter()
                .find(|p| p.folder == self.project)
                .map_or_else(
                    || visible(self.project).into_owned(),
                    sovra_core::code::projects::ProjectEntry::heading,
                );
            parts.push(project);
        }
        if !self.workspace.is_empty() {
            parts.push(self.workspace.clone());
        }
        if let Some(at) = self.updated {
            parts.push(sovra_core::notifications::when(
                crate::notifications_view::now(),
                at,
            ));
        }
        parts.join(" · ")
    }
}

impl CodeView {
    fn session_filters(&self, snapshot: &Snapshot, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let mut filters = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .flex_wrap()
            .gap(t.space.small)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex_basis(t.layout.card_min_width)
                    .child(
                        Input::new(&self.overview.search)
                            .id("code-overview-query")
                            .aria_label("Find a task, helper or branch")
                            .w_full(),
                    ),
            );
        for (filter, name) in [
            (Filter::All, "All"),
            (Filter::Attention, "Needs you"),
            (Filter::Live, "Live"),
            (Filter::Saved, "Saved"),
        ] {
            let selected = self.overview.filter == filter;
            filters = filters.child(
                design::button(format!("code-overview-filter-{name}"), name, cx)
                    .small()
                    .ghost()
                    .selected(selected)
                    .toggled(selected)
                    .accessibility_label(format!("Show {name} sessions"))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.overview.filter = filter;
                        view.overview.reset();
                        cx.notify();
                    })),
            );
        }
        if !matches!(snapshot.here, Some(agents::Here::All)) && snapshot.projects.len() > 1 {
            filters = filters.child(
                design::button("code-overview-all-projects", "All projects", cx)
                    .small()
                    .icon(IconName::FolderOpen)
                    .on_click(
                        cx.listener(|view, _, window, cx| view.show_all_projects(window, cx)),
                    ),
            );
        }
        filters.into_any_element()
    }

    pub(super) fn session_list(
        &mut self,
        snapshot: &Snapshot,
        header: AnyElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let reveal = self.terminals.reveal.take();
        if reveal.is_some() {
            self.overview.clear(window, cx);
            self.overview.selected = None;
        }
        let query = self.overview.search.read(cx).value().trim().to_lowercase();
        let mut rows = snapshot
            .rows
            .iter()
            .map(Session::managed)
            .chain(snapshot.terminal.agents.iter().map(Session::external))
            .filter(|row| row.shown(self.overview.filter, &query))
            .collect::<Vec<_>>();
        // Keep quiet sessions stable even when live activity is arriving.
        rows.sort_by_key(|row| {
            (
                row.state != AgentState::NeedsYou,
                row.saved,
                row.state != AgentState::Working,
                std::cmp::Reverse(row.updated),
            )
        });
        let mut page = v_flex()
            .id("code-agents")
            .test_support()
            .role(Role::Group)
            .aria_label("All agents")
            .size_full()
            .min_w_0()
            .min_h_0()
            .max_w(t.layout.page_width)
            .mx_auto()
            .overflow_y_scroll()
            .track_scroll(&self.overview.scroll)
            .p(t.space.medium)
            .gap(t.space.small)
            .child(header);
        let mut before = 1;
        if let Some(settings) = self.terminal_settings(&snapshot.terminal, cx) {
            page = page.child(settings);
            before += 1;
        }
        if let Some(panel) = self.tell_several_panel(window, cx) {
            page = page.child(panel);
            before += 1;
        }
        page = page.child(
            div()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .child(self.session_filters(snapshot, cx)),
        );
        before += 1;
        if let Some(index) = rows
            .iter()
            .position(|row| reveal.as_deref() == Some(row.id))
        {
            self.overview.limit = self.overview.limit.max(index + 1);
            self.overview.scroll.scroll_to_item(before + index);
        }
        if rows.is_empty() {
            page = page.child(
                v_flex()
                    .items_center()
                    .gap(t.space.small)
                    .p(t.space.medium)
                    .child("No matching sessions")
                    .child(
                        design::button("code-overview-reset", "Clear filters", cx).on_click(
                            cx.listener(|view, _, window, cx| {
                                view.overview.clear(window, cx);
                                cx.notify();
                            }),
                        ),
                    ),
            );
        }
        for row in rows.iter().take(self.overview.limit) {
            page = page.child(self.session_item(row, snapshot, cx));
        }
        if rows.len() > self.overview.limit {
            page = page.child(
                design::button(
                    "code-overview-more",
                    format!("Show more · {} remaining", rows.len() - self.overview.limit),
                    cx,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.overview.limit += PAGE;
                    cx.notify();
                })),
            );
        }
        page.into_any_element()
    }

    fn session_item(
        &self,
        row: &Session<'_>,
        snapshot: &Snapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let id = row.id.to_owned();
        let (key, open, external) = match row.source {
            Source::External(_) => (
                format!("code-terminal-row-{id}"),
                self.terminals.open.as_ref() == Some(&id),
                true,
            ),
            Source::Here(_) => (
                format!("code-overview-row-{id}"),
                self.terminals.open.is_none() && self.overview.selected.as_ref() == Some(&id),
                false,
            ),
        };
        let context = row.context(snapshot);
        let label = format!(
            "{} {}. {}. {context}",
            if open {
                "Hide details for"
            } else {
                "Show details for"
            },
            row.title,
            row.status
        );
        let label = if row.description.is_empty() || row.description == row.title {
            label
        } else {
            format!("{label}. {}", row.description)
        };
        let color = match row.state {
            AgentState::Working => t.tiles.categories[0],
            AgentState::NeedsYou => t.tiles.categories[1],
            AgentState::Finished => t.tiles.categories[2],
            AgentState::Stuck => t.tiles.categories[3],
            AgentState::Quiet => t.tiles.neutral,
        };
        let mut item = v_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .sovra_surface(Surface::Matte, cx)
            .rounded(t.radius.card)
            .child(
                design::button(key, "", cx)
                    .ghost()
                    .w_full()
                    .min_w_0()
                    .h_auto()
                    .p(t.space.medium)
                    .accessibility_label(label)
                    .tooltip(row.title.clone())
                    .toggled(open)
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap(t.space.small)
                            .items_center()
                            .child(state_icon(row.state, cx))
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .flex_1()
                                    .items_start()
                                    .gap(t.space.compact)
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .min_w_0()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(t.space.small)
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .flex_basis(t.layout.card_min_width)
                                                    .sovra_text(TextRole::SectionTitle, cx)
                                                    .whitespace_normal()
                                                    .when(!open, gpui_kit::Styled::truncate)
                                                    .child(row.title.clone()),
                                            )
                                            .child(
                                                div()
                                                    .rounded(t.radius.pill)
                                                    .px(t.space.small)
                                                    .py(t.space.compact)
                                                    .sovra_text(TextRole::Caption, cx)
                                                    .bg(color.background)
                                                    .text_color(color.foreground)
                                                    .child(row.status.clone()),
                                            ),
                                    )
                                    .when(
                                        !row.description.is_empty() && row.description != row.title,
                                        |body| {
                                            body.child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .sovra_text(TextRole::Body, cx)
                                                    .whitespace_normal()
                                                    .when(!open, gpui_kit::Styled::truncate)
                                                    .child(row.description.clone()),
                                            )
                                        },
                                    )
                                    .child(
                                        caption(context, cx)
                                            .when(!open, gpui_kit::Styled::truncate),
                                    ),
                            )
                            .child(
                                Icon::new(if open {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .small(),
                            ),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.terminals.open = if external && !open {
                            Some(id.clone())
                        } else {
                            None
                        };
                        view.overview.selected = if !external && !open {
                            Some(id.clone())
                        } else {
                            None
                        };
                        cx.notify();
                    })),
            );
        if let Source::Here(agent) = row.source
            && agent.interruption.is_some()
            && !agent.archived
        {
            item = item.children(self.unfinished_note("card", row.id, cx));
        }
        if open {
            let mut body = v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .px(t.space.medium)
                .pb(t.space.medium)
                .child(caption(format!("Folder · {}", visible(row.folder)), cx));
            match row.source {
                Source::External(agent) => {
                    body = body.child(self.external_details(agent, snapshot, cx));
                }
                Source::Here(agent) => {
                    let id = agent.id.clone();
                    if let (Some(brief), Some(ask)) = (&agent.brief, agent.asks.first()) {
                        body = body
                            .child(div().w_full().whitespace_normal().child(brief.clone()))
                            .child(self.ask_actions("overview", agent, ask, cx));
                    }
                    body = body.child(
                        h_flex().flex_wrap().gap(t.space.small).child(
                            design::button(
                                format!("code-overview-open-{id}"),
                                if agent.archived {
                                    "Restore session"
                                } else {
                                    "Open conversation"
                                },
                                cx,
                            )
                            .on_click(cx.listener(move |view, _, _, cx| view.open_agent(&id, cx))),
                        ),
                    );
                }
            }
            item = item.child(body);
        }
        if let Source::External(agent) = row.source
            && (agent.title.is_some() || agent.summary.is_some() || open)
        {
            return div()
                .id(gpui_kit::SharedString::from(format!(
                    "code-private-session-{}",
                    agent.id
                )))
                .test_support()
                .role(Role::Group)
                .aria_label("Session details")
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .child(item)
                .into_any_element();
        }
        item.into_any_element()
    }
}
