//! A local terminal for a project or one of its managed checkouts. Selecting a
//! different project never sends input to the previous project's shell.

use super::*;
use gpui_kit::component::tooltip::Tooltip;
use sovra_core::code::{
    console::project_key,
    projects::{self, ProjectEntry},
    visible::visible,
};

#[derive(Default)]
pub(in crate::code_view) struct TerminalPage {
    /// A project with no selected session uses its own shell, even before it has
    /// a first session. Only the explicit choice is remembered across pages.
    checkout: HashMap<String, String>,
    choosing: Option<String>,
    /// The session this page was opened from, to go back to.
    from: Option<String>,
    opening: Option<(String, u32)>,
    question: Option<Question>,
}

struct Question {
    id: String,
    number: u32,
    action: Action,
}

enum Action {
    End,
    // The exact bounded paste the person requested. A clipboard change while
    // the question is open must never change what reaches the shell.
    Paste(String),
}

impl TerminalPage {
    fn question(&self, id: &str, number: u32) -> Option<&Action> {
        self.question
            .as_ref()
            .filter(|question| question.id == id && question.number == number)
            .map(|question| &question.action)
    }

    pub(super) fn guard_input(&mut self, id: &str, number: u32, key: &str) -> bool {
        if self.question(id, number).is_none() {
            return false;
        }
        if key == "escape" {
            self.question = None;
        }
        true
    }

    pub(super) fn confirm_paste(&mut self, id: &str, number: u32, data: String) {
        self.question = Some(Question {
            id: id.to_owned(),
            number,
            action: Action::Paste(data),
        });
    }
}

