//! The Git tab connects each local branch to its worktree and its agents.
//! Expanding an entry is read-only. Opening an agent hands off to the same
//! conversation and Git controls as the Agents page.

mod review;

use super::*;
use sovra_core::code::{
    git_map::{BranchRow, Repository},
    projects::{self, ProjectEntry},
    visible::visible,
};

/// Keep text measurement bounded even with thousands of branches.
const PAGE_SIZE: usize = 24;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Worktrees,
    Other,
}

pub(super) struct View {
    pub(super) search: Entity<InputState>,
    project: Option<String>,
    request: u64,
    error: Option<String>,
    review: review::Flow,
    filter: Filter,
    selected: Option<usize>,
    limit: usize,
}

impl View {
    pub(super) fn new(window: &mut Window, cx: &mut Context<CodeView>) -> Self {
        Self {
            search: cx
                .new(|cx| InputState::new(window, cx).placeholder("Find a branch or worktree…")),
            project: None,
            request: 0,
            error: None,
            review: review::Flow::default(),
            filter: Filter::All,
            selected: Some(0),
            limit: PAGE_SIZE,
        }
    }

    pub(super) fn reset_results(&mut self) {
        self.limit = PAGE_SIZE;
        self.selected = None;
    }
}

impl CodeView {
    pub(crate) fn show_git_map(&mut self, cx: &mut Context<Self>) {
        self.enter_agents(cx);
        self.page = Page::Git;
        self.git_map.project = None;
        cx.notify();
    }

    pub(super) fn after_project_selection(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Git {
            if !self.rail_fits() {
                self.rail_open = None;
            }
            cx.notify();
        } else {
            self.enter_agents(cx);
        }
    }

