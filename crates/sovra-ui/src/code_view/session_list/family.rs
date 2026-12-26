//! Keep the link to an agent's parent inside its provider and project.
//! Incomplete or ambiguous metadata must never drop a session or invent a parent.
use super::*;
use sovra_core::code::terminal_agents::Snapshot as Terminals;
use sovra_core::{
    code::{RanOn, board::AgentCard, terminal_agents::Provider},
    models::{CONNECTION_PRESETS, ModelsState, ProviderKind},
};
use std::{rc::Rc, sync::Arc};

/// Group by the connection that runs the session. A Claude model reached
/// through `OpenRouter`, for example, is separate from a Claude Code session.
pub(in crate::code_view) fn managed_provider(
    card: &AgentCard,
    models: &ModelsState,
) -> &'static str {
    if let Some(engine) = &card.engine {
        return match engine.as_str() {
            "codex" => Provider::Codex.label(),
            "claude" => Provider::Claude.label(),
            "grok" => Provider::Grok.label(),
            "antigravity" => Provider::Antigravity.label(),
            "opencode" => Provider::OpenCode.label(),
            "gemini" => Provider::Gemini.label(),
            _ => "Other tools",
        };
    }
    let on = card.runs_on();
    let key = match &on {
        Some(RanOn::Model(key)) => Some(key),
        // "Same as chat" records no connection. Today's choice can differ
        // from the one used when an archived session was running.
        Some(RanOn::ChatModel) | None if card.archived => None,
        Some(RanOn::ChatModel) | None => models.preferences.active.as_ref(),
    };
    model_provider(key, models)
}

fn model_provider(key: Option<&ModelKey>, models: &ModelsState) -> &'static str {
    let Some(connection) = key.and_then(|key| {
        models
            .connections
            .iter()
            .find(|c| c.id == key.connection_id)
    }) else {
        return BUILT_IN_NAME;
    };
    match connection.kind {
        ProviderKind::Anthropic => "Anthropic",
        // Only show known preset names. A custom connection can contain a
        // private address or label and must not be exposed in a group heading.
        ProviderKind::OpenAiCompatible => CONNECTION_PRESETS
            .iter()
            .find(|preset| preset.kind == connection.kind && preset.name == connection.name)
            .map_or(connection.kind.label(), |preset| preset.name),
        ProviderKind::OpenRouter | ProviderKind::Ollama => connection.kind.label(),
    }
}

pub(super) fn external_provider(agent: &Agent) -> &'static str {
    agent.provider.label()
}

pub(in crate::code_view) struct Family<'a> {
    pub(in crate::code_view) root: &'a Agent,
    pub(in crate::code_view) members: Vec<&'a Agent>,
    pub(in crate::code_view) unlinked: bool,
    // Most sessions have no nested helpers, so this stays allocation-free.
    nested: BTreeMap<&'a str, usize>,
}

impl<'a> Family<'a> {
    fn new(root: &'a Agent, unlinked: bool) -> Self {
        Self {
            root,
            members: Vec::new(),
            unlinked,
            nested: BTreeMap::new(),
        }
    }

    pub(super) fn depth(&self, agent: &Agent) -> usize {
        if self.unlinked || agent.id == self.root.id {
            return 0;
        }
        self.nested.get(agent.id.as_str()).copied().unwrap_or(1)
    }

    pub(in crate::code_view) fn saved(&self) -> bool {
        self.members.iter().all(|a| a.saved)
    }

