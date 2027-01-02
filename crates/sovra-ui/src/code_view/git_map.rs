//! Git for one project. Inspecting a branch or commit never switches the checkout.
//! Changes to the current branch always go through the separate review flow.

mod branches;
mod history;
mod links;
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
    Sessions,
}

/// A branch can stay expanded while inspecting another. Keep only the current
/// page, and discard row indexes whenever a new Git report is requested.
#[derive(Default)]
struct Details {
    files: bool,
    session_limit: usize,
}

pub(super) struct View {
    pub(super) search: Entity<InputState>,
    project: Option<String>,
    request: u64,
    error: Option<String>,
    review: review::Flow,
    filter: Filter,
    details: BTreeMap<usize, Details>,
    page: usize,
    history: bool,
    commit: Option<usize>,
    scroll: gpui_kit::ScrollHandle,
}

impl View {
    pub(super) fn new(window: &mut Window, cx: &mut Context<CodeView>) -> Self {
        Self {
            search: cx.new(|cx| {
                InputState::new(window, cx).placeholder("Find a branch, folder, session or commit…")
            }),
            project: None,
            request: 0,
            error: None,
            review: review::Flow::default(),
            filter: Filter::All,
            details: BTreeMap::new(),
            page: 0,
            history: false,
            commit: None,
            scroll: gpui_kit::ScrollHandle::new(),
        }
    }

    pub(super) fn reset_results(&mut self) {
        self.page = 0;
        self.details.clear();
    }
}

impl CodeView {
    pub(crate) fn show_git_map(&mut self, cx: &mut Context<Self>) {
        self.close_terminal_agent(cx);
        self.enter_agents(cx);
        self.page = Page::Git;
        self.git_map.project = None;
        cx.notify();
    }

    pub(super) fn after_project_selection(&mut self, cx: &mut Context<Self>) {
        // The Cockpit follows the project in front by itself.
        if matches!(self.page, Page::Git | Page::Terminal | Page::Cockpit) {
            if !self.rail_fits() {
                self.rail_open = None;
            }
            cx.notify();
        } else {
            self.enter_agents(cx);
        }
    }

    fn request_git_map(&mut self, project: String, cx: &App) {
        self.git_map.reset_results();
        self.git_map.commit = None;
        self.git_map.details.insert(0, Details::default());
        self.git_map.scroll.set_offset(gpui_kit::Point::default());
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
            .role(Role::ScrollView)
            .aria_label("Git branches, worktrees and history")
            .track_scroll(&self.git_map.scroll)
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
            .gap(t.space.medium)
            .children(self.git_map.review.progress_link(cx));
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
            self.git_map.history = false;
            self.request_git_map(project.folder.clone(), cx);
        }
        let report = self
            .shell
            .upgrade()
            .and_then(|shell| shell.read(cx).state.code.git_map.clone())
            .filter(|r| r.project == project.folder && r.request == self.git_map.request);
        let repo = report
            .as_ref()
            .and_then(|r| r.result.as_ref().ok()?.as_ref());
        if let Some(panel) = self.git_review(&project.folder, repo, cx) {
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
                design::bar_button(
                    "code-git-map-refresh",
                    "Refresh",
                    IconName::RefreshCw,
                    self.width_class == design::WidthClass::Compact,
                    cx,
                )
                .accessibility_label("Refresh Git branches and worktrees")
                .tooltip("Refresh local Git information. This does not fetch remote changes.")
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.request_git_map(folder.clone(), cx);
                    cx.notify();
                })),
            );
        let body = body.child(heading);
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
        let mut tools = h_flex()
            .max_w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.compact);
        for (id, name, icon, history) in [
            ("code-git-branches", "Branches", IconName::GitBranch, false),
            ("code-git-history", "History", IconName::GitGraph, true),
        ] {
            let selected = self.git_map.history == history;
            tools = tools.child(
                design::button(id, name, cx)
                    .icon(icon)
                    .ghost()
                    .selected(selected)
                    .toggled(selected)
                    .accessibility_label(format!("Show Git {name}"))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.git_map.history = history;
                        view.git_map.scroll.set_offset(gpui_kit::Point::default());
                        cx.notify();
                    })),
            );
        }
        let panel = if self.git_map.history {
            self.git_history(repo, cx)
        } else {
            self.git_branches(repo, project, snapshot, cx)
        };
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .child(tools)
                    .child(div().min_w_0().max_w_full().child(message(&count, cx))),
            )
            .children(checkout_scope(repo, &project.folder, cx))
            .child(panel)
            .into_any_element()
    }
}

/// A project can be one folder inside a larger repository. Git's file names,
/// status and integration operations all refer to the whole checkout.
fn checkout_scope(repo: &Repository, project: &str, cx: &App) -> Option<AnyElement> {
    let root = &repo.rows.first()?.worktree.as_ref()?.path;
    if projects::same(root, project) {
        return None;
    }
    Some(note(
        "code-git-scope".into(),
        format!(
            "Git covers the whole checkout at {}. Pulls and merges can change files outside this folder.",
            visible(root)
        ),
        cx,
    ))
}

fn short(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

/// A text equivalent is always present, including for long, wrapped paths.
fn note(id: String, text: String, cx: &App) -> AnyElement {
    agents::caption(text.clone(), cx)
        .id(gpui_kit::SharedString::from(id))
        .test_support()
        .role(Role::Note)
        .aria_label(text)
        .into_any_element()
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
    use gpui_kit::component::{WindowExt as _, notification::Notification};
    let feedback = match kind {
        "branch" => "Branch name copied",
        "path" => "Folder path copied",
        _ => "Commit ID copied",
    };
    design::button(format!("code-git-copy-{kind}-{index}"), label, cx)
        .small()
        .icon(IconName::Copy)
        .accessibility_label(label)
        .tooltip(visible(&value).into_owned())
        .on_click(cx.listener(move |_, _, window, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
            window.push_notification(Notification::info(feedback), cx);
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