impl CodeView {
    pub(in crate::code_view) fn show_terminal_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if crate::remote_control_view::decline_phone_action("Open Terminal on the computer.", cx) {
            return;
        }
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let state = &shell.read(cx).state.code;
        let project = state.current_project().filter(|_| !state.all_projects());
        // Entering from a conversation follows that exact checkout. Else keep
        // the person's explicit choice, never the most recently updated session.
        let target = project.map(|project| {
            let active = state
                .active_session()
                .filter(|session| self.page == Page::Session && state.is_here(&session.id));
            let previous = self.terminal_page.checkout.get(&project).filter(|id| {
                state
                    .sessions
                    .iter()
                    .any(|session| session.id == **id && !session.archived && state.is_here(id))
            });
            let id = active
                .map(|session| &session.id)
                .or(previous)
                .cloned()
                .unwrap_or_else(|| project_key(&project));
            (project, id)
        });
        let returning = self.page == Page::Terminal;
        if !returning {
            self.terminal_page.from = state
                .active_session()
                .filter(|_| self.page == Page::Session)
                .map(|session| session.id.clone());
        }
        self.close_terminal_agent(cx);
        self.enter_agents(cx);
        self.page = Page::Terminal;
        self.terminal_page.question = None;
        self.terminal_page.choosing = None;
        if let Some((project, id)) = target {
            let number = self.console_shown(&id, cx);
            if !returning || self.consoles_open(&id, cx).contains(&number) {
                self.show_shell(&project, &id, number, window, cx);
            }
        }
        cx.notify();
    }

    fn show_shell(
        &mut self,
        project: &str,
        id: &str,
        number: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if crate::remote_control_view::decline_phone_action("Open Terminal on the computer.", cx) {
            return;
        }
        if id == project_key(project) {
            self.terminal_page.checkout.remove(project);
        } else {
            self.terminal_page
                .checkout
                .insert(project.to_owned(), id.to_owned());
        }
        self.focus_shell(id, number, window, cx);
    }

    /// Switching to an existing tab only changes focus. In particular, it never
    /// starts an exited shell again or discards the final output.
    pub(super) fn focus_shell(
        &mut self,
        id: &str,
        number: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if crate::remote_control_view::decline_phone_action("Open Terminal on the computer.", cx) {
            return;
        }
        let key = (id.to_owned(), number);
        let already_open = self.consoles_open(id, cx).contains(&number);
        let page = &mut self.terminal_page;
        page.choosing = None;
        page.question = None;
        if already_open {
            page.opening = None;
            cx.default_global::<ConsolePanes>()
                .shown
                .insert(id.to_owned(), number);
        } else if page.opening.as_ref() != Some(&key) {
            page.opening = Some(key);
            self.notice = None;
            self.launch_console(id, number, Place::Page, cx);
        }
        let focus = self.terminal_focus(id, number, Place::Page, cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    /// The session the page was opened from, while it is still the open one.
    fn terminal_came_from(&self, cx: &App) -> bool {
        self.terminal_page
            .from
            .as_ref()
            .is_some_and(|from| self.active(cx).is_some_and(|open| open.id == *from))
    }

    /// Back to that session, with its terminal under it again. `false`: there is none.
    pub(super) fn leave_terminal_page(&mut self, cx: &mut Context<Self>) -> bool {
        if self.page != Page::Terminal || !self.terminal_came_from(cx) {
            return false;
        }
        self.page = Page::Session;
        self.terminal_page.question = None;
        cx.notify();
        true
    }

    pub(in crate::code_view) fn terminal_page(
        &mut self,
        snapshot: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let page = v_flex()
            .id("code-private-terminal-page")
            .test_support()
            .role(Role::ScrollView)
            .aria_label("Terminal on this computer")
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .p(t.space.small)
            .gap(t.space.compact);
        let Some(project) = snapshot.projects.iter().find(|project| project.current) else {
            self.terminal_page.question = None;
            self.terminal_page.choosing = None;
            return page
                .child(Self::terminal_projects(snapshot, cx))
                .into_any_element();
        };
        if self.terminal_page.choosing.as_ref() == Some(&project.folder) {
            return page
                .child(self.terminal_checkouts(project, snapshot, cx))
                .into_any_element();
        }
        let chosen = self
            .terminal_page
            .checkout
            .get(&project.folder)
            .and_then(|id| {
                snapshot
                    .rows
                    .iter()
                    .find(|row| !row.archived && row.id == *id)
            });
        let (id, folder, name) = match chosen {
            Some(row) => (
                row.id.clone(),
                row.folder.as_str(),
                format!("{} · {}", visible(&project.heading()), session_label(row)),
            ),
            None => (
                project_key(&project.folder),
                project.folder.as_str(),
                visible(&project.heading()).into_owned(),
            ),
        };
        let open = self.consoles_open(&id, cx);
        let requested = self
            .terminal_page
            .opening
            .as_ref()
            .filter(|(key, _)| *key == id)
            .map(|(_, number)| *number);
        let waiting = requested.is_some_and(|number| !open.contains(&number))
            && self.notice.is_none()
            && snapshot.error.is_none();
        if !waiting {
            self.terminal_page.opening = None;
        }
        let number = requested
            .filter(|_| waiting)
            .unwrap_or_else(|| self.console_shown(&id, cx));
        let screen = self.terminal_screen(&id, number, Place::Page, cx);
        let ended = screen.as_ref().is_some_and(|screen| screen.ended.is_some());
        let showing = waiting || screen.is_some();
        let location = Self::terminal_location(project, &name, folder, cx);
        let mut header = h_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .items_center()
            .gap(t.space.compact)
            .children(self.terminal_came_from(cx).then(|| {
                design::bar_button(
                    "code-terminal-back",
                    "Back to the session",
                    IconName::ArrowLeft,
                    self.width_class < design::WidthClass::Expanded,
                    cx,
                )
                .ghost()
                .tooltip("Back to the session, with this terminal under it")
                .on_click(cx.listener(|view, _, _, cx| {
                    view.leave_terminal_page(cx);
                }))
            }))
            .child(location);
        if showing && !waiting {
            // Keep the scroll control in this row. Adding a footer would
            // resize the live PTY every time someone looks back.
            if screen.as_ref().is_some_and(|s| s.scrolled > 0) {
                header = header.child(Self::back_to_newest(
                    &id,
                    number,
                    "code-console-newest",
                    self.width_class == design::WidthClass::Compact,
                    cx,
                ));
            }
            header = header.child(self.terminal_actions(&id, number, &open, ended, cx));
        }
        let context = self.host_context(folder, screen.as_ref(), showing, cx);
        let mut page = page.child(header).child(context);
        if !showing {
            self.terminal_page.question = None;
            let root = project.folder.clone();
            return page
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .pt(t.space.small)
                        .child(
                            design::primary_button("code-terminal-start", "Open terminal", cx)
                                .icon(IconName::SquareTerminal)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.show_shell(&root, &id, FIRST, window, cx);
                                })),
                        ),
                )
                .into_any_element();
        }
        if open.len() > 1 {
            page = page.child(Self::terminal_tabs(&id, number, &open, cx));
        }
        if ended || self.terminal_page.question(&id, number).is_none() {
            self.terminal_page.question = None;
        } else {
            page = page.children(self.terminal_confirmation(&id, number, cx));
        }
        let focused = self
            .terminal_focus(&id, number, Place::Page, cx)
            .is_focused(window);
        let terminal = self.terminal_box(&id, number, screen.as_ref(), Place::Page, 0, cx);
        page.child(
            v_flex()
                .id("code-console-panel")
                .test_support()
                .role(Role::Group)
                .aria_label(format!("Terminal {number} · {name}"))
                .w_full()
                .min_w_0()
                .flex_grow(1.)
                .flex_shrink_0()
                .bg(t.code_background)
                .rounded(t.radius.small)
                .border_1()
                .border_color(if focused {
                    cx.theme().ring
                } else {
                    t.material_border
                })
                .child(terminal),
        )
        .children(Self::terminal_notes(
            &id,
            number,
            screen.as_ref(),
            Place::Page,
            0,
            cx,
        ))
        .into_any_element()
    }

    /// The working directory can change in the shell. Without shell integration
    /// the only path we know for certain is where we started it.
    fn host_context(
        &self,
        folder: &str,
        screen: Option<&ConsoleScreen>,
        showing: bool,
        cx: &App,
    ) -> AnyElement {
        let mut parts = Vec::new();
        if screen.is_some_and(|s| s.scrolled > 0) {
            parts.push("Earlier output".to_owned());
        }
        if let Some(screen) = screen.filter(|screen| !screen.shell.is_empty()) {
            parts.push(visible(&screen.shell).into_owned());
        }
        if let Some(shell) = self.shell.upgrade()
            && let Some(host) = shell.read(cx).state.terminal.host.as_ref()
        {
            let os = if host.os_version.trim().is_empty() {
                host.os.label()
            } else {
                host.os_version.as_str()
            };
            parts.push(format!("{} ({})", visible(os), visible(&host.arch)));
        } else {
            parts.push("This computer".to_owned());
        }
        let start = if showing { "Started in" } else { "Start in" };
        parts.push(format!("{start} {}", visible(folder)));
        let line = parts.join(" · ");
        div()
            .id("code-terminal-context")
            .test_support()
            .role(Role::Group)
            .aria_label(line.clone())
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis_middle()
            .sovra_text(TextRole::Caption, cx)
            .text_color(design::tokens(cx).text_secondary)
            .child(line.clone())
            .tooltip(move |window, cx| Tooltip::new(line.clone()).build(window, cx))
            .into_any_element()
    }

    fn terminal_location(
        project: &ProjectEntry,
        name: &str,
        folder: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let root = project.folder.clone();
        design::button("code-terminal-location", "", cx)
            .ghost()
            .flex_1()
            .min_w_0()
            .icon(IconName::FolderOpen)
            .accessibility_label(format!("Choose terminal folder, showing {name}"))
            .tooltip(format!(
                "Choose a project folder or session worktree\n{}",
                visible(folder)
            ))
            .child(div().min_w_0().flex_1().truncate().child(name.to_owned()))
            .child(Icon::new(IconName::ChevronDown).small())
            .on_click(cx.listener(move |view, _, _, cx| {
                view.terminal_page.question = None;
                view.terminal_page.choosing = Some(root.clone());
                cx.notify();
            }))
            .into_any_element()
    }

    fn end_shell(&mut self, id: &str, number: u32, window: &mut Window, cx: &mut Context<Self>) {
        if crate::remote_control_view::decline_phone_action("End the terminal on the computer.", cx)
        {
            return;
        }
        self.close_console(id, number, cx);
        if let Some(next) = self
            .consoles_open(id, cx)
            .into_iter()
            .find(|tab| *tab != number)
        {
            self.focus_shell(id, next, window, cx);
        } else {
            let panes = cx.default_global::<ConsolePanes>();
            panes.shown.remove(id);
            let key = Place::Page.key(id, number);
            panes.fits.remove(&key);
            panes.metrics.remove(&key);
        }
    }

    fn terminal_actions(
        &self,
        id: &str,
        number: u32,
        open: &[u32],
        ended: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let compact = self.width_class == design::WidthClass::Compact;
        let mut actions = h_flex()
            .flex_shrink_0()
            .gap(design::tokens(cx).space.compact);
        if ended {
            let id = id.to_owned();
            actions = actions.child(
                design::bar_button(
                    "code-console-again",
                    "Start again",
                    IconName::RefreshCw,
                    compact,
                    cx,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    if crate::remote_control_view::decline_phone_action(
                        "Open Terminal on the computer.",
                        cx,
                    ) {
                        return;
                    }
                    view.close_console(&id, number, cx);
                    view.launch_console(&id, number, Place::Page, cx);
                    let focus = view.terminal_focus(&id, number, Place::Page, cx);
                    window.focus(&focus, cx);
                })),
            );
        }
        actions = actions.children(Self::terminal_add(id, open, cx));
        let id = id.to_owned();
        let label = if ended { "Close" } else { "End terminal" };
        actions
            .child(
                design::bar_button("code-console-end", label, IconName::Close, compact, cx)
                    .ghost()
                    .accessibility_label(format!("{label} {number}"))
                    .tooltip(if ended {
                        "Close this tab"
                    } else {
                        "End this shell and stop commands running in it"
                    })
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if ended {
                            view.end_shell(&id, number, window, cx);
                        } else {
                            view.terminal_page.question = Some(Question {
                                id: id.clone(),
                                number,
                                action: Action::End,
                            });
                        }
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn terminal_confirmation(
        &self,
        id: &str,
        number: u32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (prompt, cancel, confirm) = match self.terminal_page.question(id, number)? {
            Action::End => (
                format!("End terminal {number}? This stops commands running in it."),
                "Keep running",
                "End terminal",
            ),
            Action::Paste(_) => (
                format!("Paste into terminal {number}? Line breaks can run commands immediately."),
                "Cancel",
                "Paste anyway",
            ),
        };
        let id = id.to_owned();
        let t = design::tokens(cx);
        Some(
            h_flex()
                .id("code-terminal-question")
                .test_support()
                .role(Role::Alert)
                .aria_label(prompt.clone())
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .flex_wrap()
                .sovra_surface(Surface::Subtle, cx)
                .gap(t.space.small)
                .p(t.space.small)
                .child(div().min_w_0().whitespace_normal().child(prompt))
                .child(
                    design::button("code-terminal-cancel", cancel, cx).on_click(cx.listener(
                        |view, _, _, cx| {
                            view.terminal_page.question = None;
                            cx.notify();
                        },
                    )),
                )
                .child(
                    design::button("code-terminal-confirm", confirm, cx).on_click(cx.listener(
                        move |view, _, window, cx| {
                            if crate::remote_control_view::decline_phone_action(
                                "Use the terminal on the computer.",
                                cx,
                            ) {
                                return;
                            }
                            let Some(question) =
                                view.terminal_page.question.take().filter(|question| {
                                    question.id == id && question.number == number
                                })
                            else {
                                return;
                            };
                            match question.action {
                                Action::End => view.end_shell(&id, number, window, cx),
                                Action::Paste(data) => {
                                    view.send_console_input(&id, number, data, cx);
                                    let focus = view.terminal_focus(&id, number, Place::Page, cx);
                                    window.focus(&focus, cx);
                                }
                            }
                        },
                    )),
                )
                .into_any_element(),
        )
    }

    fn terminal_projects(snapshot: &Snapshot, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let message = if !snapshot.loaded {
            "Loading projects…"
        } else if snapshot.projects.is_empty() {
            "Open a project to use the terminal in its folder."
        } else {
            "Choose a project to open its terminal."
        };
        let mut body = v_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .max_w(t.layout.reading_width)
            .mx_auto()
            .items_start()
            .gap(t.space.small)
            .p(t.space.small)
            .child(
                div()
                    .id("code-terminal-empty")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(message)
                    .whitespace_normal()
                    .child(message),
            );
        if snapshot.loaded && snapshot.projects.is_empty() {
            body = body.child(
                design::primary_button("code-terminal-new-project", "New project", cx)
                    .icon(IconName::FolderPlus)
                    .on_click(cx.listener(|view, _, _, cx| view.show_start(cx))),
            );
        }
        for (index, project) in snapshot.projects.iter().enumerate() {
            let folder = project.folder.clone();
            let name = visible(&project.heading()).into_owned();
            body = body.child(
                design::button(format!("code-terminal-project-{index}"), "", cx)
                    .ghost()
                    .w_full()
                    .min_w_0()
                    .icon(IconName::Folder)
                    .accessibility_label(format!("Open terminal in {name}"))
                    .tooltip(visible(&folder).into_owned())
                    .child(div().min_w_0().flex_1().truncate().child(name))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.choose_project(&folder, window, cx);
                        let key = project_key(&folder);
                        view.show_shell(&folder, &key, view.console_shown(&key, cx), window, cx);
                    })),
            );
        }
        body.into_any_element()
    }

    fn terminal_checkouts(
        &self,
        project: &ProjectEntry,
        snapshot: &Snapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let mut body = v_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .max_w(t.layout.reading_width)
            .mx_auto()
            .gap(t.space.small)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.small)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .whitespace_normal()
                            .child("Choose a starting folder"),
                    )
                    .child(
                        design::button("code-terminal-back", "Back", cx)
                            .ghost()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.terminal_page.choosing = None;
                                cx.notify();
                            })),
                    ),
            );
        let choice = |id: String, key: String, label: String, folder: &str| {
            let root = project.folder.clone();
            let count = self.consoles_open(&key, cx).len();
            let label = if count == 0 {
                label
            } else {
                format!("{label} · {count} open")
            };
            let path = visible(folder).into_owned();
            design::button(id, "", cx)
                .w_full()
                .min_w_0()
                .h_auto()
                .py(t.space.small)
                .icon(IconName::Folder)
                .accessibility_label(format!("{label} · {path}"))
                .tooltip(path.clone())
                .child(
                    v_flex()
                        .min_w_0()
                        .flex_1()
                        .child(div().w_full().min_w_0().truncate().child(label))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .truncate()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(t.text_secondary)
                                .child(path),
                        ),
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.show_shell(&root, &key, view.console_shown(&key, cx), window, cx);
                }))
        };
        body = body.child(choice(
            "code-terminal-root".into(),
            project_key(&project.folder),
            format!("Project folder · {}", visible(&project.heading())),
            &project.folder,
        ));
        // A folder shared by many sessions only needs one entry. Keep any
        // already-open split terminals reachable by their own session name.
        let mut folders = BTreeSet::new();
        for (index, row) in snapshot
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| !row.archived)
        {
            if (projects::same(&project.folder, &row.folder) || !folders.insert(&row.folder))
                && self.consoles_open(&row.id, cx).is_empty()
            {
                continue;
            }
            body = body.child(choice(
                format!("code-terminal-checkout-{index}"),
                row.id.clone(),
                session_label(row),
                &row.folder,
            ));
        }
        body.into_any_element()
    }
}