    /// The rail and project counters use the live representative, including
    /// when the main session has finished and a helper is still waiting.
    pub(super) fn default_member(&self) -> &'a Agent {
        self.members
            .iter()
            .copied()
            .min_by_key(|a| {
                (
                    a.saved,
                    a.approvals.is_empty(),
                    !a.needs_input(),
                    a.id != self.root.id,
                )
            })
            .unwrap_or(self.root)
    }

    pub(super) fn listed(&self, filter: Filter, query: &str) -> Option<Session<'a>> {
        let mut row = Session::external(self.root);
        row.unlinked = self.unlinked;
        if self.members.len() == 1 {
            return row.shown(filter, query).then_some(row);
        }
        // Remember the original text before replacing it with team activity.
        let main_match = !self.unlinked && !query.is_empty() && row.shown(Filter::All, query);
        if self.unlinked {
            // A group of unrelated helpers has no single branch.
            row.workspace.clear();
            row.title = format!("Other {} helpers", row.provider);
        }
        row.saved = self.saved();
        let pending = self.members.iter().filter(|a| a.needs_input()).count();
        let working = self
            .members
            .iter()
            .filter(|a| !a.saved && a.activity.as_deref() == Some("Working"))
            .count();
        if pending > 0 {
            row.state = AgentState::NeedsYou;
            row.status = if pending == 1 {
                "Needs you".to_owned()
            } else {
                format!("{pending} need you")
            };
        } else if working > 0 {
            row.state = AgentState::Working;
            row.status = format!("{working} working");
        } else if !row.saved && self.root.saved {
            row.status = "Live".into();
            row.state = AgentState::Quiet;
        }
        if !row.shown(filter, "") {
            return None;
        }
        row.updated = self
            .members
            .iter()
            .filter_map(|a| a.updated_at)
            .max()
            .and_then(timestamp);
        row.count = self.members.len();
        // Display the same pending request that the Needs you row opens.
        let active = if pending > 0 {
            Some(self.default_member())
        } else if working > 0 {
            self.members
                .iter()
                .copied()
                .find(|a| !a.saved && a.activity.as_deref() == Some("Working"))
        } else {
            None
        };
        let mut destination = if self.unlinked || filter == Filter::Attention {
            active.unwrap_or_else(|| self.default_member())
        } else {
            self.root
        };
        if let Some(active) = active {
            if active.id != self.root.id || self.unlinked {
                row.description = active
                    .title
                    .as_deref()
                    .or(active.summary.as_deref())
                    .map_or_else(
                        || terminal_agents::status(active),
                        |s| visible(s).into_owned(),
                    );
            }
        } else if self.unlinked {
            row.description.clear();
        }
        // A main title or provider matches the family, so keep the selected
        // waiting member under Needs you. An unlinked group has no main.
        if !main_match && !query.is_empty() {
            let helpers = self.members.iter().skip(usize::from(!self.unlinked));
            let matched = helpers.copied().find_map(|member| {
                if filter == Filter::Attention && !member.needs_input() {
                    return None;
                }
                let item = Session::external(member);
                item.shown(Filter::All, query)
                    .then_some((member, item.title))
            });
            if let Some((member, title)) = matched {
                destination = member;
                row.description = title;
            } else if !row.shown(Filter::All, query) {
                return None;
            }
        }
        row.source = Source::External(destination);
        Some(row)
    }
}

fn scope(agent: &Agent) -> &str {
    let project = if agent.project.is_empty() {
        agent.folder.as_str()
    } else {
        agent.project.as_str()
    };
    folder_key(project)
}

fn folder_key(project: &str) -> &str {
    let trimmed = project.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() { project } else { trimmed }
}

/// Only a unique, explicit parent ID within the same provider and project
/// can create an edge. Descendants of a missing parent remain unlinked.
fn parents(agents: &[Agent]) -> Vec<Option<usize>> {
    let mut by_session = BTreeMap::new();
    for (index, agent) in agents.iter().enumerate() {
        let project = scope(agent);
        if !project.is_empty()
            && let Some(id) = agent
                .session_id
                .as_deref()
                .filter(|id| !id.trim().is_empty())
        {
            by_session
                .entry((agent.provider, project, id))
                .and_modify(|v| *v = None)
                .or_insert(Some(index));
        }
    }
    agents
        .iter()
        .map(|agent| {
            let id = agent.parent_session_id.as_deref()?;
            *by_session.get(&(agent.provider, scope(agent), id))?
        })
        .collect()
}

