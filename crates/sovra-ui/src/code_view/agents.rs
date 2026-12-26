//! Every coding agent in one place: the list at the left, grouped by what the person
//! has to do. The **Agents** page beside it (a live pane for each agent) is in
//! `panes.rs`. A step can be allowed or a question answered in either, without
//! opening the agent first; the list does so only for what it can show whole.
//!
//! What an agent is doing comes from `sovra_core::code::board`; the bell and paired
//! phones read the same cards, so they always agree.

use super::*;
use sovra_core::code::board::{AgentAsk, AgentCard, AgentState};
use sovra_core::code::bring_in::{self, Blocked};
use sovra_core::code::projects::{self, ProjectEntry};
use sovra_core::code::{CodeAnswer, inbox::QueuedMessage, plain};
use sovra_core::models::ModelsState;

/// Shared files named on a card before "and N more".
const MAX_SHARED: usize = 3;
/// Answers offered as buttons on a card; a longer list is answered in the agent.
const MAX_ANSWERS: usize = 4;

/// What a row of the list at the left shows.
#[derive(Clone)]
pub(super) enum RailItem {
    Header,
    /// "Projects", or what to do while there are none.
    ProjectsHead,
    /// **All projects**: every agent, each under its project.
    AllProjects,
    Project(Box<ProjectEntry>, usize),
    /// The question before an agent or a project leaves the list.
    Confirm(Removing),
    /// **Show all projects** with how many more there are, or **Show fewer**.
    MoreProjects(usize),
    /// "Agents in garden", the Recent and Archived choice, and what to do when the
    /// project has no agents.
    AgentsHead,
    Group(AgentState, usize),
    /// The goal several agents share, over them.
    Goal(several::GoalHead),
    Row(Box<SessionRow>),
    Terminal(terminal_agents::Row),
}

/// What the person pressed × on, while the list asks what that does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Removing {
    /// An agent, which goes to Archived with its work kept.
    Agent { id: String, title: String },
    /// A project without agents, which leaves the list; its folder is untouched.
    Project { folder: String, name: String },
}

impl Removing {
    /// The question, in plain words: what happens and what is kept.
    pub(super) fn question(&self) -> String {
        match self {
            Self::Agent { title, .. } => format!(
                "Put “{title}” away? It stops and moves to Archived. Its work and conversation are kept, and Restore brings it back."
            ),
            Self::Project { name, .. } => format!(
                "Take {name} off this list? Its folder and files are not touched. New project brings it back."
            ),
        }
    }

    fn act(&self) -> &'static str {
        match self {
            Self::Agent { .. } => "Move to Archived",
            Self::Project { .. } => "Take off the list",
        }
    }
}

/// Whether an agent works in its own copy, and if that holds work to bring in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OwnCopy {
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
    /// A project can be one subfolder of an agent's worktree.
    pub(super) worktree_root: Option<String>,
    pub(super) archived: bool,
    /// A turn is running.
    pub(super) running: bool,
    pub(super) state: AgentState,
    pub(super) interruption: Option<String>,
    /// Its own number, which it keeps while it is on the list.
    pub(super) number: Option<u32>,
    /// Who does the work and on which model, when that is known: `Sovra · Claude
    /// Haiku 5.5`, `Codex · GPT 5 Codex`, `Claude`.
    pub(super) helper: String,
    /// The same, said aloud: `Sovra, using Claude Haiku 5.5`.
    pub(super) helper_spoken: String,
    /// The model alone, when known: `Claude Haiku 5.5`.
    pub(super) model: Option<String>,
    /// Who alone: `Sovra`, `Claude`.
    pub(super) who: String,
    /// Which coding tool or connection is actually backing this session.
    pub(super) provider: &'static str,
    pub(super) subagents: usize,
    pub(super) since: sovra_core::Timestamp,
    /// When the agent itself last did something; nothing is said when nobody knows.
    pub(super) last_active: Option<sovra_core::Timestamp>,
    pub(super) doing: String,
    pub(super) asks: Vec<AgentAsk>,
    /// The first of `asks` in full, when the list can show all of it. `None` for a long
    /// one and for a file change: those are read in the agent's pane before an answer.
    pub(super) brief: Option<String>,
    /// `my-app · feat/login · Claude`.
    pub(super) place: String,
    pub(super) workspace: String,
    pub(super) copy: OwnCopy,
    /// The project its own copy belongs to.
    pub(super) project: String,
    /// Why its work was not brought in last time, when the person can settle it.
    pub(super) blocked: Option<Blocked>,
    /// The project has saved work its own copy was made before.
    pub(super) behind: bool,
    pub(super) plan: Option<(usize, usize)>,
    pub(super) files: usize,
    /// How much it asks, as its conversation and More show it; `None` when its
    /// project is not known here.
    pub(super) mode: Option<PermissionMode>,
}

impl SessionRow {
    fn new(
        card: &AgentCard,
        session: Option<&CodeSessionSummary>,
        transcript: Option<&CodeTranscript>,
        model: Option<&str>,
        provider: &'static str,
        subagents: usize,
    ) -> Self {
        let brief = card.asks.first().and_then(AgentAsk::brief);
        let helper = sovra_core::code::helper_on(card.helper(), model);
        Self {
            id: card.id.clone(),
            title: card.title.clone(),
            folder: card.folder.clone(),
            worktree_root: session.and_then(|session| session.worktree_root.clone()),
            archived: card.archived,
            running: transcript.is_some_and(|transcript| transcript.running),
            subagents,
            state: card.state,
            interruption: card
                .unfinished
                .as_ref()
                .filter(|step| !step.dismissed())
                .map(sovra_core::code::unfinished::Interrupted::line),
            number: card.number,
            helper_spoken: sovra_core::code::helper_on_spoken(card.helper(), model),
            model: model.map(str::to_owned),
            who: card.helper().to_owned(),
            provider,
            since: card.since,
            last_active: card.last_active,
            doing: card.doing.clone(),
            asks: card.asks.clone(),
            brief,
            place: card.place_with(&helper),
            workspace: card.workspace_label(),
            helper,
            copy: match (card.own_copy, card.to_bring_in) {
                (false, _) => OwnCopy::No,
                (true, false) => OwnCopy::BroughtIn,
                (true, true) => OwnCopy::ToBringIn,
            },
            project: card.project.clone(),
            blocked: card.blocked.clone(),
            behind: card.behind,
            plan: card.plan,
            files: card.files.len(),
            mode: session.map(|session| session.mode),
        }
    }

