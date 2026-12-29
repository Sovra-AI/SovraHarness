//! Session links are keyed by the checkout, never by a branch name shared by
//! two folders. A session with helpers appears once per folder where it works.
use super::*;
use sovra_core::code::{board::AgentState, terminal_agents::Agent};

#[derive(Clone, Copy)]
pub(super) enum Link<'a> {
    Managed(&'a SessionRow),
    Team {
        root: &'a Agent,
        helpers: usize,
        pending: bool,
        busy: bool,
    },
    Unlinked(&'a Agent),
}

impl Link<'_> {
    pub(super) fn needs_input(self) -> bool {
        match self {
            Self::Managed(row) => row.state == AgentState::NeedsYou,
            Self::Team { pending, .. } => pending,
            Self::Unlinked(agent) => agent.needs_input(),
        }
    }

    fn provider(&self) -> &str {
        match self {
            Self::Managed(row) => row.provider,
            Self::Team { root, .. } | Self::Unlinked(root) => root.provider.label(),
        }
    }

    fn title(&self) -> &str {
        match self {
            Self::Managed(row) => &row.title,
            Self::Team { root, .. } | Self::Unlinked(root) => root
                .title
                .as_deref()
                .or(root.summary.as_deref())
                .unwrap_or(self.provider()),
        }
    }

    pub(super) fn matches(&self, query: &str) -> bool {
        self.title().to_lowercase().contains(query)
            || self.provider().to_lowercase().contains(query)
    }

    pub(super) fn button(self, index: usize, cx: &Context<CodeView>) -> AnyElement {
        let t = design::tokens(cx);
        let title = visible(self.title()).into_owned();
        let (id, state, kind) = match self {
            Self::Managed(row) => (&row.id, row.state.label().to_owned(), "session"),
            Self::Team {
                root,
                helpers,
                pending,
                busy,
            } => {
                let mut state = if pending {
                    "Needs you".to_owned()
                } else if busy {
                    "Working".to_owned()
                } else if root.saved {
                    "Live".to_owned()
                } else {
                    terminal_agents::status(root)
                };
                if helpers > 0 {
                    state.push_str(" · ");
                    state.push_str(&counted(helpers, "helper", "helpers"));
                }
                (&root.id, state, "session")
            }
            Self::Unlinked(agent) => (
                &agent.id,
                format!("Unlinked helper · {}", terminal_agents::status(agent)),
                "helper",
            ),
        };
        let detail = if title == self.provider() {
            state
        } else {
            format!("{} · {state}", self.provider())
        };
        let managed = matches!(self, Self::Managed(_));
        let to = id.clone();
        // Helpers of one session can occupy several worktrees at once. Keep
        // their control IDs distinct even when two folders are expanded.
        let key = if managed {
            format!("code-git-agent-{id}")
        } else if index == 0 {
            format!("code-terminal-git-{id}")
        } else {
            format!("code-terminal-git-tree-{index}-{id}")
        };
        let item = design::button(key, "", cx)
            .ghost()
            .w_full()
            .min_w_0()
            .h_auto()
            .py(t.space.compact)
            .icon(if self.needs_input() {
                IconName::BellRing
            } else {
                IconName::Bot
            })
            .accessibility_label(format!("Open {kind} {title}"))
            .tooltip(format!("{title} · {detail}"))
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .items_start()
                    .child(div().w_full().truncate().child(title))
                    .child(agents::caption(detail, cx)),
            )
            .child(Icon::new(IconName::ChevronRight).small())
            .on_click(cx.listener(move |view, _, _, cx| {
                if managed {
                    view.open_agent(&to, cx);
                } else {
                    view.open_terminal_agent(&to, cx);
                }
            }))
            .into_any_element();
        // Keep external conversation descriptions out of phone window control,
        // just like the same conversation on the Sessions page.
        if self.private() {
            return div()
                .id(gpui_kit::SharedString::from(format!(
                    "code-private-git-session-{index}-{id}"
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
        item
    }

    pub(super) fn private(self) -> bool {
        match self {
            Self::Managed(_) => false,
            Self::Team { root, helpers, .. } => {
                helpers > 0
                    || root.title.is_some()
                    || root.summary.is_some()
                    || root.activity.is_some()
            }
            Self::Unlinked(_) => true,
        }
    }
}

/// Review a checkout from the selected project, including a project opened
/// below the repository root. An explicit linked root always takes priority.
pub(super) fn by_worktree<'a>(
    repo: &Repository,
    project: &ProjectEntry,
    snapshot: &'a Snapshot,
) -> HashMap<usize, Vec<Link<'a>>> {
    let folders = repo
        .rows
        .iter()
        .take(repo.worktrees)
        .enumerate()
        .filter_map(|(i, row)| Some((row.worktree.as_ref()?.path.trim_end_matches(['/', '\\']), i)))
        .collect::<HashMap<_, _>>();
    let locate = |folder: &str| {
        folders
            .get(folder.trim_end_matches(['/', '\\']))
            .copied()
            .or_else(|| projects::same(folder, &project.folder).then_some(0))
    };
    let mut groups = HashMap::<_, Vec<_>>::new();
    for row in snapshot.rows.iter().filter(|r| !r.archived) {
        if let Some(index) = locate(row.worktree_root.as_ref().unwrap_or(&row.folder)) {
            groups.entry(index).or_default().push(Link::Managed(row));
        }
    }
    for family in snapshot.families.live_groups() {
        let mut targets = BTreeSet::new();
        for member in family.members.iter().filter(|agent| !agent.saved) {
            if let Some(index) = locate(member.worktree_root.as_ref().unwrap_or(&member.folder)) {
                if family.unlinked {
                    groups
                        .entry(index)
                        .or_default()
                        .push(Link::Unlinked(member));
                } else {
                    targets.insert(index);
                }
            }
        }
        if !targets.is_empty() {
            let link = Link::Team {
                root: family.root,
                helpers: family.members.len().saturating_sub(1),
                pending: family.members.iter().any(|agent| agent.needs_input()),
                busy: family
                    .members
                    .iter()
                    .any(|agent| !agent.saved && agent.activity.as_deref() == Some("Working")),
            };
            for index in targets {
                groups.entry(index).or_default().push(link);
            }
        }
    }
    for group in groups.values_mut() {
        group.sort_by_key(|link| !link.needs_input());
    }
    groups
}
