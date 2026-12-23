//! Keep the link to an agent's parent inside its provider and project.
//! Incomplete or ambiguous metadata must never drop a session or invent a parent.
use super::*;

pub(super) struct Family<'a> {
    pub(super) root: &'a Agent,
    pub(super) members: Vec<&'a Agent>,
    pub(super) unlinked: bool,
}

impl<'a> Family<'a> {
    pub(super) fn saved(&self) -> bool {
        self.members.iter().all(|a| a.saved)
    }

    pub(super) fn default_member(&self) -> &'a Agent {
        self.members
            .iter()
            .copied()
            .min_by_key(|a| {
                (
                    a.approvals.is_empty(),
                    !a.needs_input(),
                    a.saved,
                    a.id != self.root.id,
                )
            })
            .unwrap_or(self.root)
    }

    pub(super) fn listed(&self, filter: Filter, query: &str) -> Option<Session<'a>> {
        let mut row = Session::external(self.root);
        if self.unlinked && self.members.len() > 1 {
            // A group of unrelated helpers has no single branch.
            row.workspace.clear();
            row.title = format!("Other {} helpers", row.provider);
        }
        let mut destination = self.default_member();
        row.saved = self.saved();
        if self.members.len() > 1 {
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
            row.updated = self
                .members
                .iter()
                .filter_map(|a| a.updated_at)
                .max()
                .and_then(timestamp);
            row.count = self.members.len();
            if let Some(active) = self
                .members
                .iter()
                .copied()
                .find(|a| a.needs_input())
                .or_else(|| {
                    self.members
                        .iter()
                        .copied()
                        .find(|a| !a.saved && a.activity.as_deref() == Some("Working"))
                })
            {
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
        }
        if !row.shown(filter, "") {
            return None;
        }
        if !query.is_empty() {
            // The group description can borrow a working helper's title. Match
            // actual conversations first, keeping the usual priority on ties.
            let matched = std::iter::once(destination)
                .chain(
                    self.members
                        .iter()
                        .copied()
                        .filter(|a| a.id != destination.id),
                )
                .find(|a| Session::external(a).shown(Filter::All, query));
            if let Some(member) = matched {
                destination = member;
                if member.id != self.root.id || self.unlinked {
                    row.description = Session::external(member).title;
                }
            } else if !row.shown(Filter::All, query) {
                return None;
            }
        }
        row.source = Source::External(destination);
        Some(row)
    }
}

pub(super) fn families(agents: &[Agent]) -> Vec<Family<'_>> {
    let mut by_session = BTreeMap::new();
    for (index, agent) in agents.iter().enumerate() {
        if let Some(session) = agent.session_id.as_deref().filter(|s| !s.is_empty()) {
            by_session
                .entry((agent.provider, agent.project.as_str(), session))
                .and_modify(|v| *v = None)
                .or_insert(Some(index));
        }
    }
    // Resolve each edge once, including chains of nested helpers. A cycle
    // leaves the participants in their provider's unlinked group.
    let mut owners = vec![None; agents.len()];
    let mut path = Vec::new();
    let mut visiting = vec![false; agents.len()];
    let mut orphan_heads = BTreeMap::new();
    let mut groups: BTreeMap<usize, Family<'_>> = BTreeMap::new();
    for (index, agent) in agents.iter().enumerate() {
        let mut at = index;
        let parent = loop {
            if let Some(owner) = owners[at] {
                break owner;
            }
            if visiting[at] {
                break None;
            }
            visiting[at] = true;
            path.push(at);
            let current = &agents[at];
            let Some(link) = current
                .parent_session_id
                .as_deref()
                .filter(|s| !s.is_empty())
            else {
                break (!current.is_subagent).then_some(at);
            };
            let Some(Some(next)) =
                by_session.get(&(current.provider, current.project.as_str(), link))
            else {
                break None;
            };
            at = *next;
        };
        for visited in path.drain(..) {
            visiting[visited] = false;
            owners[visited] = Some(parent);
        }
        let root = parent.unwrap_or_else(|| {
            *orphan_heads
                .entry((agent.provider, agent.project.as_str()))
                .or_insert(index)
        });
        let family = groups.entry(root).or_insert_with(|| Family {
            root: &agents[root],
            members: Vec::new(),
            unlinked: parent.is_none(),
        });
        family.members.push(agent);
    }
    groups.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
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
        team[3].provider = sovra_core::code::terminal_agents::Provider::Grok;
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
        assert_eq!(groups[1].root.id, "other");
    }
}
