//! An overview of the places people can work independently. Only the
//! selected checkout can receive a pull or merge, even when the list is filtered.
use super::*;
use design::FitsPane as _;
use links::Link;
use sovra_core::code::{
    FileState, GitFile,
    board::folder_name,
    git_map::{Tracking, TrackingKind},
};

const SESSION_PREVIEW: usize = 3;

fn branch_name(row: &BranchRow) -> String {
    if let Some(name) = &row.branch {
        visible(name).into_owned()
    } else {
        row.commit.as_deref().map_or_else(
            || "Bare repository".to_owned(),
            |id| format!("Detached at {}", short(id)),
        )
    }
}

fn tracking_line(tracking: &Tracking) -> String {
    let upstream = visible(&tracking.upstream);
    let upstream = match tracking.kind {
        TrackingKind::Local => format!("Local branch · {upstream}"),
        TrackingKind::Remote | TrackingKind::Other => upstream.into_owned(),
    };
    if tracking.gone {
        format!("{upstream} · No local record")
    } else if tracking.ahead == 0 && tracking.behind == 0 {
        format!("{upstream} · No known differences")
    } else if tracking.kind == TrackingKind::Remote {
        format!(
            "{upstream} · {} outgoing · {} incoming",
            tracking.ahead, tracking.behind
        )
    } else {
        format!(
            "{upstream} · {} ahead · {} behind",
            tracking.ahead, tracking.behind
        )
    }
}

