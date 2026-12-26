//! The active session's git, in two parts of More. **Saving your work** says whether
//! everything is saved and offers a checkpoint (a commit) or a separate try (a new
//! branch), in plain words. Under **Advanced**: the branch and its tracking, changing
//! branch, a new worktree, removing an agent's own copy and checking again. Reads the
//! shell's Code state; sends commands.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, WeakEntity,
    Window, div,
};
use sovra_core::{
    Command,
    code::{CodeCommand, FileState, GitFile, GitStatus, SessionGit, more, sovra_worktree},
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
    /// A new branch here, named in the person's own words.
    Try,
    Branch,
    Worktree,
}

/// Which part of More a panel shows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    /// Saving your work: whether it is saved, a checkpoint, a separate try.
    Everyday,
    /// The branch and the rest of git, under Advanced.
    Advanced,
}

pub(crate) struct GitPanel {
    part: Part,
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
    /// The area around the box of the open form, for when the box itself is no safe place for
    /// the keyboard.
    box_area: FocusHandle,
    /// A try this panel started: the session, the line of work it left and the
    /// try's name, so **Go back to the saved work** is offered in plain sight.
    tried: Option<(String, String, String)>,
    _subscriptions: Vec<Subscription>,
}

impl GitPanel {
    pub(crate) fn new(
        shell: WeakEntity<Shell>,
        part: Part,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let message =
            cx.new(|cx| InputState::new(window, cx).placeholder("What changed, in a few words"));
        let branch = cx.new(|cx| {
            InputState::new(window, cx).placeholder(match part {
                Part::Everyday => "For example: new colours",
                Part::Advanced => "Branch name",
            })
        });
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
            part,
            shell,
            session: None,
            files_open: false,
            form: None,
            confirm_remove: false,
            message,
            clear_message: false,
            branch,
            box_area: cx.focus_handle(),
            tried: None,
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
                    .child("Remove this session's own copy of the project and archive the session? Work it already saved stays in the project's history, and Sovra won't remove the copy while it holds changes that are not saved yet."),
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

    /// Opens the form, with the keyboard in its box, or puts it away again. The box still has
    /// the words of a form that was put away, and a person may press Enter twice. So with words
    /// in it the area around it gets the keyboard then: Enter there sends nothing.
    fn toggle(&mut self, form: Form, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_remove = false;
        cx.notify();
        if self.form == Some(form) {
            // The keyboard stays on the button.
            self.form = None;
            return;
        }
        self.form = Some(form);
        let input = self.input(form).read(cx);
        let waiting = !input.value().trim().is_empty();
        let field = input.focus_handle(cx);
        let by_key = self
            .shell
            .upgrade()
            .is_some_and(|shell| shell.read(cx).keyboard.by_key());
        if waiting && by_key {
            self.box_area.focus(window, cx);
        } else {
            field.focus(window, cx);
        }
    }

    /// The box of a form.
    fn input(&self, form: Form) -> &Entity<InputState> {
        match form {
            Form::Commit => &self.message,
            Form::Try | Form::Branch | Form::Worktree => &self.branch,
        }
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
            Form::Try => {
                let Some(branch) = more::try_branch_name(self.branch.read(cx).value().as_ref())
                else {
                    return;
                };
                let from = self.git(cx).status.and_then(|status| status.branch);
                self.tried = self
                    .session
                    .clone()
                    .zip(from)
                    .map(|(session, from)| (session, from, branch.clone()));
                self.send(
                    |session_id| CodeCommand::GitSwitch {
                        session_id,
                        branch,
                        create: true,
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

    /// Whether everything is saved; when not, a button that lists what changed.
    fn saved_line(&self, status: &GitStatus, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let changed = status.files.len();
        let words = more::saved_summary(changed, status.truncated);
        if changed == 0 {
            return h_flex()
                .id("code-git-files")
                .test_support()
                .role(Role::Status)
                .aria_label(words.clone())
                .min_w_0()
                .gap(t.space.small)
                .items_center()
                .child(Icon::new(IconName::CircleCheck).text_color(t.text_secondary))
                .child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Body, cx)
                        .child(words),
                )
                .into_any_element();
        }
        // At its own width, at the start of the line, like the status it replaces.
        let button = design::button("code-git-files", words.clone(), cx)
            .ghost()
            .icon(if self.files_open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .selected(self.files_open)
            .accessibility_label(if self.files_open {
                format!("{words}. Hide which")
            } else {
                format!("{words}. Show which")
            })
            .on_click(cx.listener(|panel, _, _, cx| {
                panel.files_open = !panel.files_open;
                cx.notify();
            }));
        h_flex().min_w_0().child(button).into_any_element()
    }

    /// The branch, and how far it is ahead of or behind the one it follows.
    fn branch_line(status: &GitStatus, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let branch = status.branch.as_deref().map_or_else(
            || {
                format!(
                    "Detached at {}",
                    short(status.commit.as_deref().unwrap_or_default())
                )
            },
            |name| sovra_core::code::visible::visible(name).into_owned(),
        );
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
            .children(status.tracking_label().map(|tracking| {
                div()
                    .id("code-git-tracking")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(tracking.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(tracking)
            }))
            .into_any_element()
    }

    /// While a try this panel started is open: what is happening, and the way back.
    fn way_back(&self, status: &GitStatus, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let (session, from, name) = self.tried.as_ref()?;
        if self.session.as_deref() != Some(session.as_str())
            || status.branch.as_deref() != Some(name.as_str())
        {
            return None;
        }
        let mut words = more::trying(name);
        if status.dirty() {
            words.push_str(
                " Save a checkpoint before going back, so these changes stay on this branch.",
            );
        }
        let from = from.clone();
        Some(
            v_flex()
                .id("code-git-trying")
                .test_support()
                .role(Role::Status)
                .aria_label(words.clone())
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.compact)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(words),
                )
                .child(
                    design::button("code-git-go-back", more::GO_BACK_FROM_TRY, cx)
                        .icon(IconName::Undo2)
                        .disabled(status.dirty())
                        .tooltip(format!("Switch this folder back to {from}"))
                        .on_click(cx.listener(move |panel, _, _, cx| {
                            let branch = from.clone();
                            panel.send(
                                |session_id| CodeCommand::GitSwitch {
                                    session_id,
                                    branch,
                                    create: false,
                                },
                                cx,
                            );
                            // Keep the way back available if the switch fails.
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    /// Save a checkpoint and try an idea on a branch in the same folder.
    fn everyday_actions(&self, status: &GitStatus, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let can_save = status.dirty() && !status.conflicted();
        let save = design::button("code-git-commit", more::SAVE_CHECKPOINT, cx)
            .icon(IconName::GitCommitHorizontal)
            .selected(self.form == Some(Form::Commit))
            .disabled(!can_save)
            .tooltip(if can_save {
                "Keep every change made so far, so you can come back to this point"
            } else {
                "Nothing new to save yet"
            })
            .on_click(cx.listener(|panel, _, window, cx| {
                panel.toggle(Form::Commit, window, cx);
            }));
        let save = if can_save {
            save.primary()
        } else {
            save.ghost()
        };
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.small)
            .child(save)
            .child(
                design::button("code-git-try", more::TRY_SEPARATELY, cx)
                    .ghost()
                    .icon(IconName::GitBranchPlus)
                    .selected(self.form == Some(Form::Try))
                    .tooltip("Create a new branch in this folder for everyone working here")
                    .on_click(cx.listener(|panel, _, window, cx| {
                        panel.toggle(Form::Try, window, cx);
                    })),
            )
            .into_any_element()
    }

    /// Changing branch, a new worktree, removing its own copy and checking again.
    fn advanced_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let removable = self.in_worktree(cx);
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.compact)
            .child(
                design::button("code-git-branch-action", "Change branch…", cx)
                    .ghost()
                    .icon(IconName::GitBranch)
                    .selected(self.form == Some(Form::Branch))
                    .tooltip("Create a branch here, or switch to one that exists")
                    .on_click(cx.listener(|panel, _, window, cx| {
                        panel.toggle(Form::Branch, window, cx);
                    })),
            )
            .child(
                design::button("code-git-worktree", "New worktree…", cx)
                    .ghost()
                    .icon(IconName::FolderGit)
                    .selected(self.form == Some(Form::Worktree))
                    .tooltip("A new session in its own copy of the project, on a new branch")
                    .on_click(cx.listener(|panel, _, window, cx| {
                        panel.toggle(Form::Worktree, window, cx);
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
                design::button("code-git-refresh", "Check again", cx)
                    .ghost()
                    .icon(IconName::RefreshCw)
                    .accessibility_label("Check again: refresh what is saved and the branch")
                    .tooltip("Read the project's git status again")
                    .on_click(cx.listener(|panel, _, _, cx| {
                        panel.send(|session_id| CodeCommand::GitRefresh { session_id }, cx);
                    })),
            )
            .into_any_element()
    }

    fn form(&self, form: Form, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let (field, area, label, hint) = match form {
            Form::Commit => (
                "code-git-message",
                "code-git-message-area",
                "What changed, in a few words",
                "Saves every changed file in this project as a checkpoint you can come back to.",
            ),
            Form::Try => (
                "code-git-try-name",
                "code-git-try-area",
                "Name for this try",
                more::TRY_HINT,
            ),
            Form::Branch => (
                "code-git-branch-name",
                "code-git-branch-area",
                "Branch name",
                "Create a branch from here, or switch to an existing one.",
            ),
            Form::Worktree => (
                "code-git-worktree-name",
                "code-git-worktree-area",
                "New worktree branch name",
                "Creates the branch in its own folder under .sovra/worktrees and opens a session there, so this session's files stay untouched.",
            ),
        };
        let mut buttons = h_flex().flex_wrap().gap(t.space.small);
        buttons = match form {
            Form::Commit => buttons.child(
                design::primary_button("code-git-commit-submit", "Save checkpoint", cx)
                    .on_click(cx.listener(|panel, _, _, cx| panel.submit(Form::Commit, false, cx))),
            ),
            Form::Try => buttons.child(
                design::primary_button("code-git-try-submit", "Start this try", cx)
                    .on_click(cx.listener(|panel, _, _, cx| panel.submit(Form::Try, true, cx))),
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
            .child(
                div()
                    .id(area)
                    .test_support()
                    .map(|this| {
                        let name = self.box_area.is_focused(window).then_some(label);
                        crate::keyboard::around_box(this, &self.box_area, name, self.input(form))
                    })
                    .w_full()
                    .min_w_0()
                    .child(
                        Input::new(self.input(form))
                            .id(field)
                            .aria_label(label)
                            .w_full(),
                    ),
            )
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
            .id(match self.part {
                Part::Everyday => "code-git",
                Part::Advanced => "code-git-advanced",
            })
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.small);
        if self.part == Part::Advanced {
            // Only a project that keeps checkpoints has branches to show.
            if let (Some(status), true) = (&git.status, git.checked) {
                strip = strip
                    .child(Self::branch_line(status, cx))
                    .child(self.advanced_actions(cx));
                if let Some(form @ (Form::Branch | Form::Worktree)) = self.form {
                    strip = strip.child(self.form(form, window, cx));
                }
                if self.confirm_remove {
                    strip = strip.child(Self::remove_prompt(cx));
                }
            }
            return strip;
        }
        match (&git.status, git.checked) {
            (_, false) if git.error.is_some() => {
                strip = strip.child(
                    design::button("code-git-retry", "Check again", cx)
                        .ghost()
                        .icon(IconName::RefreshCw)
                        .on_click(cx.listener(|panel, _, _, cx| {
                            panel.send(|session_id| CodeCommand::GitRefresh { session_id }, cx);
                        })),
                );
            }
            (_, false) => {
                strip = strip.child(
                    div()
                        .id("code-git-checking")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(CHECKING)
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(CHECKING),
                );
            }
            (None, true) => {
                strip = strip.child(
                    div()
                        .id("code-git-none")
                        .test_support()
                        .role(Role::Note)
                        .aria_label(NO_CHECKPOINTS)
                        .whitespace_normal()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(NO_CHECKPOINTS),
                );
            }
            (Some(status), true) => {
                strip = strip
                    .child(self.saved_line(status, cx))
                    .children(self.way_back(status, cx))
                    .child(self.everyday_actions(status, cx));
                if self.files_open && status.dirty() {
                    strip = strip.child(Self::files(status, cx));
                }
                if let Some(form @ (Form::Commit | Form::Try)) = self.form {
                    strip = strip.child(self.form(form, window, cx));
                }
                if status.conflicted() {
                    strip = strip.child(
                        div()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .child("Some files have clashing changes. Settle them before saving a checkpoint."),
                    );
                }
            }
        }
        if let Some(commit) = &git.last_commit {
            // The code names the checkpoint for people who look it up elsewhere;
            // it is a detail, not part of the news.
            let details = format!("Its code is {}", short(commit));
            strip = strip.child(
                div()
                    .id("code-git-committed")
                    .test_support()
                    .role(Role::Status)
                    .aria_label("Checkpoint saved")
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(details.clone())
                            .build(window, cx)
                    })
                    .child("Checkpoint saved"),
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

/// Said until git has answered for this project.
const CHECKING: &str = "Checking whether your work is saved…";

/// Said when the project's folder is not a git repository.
const NO_CHECKPOINTS: &str =
    "This folder doesn't keep checkpoints, so there is nothing to save here.";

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
