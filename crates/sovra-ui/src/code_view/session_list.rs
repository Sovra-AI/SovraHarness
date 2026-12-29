//! A single native session list. Opening a row shows its own conversation.
//! Provider sessions can include a team. Agents started here keep their full workspace.
//! The side-by-side panes keep their own drafts, scroll position and focus.
mod detail;
pub(super) mod family;
mod managed;
mod providers;
use super::*;
use agents::{caption, state_icon};
use gpui_kit::prelude::FluentBuilder as _;
use sovra_core::{
    Timestamp,
    code::{board::AgentState, terminal_agents::Agent, visible::visible},
};

const PAGE: usize = 40;

/// Count sessions once per snapshot. The toolbar, project list and overview
/// all read the same totals even when several helpers are waiting.
#[derive(Clone, Copy, Default)]
pub(super) struct Totals {
    pub(super) live: usize,
    pub(super) saved: usize,
    pub(super) waiting: usize,
    pub(super) unlinked: usize,
    subagents: usize,
}

impl Totals {
    pub(super) fn include(&mut self, group: &family::Family<'_>) {
        self.subagents += group.members.len() - usize::from(!group.unlinked);
        if group.unlinked {
            self.unlinked += group.members.len();
            self.waiting += group.members.iter().filter(|a| a.needs_input()).count();
        } else {
            self.waiting += usize::from(group.members.iter().any(|a| a.needs_input()));
            if group.saved() {
                self.saved += 1;
            } else {
                self.live += 1;
            }
        }
    }
}

/// Overall counts stay independent of the search and provider shown below.
pub(super) fn project_totals(snapshot: &Snapshot) -> String {
    let external = snapshot.external;
    let sessions = snapshot.rows.len() + external.live + external.saved;
    let subagents = external.subagents + snapshot.rows.iter().map(|r| r.subagents).sum::<usize>();
    let saved = external.saved + snapshot.rows.iter().filter(|r| r.archived).count();
    if sessions == 0 {
        if subagents > 0 {
            return "Subagents without a main session".into();
        }
        return "Start a session to work on this project.".into();
    }
    providers::summary(sessions, subagents, saved)
}

fn timestamp(seconds: u64) -> Option<Timestamp> {
    i64::try_from(seconds)
        .ok()
        .filter(|s| *s > 0)
        .map(|s| Timestamp(s.saturating_mul(1000)))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Attention,
    Live,
    Saved,
}

pub(super) struct View {
    pub(super) index: std::rc::Rc<family::Index>,
    pub(super) search: Entity<InputState>,
    pub(super) panes: bool,
    /// What the projects were searched for, to go on with once the project in front
    /// is the one chosen there.
    pub(super) looking_for: Option<String>,
    filter: Filter,
    project: Option<String>,
    scope: providers::Scope,
    limit: usize,
    detail: detail::View,
    detail_width: design::WidthClass,
    scroll: gpui_kit::ScrollHandle,
}

impl View {
    pub(super) fn new(window: &mut Window, cx: &mut Context<CodeView>) -> Self {
        Self {
            index: std::rc::Rc::default(),
            search: cx.new(|cx| {
                InputState::new(window, cx).placeholder("Find a task, helper or branch…")
            }),
            panes: false,
            looking_for: None,
            filter: Filter::All,
            project: None,
            scope: providers::Scope::Providers,
            limit: PAGE,
            detail: detail::View::default(),
            detail_width: design::WidthClass::Compact,
            scroll: gpui_kit::ScrollHandle::new(),
        }
    }

    pub(super) fn reset(&mut self) {
        self.limit = PAGE;
        self.scroll.scroll_to_item(0);
    }

    pub(super) fn clear(&mut self, window: &mut Window, cx: &mut Context<CodeView>) {
        self.scope = providers::Scope::Providers;
        self.clear_filters(window, cx);
    }

