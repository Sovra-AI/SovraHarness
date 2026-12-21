//! The active session's git strip: branch and tracking, changed files, and commit,
//! branch and new-worktree actions. Reads the shell's Code state; sends commands.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Role, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, WeakEntity, Window, div,
};
use sovra_core::{
    Command,
    code::{CodeCommand, FileState, GitFile, GitStatus, SessionGit, sovra_worktree},
};

use crate::{
    RuntimeClient, Shell,
    design::{self, SovraStyled as _, TextRole},
};

/// Changed files listed before "and N more"; the rest stay one click away in git.
const SHOWN_FILES: usize = 50;

/// Which inline form is open.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    Commit,
    Branch,
    Worktree,
}

pub(crate) struct GitPanel {
    shell: WeakEntity<Shell>,
    session: Option<String>,
    files_open: bool,
    form: Option<Form>,
    /// Removing a worktree asks once more before anything is sent.
    confirm_remove: bool,
    message: Entity<InputState>,
    /// A commit went through: the message box is emptied on the next frame (a
    /// failed commit keeps its message so it can be tried again).
    clear_message: bool,
    branch: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl GitPanel {
    pub(crate) fn new(
        shell: WeakEntity<Shell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let message = cx.new(|cx| InputState::new(window, cx).placeholder("Commit message"));
        let branch = cx.new(|cx| InputState::new(window, cx).placeholder("Branch name"));
        let subscriptions = vec![
            cx.subscribe(&message, |panel, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    panel.submit(Form::Commit, false, cx);
                }
            }),
            cx.subscribe(&branch, |panel, _, event: &InputEvent, cx| {
                if let (InputEvent::PressEnter { .. }, Some(form)) = (event, panel.form) {
                    // Enter in the branch form creates: the safe default for a new name.
                    panel.submit(form, true, cx);
                }
            }),
        ];
        Self {
            shell,
            session: None,
            files_open: false,
            form: None,
            confirm_remove: false,
            message,
            clear_message: false,
            branch,
            _subscriptions: subscriptions,
        }
    }

    /// Follows the active session; a different session closes the open form.
    pub(crate) fn show(&mut self, session_id: &str) {
        if self.session.as_deref() != Some(session_id) {
            self.session = Some(session_id.to_owned());
            self.form = None;
            self.files_open = false;
            self.confirm_remove = false;
        }
    }

    /// Whether the session's folder is a worktree Sovra created, so it can be removed.
    fn in_worktree(&self, cx: &Context<Self>) -> bool {
        let (Some(shell), Some(id)) = (self.shell.upgrade(), self.session.as_ref()) else {
            return false;
        };
        shell
            .read(cx)
            .state
            .code
            .sessions
            .iter()
            .find(|session| session.id == *id)
            .is_some_and(|session| {
                session.worktree_root.is_some()
                    || sovra_worktree(std::path::Path::new(&session.folder)).is_some()
            })
    }

    fn remove_prompt(cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(
                div()
                    .id("code-git-remove-prompt")
                    .test_support()
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .child("Remove this agent's own copy of the project and archive the agent? Work it already saved stays in the project's history, and Sovra won't remove the copy while it holds changes that are not saved yet."),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::button("code-git-remove-confirm", "Remove its own copy", cx)
                            .danger()
                            .on_click(cx.listener(|panel, _, _, cx| {
                                panel.confirm_remove = false;
                                panel.send(|session_id| CodeCommand::RemoveWorktree { session_id }, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        design::button("code-git-remove-cancel", "Keep it", cx)
                            .ghost()
                            .on_click(cx.listener(|panel, _, _, cx| {
                                panel.confirm_remove = false;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    fn git(&self, cx: &Context<Self>) -> SessionGit {
        let (Some(shell), Some(id)) = (self.shell.upgrade(), self.session.as_ref()) else {
            return SessionGit::default();
        };
        shell
            .read(cx)
            .state
            .code
            .git
            .get(id)
            .cloned()
            .unwrap_or_default()
    }

    /// The commit for `session_id` was made: the next commit starts with an empty
    /// message, so Enter cannot commit new work under the old words.
    pub(crate) fn committed(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if self.session.as_deref() == Some(session_id) {
            self.clear_message = true;
            cx.notify();
        }
    }

    fn send(&self, command: impl FnOnce(String) -> CodeCommand, cx: &mut Context<Self>) {
        if let Some(id) = self.session.clone() {
            // A closed runtime is reported by the shell's connection banner.
            let _ = cx
                .global::<RuntimeClient>()
                .0
                .send(Command::Code(command(id)));
        }
    }

    fn toggle(&mut self, form: Form, cx: &mut Context<Self>) {
        self.form = (self.form != Some(form)).then_some(form);
        self.confirm_remove = false;
        cx.notify();
    }

    /// Sends the open form. `create` picks between creating and switching a branch.
    fn submit(&mut self, form: Form, create: bool, cx: &mut Context<Self>) {
        match form {
            Form::Commit => {
                let message = self.message.read(cx).value().to_string();
                if message.trim().is_empty() {
                    return;
                }
                self.send(
                    |session_id| CodeCommand::GitCommit {
                        session_id,
                        message,
                    },
                    cx,
                );
            }
            Form::Branch | Form::Worktree => {
                let branch = self.branch.read(cx).value().trim().to_owned();
                if branch.is_empty() {
                    return;
                }
                self.send(
                    |session_id| {
                        if form == Form::Worktree {
                            CodeCommand::NewWorktree { session_id, branch }
                        } else {
                            CodeCommand::GitSwitch {
                                session_id,
                                branch,
                                create,
                            }
                        }
                    },
                    cx,
                );
            }
        }
        self.form = None;
        cx.notify();
    }

    fn summary(&self, status: &GitStatus, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let branch = status.branch.clone().unwrap_or_else(|| {
            let commit = status.commit.as_deref().unwrap_or("");
            format!("detached at {}", short(commit))
        });
        let mut tracking = Vec::new();
        if status.ahead > 0 {
            tracking.push(format!("↑{}", status.ahead));
        }
        if status.behind > 0 {
            tracking.push(format!("↓{}", status.behind));
        }
        let changed = status.files.len();
        let files_label = match (changed, status.truncated) {
            (0, _) => "No changes".to_owned(),
            (n, true) => format!("{n}+ changed"),
            (1, false) => "1 changed".to_owned(),
            (n, false) => format!("{n} changed"),
        };
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .child(Icon::new(IconName::GitBranch).text_color(t.text_secondary))
            .child(
                div()
                    .id("code-git-branch")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(format!("Branch {branch}"))
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::Body, cx)
                    .font_family(cx.theme().mono_font_family.clone())
                    .child(branch),
            )
            .children((!tracking.is_empty()).then(|| {
                div()
                    .flex_shrink_0()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(tracking.join(" "))
            }))
            .child(
                design::button("code-git-files", files_label, cx)
                    .ghost()
                    .selected(self.files_open)
                    .disabled(changed == 0)
                    .on_click(cx.listener(|panel, _, _, cx| {
                        panel.files_open = !panel.files_open;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn actions(&self, status: &GitStatus, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let removable = self.in_worktree(cx);
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.compact)
            .child(
                design::button("code-git-commit", "Commit…", cx)
                    .ghost()
                    .icon(IconName::GitCommitHorizontal)
                    .selected(self.form == Some(Form::Commit))
                    .disabled(!status.dirty() || status.conflicted())
                    .on_click(cx.listener(|panel, _, window, cx| {
                        panel.toggle(Form::Commit, cx);
                        panel
                            .message
                            .update(cx, |input, cx| input.focus(window, cx));
                    })),
            )
            .child(
                design::button("code-git-branch-action", "Branch…", cx)
                    .ghost()
                    .icon(IconName::GitBranchPlus)
                    .selected(self.form == Some(Form::Branch))
                    .on_click(cx.listener(|panel, _, window, cx| {
                        panel.toggle(Form::Branch, cx);
                        panel.branch.update(cx, |input, cx| input.focus(window, cx));
                    })),
            )
            .child(
                design::button("code-git-worktree", "New worktree…", cx)
                    .ghost()
                    .icon(IconName::FolderGit)
                    .selected(self.form == Some(Form::Worktree))
                    .on_click(cx.listener(|panel, _, window, cx| {
                        panel.toggle(Form::Worktree, cx);
                        panel.branch.update(cx, |input, cx| input.focus(window, cx));
                    })),
            )
            .children(removable.then(|| {
                design::button("code-git-remove", "Remove its own copy…", cx)
                    .ghost()
                    .icon(IconName::Trash)
                    .selected(self.confirm_remove)
                    .on_click(cx.listener(|panel, _, _, cx| {
                        panel.confirm_remove = !panel.confirm_remove;
                        panel.form = None;
                        cx.notify();
                    }))
            }))
            .child(
                design::button("code-git-refresh", "", cx)
                    .ghost()
                    .icon(IconName::RefreshCw)
                    .accessibility_label("Refresh git status")
                    .tooltip("Refresh git status")
                    .on_click(cx.listener(|panel, _, _, cx| {
                        panel.send(|session_id| CodeCommand::GitRefresh { session_id }, cx);
                    })),
            )
            .into_any_element()
    }

    fn form(&self, form: Form, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let (input, hint) = match form {
            Form::Commit => (
                Input::new(&self.message)
                    .id("code-git-message")
                    .aria_label("Commit message"),
                "Stages every change in the repository, then commits.",
            ),
            Form::Branch => (
                Input::new(&self.branch)
                    .id("code-git-branch-name")
                    .aria_label("Branch name"),
                "Create a branch from here, or switch to an existing one.",
            ),
            Form::Worktree => (
                Input::new(&self.branch)
                    .id("code-git-worktree-name")
                    .aria_label("New worktree branch name"),
                "Creates the branch in its own folder under .sovra/worktrees and opens a session there, so this session's files stay untouched.",
            ),
        };
        let mut buttons = h_flex().flex_wrap().gap(t.space.small);
        buttons = match form {
            Form::Commit => buttons.child(
                design::primary_button("code-git-commit-submit", "Commit", cx)
                    .on_click(cx.listener(|panel, _, _, cx| panel.submit(Form::Commit, false, cx))),
            ),
            Form::Branch => buttons
                .child(
                    design::primary_button("code-git-create-branch", "Create branch", cx).on_click(
                        cx.listener(|panel, _, _, cx| panel.submit(Form::Branch, true, cx)),
                    ),
                )
                .child(
                    design::button("code-git-switch-branch", "Switch", cx).on_click(
                        cx.listener(|panel, _, _, cx| panel.submit(Form::Branch, false, cx)),
                    ),
                ),
            Form::Worktree => buttons.child(
                design::primary_button("code-git-create-worktree", "Create worktree", cx).on_click(
                    cx.listener(|panel, _, _, cx| panel.submit(Form::Worktree, true, cx)),
                ),
            ),
        };
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(input.w_full())
            .child(
                div()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(hint),
            )
            .child(
                buttons.child(
                    design::button("code-git-cancel", "Cancel", cx)
                        .ghost()
                        .on_click(cx.listener(|panel, _, _, cx| {
                            panel.form = None;
                            cx.notify();
                        })),
                ),
            )
            .into_any_element()
    }

    fn files(status: &GitStatus, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let mut list = v_flex()
            .id("code-git-file-list")
            .test_support()
            .w_full()
            .min_w_0()
            // A long list scrolls in place instead of pushing the conversation away.
            .max_h(t.chat.thinking_max_height)
            .overflow_y_scroll()
            .gap(t.space.hair);
        for file in status.files.iter().take(SHOWN_FILES) {
            list = list.child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.small)
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_family(cx.theme().mono_font_family.clone())
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(state_code(file)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(cx.theme().mono_font_family.clone())
                            .sovra_text(TextRole::Caption, cx)
                            .child(match &file.original {
                                Some(original) => format!("{original} → {}", file.path),
                                None => file.path.clone(),
                            }),
                    ),
            );
        }
        let hidden = status.files.len().saturating_sub(SHOWN_FILES);
        if hidden > 0 || status.truncated {
            list = list.child(
                div()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(if status.truncated {
                        "More files changed than are listed here. Run git status for the full list."
                            .to_owned()
                    } else {
                        format!("and {hidden} more")
                    }),
            );
        }
        list.into_any_element()
    }
}

impl Render for GitPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.clear_message) {
            self.message
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        let t = design::tokens(cx);
        let git = self.git(cx);
        let mut strip = v_flex()
            .id("code-git")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small);
        match (&git.status, git.checked) {
            (_, false) => {
                strip = strip.child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child("Reading git status…"),
                );
            }
            (None, true) => {
                strip = strip.child(
                    h_flex().min_w_0().flex_wrap().gap(t.space.small).child(
                        div()
                            .id("code-git-none")
                            .test_support()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child("Not a git repository."),
                    ),
                );
            }
            (Some(status), true) => {
                strip = strip
                    .child(self.summary(status, cx))
                    .child(self.actions(status, cx));
                if self.files_open && status.dirty() {
                    strip = strip.child(Self::files(status, cx));
                }
                if let Some(form) = self.form {
                    strip = strip.child(self.form(form, cx));
                }
                if self.confirm_remove {
                    strip = strip.child(Self::remove_prompt(cx));
                }
                if status.conflicted() {
                    strip = strip.child(
                        div()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .child("Resolve the conflicted files before committing."),
                    );
                }
            }
        }
        if let Some(commit) = &git.last_commit {
            strip = strip.child(
                div()
                    .id("code-git-committed")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(format!("Committed {}", short(commit)))
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(format!("Committed {}", short(commit))),
            );
        }
        if let Some(error) = &git.error {
            strip = strip.child(
                div()
                    .id("code-git-error")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(error.clone())
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        strip
    }
}

/// Git's own two-letter code: staged then unstaged.
fn state_code(file: &GitFile) -> String {
    let code = |state: FileState| match state {
        FileState::Unchanged => '·',
        FileState::Modified => 'M',
        FileState::Added => 'A',
        FileState::Deleted => 'D',
        FileState::Renamed => 'R',
        FileState::Copied => 'C',
        FileState::TypeChanged => 'T',
        FileState::Untracked => '?',
        FileState::Conflicted => 'U',
    };
    [code(file.staged), code(file.unstaged)].iter().collect()
}

/// A commit hash as people read it.
fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}