/// Keep each branch together with the ones waiting for the person first.
/// Priority only increases (at most four times), even around a bad cycle.
fn ordered_children(agents: &[Agent], parents: &[Option<usize>]) -> Vec<Vec<usize>> {
    let mut priority: Vec<u8> = agents
        .iter()
        .map(|agent| {
            if agent.saved {
                4
            } else if !agent.approvals.is_empty() {
                0
            } else if agent.needs_input() {
                1
            } else if agent.activity.as_deref() == Some("Working") {
                2
            } else {
                3
            }
        })
        .collect();
    let mut children = vec![Vec::new(); agents.len()];
    for (child, &parent) in parents.iter().enumerate() {
        if let Some(index) = parent {
            children[index].push(child);
        }
        let mut ancestor = parent;
        while let Some(index) = ancestor {
            if priority[index] <= priority[child] {
                break;
            }
            priority[index] = priority[child];
            ancestor = parents[index];
        }
    }
    for branch in &mut children {
        branch.sort_by_key(|&child| priority[child]);
    }
    children
}

fn main_session(agent: &Agent) -> bool {
    !agent.is_subagent && agent.parent_session_id.as_deref().is_none_or(str::is_empty)
}

/// Keep the tree and its counts for one immutable provider update and one
/// project. A new approval, message or project selection replaces the index.
/// The stored positions only ever refer to the snapshot that supplied them.
#[derive(Default)]
pub(in crate::code_view) struct Index {
    source: std::sync::Weak<Terminals>,
    project: Option<String>,
    pub(in crate::code_view) terminal: Arc<Terminals>,
    pub(in crate::code_view) all: Totals,
    pub(in crate::code_view) here: Totals,
    by_project: HashMap<String, Totals>,
    groups: Vec<Group>,
    live: Vec<usize>,
}

impl Index {
    pub(in crate::code_view) fn for_project(
        cache: &mut Rc<Self>,
        source: &Arc<Terminals>,
        project: Option<&str>,
    ) -> Rc<Self> {
        let token = Arc::downgrade(source);
        if cache.source.ptr_eq(&token) && cache.project.as_deref() == project {
            return Rc::clone(cache);
        }
        let mut index = Self {
            source: token,
            project: project.map(str::to_owned),
            terminal: project.map_or_else(|| Arc::clone(source), |p| source.in_project(p)),
            groups: layout(&source.agents),
            ..Self::default()
        };
        for group in &index.groups {
            let family = group.view(&source.agents);
            index.all.include(&family);
            if !family.unlinked {
                let folder = folder_key(&family.root.project);
                index
                    .by_project
                    .entry(folder.to_owned())
                    .or_default()
                    .include(&family);
            }
        }
        if !Arc::ptr_eq(source, &index.terminal) {
            index.groups = layout(&index.terminal.agents);
        }
        for (position, group) in index.groups.iter().enumerate() {
            let family = group.view(&index.terminal.agents);
            index.here.include(&family);
            if !family.saved() {
                index.live.push(position);
            }
        }
        *cache = Rc::new(index);
        Rc::clone(cache)
    }

    pub(in crate::code_view) fn for_folder(&self, folder: &str) -> Totals {
        self.by_project
            .get(folder_key(folder))
            .copied()
            .unwrap_or_default()
    }

    pub(in crate::code_view) fn groups(&self) -> impl Iterator<Item = Family<'_>> {
        self.groups
            .iter()
            .map(|group| group.view(&self.terminal.agents))
    }

    pub(in crate::code_view) fn live_groups(&self) -> impl Iterator<Item = Family<'_>> {
        self.live
            .iter()
            .map(|&at| self.groups[at].view(&self.terminal.agents))
    }

    pub(in crate::code_view) fn roots(&self) -> impl Iterator<Item = &Agent> {
        self.live_groups().map(|group| group.default_member())
    }
}

struct Group {
    members: Vec<(usize, usize)>,
    unlinked: bool,
}