    /// The helper and its activity. The location stays on a separate line
    /// even when the agent is working.
    fn line(&self) -> String {
        match self.state {
            AgentState::Quiet => self.helper.clone(),
            // What it asks is written out under the row.
            AgentState::NeedsYou if self.brief.is_some() => {
                format!("{} · {}", self.helper, self.state.label())
            }
            AgentState::NeedsYou
            | AgentState::Stuck
            | AgentState::Finished
            | AgentState::Working => format!("{} · {}", self.helper, self.doing),
        }
    }

    pub(super) fn workspace_line(&self, at: &str, cx: &App) -> AnyElement {
        div()
            .id(gpui_kit::SharedString::from(format!(
                "code-location-{at}-{}",
                self.id
            )))
            .test_support()
            .role(Role::Note)
            .aria_label(self.workspace.clone())
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .whitespace_normal()
            .sovra_text(TextRole::Caption, cx)
            .text_color(design::tokens(cx).text_secondary)
            .child(self.workspace.clone())
            .into_any_element()
    }

    /// What changes this row's height or place in the list.
    fn key(&self, expanded: &BTreeSet<String>) -> String {
        let more = self
            .asks
            .first()
            .is_some_and(|ask| expanded.contains(&format!("more:{}", ask.call_id())));
        let asks: Vec<&str> = self.asks.iter().map(AgentAsk::call_id).collect();
        format!(
            "{}|{:?}|{}|{}|{more}|{}",
            self.id,
            self.state,
            asks.join(","),
            self.brief.as_deref().unwrap_or_default(),
            self.workspace
        )
    }
}

/// Every session of the project in front: the ones on the board in its order, then
/// the archived ones. Other projects' agents are not drawn at all.
pub(super) fn rows(
    state: &CodeState,
    project: Option<&str>,
    models: &ModelsState,
) -> Vec<SessionRow> {
    let board = &state.board;
    let shown = board.cards();
    let archived = state
        .sessions
        .iter()
        .filter_map(|session| board.get(&session.id))
        .filter(|card| card.archived);
    shown
        .into_iter()
        .chain(archived)
        .filter(|card| project.is_none_or(|p| projects::same(&card.project, p)))
        .map(|card| {
            let session = state.sessions.iter().find(|session| session.id == card.id);
            let model = model_words(card, state.engine_options.get(&card.id), models);
            SessionRow::new(
                card,
                session,
                state.transcripts.get(&card.id),
                model.as_deref(),
                session_list::family::managed_provider(card, models),
                state
                    .subagent_counts
                    .get(&card.id)
                    .copied()
                    .unwrap_or_default(),
            )
        })
        .collect()
}

/// The model an agent runs on now, in plain words: what Sovra's own helper's
/// request runs on, or the model another helper says it uses. `None` when that is
/// not known, rather than a guess.
fn model_words(
    card: &AgentCard,
    options: Option<&Vec<EngineOption>>,
    models: &ModelsState,
) -> Option<String> {
    if card.engine.is_some() {
        return options
            .and_then(|options| sovra_core::code::engine_model(options))
            .map(str::to_owned);
    }
    card.runs_on()
        .and_then(|on| sovra_core::code::ran_on_words(&on, models))
}

/// `2 need you · 1 working`, or `None` when nothing is going on.
pub(super) fn summary(snapshot: &Snapshot) -> Option<String> {
    summary_of(
        snapshot
            .rows
            .iter()
            .filter(|row| !row.archived)
            .map(|row| row.state),
        snapshot.external,
    )
}

/// The All projects row includes saved provider conversations, excluding Archived.
pub(super) fn summary_everywhere(
    board: &sovra_core::code::board::AgentBoard,
    external: session_list::Totals,
) -> String {
    let cards = board.cards();
    let summary = summary_of(cards.iter().map(|card| card.state), external);
    project_line(summary, cards.len() + external.live, external.saved)
}