fn match_row(
    row: &BranchRow,
    links: &[Link<'_>],
    filter: Filter,
    query: &str,
    full_commit: bool,
) -> bool {
    let included = match filter {
        Filter::All => true,
        Filter::Sessions => !links.is_empty(),
        Filter::Worktrees => row.worktree.is_some(),
        Filter::Other => row.worktree.is_none(),
    };
    if full_commit {
        // History's “See branches” action searches by object ID. A message
        // mentioning a commit is not another checkout pointing to that tip.
        return included && row.commit.as_deref() == Some(query);
    }
    included
        && (query.is_empty()
            || row
                .branch
                .as_ref()
                .is_some_and(|b| b.to_lowercase().contains(query))
            || row
                .worktree
                .as_ref()
                .is_some_and(|w| w.path.to_lowercase().contains(query))
            || row.commit.as_ref().is_some_and(|id| id.contains(query))
            || row.subject.to_lowercase().contains(query)
            || links.iter().any(|link| link.matches(query)))
}

impl CodeView {
    pub(super) fn git_branches(
        &self,
        repo: &Repository,
        project: &ProjectEntry,
        snapshot: &Snapshot,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let target = repo.rows.first().and_then(|r| r.branch.as_deref());
        let groups = links::by_worktree(repo, project, snapshot);
        let links = |i: usize| groups.get(&i).map_or(&[][..], Vec::as_slice);
        let query = self.git_map.search.read(cx).value().trim().to_lowercase();
        let full_commit =
            matches!(query.len(), 40 | 64) && query.bytes().all(|c| c.is_ascii_hexdigit());
        let mut filters = h_flex()
            .max_w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.compact);
        for (id, label, filter) in [
            ("all", "All", Filter::All),
            ("sessions", "With sessions", Filter::Sessions),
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
        // Searching titles from another app can reveal information even when
        // the matching row is closed. Apply the same privacy boundary as the link.
        let filters = if !query.is_empty() && groups.values().flatten().any(|link| link.private()) {
            filters
                .id("code-private-git-query")
                .test_support()
                .role(Role::Group)
                .aria_label("Private session search")
                .into_any_element()
        } else {
            filters.into_any_element()
        };
        let mut body = v_flex().w_full().min_w_0().gap(t.space.small).child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .child(
                    div().prefer_width(t.layout.card_min_width).child(
                        Input::new(&self.git_map.search)
                            .id("code-git-search")
                            .aria_label("Find a branch, folder, session or commit")
                            .cleanable(true)
                            .w_full(),
                    ),
                )
                .child(filters),
        );

        // Keep the selected project first. Among its linked folders put the
        // ones with sessions first, preserving Git's order within each group.
        let mut rows = repo
            .rows
            .iter()
            .enumerate()
            .take(repo.worktrees)
            .filter(|(i, row)| match_row(row, links(*i), self.git_map.filter, &query, full_commit))
            .collect::<Vec<_>>();
        rows.sort_by_key(|(i, _)| (*i != 0, links(*i).is_empty()));
        rows.extend(
            repo.rows
                .iter()
                .enumerate()
                .skip(repo.worktrees)
                .filter(|(_, row)| match_row(row, &[], self.git_map.filter, &query, full_commit)),
        );
        if rows.is_empty() {
            let words = if !query.is_empty() {
                "No matches. Try another name or choose All."
            } else if self.git_map.filter == Filter::Sessions {
                "No sessions are open in these folders. Choose All to see every branch."
            } else {
                "Every local branch is already in a worktree."
            };
            return body.child(agents::caption(words, cx)).into_any_element();
        }
        let pages = rows.len().div_ceil(PAGE_SIZE);
        let page = self.git_map.page.min(pages - 1);
        let mut group = None;
        for &(index, row) in rows.iter().skip(page * PAGE_SIZE).take(PAGE_SIZE) {
            let section = if index == 0 {
                ""
            } else if row.worktree.is_some() {
                "Worktrees · Separate folders"
            } else {
                "Other local branches"
            };
            if !section.is_empty() && group != Some(section) {
                group = Some(section);
                body = body.child(
                    div()
                        .pt(t.space.compact)
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child(section),
                );
            }
            body = body.child(self.branch_card(row, index, target, links(index), &query, cx));
        }
        if pages > 1 {
            let mut nav = h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .flex_wrap()
                .gap(t.space.small)
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .child(format!("Page {} of {pages}", page + 1)),
                );
            for (id, label, next) in [
                ("code-git-previous", "Previous", page.checked_sub(1)),
                (
                    "code-git-show-more",
                    "Next",
                    (page + 1 < pages).then_some(page + 1),
                ),
            ] {
                nav = nav.child(
                    design::button(id, label, cx)
                        .disabled(next.is_none())
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if let Some(next) = next {
                                view.git_map.reset_results();
                                view.git_map.page = next;
                                view.git_map.scroll.set_offset(gpui_kit::Point::default());
                                cx.notify();
                            }
                        })),
                );
            }
            body = body.child(nav);
        }
        body.into_any_element()
    }

    fn branch_card(
        &self,
        row: &BranchRow,
        index: usize,
        target: Option<&str>,
        links: &[Link<'_>],
        query: &str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let name = branch_name(row);
        let details = self.git_map.details.get(&index);
        let selected = details.is_some();
        let status = summary(row, index, links);
        let tracking = row.tracking.as_ref().map(tracking_line);
        let action = if selected {
            "Hide details"
        } else {
            "Show details"
        };
        let mut label = format!("{action} for {name}. {status}");
        if let Some(text) = &tracking {
            label.push_str(" · ");
            label.push_str(text);
        }
        let (icon, tone) = if index == 0 {
            (IconName::GitBranch, t.tiles.categories[0])
        } else if row.worktree.is_some() {
            (IconName::FolderOpen, t.tiles.categories[1])
        } else {
            (IconName::GitBranch, t.tiles.neutral)
        };
        let mut title = div()
            .w_full()
            .min_w_0()
            .sovra_text(TextRole::SectionTitle, cx);
        title = if selected {
            title.whitespace_normal()
        } else {
            title.truncate()
        };
        let mut description = v_flex()
            .flex_1()
            .min_w_0()
            .items_start()
            .gap(t.space.hair)
            .child(title.child(name.clone()))
            .child(agents::caption(status, cx));
        if let Some(text) = tracking {
            description = description.child(agents::caption(text, cx));
        }
        let button = design::button(format!("code-git-branch-{index}"), "", cx)
            .ghost()
            .w_full()
            .min_w_0()
            .h_auto()
            .py(t.space.small)
            .px(t.space.small)
            .toggled(selected)
            .selected(selected)
            .accessibility_label(label)
            .tooltip(name)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .justify_center()
                            .items_center()
                            .size(t.layout.navigation_height)
                            .rounded(t.radius.input)
                            .bg(tone.background)
                            .child(Icon::new(icon).small().text_color(tone.foreground)),
                    )
                    .child(description)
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
                if selected {
                    view.git_map.details.remove(&index);
                } else {
                    view.git_map.details.insert(index, Details::default());
                }
                cx.notify();
            }));
        let mut card = v_flex()
            .w_full()
            .min_w_0()
            .sovra_surface(Surface::Matte, cx)
            .child(button);
        if let Some(details) = details {
            let mut body = v_flex()
                .w_full()
                .min_w_0()
                .p(t.space.small)
                .items_start()
                .gap(t.space.small);
            if let Some(tree) = &row.worktree {
                body = body.child(agents::caption(visible(&tree.path).into_owned(), cx));
            }
            if let Some(commit) = &row.commit {
                let id = short(commit);
                let tip = if row.subject.is_empty() {
                    format!("Latest commit · {id}")
                } else {
                    format!("{id} · {}", row.subject)
                };
                body = body.child(note(format!("code-git-tip-{index}"), tip, cx));
            } else if row.branch.is_some() {
                body = body.child(agents::caption("No commits yet", cx));
            }
            if let Some(text) = explanation(row, index) {
                body = body.child(agents::caption(text, cx));
            }
            if let (Some(source), Some(target)) = (&row.branch, target)
                && source != target
                && row.commit.is_some()
            {
                body = body.child(note(
                    format!("code-git-destination-{index}"),
                    format!("Merge destination · {}", visible(target)),
                    cx,
                ));
            }
            body = body.child(branch_actions(
                row,
                index,
                target,
                details,
                self.git_map.review.updating().is_some(),
                cx,
            ));
            if details.files
                && let Some(status) = &row.status
            {
                for (i, file) in status.files.iter().enumerate() {
                    body = body.child(note(
                        format!("code-git-path-{index}-{i}"),
                        file_description(file),
                        cx,
                    ));
                }
                if status.truncated {
                    body = body.child(agents::caption(
                        "More files changed. Open the folder in Git for the full list.",
                        cx,
                    ));
                }
            }
            if !links.is_empty() {
                body = body.child(session_buttons(
                    index,
                    links,
                    query,
                    details.session_limit,
                    cx,
                ));
            }
            card = card.child(body);
        }
        card.into_any_element()
    }
}