fn session_label(row: &SessionRow) -> String {
    format!("{} · {}", visible(&row.workspace), visible(&row.title))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote_control_view::set_remote_input;
    use gpui_kit::component::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, px, size};
    use sovra_runtime::Client;

    #[gpui_kit::test]
    fn phone_input_cannot_open_or_type_into_the_host_terminal(cx: &mut TestAppContext) {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut held = None;
        let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(0, window, cx);
                shell.select_tab(NavTab::Code, cx);
                shell.state.code.loaded = true;
                shell.state.code.projects.choose("/projects/garden");
                held = Some(shell.code_view.clone());
                shell
            });
            Root::new(shell, window, cx)
        });
        let code = held.unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            set_remote_input(true, cx);
            window.click("code-terminal-tab", cx);
            code.update(cx, |_, cx| CodeView::show_terminal(cx));
            set_remote_input(false, cx);
            for _ in 0..3 {
                window.render_frame(cx);
            }
            assert!(window.try_find("code-private-terminal-page").is_none());
            assert!(
                !std::iter::from_fn(|| commands.try_recv().ok()).any(|command| {
                    matches!(command, Command::Code(CodeCommand::ConsoleOpen { .. }))
                })
            );
            window.click("code-terminal-tab", cx);
            window.render_frame(cx);
            assert!(window.find("code-private-terminal-page").visible());
            window.click("code-console", cx);
            set_remote_input(true, cx);
            window.press("x", cx);
            set_remote_input(false, cx);
            assert!(
                !std::iter::from_fn(|| commands.try_recv().ok()).any(|command| {
                    matches!(command, Command::Code(CodeCommand::ConsoleInput { .. }))
                })
            );
        })
        .unwrap();
    }

    /// What a phone may see is decided by what is on the screen now, not by the last
    /// frame that was drawn.
    #[gpui_kit::test]
    fn a_phone_does_not_see_a_terminal_that_opened_since_the_last_frame(cx: &mut TestAppContext) {
        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut held = None;
        let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
            let shell = cx.new(|cx| {
                let mut shell = Shell::new(0, window, cx);
                shell.select_tab(NavTab::Code, cx);
                shell.state.route = sovra_core::ScreenRoute::MainWorkspace;
                shell.state.code.loaded = true;
                shell.state.code.projects.choose("/projects/garden");
                shell
            });
            held = Some(shell.clone());
            Root::new(shell, window, cx)
        });
        let shell = held.unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let look = |window: &mut Window, cx: &mut App| {
                let viewport = gpui_kit::Bounds::new(Point::default(), window.viewport_size());
                crate::remote_control_view::execute(
                    sovra_core::development::UiRequest::Inspect {},
                    "phone",
                    None,
                    Some(shell.clone()),
                    viewport,
                    window,
                    cx,
                )
            };
            assert!(look(window, cx).is_ok());
            let code = shell.read(cx).code_view.clone();
            code.update(cx, |_, cx| CodeView::show_terminal(cx));
            assert!(window.try_find("code-private-terminal-page").is_none());
            let seen = look(window, cx);
            assert!(window.try_find("code-private-terminal-page").is_some());
            assert!(seen.is_err(), "it is the person's own terminal");
        })
        .unwrap();
    }
}