    fn clear_filters(&mut self, window: &mut Window, cx: &mut Context<CodeView>) {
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
    provider: &'static str,
    project: &'a str,
    folder: &'a str,
    workspace: String,
    state: AgentState,
    status: String,
    description: String,
    updated: Option<Timestamp>,
    saved: bool,
    count: usize,
    unlinked: bool,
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
            provider: row.provider,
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
            count: 1 + row.subagents,
            unlinked: false,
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
        let provider = family::external_provider(agent);
        let title = agent
            .name
            .as_deref()
            .or(agent.title.as_deref())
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
        let updated = agent.updated_at.and_then(timestamp);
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
            count: 1,
            unlinked: false,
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
                    match self.source {
                        Source::Here(row) => row.helper.as_str(),
                        Source::External(_) => "",
                    },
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
        let mut parts = Vec::new();
        if let Source::Here(row) = self.source
            && let Some(number) = row.number
        {
            parts.push(format!("Session {number}"));
        }
        parts.push(self.provider.to_owned());
        if let Source::Here(row) = self.source
            && let Some(model) = &row.model
        {
            parts.push(model.clone());
        }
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
        if self.unlinked {
            parts.push(format!(
                "{} · Main session unavailable",
                providers::count(self.count, "subagent")
            ));
        } else if self.count > 1 {
            parts.push(providers::count(self.count - 1, "subagent"));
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
        let project = snapshot
            .projects
            .iter()
            .find(|p| p.current)
            .map(|p| p.folder.as_str());
        if self.overview.project.as_deref() != project {
            self.overview.project = project.map(str::to_owned);
            self.overview.clear(window, cx);
        }
        if let Some(query) = self.overview.looking_for.take() {
            self.overview
                .search
                .update(cx, |input, cx| input.set_value(query, window, cx));
        }
        let groups: Vec<_> = snapshot.families.groups().collect();
        if let Some(id) = self.terminals.open.as_deref()
            && let Some((group, agent)) = groups.iter().find_map(|group| {
                group
                    .members
                    .iter()
                    .copied()
                    .find(|a| a.id == id)
                    .map(|agent| (group, agent))
            })
        {
            return self.session_detail(group, agent, snapshot, window, cx);
        }
        let query = self.overview.search.read(cx).value().trim().to_lowercase();
        let counts = providers::counts(&snapshot.rows, &groups);
        let scope = self.overview.scope;
        let directory = scope == providers::Scope::Providers
            && counts.len() > 1
            && self.overview.filter == Filter::All
            && query.is_empty();
        let filter = if directory {
            Filter::Attention
        } else {
            self.overview.filter
        };
        let mut rows = snapshot
            .rows
            .iter()
            .filter(|row| scope.includes(row.provider))
            .map(Session::managed)
            .filter(|row| row.shown(filter, &query))
            .chain(
                groups
                    .iter()
                    .filter(|group| scope.includes(family::external_provider(group.root)))
                    .filter_map(|group| group.listed(filter, &query)),
            )
            .collect::<Vec<_>>();
        let goals = self.goals_of(snapshot, cx);
        let goal_of = |row: &Session<'_>| goals.get(row.id).map(|(place, _)| *place);
        // Keep quiet sessions stable even when live activity is arriving.
        rows.sort_by_key(|row| {
            (
                row.state != AgentState::NeedsYou,
                row.saved,
                goal_of(row).unwrap_or(usize::MAX),
                row.state != AgentState::Working,
                std::cmp::Reverse(row.updated),
            )
        });
        let mut page = v_flex()
            .id("code-agents")
            .test_support()
            .role(Role::Group)
            .aria_label("All sessions")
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
        if let Some(settings) = self.terminal_settings(&snapshot.terminal, cx) {
            page = page.child(settings);
        }
        if let Some(panel) = self.tell_several_panel(window, cx) {
            page = page.child(panel);
        }
        page = page.child(
            div()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .child(self.session_filters(snapshot, cx)),
        );
        if directory {
            // Whoever waits for the person comes before the choice of an app: nobody
            // should have to guess which one asks.
            for row in rows.iter().take(self.overview.limit) {
                page = page.child(self.session_item(row, snapshot, cx));
            }
            return page
                .child(Self::provider_directory(&counts, cx))
                .into_any_element();
        }
        page = page.child(self.provider_heading(&counts, &rows, cx));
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
                                view.overview.clear_filters(window, cx);
                                cx.notify();
                            }),
                        ),
                    ),
            );
        }
        // Sessions that share a goal stand under it. Who waits for the person is
        // still first of all, above every goal.
        let mut under = None;
        for row in rows.iter().take(self.overview.limit) {
            let goal = goal_of(row).filter(|_| row.state != AgentState::NeedsYou && !row.saved);
            if goal != under {
                let head = match goal {
                    Some(_) => goals.get(row.id).map(|(_, head)| head.clone()),
                    None => Some(several::GoalHead::others()),
                };
                page = page.children(head.map(|head| several::goal_heading("list", &head, cx)));
                under = goal;
            }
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

    /// The goal of each session that has one, with the goal's place in the list.
    fn goals_of(
        &self,
        snapshot: &Snapshot,
        cx: &App,
    ) -> HashMap<String, (usize, several::GoalHead)> {
        if matches!(snapshot.here, Some(agents::Here::All)) {
            return HashMap::new();
        }
        let here: Vec<&SessionRow> = snapshot.rows.iter().filter(|row| !row.archived).collect();
        self.goal_sections(&here, cx)
            .into_iter()
            .enumerate()
            .filter_map(|(place, (head, rows))| {
                head.filter(several::GoalHead::has_goal)
                    .map(|head| (place, head, rows))
            })
            .flat_map(|(place, head, rows)| {
                rows.into_iter()
                    .map(move |row| (row.id.clone(), (place, head.clone())))
            })
            .collect()
    }

    fn session_item(
        &self,
        row: &Session<'_>,
        snapshot: &Snapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let (key, id, external) = match row.source {
            Source::External(agent) => (
                format!("code-terminal-row-{}", row.id),
                agent.id.clone(),
                true,
            ),
            Source::Here(agent) => (
                format!("code-overview-row-{}", row.id),
                agent.id.clone(),
                false,
            ),
        };
        let context = row.context(snapshot);
        let label = format!("Open {}. {}. {context}", row.title, row.status);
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
            .rounded(t.radius.card);
        let open = design::button(key, "", cx)
            .ghost()
            .flex_1()
            .min_w_0()
            .h_auto()
            .p(t.space.medium)
            .accessibility_label(label)
            .tooltip(row.title.clone())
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
                                            .truncate()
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
                                            .truncate()
                                            .child(row.description.clone()),
                                    )
                                },
                            )
                            .child(caption(context, cx).truncate()),
                    )
                    .child(Icon::new(IconName::ChevronRight).small()),
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                if external {
                    if !crate::remote_control_view::is_remote_input(cx) {
                        view.open_terminal_agent(&id, cx);
                    }
                } else {
                    view.open_agent(&id, cx);
                }
            }));
        let (who, rename, put_away) = match row.source {
            Source::Here(agent) => {
                let who = names::Named::Here(agent.id.clone());
                let rename = self.name_button(
                    format!("code-session-rename-{}", row.id),
                    who.clone(),
                    names::Spot::List,
                    &row.title,
                    cx,
                );
                (who, Some(rename), self.put_away_button(agent, cx))
            }
            Source::External(agent) => (
                names::Named::Elsewhere(agent.id.clone()),
                (!row.unlinked)
                    .then(|| {
                        self.name_elsewhere(
                            format!("code-session-rename-{}", row.id),
                            agent,
                            names::Spot::List,
                            &row.title,
                            cx,
                        )
                    })
                    .flatten(),
                None,
            ),
        };
        item = item.child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap(t.space.hair)
                .child(open)
                .children(rename)
                .children(put_away),
        );
        let below = |body: AnyElement| {
            div()
                .w_full()
                .min_w_0()
                .px(t.space.medium)
                .pb(t.space.small)
                .child(body)
        };
        item = item.children(self.name_box(&who, names::Spot::List, cx).map(below));
        if let Source::Here(agent) = row.source {
            if agent.interruption.is_some() && !agent.archived {
                item = item.children(self.unfinished_note("card", row.id, cx));
            }
            item = item.children(agent.asks.first().map(|ask| self.list_ask(agent, ask, cx)));
            if let Some(removing @ agents::Removing::Agent { id, .. }) = &self.removing
                && id == row.id
            {
                item = item.child(below(self.confirm_removal(removing, cx)));
            }
        }
        if let Source::External(agent) = row.source
            && (agent.title.is_some() || agent.summary.is_some() || row.count > 1)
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