fn summary(row: &BranchRow, index: usize, links: &[Link<'_>]) -> String {
    let mut parts = Vec::new();
    if index == 0 {
        parts.push(
            if row.branch.is_some() {
                "Current branch"
            } else {
                "Current folder"
            }
            .to_owned(),
        );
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
        let helpers = links
            .iter()
            .filter(|l| matches!(l, Link::Unlinked(_)))
            .count();
        if helpers < links.len() {
            parts.push(counted(links.len() - helpers, "session", "sessions"));
        }
        if helpers > 0 {
            parts.push(counted(helpers, "unlinked helper", "unlinked helpers"));
        }
        if links.iter().any(|l| l.needs_input()) {
            parts.push("Needs you".to_owned());
        }
        if index != 0 || parts.is_empty() {
            parts.push(visible(folder_name(&tree.path)).into_owned());
        }
    } else {
        parts.push("No worktree".to_owned());
        if !row.subject.is_empty() {
            parts.push(row.subject.clone());
        }
    }
    parts.join(" · ")
}

fn explanation(row: &BranchRow, index: usize) -> Option<&'static str> {
    if index == 0 && row.branch.is_none() {
        return Some(
            "This folder has no active branch. Open a project on a branch to merge changes.",
        );
    }
    if row.status.as_ref().is_some_and(|s| s.conflicted()) {
        return Some("Resolve conflicts in this folder before combining changes.");
    }
    if row.worktree.is_some() && row.changes.is_none() {
        return Some("Local file changes haven’t been checked in this folder.");
    }
    if row.status.as_ref().is_some_and(|s| s.dirty()) {
        return Some(if index == 0 {
            "Commit or set aside your changed files before pulling or merging into this branch."
        } else {
            "Only committed changes can be merged. Uncommitted files stay in this folder."
        });
    }
    match &row.tracking {
        Some(t) if t.gone && t.kind == TrackingKind::Remote && index == 0 => Some(
            "This computer has no copy of the tracked branch. Review a pull to try downloading it.",
        ),
        Some(t) if t.gone => Some("Git can’t find the tracked branch in its local records."),
        Some(t) if t.kind == TrackingKind::Local && index == 0 => Some(
            "This branch tracks another local branch. Review a merge from that branch to bring in its commits.",
        ),
        Some(t) if t.kind == TrackingKind::Local => {
            Some("This comparison is with another branch on this computer.")
        }
        Some(t) if t.kind == TrackingKind::Other => {
            Some("This branch uses a custom tracking setup. Use Git to update it.")
        }
        Some(t) if t.ahead > 0 && t.behind > 0 => Some(
            "Both branches have new commits in local Git records. If they still differ after downloading, pull will stop before combining changes.",
        ),
        Some(t) if t.ahead > 0 || t.behind > 0 => Some(
            "Outgoing commits are local. Incoming commits are on the tracked branch. Counts use local Git records.",
        ),
        Some(_) => Some("This comparison uses local Git records."),
        None if index == 0 => Some("No upstream set. Link a remote branch in Git to pull updates."),
        None => None,
    }
}