impl Group {
    fn view<'a>(&self, agents: &'a [Agent]) -> Family<'a> {
        let mut family = Family::new(&agents[self.members[0].0], self.unlinked);
        for &(at, depth) in &self.members {
            let member = &agents[at];
            family.members.push(member);
            if depth > 1 {
                family.nested.insert(&member.id, depth);
            }
        }
        family
    }
}

fn layout(agents: &[Agent]) -> Vec<Group> {
    // Don't index the full history when no provider reported a child.
    if agents.iter().all(main_session) {
        return (0..agents.len())
            .map(|i| Group {
                members: vec![(i, 0)],
                unlinked: false,
            })
            .collect();
    }
    let mut groups = BTreeMap::new();
    let children = ordered_children(agents, &parents(agents));
    let mut linked = vec![false; agents.len()];
    let mut stack = Vec::new();
    for (index, agent) in agents.iter().enumerate() {
        if !main_session(agent) {
            continue;
        }
        // Only start at real roots. Each helper has at most one parent, so
        // cycles cannot be reached. A long chain never grows the call stack.
        let mut family = Group {
            members: Vec::new(),
            unlinked: false,
        };
        stack.push((index, 0));
        while let Some((at, depth)) = stack.pop() {
            linked[at] = true;
            family.members.push((at, depth));
            stack.extend(children[at].iter().rev().map(|&child| (child, depth + 1)));
        }
        groups.insert(index, family);
    }
    // Never lose a helper because the provider no longer has the main
    // session, reported conflicting IDs or left a cycle.
    let mut orphan_heads = BTreeMap::new();
    for (index, agent) in agents.iter().enumerate() {
        if !linked[index] {
            let head = *orphan_heads
                .entry((agent.provider, scope(agent)))
                .or_insert(index);
            groups
                .entry(head)
                .or_insert_with(|| Group {
                    members: Vec::new(),
                    unlinked: true,
                })
                .members
                .push((index, 0));
        }
    }
    groups.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn families(agents: &[Agent]) -> Vec<Family<'_>> {
        layout(agents)
            .iter()
            .map(|group| group.view(agents))
            .collect()
    }

    #[test]
    fn session_index_tracks_the_project_and_each_new_provider_update() {
        let mut cache = Rc::default();
        let mut other = agent("other", None);
        other.project = "/kitchen".into();
        other.saved = true;
        let mut source = Arc::new(Terminals {
            agents: vec![agent("main", None), agent("nested", Some("main")), other],
            ..Default::default()
        });
        let garden = Index::for_project(&mut cache, &source, Some("/garden/"));
        assert_eq!(garden.here.live, 1);
        assert_eq!(garden.here.subagents, 1);
        assert_eq!(garden.for_folder("/garden").live, 1);
        assert_eq!(garden.for_folder("/kitchen/").saved, 1);
        assert_eq!(garden.all.saved, 1);
        assert_eq!(garden.groups().next().unwrap().root.id, "main");
        let drawn_again = Index::for_project(&mut cache, &source, Some("/garden/"));
        assert!(Rc::ptr_eq(&garden, &drawn_again));
        let kitchen = Index::for_project(&mut cache, &source, Some("/kitchen"));
        assert_eq!(kitchen.groups().count(), 1);
        assert_eq!(kitchen.groups().next().unwrap().root.id, "other");
        assert!(kitchen.roots().next().is_none());
        let all = Index::for_project(&mut cache, &source, None);
        assert_eq!(all.groups().count(), 2);
        assert_eq!(all.here.waiting, 0);
        Arc::make_mut(&mut source).agents[1].activity = Some("Waiting for input".into());
        let waiting = Index::for_project(&mut cache, &source, None);
        assert_eq!(waiting.here.waiting, 1);
        assert_eq!(waiting.for_folder("/garden").waiting, 1);
        assert_eq!(waiting.roots().next().unwrap().id, "nested");
    }

    fn agent(id: &str, parent: Option<&str>) -> Agent {
        Agent {
            id: id.to_owned(),
            session_id: Some(id.to_owned()),
            parent_session_id: parent.map(str::to_owned),
            project: "/garden".into(),
            ..Agent::default()
        }
    }

    #[test]
    fn defaults_to_the_main_even_if_another_member_is_live_or_waiting() {
        let mut team = [agent("child", Some("main")), agent("main", None)];
        team[0].title = Some("Shared work on weather".into());
        team[0].activity = Some("Waiting for input".into());
        team[1].title = Some("Shared work on gardens".into());
        team[1].saved = true;
        let groups = families(&team);
        let family = &groups[0];
        assert_eq!(family.members[0].id, "main");
        assert!(!family.saved());
        for (filter, query, id) in [
            (Filter::All, "", "main"),
            (Filter::Live, "", "main"),
            (Filter::All, "shared work", "main"),
            (Filter::All, "claude", "main"),
            (Filter::All, "weather", "child"),
            (Filter::Attention, "", "child"),
            (Filter::Attention, "gardens", "child"),
            (Filter::Attention, "claude", "child"),
            (Filter::Attention, "shared work", "child"),
        ] {
            let row = family.listed(filter, query).unwrap();
            assert_eq!(row.id, "main");
            assert_eq!(row.state, AgentState::NeedsYou);
            let Source::External(recipient) = row.source else {
                panic!("expected an external conversation");
            };
            assert_eq!(recipient.id, id, "query {query:?}");
        }
    }

    #[test]
    fn needs_you_only_opens_waiting_members_that_match_the_search() {
        let mut team = [
            agent("main", None),
            agent("idle", Some("main")),
            agent("waiting", Some("main")),
        ];
        team[0].title = Some("Plan a trip".into());
        team[0].activity = Some("Waiting for input".into());
        team[1].title = Some("Check flights".into());
        team[2].title = Some("Check trains".into());
        team[2].activity = Some("Waiting for input".into());
        let groups = families(&team);
        let family = &groups[0];
        let row = family.listed(Filter::Attention, "trains").unwrap();
        let Source::External(member) = row.source else {
            panic!("expected an external session");
        };
        assert_eq!(member.id, "waiting");
        assert_eq!(row.description, "Check trains");
        assert!(family.listed(Filter::Attention, "flights").is_none());
        assert!(family.listed(Filter::All, "flights").is_some());
    }

    #[test]
    fn needs_you_previews_the_approval_it_will_open() {
        use sovra_core::code::terminal_agents::Approval;
        let mut team = [agent("main", None), agent("child", Some("main"))];
        team[0].activity = Some("Waiting for input".into());
        team[1].title = Some("Review changes".into());
        team[1].approvals.push(Approval::default());
        let groups = families(&team);
        let row = groups[0].listed(Filter::Attention, "claude").unwrap();
        let Source::External(member) = row.source else {
            panic!("expected an external session");
        };
        assert_eq!(member.id, "child");
        assert_eq!(row.description, "Review changes");
    }

    #[test]
    fn unlinked_search_treats_the_first_helper_like_every_other_helper() {
        let mut team = [agent("idle", Some("gone")), agent("waiting", Some("gone"))];
        team[0].title = Some("Check spelling".into());
        team[1].title = Some("Check labels".into());
        team[1].activity = Some("Waiting for input".into());
        let groups = families(&team);
        let family = &groups[0];
        assert!(family.unlinked);
        assert!(family.listed(Filter::Attention, "spelling").is_none());
        for (filter, query, id) in [
            (Filter::All, "spelling", "idle"),
            (Filter::Attention, "claude", "waiting"),
            (Filter::Attention, "labels", "waiting"),
        ] {
            let row = family.listed(filter, query).unwrap();
            let Source::External(member) = row.source else {
                panic!("expected an external session");
            };
            assert_eq!(member.id, id);
        }
    }

    #[test]
    fn a_waiting_descendant_brings_its_branch_forward_without_losing_its_parent() {
        let mut team = [
            agent("first", Some("main")),
            agent("grandchild", Some("second")),
            agent("main", None),
            agent("third", Some("main")),
            agent("second", Some("main")),
            agent("extra", Some("second")),
        ];
        team[1].activity = Some("Waiting for input".into());
        team[3].activity = Some("Working".into());
        let groups = families(&team);
        let family = &groups[0];
        let rows: Vec<_> = family
            .members
            .iter()
            .map(|a| (a.id.as_str(), family.depth(a)))
            .collect();
        assert_eq!(
            rows,
            [
                ("main", 0),
                ("second", 1),
                ("grandchild", 2),
                ("extra", 2),
                ("third", 1),
                ("first", 1)
            ]
        );
    }

    #[test]
    fn no_association_is_invented_between_different_folders_when_project_is_missing() {
        let mut team = [agent("main", None), agent("child", Some("main"))];
        team[0].project.clear();
        team[1].project.clear();
        team[0].folder = "/north".into();
        team[1].folder = "/south".into();
        let groups = families(&team);
        assert_eq!(groups.len(), 2);
        assert!(groups[1].unlinked);
        assert_eq!(groups[1].depth(&team[1]), 0);
        assert!(groups[1].listed(Filter::All, "").unwrap().unlinked);
        assert!(!groups[0].listed(Filter::All, "").unwrap().unlinked);
    }

    #[test]
    fn a_long_chain_is_ordered_without_recursive_descent() {
        let team: Vec<_> = (1..=1024)
            .rev()
            .map(|i| {
                let parent = (i > 1).then(|| (i - 1).to_string());
                agent(&i.to_string(), parent.as_deref())
            })
            .collect();
        let groups = families(&team);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].members.len(), team.len());
        assert_eq!(groups[0].members[0].id, "1");
        assert_eq!(groups[0].depth(&team[0]), team.len() - 1);
    }

    #[test]
    fn built_in_sessions_use_the_connection_not_a_word_in_the_model_name() {
        use sovra_core::models::ModelConnection;
        let mut models = ModelsState::default();
        models
            .connections
            .push(ModelConnection::new("chosen", ProviderKind::OpenRouter));
        models
            .connections
            .push(ModelConnection::new("local", ProviderKind::Ollama));
        let key = |connection: &str| ModelKey {
            connection_id: connection.into(),
            model_id: "anthropic/claude-sonnet".into(),
        };
        models.preferences.active = Some(key("local"));
        let mut card = AgentCard::default();
        assert_eq!(managed_provider(&card, &models), "Ollama");
        card.archived = true;
        assert_eq!(managed_provider(&card, &models), "Sovra");
        assert_eq!(model_provider(Some(&key("chosen")), &models), "OpenRouter");
        assert_eq!(model_provider(Some(&key("removed")), &models), "Sovra");
        card.archived = false;
        for (engine, provider) in [
            ("codex", Provider::Codex),
            ("claude", Provider::Claude),
            ("grok", Provider::Grok),
            ("antigravity", Provider::Antigravity),
            ("opencode", Provider::OpenCode),
            ("gemini", Provider::Gemini),
        ] {
            card.engine = Some(engine.to_owned());
            let terminal = Agent {
                provider,
                ..Agent::default()
            };
            assert_eq!(
                managed_provider(&card, &models),
                external_provider(&terminal)
            );
        }
    }

    #[test]
    fn custom_connections_never_expose_private_names_or_spoof_a_cli_provider() {
        use sovra_core::models::ModelConnection;
        let mut models = ModelsState::default();
        let mut connection = ModelConnection::new("compatible", ProviderKind::OpenAiCompatible);
        connection.name = "Codex".into();
        models.connections.push(connection);
        let key = ModelKey {
            connection_id: "compatible".into(),
            model_id: "custom".into(),
        };
        assert_eq!(model_provider(Some(&key), &models), "OpenAI compatible");
        models.connections[0].name = "LM Studio".into();
        assert_eq!(model_provider(Some(&key), &models), "LM Studio");
        models.connections[0].kind = ProviderKind::Anthropic;
        assert_eq!(model_provider(Some(&key), &models), "Anthropic");
    }

    #[test]
    fn an_archived_chat_fallback_does_not_follow_todays_connection() {
        use sovra_core::{code::board::AgentBoard, models::ModelConnection};
        let mut models = ModelsState::default();
        models
            .connections
            .push(ModelConnection::new("local", ProviderKind::Ollama));
        let key = ModelKey {
            connection_id: "local".into(),
            model_id: "local-model".into(),
        };
        models.preferences.active = Some(key.clone());
        let mut board = AgentBoard::default();
        let session = serde_json::from_value(serde_json::json!({
            "id": "past", "folder": "/garden", "title": "Plans",
            "mode": "Manual", "archived": true
        }))
        .unwrap();
        board.apply(
            &CodeEvent::Loaded {
                sessions: vec![session],
                sandboxed: false,
            },
            Timestamp(1),
        );
        for (on, expected) in [(RanOn::ChatModel, "Sovra"), (RanOn::Model(key), "Ollama")] {
            board.apply(
                &CodeEvent::ModelInUse {
                    session_id: "past".into(),
                    on,
                },
                Timestamp(2),
            );
            assert_eq!(
                managed_provider(board.get("past").unwrap(), &models),
                expected
            );
        }
    }

    #[test]
    fn nested_matches_keep_their_main_session_and_never_cross_projects() {
        let mut team = [
            agent("nested", Some("child")),
            agent("child", Some("main")),
            agent("main", None),
            agent("other", Some("main")),
        ];
        team[0].title = Some("Weather".into());
        team[0].activity = Some("Waiting for input".into());
        team[1].saved = true;
        team[2].saved = true;
        team[3].project = "/elsewhere".into();
        let groups = families(&team);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].root.id, "main");
        assert_eq!(groups[0].default_member().id, "nested");
        assert!(groups[0].listed(Filter::Attention, "weather").is_some());
        assert!(groups[0].listed(Filter::Saved, "").is_none());
        assert!(groups[1].unlinked);
    }

    #[test]
    fn searching_for_the_working_helper_opens_its_own_conversation() {
        let mut team = [agent("main", None), agent("child", Some("main"))];
        team[0].title = Some("Garden plan".into());
        team[1].title = Some("Rain forecast".into());
        team[1].activity = Some("Working".into());
        let groups = families(&team);
        for (query, expected) in [
            ("", "main"),
            ("rain", "child"),
            ("garden plan", "main"),
            ("1 working", "main"),
        ] {
            let row = groups[0].listed(Filter::Live, query).unwrap();
            let Source::External(member) = row.source else {
                panic!("expected an external session");
            };
            assert_eq!(member.id, expected, "searching for {query:?}");
        }
        assert!(groups[0].listed(Filter::All, "unrelated").is_none());
    }

    #[test]
    fn duplicated_keys_and_other_providers_cannot_claim_a_helper() {
        let mut team = [
            agent("main", None),
            agent("copy", None),
            agent("child", Some("main")),
            agent("alternate", Some("main")),
        ];
        team[1].session_id = Some("main".to_owned());
        team[3].provider = Provider::Grok;
        let groups = families(&team);
        assert_eq!(groups.len(), team.len());
        assert!(groups[2].unlinked);
        assert!(groups[3].unlinked);
    }

    #[test]
    fn orphaned_helpers_and_cycles_remain_reachable() {
        let mut team = [
            agent("a", Some("b")),
            agent("b", Some("a")),
            agent("extra", None),
            agent("other", None),
        ];
        team[2].is_subagent = true;
        let groups = families(&team);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].members.len(), 3);
        assert!(groups[0].unlinked);
        let orphans = groups[0].listed(Filter::All, "").unwrap();
        assert!(orphans.unlinked);
        assert_eq!(orphans.count, 3);
        assert_eq!(groups[1].root.id, "other");
    }
}