fn summary_of(
    states: impl Iterator<Item = AgentState>,
    external: session_list::Totals,
) -> Option<String> {
    let session_list::Totals { live, waiting, .. } = external;
    let states: Vec<AgentState> = states
        .chain(std::iter::repeat_n(AgentState::NeedsYou, waiting))
        .collect();
    let count = |state| states.iter().filter(|shown| **shown == state).count();
    let mut parts: Vec<String> = [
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
    if live > 0 {
        parts.push(format!("{live} live"));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// What waits in the box's queue, as a person reads it: a message from another agent
/// is shown as that, not as the instructions wrapped around it.
pub(super) fn inbox_words(message: &QueuedMessage) -> String {
    sovra_core::code::agent_talk::shown(&message.text).unwrap_or_else(|| message.text.clone())
}

/// The mark for a state. Colour is never the only sign: the shape differs too.
pub(super) fn state_icon(state: AgentState, cx: &App) -> AnyElement {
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
        // Opened from its pane: Esc brings the person back to that pane.
        self.panes.back = (self.page == Page::Agents).then(|| session_id.to_owned());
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
        self.close_terminal_agent(cx);
        self.overview.panes = false;
        self.panes.arriving = Some(self.page == Page::Session);
        self.enter_agents(cx);
    }

    /// Puts the Agents page in front, leaving the pane it attends to as it is.
    pub(super) fn enter_agents(&mut self, cx: &mut Context<Self>) {
        self.removing = None;
        if let Some(carried) = &mut self.carried {
            carried.send = false;
        }
        self.panes.back = None;
        self.page = Page::Agents;
        self.confirm_bring = None;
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
                // On the Agents page the keyboard goes to the pane being attended
                // to, so Enter, next and previous act on it at once.
                match view.attended_pane().filter(|_| view.page == Page::Agents) {
                    Some(pane) => pane.focus(window, cx),
                    None => view.focus.focus(window, cx),
                }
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
        let terminals = snapshot
            .families
            .roots()
            .filter(|agent| !self.archived && terminal_agents::matches(agent, &query))
            .map(terminal_agents::Row::new)
            .collect::<Vec<_>>();
        let empty = rows.is_empty() && terminals.is_empty();
        let any_archived = snapshot.rows.iter().any(|row| row.archived);
        let has_saved = snapshot.terminal.agents.iter().any(|a| a.saved);
        // Headings appear once something is going on; a plain list needs none.
        let grouped = !self.archived && rows.iter().any(|row| row.state != AgentState::Quiet);
        let mut items = vec![RailItem::Header, RailItem::ProjectsHead];
        let (projects, more) = projects::shown(
            &snapshot.projects,
            &query,
            self.all_projects == ProjectList::All,
        );
        if snapshot.projects.len() > 1 || matches!(snapshot.here, Some(Here::All)) {
            items.push(RailItem::AllProjects);
        }
        for project in projects {
            let saved = snapshot.families.for_folder(&project.folder).saved;
            items.push(RailItem::Project(Box::new(project.clone()), saved));
            if let Some(removing @ Removing::Project { folder, .. }) = &self.removing
                && *folder == project.folder
            {
                items.push(RailItem::Confirm(removing.clone()));
            }
        }
        if more > 0
            || (self.all_projects == ProjectList::All
                && snapshot.projects.len() > projects::MAX_SHOWN)
        {
            items.push(RailItem::MoreProjects(more));
        }
        if !snapshot.projects.is_empty() {
            items.push(RailItem::AgentsHead);
        }
        items.extend(terminals.into_iter().map(RailItem::Terminal));
        let mut group = None;
        let counts = AgentState::ALL
            .map(|state| (state, rows.iter().filter(|row| row.state == state).count()));
        // Agents that share a goal stand under it. Who needs the person is still
        // first of all, above every goal, and the agents without a goal keep their
        // headings and counts: one agent with a goal must not hide who is waiting.
        // Without goals the list is as it always was.
        let by_goal: Vec<(Option<several::GoalHead>, Vec<SessionRow>)> = if self.archived {
            Vec::new()
        } else {
            let sections = self.goal_sections(&rows.iter().collect::<Vec<_>>(), cx);
            if matches!(snapshot.here, Some(Here::All))
                || sections.iter().any(|(head, _)| head.is_some())
            {
                sections
                    .into_iter()
                    .map(|(head, rows)| (head, rows.into_iter().cloned().collect()))
                    .collect()
            } else {
                Vec::new()
            }
        };
        let heading = |state: AgentState| {
            let count = counts
                .iter()
                .find(|(counted, _)| *counted == state)
                .map_or(0, |(_, count)| *count);
            RailItem::Group(state, count)
        };
        if matches!(snapshot.here, Some(Here::All)) && !self.archived {
            // Every project's agents, each under its project's name, in the order
            // the list always has: who needs the person first.
            for (head, rows) in by_goal {
                items.extend(head.map(RailItem::Goal));
                let mut ordered = rows;
                ordered.sort_by_key(|row| {
                    AgentState::ALL.iter().position(|state| *state == row.state)
                });
                items.extend(ordered.into_iter().map(|row| RailItem::Row(Box::new(row))));
            }
        } else if by_goal.is_empty() {
            for row in rows {
                if grouped && group != Some(row.state) {
                    group = Some(row.state);
                    items.push(heading(row.state));
                }
                items.push(RailItem::Row(Box::new(row)));
            }
        } else {
            let waiting: Vec<&SessionRow> = rows
                .iter()
                .filter(|row| row.state == AgentState::NeedsYou)
                .collect();
            if !waiting.is_empty() {
                items.push(heading(AgentState::NeedsYou));
                items.extend(
                    waiting
                        .into_iter()
                        .map(|row| RailItem::Row(Box::new(row.clone()))),
                );
            }
            for (head, rows) in by_goal {
                let with_goal = head.as_ref().is_some_and(several::GoalHead::has_goal);
                let rest: Vec<SessionRow> = rows
                    .into_iter()
                    .filter(|row| row.state != AgentState::NeedsYou)
                    .collect();
                if rest.is_empty() {
                    continue;
                }
                items.extend(head.map(RailItem::Goal));
                if with_goal {
                    items.extend(rest.into_iter().map(|row| RailItem::Row(Box::new(row))));
                    continue;
                }
                // The agents without a goal, under the headings they always had.
                let mut ordered = rest;
                ordered.sort_by_key(|row| {
                    AgentState::ALL.iter().position(|state| *state == row.state)
                });
                // Counted among these agents only: the ones on a goal stand
                // under their goal.
                let among = AgentState::ALL
                    .map(|state| ordered.iter().filter(|row| row.state == state).count());
                for row in ordered {
                    if grouped && group != Some(row.state) {
                        group = Some(row.state);
                        let count = AgentState::ALL
                            .iter()
                            .position(|state| *state == row.state)
                            .map_or(0, |index| among[index]);
                        items.push(RailItem::Group(row.state, count));
                    }
                    items.push(RailItem::Row(Box::new(row)));
                }
            }
        }
        if let Some(removing @ Removing::Agent { id, .. }) = &self.removing
            && let Some(at) = items
                .iter()
                .position(|item| matches!(item, RailItem::Row(row) if row.id == *id))
        {
            items.insert(at + 1, RailItem::Confirm(removing.clone()));
        }
        let all_line = snapshot.summary_all.clone();
        let keys: Vec<_> = items
            .iter()
            .map(|item| match item {
                RailItem::Header => format!("header{}{:?}", self.files_dock(), self.width_class),
                RailItem::ProjectsHead => format!("projects{}", snapshot.projects.is_empty()),
                RailItem::AllProjects => {
                    format!("all{}{all_line}", matches!(snapshot.here, Some(Here::All)))
                }
                RailItem::Confirm(removing) => format!("confirm{removing:?}"),
                RailItem::Project(project, saved) => format!("{project:?}{saved}"),
                RailItem::MoreProjects(more) => format!("more{more}"),
                RailItem::AgentsHead => format!(
                    "agents{any_archived}{has_saved}{}{empty}{:?}{}",
                    self.archived,
                    snapshot.projects.iter().find(|project| project.current),
                    matches!(snapshot.here, Some(Here::All))
                ),
                RailItem::Group(state, count) => format!("{state:?}{count}"),
                RailItem::Goal(head) => head.key(),
                RailItem::Terminal(row) => row.key(),
                RailItem::Row(row) => row.key(&self.expanded),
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
        let here = snapshot.here.clone();
        let no_projects = snapshot.projects.is_empty();
        let all_projects = matches!(snapshot.here, Some(Here::All));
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
                        Some(RailItem::Header) => view.session_header(cx),
                        Some(RailItem::ProjectsHead) => Self::projects_heading(no_projects, cx),
                        Some(RailItem::AllProjects) => {
                            Self::all_projects_row(all_projects, &all_line, cx)
                        }
                        Some(RailItem::Project(project, saved)) => {
                            view.project_row(project, *saved, all_projects, cx)
                        }
                        Some(RailItem::Confirm(removing)) => view.confirm_removal(removing, cx),
                        Some(RailItem::MoreProjects(more)) => Self::more_projects(*more, cx),
                        Some(RailItem::AgentsHead) => {
                            view.agents_heading(here.as_ref(), empty, any_archived, has_saved, cx)
                        }
                        Some(RailItem::Group(state, count)) => group_heading(*state, *count, cx),
                        Some(RailItem::Goal(head)) => several::goal_heading("list", head, cx),
                        Some(RailItem::Terminal(row)) => row.link("rail", cx),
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

    fn session_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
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
                        design::button("code-new", "New project", cx)
                            .ghost()
                            .flex_1()
                            .justify_start()
                            .icon(IconName::FolderPlus)
                            // The name paired phones look for; the words say what it does.
                            .accessibility_label("Start something new")
                            .tooltip("Open a folder you already have, make a new one, or connect a board")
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
                    .children((self.width_class == design::WidthClass::Compact).then(|| {
                        design::button("code-all-agents", "Sessions", cx)
                            .ghost()
                            .icon(IconName::LayoutGrid)
                            .tooltip("See all sessions and what needs you")
                            .on_click(cx.listener(|view, _, _, cx| view.show_agents(cx)))
                    }))
                    // Beside the page, the top bar's Projects hides the list. Here only
                    // where the list covers the page and that button with it.
                    .children((!self.files_dock()).then(|| {
                        design::button("code-close-sessions", "Close", cx)
                            .ghost()
                            .icon(IconName::Close)
                            .accessibility_label("Close")
                            .tooltip("Hide the projects list")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.rail_open = Some(false);
                                cx.notify();
                            }))
                    })),
            )
            .child(
                h_flex().w_full().min_w_0().gap(t.space.compact).child(
                    div().flex_1().min_w_0().child(
                        Input::new(&self.search)
                            .id("code-session-search")
                            .aria_label("Find a session or project")
                            .w_full(),
                    ),
                ),
            )
            .into_any_element()
    }

    /// "Projects" over the list of projects, or the first step while there are none.
    fn projects_heading(none: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let heading = section_heading("code-projects-heading", "Projects", cx);
        if !none {
            return heading;
        }
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .pb(t.space.small)
            .child(heading)
            .child(
                caption(
                    "No projects yet. A project is a folder your sessions work in.",
                    cx,
                )
                .id("code-projects-empty")
                .test_support()
                .role(Role::Note)
                .aria_label("No projects yet. A project is a folder your sessions work in.")
                .px(t.space.small),
            )
            .child(
                h_flex().w_full().min_w_0().px(t.space.small).child(
                    design::primary_button("code-projects-open", "Open a project", cx)
                        .small()
                        .icon(IconName::FolderPlus)
                        .accessibility_label("Open a project folder")
                        .tooltip("Choose a folder, or start something new")
                        .on_click(cx.listener(|view, _, _, cx| view.start_empty(cx))),
                ),
            )
            .into_any_element()
    }

    /// One project. Pressing it shows its agents and hides the others'; what waits
    /// there is said beside its name, with its own mark, never in colour alone.
    fn project_row(
        &self,
        project: &ProjectEntry,
        saved: usize,
        all_projects: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let folder = project.folder.clone();
        let waiting = project.waiting();
        // Only a question or a problem rings the bell; finished work gets a calm tick.
        let calls_you = project.calls_you();
        let (line, label) = if saved == 0 && project.agents == 0 && project.archived > 0 {
            (format!("{} archived", project.archived), project.label())
        } else if saved == 0 {
            (project.line(), project.label())
        } else {
            let summary = project
                .marker()
                .or_else(|| (project.working > 0).then(|| format!("{} working", project.working)));
            let line = project_line(summary, project.agents, saved);
            // The accessible label already includes any urgent marker.
            let label = if waiting {
                format!("{}, {saved} saved", project.label())
            } else {
                format!("{}, {line}", project.label())
            };
            (line, label)
        };
        let open = design::button(format!("code-project-{}", project.folder), "", cx)
            .ghost()
            .selected(project.current)
            .toggled(project.current)
            .flex_1()
            .min_w_0()
            .h_auto()
            .min_h(t.layout.control_height)
            .px(t.space.small)
            .py(t.space.compact)
            .accessibility_label(label)
            .tooltip(project.folder.clone())
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.small)
                    .child(
                        div().pt(t.space.hair).child(
                            Icon::new(if project.current {
                                IconName::FolderOpen
                            } else {
                                IconName::Folder
                            })
                            .small()
                            .flex_shrink_0()
                            .text_color(t.text_secondary),
                        ),
                    )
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
                                    .child(project.name.clone()),
                            )
                            // Two projects with one name: the folder tells them apart.
                            .children(project.distinct_path.as_ref().map(|path| {
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .sovra_text(TextRole::Caption, cx)
                                    .text_color(t.text_secondary)
                                    .child(path.clone())
                            }))
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(t.space.hair)
                                    .items_center()
                                    .children(waiting.then(|| {
                                        if calls_you {
                                            Icon::new(IconName::BellRing)
                                                .small()
                                                .flex_shrink_0()
                                                .text_color(cx.theme().warning)
                                        } else {
                                            Icon::new(IconName::CircleCheck)
                                                .small()
                                                .flex_shrink_0()
                                                .text_color(cx.theme().success)
                                        }
                                    }))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .sovra_text(TextRole::Caption, cx)
                                            .text_color(if calls_you {
                                                cx.theme().warning
                                            } else {
                                                t.text_secondary
                                            })
                                            .child(line),
                                    ),
                            ),
                    ),
            )
            .on_click(cx.listener(move |view, _, window, cx| {
                view.choose_project(&folder, window, cx);
            }));
        // Under All projects none is shown alone, so the one last in front may go too.
        let removable = project.agents == 0 && (all_projects || project.removable());
        let hide = removable.then(|| {
            let folder = project.folder.clone();
            let name = project.heading();
            design::button(format!("code-project-remove-{}", project.folder), "", cx)
                .ghost()
                .small()
                .flex_shrink_0()
                .icon(IconName::Close)
                .accessibility_label(format!("Remove {} from the projects list", project.name))
                .tooltip(
                    "Asks first. Takes it off this list; its folder and files are not touched.",
                )
                .disabled(self.pending.is_some())
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.ask_removal(
                        Removing::Project {
                            folder: folder.clone(),
                            name: name.clone(),
                        },
                        cx,
                    );
                }))
        });
        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .px(t.space.compact)
            .pb(t.space.hair)
            .child(open)
            .children(hide)
            .into_any_element()
    }

    /// **Show all projects (4 more)**, or **Show fewer projects** once they are all
    /// shown.
    fn more_projects(more: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let label = if more > 0 {
            format!("Show all projects ({more} more)")
        } else {
            "Show fewer projects".to_owned()
        };
        h_flex()
            .w_full()
            .min_w_0()
            .px(t.space.compact)
            .pb(t.space.compact)
            .child(
                design::button("code-projects-more", label, cx)
                    .ghost()
                    .small()
                    .icon(if more > 0 {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.all_projects = match view.all_projects {
                            ProjectList::Few => ProjectList::All,
                            ProjectList::All => ProjectList::Few,
                        };
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// Over the agents: whose they are, the Recent and Archived choice, and the
    /// first step when there are none here.
    fn agents_heading(
        &self,
        project: Option<&Here>,
        empty: bool,
        any_archived: bool,
        has_saved: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let title = match project {
            None => "Sessions".to_owned(),
            Some(Here::All) => "Sessions in all projects".to_owned(),
            Some(Here::One(name)) => format!("Sessions in {name}"),
        };
        let mut header = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .pb(t.space.compact)
            .border_t_1()
            .border_color(cx.theme().border)
            .child(section_heading("code-agents-in", title, cx));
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
                    .px(t.space.small)
                    .child(choice("code-recent", "Recent", false))
                    .child(choice("code-archived", "Archived", true)),
            );
        }
        if empty {
            let searching = !self.search.read(cx).value().is_empty();
            header = header.child(
                div()
                    .px(t.space.small)
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .child(if searching {
                        "No matching sessions."
                    } else if self.archived {
                        "Nothing is archived."
                    } else if has_saved {
                        "Open Sessions to see saved work."
                    } else if any_archived {
                        "Choose Archived to see older sessions."
                    } else if matches!(project, Some(Here::All)) {
                        "No sessions yet."
                    } else {
                        "No sessions in this project yet."
                    }),
            );
        }
        if !self.archived
            && self.search.read(cx).value().is_empty()
            && (empty || self.width_class == design::WidthClass::Compact)
        {
            header = header.child(
                h_flex().w_full().min_w_0().px(t.space.small).child(
                    design::primary_button("code-rail-start-agent", "New session", cx)
                        .small()
                        .icon(IconName::Plus)
                        .accessibility_label("Start a session in this project")
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.show_new_agent(window, cx);
                        })),
                ),
            );
        }
        header.into_any_element()
    }

    /// Puts `folder` in front: its agents show and the others' are hidden, every
    /// one of them still working. Saved, so Code opens on it next time.
    pub(super) fn choose_project(
        &mut self,
        folder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A search that found the project would hide its agents.
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.panes.focus = None;
        self.overview.clear(window, cx);
        self.close_terminal_agent(cx);
        self.archived = false;
        self.dispatch(
            CodeCommand::ChooseProject {
                folder: folder.to_owned(),
            },
            cx,
        );
        self.after_project_selection(cx);
    }

    /// **All projects**: every agent shows, each under its project's name.
    pub(super) fn show_all_projects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.panes.focus = None;
        self.overview.clear(window, cx);
        self.close_terminal_agent(cx);
        self.archived = false;
        self.dispatch(CodeCommand::ShowAllProjects, cx);
        self.after_project_selection(cx);
    }

    /// The first row of the projects: every project at once.
    fn all_projects_row(showing: bool, line: &str, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let line = line.to_owned();
        h_flex()
            .w_full()
            .min_w_0()
            .px(t.space.compact)
            .pb(t.space.hair)
            .child(
                design::button("code-all-projects", "", cx)
                    .ghost()
                    .selected(showing)
                    .toggled(showing)
                    .flex_1()
                    .min_w_0()
                    .h_auto()
                    .min_h(t.layout.control_height)
                    .px(t.space.small)
                    .py(t.space.compact)
                    .accessibility_label(if showing {
                        format!("All projects, showing, {line}")
                    } else {
                        format!("Show all projects, {line}")
                    })
                    .tooltip("Every session in every project, each under its project's name")
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_start()
                            .gap(t.space.small)
                            .child(
                                div().pt(t.space.hair).child(
                                    Icon::new(IconName::LayoutGrid)
                                        .small()
                                        .flex_shrink_0()
                                        .text_color(t.text_secondary),
                                ),
                            )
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
                                            .child("All projects"),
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
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.show_all_projects(window, cx);
                    })),
            )
            .into_any_element()
    }

    /// × on an agent or a project: the list asks first, saying what happens. A
    /// press from a paired phone acts at once: the phone shows its own question and
    /// cannot see this one.
    fn ask_removal(&mut self, removing: Removing, cx: &mut Context<Self>) {
        if crate::remote_control_view::is_remote_input(cx) {
            self.remove_now(removing, cx);
            return;
        }
        self.removing = Some(removing);
        cx.notify();
    }

    fn remove_now(&mut self, removing: Removing, cx: &mut Context<Self>) {
        self.removing = None;
        match removing {
            Removing::Agent { id, .. } => self.send(CodeCommand::Archive { session_id: id }, cx),
            Removing::Project { folder, .. } => {
                self.dispatch(CodeCommand::HideProject { folder }, cx);
            }
        }
    }

    /// The question under the row whose × was pressed.
    fn confirm_removal(&self, removing: &Removing, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let question = removing.question();
        let act = removing.clone();
        v_flex()
            .id("code-remove-question")
            .test_support()
            .role(Role::Alert)
            .aria_label(question.clone())
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .mx(t.space.compact)
            .mb(t.space.compact)
            .p(t.space.small)
            .rounded(t.radius.card)
            .border_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .child(question),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.compact)
                    .child(
                        design::button("code-remove-confirm", removing.act(), cx)
                            .small()
                            .disabled(self.pending.is_some())
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.remove_now(act.clone(), cx);
                            })),
                    )
                    .child(
                        design::button("code-remove-cancel", "Keep it", cx)
                            .small()
                            .ghost()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.removing = None;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    fn session_row(&self, row: &SessionRow, active: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let id = row.id.clone();
        let remove_id = row.id.clone();
        let remove_title = row.title.clone();
        let line = row.line();
        let number = row.number.map(|number| {
            div()
                .id(gpui_kit::SharedString::from(format!(
                    "code-session-number-{}",
                    row.id
                )))
                .test_support()
                .role(Role::Note)
                .aria_label(format!("Session {number}"))
                .flex_shrink_0()
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child(number.to_string())
        });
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
                "{} {}{}{}",
                if row.archived { "Restore" } else { "Resume" },
                row.title,
                // Only when known: paired phones read this label, and one without a
                // model reads as it always did.
                row.model
                    .as_ref()
                    .map(|model| format!(", using {model}"))
                    .unwrap_or_default(),
                if row.running { ", working" } else { "" }
            ))
            .tooltip(format!(
                "{} · {}\n{}",
                row.state.label(),
                row.workspace,
                sovra_core::code::visible::visible(&row.folder)
            ))
            .disabled(self.pending.is_some())
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.small)
                    .children(number)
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
                            )
                            .child(row.workspace_line("rail", cx)),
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
                .tooltip("Asks first. It moves to Archived; its work is kept.")
                .disabled(self.pending.is_some())
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.ask_removal(
                        Removing::Agent {
                            id: remove_id.clone(),
                            title: remove_title.clone(),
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
            .children(row.asks.first().map(|ask| self.rail_ask(row, ask, cx)))
            .into_any_element()
    }

    /// What an agent asks, under its row. The list answers only what it can show whole;
    /// anything else is read in the agent's pane first.
    fn rail_ask(&self, row: &SessionRow, ask: &AgentAsk, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        if let Some(brief) = &row.brief {
            return v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .child(
                    // Not labelled: the buttons say it, and paired phones read the
                    // list's labels.
                    div()
                        .id(gpui_kit::SharedString::from(format!(
                            "code-agent-ask-rail-{}",
                            row.id
                        )))
                        .test_support()
                        .w_full()
                        .min_w_0()
                        .px(t.space.small)
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .child(brief.clone()),
                )
                // Why Sovra asks, apart from the step's own words.
                .children(
                    ask.why()
                        .map(|why| caption(why.to_owned(), cx).px(t.space.small)),
                )
                .child(self.ask_actions("rail", row, ask, cx))
                .into_any_element();
        }
        let id = row.id.clone();
        h_flex()
            .w_full()
            .min_w_0()
            .px(t.space.small)
            .pb(t.space.compact)
            .child(
                design::primary_button(
                    format!("code-agent-read-rail-{}", row.id),
                    "See what it asks",
                    cx,
                )
                .small()
                .accessibility_label(format!("See all of what {} asks", row.title))
                .tooltip("There is more than fits here. Read it all, then answer.")
                .on_click(cx.listener(move |view, _, window, cx| {
                    // In a narrow pane the list covers the page it leads to.
                    if !view.rail_fits() {
                        view.rail_open = None;
                    }
                    view.focus_pane(&id, window, cx);
                })),
            )
            .into_any_element()
    }

    /// The buttons that answer what an agent waits for. A step shows what it would do
    /// first; anything longer than a few words is answered in the agent itself.
    pub(super) fn ask_actions(
        &self,
        place: &'static str,
        row: &SessionRow,
        ask: &AgentAsk,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (session_id, title) = (row.id.as_str(), row.title.as_str());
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
                call_id,
                summary,
                changes,
                ..
            } => {
                // The same two answers as in the agent's own conversation, then More
                // choices with the rest, each said in a line.
                for (slug, choice, answer) in [
                    ("allow", plain::ALLOW, CodeAnswer::Allow),
                    ("decline", plain::DONT_ALLOW, CodeAnswer::Decline),
                ] {
                    let (sid, cid) = (session_id.to_owned(), call_id.clone());
                    let id = format!("code-agent-{slug}-{place}-{session_id}");
                    let button = if slug == "allow" {
                        design::primary_button(id, choice.label, cx)
                    } else {
                        design::button(id, choice.label, cx)
                    };
                    actions = actions.child(
                        button
                            .small()
                            .tooltip(choice.explains)
                            .accessibility_label(format!(
                                "{}: {summary}, for {title}",
                                choice.label
                            ))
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
                let key = format!("more:{call_id}");
                let open = self.expanded.contains(&key);
                actions = actions.child(
                    design::button(
                        format!("code-agent-more-{place}-{session_id}"),
                        if open {
                            plain::FEWER_CHOICES
                        } else {
                            plain::MORE_CHOICES
                        },
                        cx,
                    )
                    .small()
                    .ghost()
                    .icon(if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .accessibility_label(format!(
                        "{} for {title}",
                        if open {
                            plain::FEWER_CHOICES
                        } else {
                            plain::MORE_CHOICES
                        }
                    ))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if !view.expanded.remove(&key) {
                            view.expanded.insert(key.clone());
                        }
                        cx.notify();
                    })),
                );
                if open {
                    let edits = !changes.is_empty() && row.mode == Some(PermissionMode::Manual);
                    let mut more = v_flex()
                        .w_full()
                        .min_w_0()
                        .gap(t.space.compact)
                        .px(t.space.small)
                        .pb(t.space.compact);
                    for (slug, choice, answer) in [
                        ("always", plain::ALWAYS_ALLOW, Some(CodeAnswer::AllowAlways)),
                        (
                            "edits",
                            plain::ALLOW_ALL_EDITS,
                            Some(CodeAnswer::AllowEdits),
                        ),
                        ("instead", plain::INSTEAD, None),
                    ] {
                        if slug == "edits" && !edits {
                            continue;
                        }
                        let (sid, cid) = (session_id.to_owned(), call_id.clone());
                        more = more.child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .flex_wrap()
                                .items_center()
                                .gap(t.space.small)
                                .child(
                                    design::button(
                                        format!("code-agent-{slug}-{place}-{session_id}"),
                                        choice.label,
                                        cx,
                                    )
                                    .small()
                                    .accessibility_label(format!(
                                        "{}: {summary}, for {title}",
                                        choice.label
                                    ))
                                    .on_click(cx.listener(
                                        move |view, _, window, cx| match &answer {
                                            Some(answer) => view.dispatch(
                                                CodeCommand::Answer {
                                                    session_id: sid.clone(),
                                                    call_id: cid.clone(),
                                                    answer: answer.clone(),
                                                },
                                                cx,
                                            ),
                                            None => view.instead_from_card(&sid, &cid, window, cx),
                                        },
                                    )),
                                )
                                .child(
                                    caption(choice.explains, cx)
                                        .flex_1()
                                        .min_w_0()
                                        .whitespace_normal(),
                                ),
                        );
                    }
                    return v_flex()
                        .w_full()
                        .min_w_0()
                        .child(actions)
                        .child(more)
                        .into_any_element();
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

    /// `/bring-in` and `/update-copy`: opens the agent, so its card shows what
    /// happened and what to do next, and does what the card's own button does.
    pub(crate) fn copy_from_skill(
        &mut self,
        session_id: &str,
        bring: bool,
        cx: &mut Context<Self>,
    ) {
        self.open_agent(session_id, cx);
        let session_id = session_id.to_owned();
        if bring {
            self.ask_to_bring(session_id, cx);
        } else {
            self.dispatch(CodeCommand::FitToProject { session_id }, cx);
        }
    }

    /// The question sits below the transcript. Reveal it even when this agent
    /// was previously left midway through a long conversation.
    fn ask_to_bring(&mut self, id: String, cx: &mut Context<Self>) {
        if self.reading.as_deref() == Some(&id) {
            self.pin = Pin::default();
        } else if let Some(place) = self.places.get_mut(&id) {
            place.pin = Pin::default();
        }
        self.confirm_bring = Some(id);
        cx.notify();
    }

    fn bring_confirmation(&self, row: &SessionRow, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let id = row.id.clone();
        let files = self
            .shell
            .upgrade()
            .and_then(|shell| {
                shell
                    .read(cx)
                    .state
                    .code
                    .board
                    .get(&id)
                    .map(|card| card.files.iter().cloned().collect::<Vec<_>>())
            })
            .unwrap_or_default();
        let question = bring_in::bring_question(&row.title, &row.project, &files);
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(
                div()
                    .id(gpui_kit::SharedString::from(format!(
                        "code-bring-question-{id}"
                    )))
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(question.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .child(question),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::button(format!("code-bring-cancel-{id}"), "Cancel", cx)
                            .ghost()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.confirm_bring = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        design::primary_button(
                            format!("code-bring-confirm-{id}"),
                            "Bring into project",
                            cx,
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if let Some(session_id) =
                                view.confirm_bring.take_if(|pending| *pending == id)
                            {
                                view.dispatch(CodeCommand::BringIn { session_id }, cx);
                                cx.notify();
                            }
                        })),
                    ),
            )
            .into_any_element()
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
        .tooltip("Review the destination before adding this copy’s work to the project")
        .on_click(cx.listener(move |view, _, _, cx| {
            if place == "card" {
                view.open_agent(&id, cx);
            }
            view.ask_to_bring(id.clone(), cx);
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
            let card = code.board.get(session_id)?;
            SessionRow::new(
                card,
                None,
                code.transcripts.get(session_id),
                // Copy actions do not name the model.
                None,
                session_list::family::managed_provider(card, shell.read(cx).models_state(cx)),
                code.subagent_counts
                    .get(session_id)
                    .copied()
                    .unwrap_or_default(),
            )
        };
        let shared = self.shared_files(session_id, cx);
        let ready = row.copy == OwnCopy::ToBringIn && !row.running;
        if self.confirm_bring.as_deref() == Some(session_id) {
            if ready {
                return Some(self.bring_confirmation(&row, cx));
            }
            let words = if row.running {
                "Wait for the session to finish, then choose Bring into project."
            } else {
                "There is no new work to bring into the project."
            };
            return Some(caption(words, cx).whitespace_normal().into_any_element());
        }
        let actions = self.copy_actions("open", &row, cx);
        if !ready && shared.is_none() && actions.is_none() {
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
                        "This session worked in its own copy. The project itself has not changed yet.",
                        cx,
                    )
                }))
                .children(ready.then(|| self.copy_problem("open", session_id, cx)).flatten())
                .children(actions)
                .children(ready.then(|| Self::bring_in_button("open", session_id, &row.title, cx)))
                .into_any_element(),
        )
    }

    /// What can be done about an agent's own copy besides bringing its work in: why
    /// its work did not go in last time with the way forward (ask it to fit its work
    /// to the project, or save the project's own changes first), or that the project
    /// has moved on since its copy was made. `None` when there is nothing to say.
    pub(super) fn copy_actions(
        &self,
        place: &'static str,
        row: &SessionRow,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if row.copy == OwnCopy::No || row.archived {
            return None;
        }
        let t = design::tokens(cx);
        let at_work =
            row.running || matches!(row.state, AgentState::Working | AgentState::NeedsYou);
        let block = v_flex()
            .id(gpui_kit::SharedString::from(format!(
                "code-copy-actions-{place}-{}",
                row.id
            )))
            .test_support()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.compact);
        let block = match &row.blocked {
            Some(blocked) => {
                let words = blocked.words(&row.title);
                let said = caption(words.clone(), cx)
                    .id(gpui_kit::SharedString::from(format!(
                        "code-not-brought-in-{place}-{}",
                        row.id
                    )))
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(words)
                    .text_color(cx.theme().warning);
                let block = block.child(said);
                match blocked {
                    Blocked::Clash { .. } => {
                        block.children((!at_work).then(|| Self::fit_button(place, row, true, cx)))
                    }
                    Blocked::Unsaved { files } => {
                        block.child(self.save_changes(place, row, files, cx))
                    }
                }
            }
            None if row.behind && !at_work => block
                .child(
                    caption(
                        "The project has new work in it since this session's copy was made.",
                        cx,
                    )
                    .id(gpui_kit::SharedString::from(format!(
                        "code-copy-behind-{place}-{}",
                        row.id
                    )))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(
                        "The project has new work in it since this session's copy was made.",
                    ),
                )
                .child(Self::fit_button(place, row, false, cx)),
            None => return None,
        };
        Some(block.into_any_element())
    }

    /// "Ask agent 2 to fit its work to the project", or "Update this copy from the
    /// project": Sovra's own request to the agent, sent at once.
    fn fit_button(
        place: &'static str,
        row: &SessionRow,
        clash: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let who = row.number.map_or_else(
            || "this session".to_owned(),
            |number| format!("session {number}"),
        );
        let (id, label, name, tip) = if clash {
            (
                format!("code-fit-{place}-{}", row.id),
                format!("Ask {who} to fit its work to the project"),
                format!("Ask {} to fit its work to the project", row.title),
                "It takes the project's latest work into its own copy and keeps both changes, then says when it is done. Bring into project is offered again after.",
            )
        } else {
            (
                format!("code-update-copy-{place}-{}", row.id),
                "Update this copy from the project".to_owned(),
                format!("Update the copy of {} from the project", row.title),
                "The session takes the work brought into the project since its copy was made, so it works with the latest version.",
            )
        };
        let session_id = row.id.clone();
        design::button(id, label, cx)
            .small()
            .icon(IconName::RefreshCw)
            .accessibility_label(name)
            .tooltip(tip)
            .on_click(cx.listener(move |view, _, _, cx| {
                view.dispatch(
                    CodeCommand::FitToProject {
                        session_id: session_id.clone(),
                    },
                    cx,
                );
            }))
            .into_any_element()
    }

    /// **Save these changes…** and, once pressed, the question that lists every
    /// file it would save. Not while an agent works in the project folder itself.
    fn save_changes(
        &self,
        place: &'static str,
        row: &SessionRow,
        files: &[String],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let busy = self.shell.upgrade().is_some_and(|shell| {
            bring_in::may_save(&shell.read(cx).state.code.board, &row.project).is_err()
        });
        if busy {
            return caption(bring_in::WORKING_IN_PROJECT, cx)
                .id(gpui_kit::SharedString::from(format!(
                    "code-save-project-busy-{place}-{}",
                    row.id
                )))
                .test_support()
                .role(Role::Note)
                .aria_label(bring_in::WORKING_IN_PROJECT)
                .into_any_element();
        }
        let id = row.id.clone();
        if self.confirm_save.as_deref() != Some(row.id.as_str()) {
            return design::button(
                format!("code-save-project-{place}-{}", row.id),
                "Save these changes…",
                cx,
            )
            .small()
            .accessibility_label(format!(
                "Save the project's unsaved changes so the work of {} can be brought in",
                row.title
            ))
            .tooltip("Shows exactly which files would be saved, and saves only after you say yes.")
            .on_click(cx.listener(move |view, _, _, cx| {
                view.confirm_save = Some(id.clone());
                cx.notify();
            }))
            .into_any_element();
        }
        let question = bring_in::save_question(&row.project, files);
        let saved: Vec<String> = files.to_vec();
        let cancel_id = row.id.clone();
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .p(t.space.small)
            .rounded(t.radius.card)
            .border_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .id(gpui_kit::SharedString::from(format!(
                        "code-save-project-question-{place}-{}",
                        row.id
                    )))
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(question.clone())
                    .w_full()
                    .min_w_0()
                    .max_h(t.chat.thinking_max_height)
                    .overflow_y_scroll()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .child(question),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.compact)
                    .child(
                        design::primary_button(
                            format!("code-save-project-confirm-{place}-{}", row.id),
                            "Save these changes",
                            cx,
                        )
                        .small()
                        .accessibility_label(format!(
                            "Save these changes in the project, for {}",
                            row.title
                        ))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.confirm_save = None;
                            view.dispatch(
                                CodeCommand::SaveProjectChanges {
                                    session_id: id.clone(),
                                    files: saved.clone(),
                                },
                                cx,
                            );
                        })),
                    )
                    .child(
                        design::button(
                            format!("code-save-project-cancel-{place}-{}", row.id),
                            "Cancel",
                            cx,
                        )
                        .small()
                        .ghost()
                        .accessibility_label("Don't save the project's changes")
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if view.confirm_save.as_deref() == Some(cancel_id.as_str()) {
                                view.confirm_save = None;
                            }
                            cx.notify();
                        })),
                    ),
            )
            .into_any_element()
    }

    /// What git last refused for this copy, such as "the project has a merge that
    /// isn't finished". Shown where **Bring into project** is, so pressing it never
    /// seems to do nothing; the same words are under More, with the git controls.
    pub(super) fn copy_problem(
        &self,
        place: &'static str,
        session_id: &str,
        cx: &App,
    ) -> Option<AnyElement> {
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
            format!("Other sessions also changed {named}.")
        })
    }
}