fn branch_actions(
    row: &BranchRow,
    index: usize,
    target: Option<&str>,
    details: &Details,
    updating: bool,
    cx: &Context<CodeView>,
) -> AnyElement {
    let t = design::tokens(cx);
    let mut actions = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.small);
    if row.status.as_ref().is_some_and(|status| status.dirty()) {
        actions = actions.child(
            design::button(
                format!("code-git-changes-{index}"),
                if details.files {
                    "Hide files"
                } else {
                    "Changed files"
                },
                cx,
            )
            .icon(IconName::FileDiff)
            .small()
            .toggled(details.files)
            .selected(details.files)
            .on_click(cx.listener(move |view, _, _, cx| {
                if let Some(info) = view.git_map.details.get_mut(&index) {
                    info.files = !info.files;
                    cx.notify();
                }
            })),
        );
    }
    if index == 0
        && row.branch.is_some()
        && row
            .tracking
            .as_ref()
            .is_some_and(|t| t.kind == TrackingKind::Remote)
    {
        actions = actions.child(
            design::button("code-git-pull", "Review pull", cx)
                .icon(IconName::ArrowDown)
                .disabled(updating)
                .small()
                .tooltip("Check the destination before bringing in remote updates")
                .on_click(
                    cx.listener(|view, _, window, cx| view.begin_git_review(None, window, cx)),
                ),
        );
    } else if let (Some(source), Some(target)) = (&row.branch, target)
        && source != target
        && row.commit.is_some()
    {
        let label = format!(
            "Review merge of {} into {}",
            visible(source),
            visible(target)
        );
        let source = source.clone();
        actions = actions.child(
            design::button(format!("code-git-merge-{index}"), "Review merge", cx)
                .icon(IconName::GitMerge)
                .disabled(updating)
                .small()
                .accessibility_label(label.clone())
                .tooltip(label)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.begin_git_review(Some(&source), window, cx);
                })),
        );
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
    if let Some(tree) = &row.worktree {
        actions = actions.child(copy_button(
            index,
            "path",
            "Copy path",
            tree.path.clone(),
            cx,
        ));
    }
    actions.into_any_element()
}

fn session_buttons(
    index: usize,
    links: &[Link<'_>],
    query: &str,
    limit: usize,
    cx: &Context<CodeView>,
) -> AnyElement {
    let t = design::tokens(cx);
    let mut body = v_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .border_t_1()
        .border_color(cx.theme().border)
        .pt(t.space.small)
        .child(
            div()
                .sovra_text(TextRole::Caption, cx)
                .child("Sessions in this folder"),
        );
    let mut order = links.to_vec();
    if !query.is_empty() {
        order.sort_by_key(|l| !l.matches(query));
    }
    let limit = limit.max(SESSION_PREVIEW);
    body = body.children(
        order
            .into_iter()
            .take(limit)
            .map(|link| link.button(index, cx)),
    );
    if links.len() > limit {
        body = body.child(
            design::button(
                format!("code-git-more-sessions-{index}"),
                "More sessions",
                cx,
            )
            .small()
            .ghost()
            .on_click(cx.listener(move |view, _, _, cx| {
                if let Some(info) = view.git_map.details.get_mut(&index) {
                    info.session_limit = limit + PAGE_SIZE;
                    cx.notify();
                }
            })),
        );
    }
    body.into_any_element()
}

/// Explain both sides when a file has been edited again after staging.
fn file_description(file: &GitFile) -> String {
    let state = |kind: FileState| match kind {
        FileState::Unchanged => "Unchanged",
        FileState::Modified => "Modified",
        FileState::Added => "Added",
        FileState::Deleted => "Deleted",
        FileState::Renamed => "Renamed",
        FileState::Copied => "Copied",
        FileState::TypeChanged => "Type changed",
        FileState::Untracked => "Untracked",
        FileState::Conflicted => "Conflict",
    };
    let label = match (file.staged, file.unstaged) {
        (FileState::Conflicted, _) | (_, FileState::Conflicted) => "Conflict".to_owned(),
        (_, FileState::Untracked) => "Untracked".to_owned(),
        (FileState::Unchanged, b) => format!("Unstaged · {}", state(b)),
        (a, FileState::Unchanged) => format!("Staged · {}", state(a)),
        (a, b) => format!("Staged · {} · Unstaged · {}", state(a), state(b)),
    };
    let path = visible(&file.path);
    if let Some(old) = &file.original {
        format!("{label} · {} → {path}", visible(old))
    } else {
        format!("{label} · {path}")
    }
}