    fn request_git_map(&mut self, project: String, cx: &App) {
        let last = self
            .shell
            .upgrade()
            .and_then(|shell| {
                shell
                    .read(cx)
                    .state
                    .code
                    .git_map
                    .as_ref()
                    .map(|report| report.request)
            })
            .unwrap_or_default();
        self.git_map.request = self.git_map.request.max(last).wrapping_add(1);
        self.git_map.project = Some(project.clone());
        self.git_map.error = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Code(CodeCommand::GitMap {
                project,
                request: self.git_map.request,
            }))
            .err()
            .map(|err| err.to_string());
    }

    pub(super) fn git_map_page(
        &mut self,
        snapshot: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let outer = div()
            .id("code-git-scroll")
            .test_support()
            .role(Role::Group)
            .aria_label("Git branches and worktrees")
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll();
        let body = v_flex()
            .w_full()
            .min_w_0()
            .max_w(t.layout.page_width)
            .mx_auto()
            .p(t.space.medium)
            .gap(t.space.medium);
        let Some(project) = snapshot.projects.iter().find(|project| project.current) else {
            self.git_map.project = None;
            return outer
                .child(body.child(Self::git_project_picker(snapshot, cx)))
                .into_any_element();
        };
        // This also follows a change from the rail. A result for the old project
        // never appears under a new name, even when switching A → B → A.
        if self.git_map.project.as_ref() != Some(&project.folder) {
            self.git_map.filter = Filter::All;
            if !self.git_map.search.read(cx).value().is_empty() {
                self.git_map
                    .search
                    .update(cx, |input, cx| input.set_value("", window, cx));
            }
            self.git_map.limit = PAGE_SIZE;
            self.git_map.selected = Some(0);
            self.request_git_map(project.folder.clone(), cx);
        }
        if let Some(panel) = self.git_review(&project.folder, cx) {
            return div()
                .id("code-git-review-scroll")
                .role(Role::Group)
                .aria_label("Review Git changes")
                .test_support()
                .size_full()
                .min_h_0()
                .min_w_0()
                .overflow_y_scroll()
                .child(panel)
                .into_any_element();
        }
        let report = self
            .shell
            .upgrade()
            .and_then(|shell| shell.read(cx).state.code.git_map.clone())
            .filter(|r| r.project == project.folder && r.request == self.git_map.request);
        let label = format!("Git · {}", project_name(project));
        let folder = project.folder.clone();
        let heading = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(t.space.small)
            .child(
                div()
                    .id("code-git-heading")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(label.clone())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::PageTitle, cx)
                    .child(label),
            )
            .child(
                design::button("code-git-map-refresh", "Refresh", cx)
                    .icon(IconName::RefreshCw)
                    .accessibility_label("Refresh Git branches and worktrees")
                    .tooltip("Read the local Git information again")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.git_map.reset_results();
                        view.request_git_map(folder.clone(), cx);
                        cx.notify();
                    })),
            );
        let body = body
            .child(heading)
            .child(agents::caption(visible(&project.folder).into_owned(), cx));
        let body = if let Some(error) = &self.git_map.error {
            body.child(message(error, cx))
        } else {
            match report.as_ref().map(|r| &r.result) {
                None => body.child(message("Checking branches and worktrees…", cx)),
                Some(Err(error)) => body.child(message(error, cx)),
                Some(Ok(None)) => body.child(message("This folder doesn’t use Git yet. You can keep working here or choose a project with Git.",cx)),
                Some(Ok(Some(repo))) => body.child(self.git_overview(repo, project, snapshot, cx)),
            }
        };
        outer.child(body).into_any_element()
    }

    fn git_project_picker(snapshot: &Snapshot, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let mut body = v_flex().w_full().min_w_0().items_start().gap(t.space.small);
        if !snapshot.loaded {
            return body
                .child(message("Loading projects…", cx))
                .into_any_element();
        }
        if snapshot.projects.is_empty() {
            return body
                .child(message(
                    "Open a project folder to see its branches and worktrees here.",
                    cx,
                ))
                .child(
                    design::primary_button("code-git-new", "New project", cx)
                        .icon(IconName::FolderPlus)
                        .on_click(cx.listener(|view, _, _, cx| view.show_start(cx))),
                )
                .into_any_element();
        }
        body = body.child(message(
            "Choose a project to see its Git branches and worktrees.",
            cx,
        ));
        for (index, project) in snapshot.projects.iter().enumerate() {
            let folder = project.folder.clone();
            let name = project_name(project);
            body = body.child(
                design::button(format!("code-git-project-{index}"), "", cx)
                    .ghost()
                    .w_full()
                    .min_w_0()
                    .icon(IconName::Folder)
                    .accessibility_label(format!("Show Git for {name}"))
                    .tooltip(folder.clone())
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.choose_project(&folder, window, cx);
                    })),
            );
        }
        body.into_any_element()
    }

    fn git_overview(
        &self,
        repo: &Repository,
        project: &ProjectEntry,
        snapshot: &Snapshot,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let count = format!(
            "{} · {}",
            counted(repo.worktrees, "worktree", "worktrees"),
            counted(repo.branches, "local branch", "local branches")
        );
        let mut filters = h_flex().w_full().min_w_0().flex_wrap().gap(t.space.compact);
        for (id, label, filter) in [
            ("all", "All", Filter::All),
            ("trees", "Worktrees", Filter::Worktrees),
            ("other", "Other branches", Filter::Other),
        ] {
            let selected = self.git_map.filter == filter;
            filters = filters.child(
                design::button(format!("code-git-filter-{id}"), label, cx)
                    .small()
                    .ghost()
                    .toggled(selected)
                    .selected(selected)
                    .accessibility_label(format!("Git filter: {label}"))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.git_map.filter = filter;
                        view.git_map.reset_results();
                        cx.notify();
                    })),
            );
        }
        let mut body = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(message(&count, cx))
            .children(repo.rows.first().and_then(|row| row.branch.as_ref()).map(|target| {
                let name = visible(target);
                let hint = format!("Merge into {name} · Choose a branch below to review its changes.");
                let pull = design::button("code-git-pull", "Pull updates…", cx)
                    .tooltip("Review the remote branch before bringing updates into this project")
                    .on_click(cx.listener(|view, _, window, cx| view.begin_git_review(None, window, cx)));
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex_basis(t.layout.side_panel_width)
                            .whitespace_normal()
                            .sovra_text(TextRole::Body, cx)
                            .child(hint),
                    )
                    .child(pull)
            }))
            .child(
                Input::new(&self.git_map.search)
                    .id("code-git-search")
                    .aria_label("Find a branch or worktree")
                    .w_full(),
            )
            .child(filters);
        let query = self.git_map.search.read(cx).value().trim().to_lowercase();
        let matching = repo.rows.iter().enumerate().filter(|(_, row)| {
            let included = match self.git_map.filter {
                Filter::All => true,
                Filter::Worktrees => row.worktree.is_some(),
                Filter::Other => row.worktree.is_none(),
            };
            included
                && (query.is_empty()
                    || row
                        .branch
                        .as_ref()
                        .is_some_and(|b| b.to_lowercase().contains(&query))
                    || row
                        .worktree
                        .as_ref()
                        .is_some_and(|tree| tree.path.to_lowercase().contains(&query))
                    || row
                        .commit
                        .as_ref()
                        .is_some_and(|hash| hash.contains(&query)))
        });
        let mut section = None;
        for (shown, (index, row)) in matching.enumerate() {
            if shown == self.git_map.limit {
                body = body.child(
                    design::button("code-git-show-more", "Show more", cx).on_click(cx.listener(
                        |view, _, _, cx| {
                            view.git_map.limit += PAGE_SIZE;
                            cx.notify();
                        },
                    )),
                );
                break;
            }
            let tree = row.worktree.is_some();
            if section != Some(tree) {
                section = Some(tree);
                let heading = if tree {
                    "Worktrees"
                } else {
                    "Other local branches"
                };
                body = body.child(
                    div()
                        .pt(t.space.small)
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child(heading),
                );
            }
            let agents = snapshot
                .rows
                .iter()
                .filter(|agent| {
                    !agent.archived
                        && row.worktree.as_ref().is_some_and(|tree| {
                            projects::same(
                                agent.worktree_root.as_ref().unwrap_or(&agent.folder),
                                &tree.path,
                            ) || (index == 0 && projects::same(&agent.folder, &project.folder))
                        })
                })
                .collect::<Vec<_>>();
            let terminals = snapshot
                .terminal
                .agents
                .iter()
                .filter(|agent| !agent.saved)
                .filter(|agent| {
                    row.worktree.as_ref().is_some_and(|tree| {
                        let root = agent.worktree_root.as_ref().unwrap_or(&agent.folder);
                        projects::same(root, &tree.path)
                            || (index == 0 && projects::same(root, &project.folder))
                    })
                })
                .map(terminal_agents::Row::new)
                .collect::<Vec<_>>();
            let branch = self.git_branch(row, index, &agents, &terminals, cx);
            let destination = repo.rows.first().and_then(|entry| entry.branch.as_ref());
            if let (Some(source), Some(target)) = (&row.branch, destination)
                && source != target
                && row.commit.is_some()
            {
                let label = format!(
                    "Review merge of {} into {}",
                    visible(source),
                    visible(target)
                );
                let source = source.clone();
                body = body.child(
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
                                .flex_basis(t.layout.side_panel_width)
                                .child(branch),
                        )
                        .child(
                            design::button(format!("code-git-merge-{index}"), "Review merge", cx)
                                .accessibility_label(label.clone())
                                .tooltip(label)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.begin_git_review(Some(&source), window, cx);
                                })),
                        ),
                );
            } else {
                body = body.child(branch);
            }
        }
        if section.is_none() {
            let words = if query.is_empty() {
                "Every local branch is already in a worktree."
            } else {
                "No matches. Try another branch name or folder."
            };
            body = body.child(agents::caption(words, cx));
        }
        body.into_any_element()
    }

    fn git_branch(
        &self,
        row: &BranchRow,
        index: usize,
        agents: &[&SessionRow],
        terminals: &[terminal_agents::Row],
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let selected = self.git_map.selected == Some(index);
        let name = row.branch.as_ref().map_or_else(
            || {
                row.commit.as_ref().map_or_else(
                    || "Bare repository".to_owned(),
                    |hash| format!("Detached at {hash}"),
                )
            },
            |branch| visible(branch).into_owned(),
        );
        let mut parts = Vec::new();
        if index == 0 {
            parts.push("This project".to_owned());
        }
        if let Some(tree) = &row.worktree {
            if tree.locked {
                parts.push("Locked".to_owned());
            }
            if tree.prunable {
                parts.push("Missing folder".to_owned());
            }
            if let Some(changes) = &row.changes {
                parts.push(changes.clone());
            }
            let count = agents.len() + terminals.len();
            if count > 0 {
                parts.push(counted(count, "session", "sessions"));
            }
            if index != 0 {
                parts.push(visible(&tree.path).into_owned());
            }
        } else {
            parts.push("No worktree".to_owned());
            if !row.subject.is_empty() {
                parts.push(row.subject.clone());
            }
        }
        let line = parts.join(" · ");
        let expanded = if selected {
            "Hide details"
        } else {
            "Show details"
        };
        let button = design::button(format!("code-git-branch-{index}"), "", cx)
            .ghost()
            .w_full()
            .min_w_0()
            .h_auto()
            .py(t.space.small)
            .px(t.space.small)
            .toggled(selected)
            .selected(selected)
            .accessibility_label(format!("{expanded} for {name}. {line}"))
            .tooltip(name.clone())
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        Icon::new(if row.worktree.is_some() {
                            IconName::FolderOpen
                        } else {
                            IconName::GitBranch
                        })
                        .small(),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start()
                            .gap(t.space.compact)
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .sovra_text(TextRole::Body, cx)
                                    .child(name),
                            )
                            .child(agents::caption(line, cx).truncate()),
                    )
                    .child(
                        Icon::new(if selected {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .small(),
                    ),
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                view.git_map.selected = (!selected).then_some(index);
                cx.notify();
            }));
        let mut card = v_flex()
            .flex_1()
            .min_w_0()
            .sovra_surface(Surface::Matte, cx)
            .rounded(t.radius.card)
            .child(button);
        if selected {
            card = card.child(Self::git_details(row, index, agents, terminals, cx));
        }
        // A rail joins worktree nodes in one repository. It does not claim
        // ancestry between independent local branches.
        let node = v_flex()
            .flex_shrink_0()
            .items_center()
            .pt(t.space.medium)
            .child(Icon::new(IconName::GitCommitHorizontal).small().text_color(
                if index == 0 || selected {
                    cx.theme().link
                } else {
                    t.text_secondary
                },
            ))
            .child(div().flex_1().w(t.layout.hairline).bg(cx.theme().border));
        h_flex()
            .w_full()
            .min_w_0()
            .items_stretch()
            .gap(t.space.small)
            .child(node)
            .child(card)
            .into_any_element()
    }

    fn git_details(
        row: &BranchRow,
        index: usize,
        agents: &[&SessionRow],
        terminals: &[terminal_agents::Row],
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let mut body = v_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .p(t.space.small)
            .gap(t.space.small);
        let mut actions = h_flex().w_full().min_w_0().flex_wrap().gap(t.space.small);
        if let Some(tree) = &row.worktree {
            body = body.child(agents::caption(visible(&tree.path).into_owned(), cx));
            let path = tree.path.clone();
            actions = actions.child(copy_button(index, "path", "Copy folder path", path, cx));
        }
        if let Some(branch) = &row.branch {
            actions = actions.child(copy_button(
                index,
                "branch",
                "Copy branch",
                branch.clone(),
                cx,
            ));
        }
        if let Some(commit) = &row.commit {
            let title = if row.subject.is_empty() {
                format!("Latest commit · {commit}")
            } else {
                format!("{commit} · {}", row.subject)
            };
            body = body.child(
                agents::caption(title.clone(), cx)
                    .id(gpui_kit::SharedString::from(format!(
                        "code-git-tip-{index}"
                    )))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(title),
            );
        } else if row.branch.is_some() {
            body = body.child(agents::caption("No commits yet", cx));
        }
        if let Some(upstream) = &row.tracking {
            body = body.child(agents::caption(
                format!("Tracking {} · local snapshot", visible(upstream)),
                cx,
            ));
        }
        if row.worktree.is_some() && row.changes.is_none() {
            body = body.child(agents::caption(
                "Local file changes haven’t been checked in this folder.",
                cx,
            ));
        }
        for agent in agents {
            let id = agent.id.clone();
            let title = format!("{} · {} · {}", agent.title, agent.who, agent.state.label());
            body = body.child(
                design::button(format!("code-git-agent-{id}"), "", cx)
                    .ghost()
                    .w_full()
                    .min_w_0()
                    .icon(IconName::Bot)
                    .accessibility_label(format!("Open session {}", agent.title))
                    .tooltip(format!("Open {title}"))
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .on_click(cx.listener(move |view, _, _, cx| view.open_agent(&id, cx))),
            );
        }
        body.children(terminals.iter().map(|row| row.link("git", cx)))
            .child(actions)
            .into_any_element()
    }
}

fn project_name(project: &ProjectEntry) -> String {
    visible(project.distinct_path.as_ref().unwrap_or(&project.name)).into_owned()
}

fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn copy_button(
    index: usize,
    kind: &str,
    label: &'static str,
    value: String,
    cx: &Context<CodeView>,
) -> AnyElement {
    design::button(format!("code-git-copy-{kind}-{index}"), label, cx)
        .small()
        .icon(IconName::Copy)
        .accessibility_label(label)
        .tooltip(visible(&value).into_owned())
        .on_click(cx.listener(move |_, _, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
        }))
        .into_any_element()
}

fn message(text: &str, cx: &App) -> AnyElement {
    agents::caption(text.to_owned(), cx)
        .id("code-git-summary")
        .test_support()
        .role(Role::Status)
        .aria_label(text.to_owned())
        .into_any_element()
}