pub(super) fn caption(text: impl Into<gpui_kit::SharedString>, cx: &App) -> gpui_kit::Div {
    div()
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Caption, cx)
        .text_color(design::tokens(cx).text_secondary)
        .child(text.into())
}

/// A heading over a part of the list at the left.
fn section_heading(
    id: &'static str,
    label: impl Into<gpui_kit::SharedString>,
    cx: &App,
) -> AnyElement {
    let t = design::tokens(cx);
    let label = label.into();
    div()
        .id(id)
        .test_support()
        .role(Role::Heading)
        .aria_label(label.clone())
        .w_full()
        .min_w_0()
        .truncate()
        .px(t.space.small)
        .pt(t.space.small)
        .sovra_text(TextRole::Caption, cx)
        .text_color(t.text_secondary)
        .child(label)
        .into_any_element()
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

/// Whose agents the list shows: one project's, by its name, or every project's.
#[derive(Clone)]
pub(super) enum Here {
    All,
    One(String),
}

/// A saved team contributes one session, even when it has many helpers.
fn project_line(summary: Option<String>, current: usize, saved: usize) -> String {
    if current == 0 && saved > 0 {
        return format!("{saved} saved");
    }
    let line = summary.unwrap_or_else(|| match current + saved {
        0 => "No recent sessions".to_owned(),
        1 => "1 session".to_owned(),
        count => format!("{count} sessions"),
    });
    if saved > 0 {
        format!("{line} · {saved} saved")
    } else {
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(state: AgentState) -> SessionRow {
        SessionRow {
            id: "three".into(),
            title: "Tidy the styles".into(),
            folder: "/projects/garden".into(),
            worktree_root: None,
            archived: false,
            running: state == AgentState::Working,
            state,
            interruption: None,
            number: Some(3),
            helper: "Grok · Grok 4".into(),
            helper_spoken: "Grok, using Grok 4".into(),
            model: Some("Grok 4".into()),
            who: "Grok".into(),
            provider: "Grok",
            subagents: 0,
            since: sovra_core::Timestamp::default(),
            last_active: None,
            doing: "Editing 2 files".into(),
            asks: Vec::new(),
            brief: None,
            place: "garden · main · Grok · Grok 4".into(),
            workspace: "Project · main".into(),
            copy: OwnCopy::No,
            project: "/projects/garden".into(),
            blocked: None,
            behind: false,
            plan: None,
            files: 0,
            mode: None,
        }
    }

    #[test]
    fn a_list_row_names_who_does_the_work_before_what_it_is_doing() {
        for state in [
            AgentState::NeedsYou,
            AgentState::Stuck,
            AgentState::Finished,
            AgentState::Working,
        ] {
            assert_eq!(
                row(state).line(),
                "Grok · Grok 4 · Editing 2 files",
                "{state:?}"
            );
        }
        // The location has its own line, even while an agent is working.
        assert_eq!(row(AgentState::Quiet).line(), "Grok · Grok 4");
    }
}
