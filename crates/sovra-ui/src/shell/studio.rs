//! One conversation, one composer. The tools beside it can take the full
//! window on demand or yield the space when the window gets smaller.
use super::*;
use gpui_kit::{
    AnyElement,
    assets::IconName,
    component::{Sizable as _, button::ButtonVariants as _},
    prelude::FluentBuilder as _,
    relative,
};
use sovra_core::{projects::ProjectCommand, teams::TeamRoom};

#[derive(Default)]
pub(super) struct Studio {
    regular: Option<String>,
    tools: Option<bool>,
    full: bool,
    wide: bool,
}

impl Studio {
    pub(super) fn reset_panel(&mut self) {
        self.tools = None;
        self.full = false;
    }

    pub(super) fn show_tools(&mut self) {
        self.tools = Some(true);
    }
}

impl Shell {
    /// Whether the window shows a chat: the Chat page, or a project's page with a chat of
    /// that project. While that page asks where to put a chat, there is none on it.
    pub(crate) fn chat_on_screen(&self, cx: &App) -> bool {
        self.state.route == ScreenRoute::MainWorkspace
            && self.state.showing_chat()
            && !(self.state.active_tab == NavTab::Projects
                && self.projects_view.read(cx).filing_chat())
    }

    /// The tools and what sits beside the chat have one place between them. So what is
    /// there is put away, as after its own Close, and the tools have it.
    pub(super) fn reveal_project_tools(&mut self, cx: &mut Context<Self>) {
        self.studio.show_tools();
        // A button of the project's page can lead here, while that page is being changed.
        // The project may have been opened just now, too. What is beside the chat that was
        // left stays there: only this project's chat makes room.
        let shell = cx.entity();
        cx.defer(move |cx| {
            shell.update(cx, |shell, cx| {
                shell.sync_studio(cx);
                if shell.chat_on_screen(cx) {
                    shell.put_side_pane_away(cx);
                }
            });
        });
    }

    /// Something stands beside the chat, or over it, and a button in the tools can have
    /// opened it. When it goes, **Back to chat** has to lead to the chat, so tools that
    /// had the page to themselves do not come up again.
    pub(crate) fn chat_comes_after_the_pane(&mut self) {
        self.studio.full = false;
        if !self.side.docked() {
            self.studio.tools = None;
        }
    }

    /// Starts an empty chat where the person is: in the project whose chat is open, or
    /// an ordinary one. Says why when the project has no room for another.
    pub(crate) fn start_chat_here(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let project = self
            .state
            .chat_project()
            .filter(|_| self.state.showing_chat())
            .map(|project| project.id.clone());
        let Some(id) = project else {
            self.open_empty_chat(window, cx);
            return true;
        };
        let started = self.start_project_chat(&id, window, cx);
        if !started && let Some(why) = self.state.projects.notice.clone() {
            self.project_draft_notice(why, window, cx);
        }
        started
    }

    pub(super) fn remember_regular_chat(&mut self) {
        if self.state.chat_project().is_none() {
            self.studio.regular = Some(self.state.session_id.clone());
        }
    }

    pub(crate) fn open_regular_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.chat_project().is_some() {
            self.return_to_regular_chat(window, cx);
        } else {
            self.select_tab(NavTab::Chat, cx);
        }
    }

    pub(super) fn return_to_regular_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let previous = self.studio.regular.take().filter(|id| {
            self.state
                .threads
                .iter()
                .any(|t| t.is_active() && t.id == *id)
                && self.state.projects.book.of_chat(id).is_none()
        });
        if let Some(id) = previous {
            self.select_thread(&id, cx);
            self.select_tab(NavTab::Chat, cx);
            self.return_to_message_box(window, cx);
        } else {
            self.open_empty_chat(window, cx);
        }
    }

    // Creation, reopening from history and a project mention can all change the
    // destination. Resolve it before restoring any pending input for this frame.
    pub(super) fn sync_studio(&mut self, cx: &mut Context<Self>) {
        let before = (self.state.active_tab, self.state.session_id.clone());
        self.open_the_projects_chat(cx);
        if before != (self.state.active_tab, self.state.session_id.clone()) {
            // The window is in the middle of drawing itself. What it keeps of the
            // conversation and the sidebar is right again one frame later, so there has
            // to be one.
            let shell = cx.entity();
            cx.defer(move |cx| shell.update(cx, |shell, cx| shell.refresh(cx)));
        }
    }

    fn open_the_projects_chat(&mut self, cx: &mut Context<Self>) {
        if self.state.route != ScreenRoute::MainWorkspace {
            return;
        }
        if self.state.active_tab == NavTab::Chat
            && let Some(id) = self
                .state
                .chat_project()
                .filter(|p| p.is_active())
                .map(|p| p.id.clone())
        {
            self.state.projects.open = Some(id);
            self.state.active_tab = NavTab::Projects;
            // The chat was asked for, so it is not left behind the project's tools.
            self.studio.reset_panel();
        }
        if self.state.active_tab != NavTab::Projects || self.projects_view.read(cx).filing_chat() {
            return;
        }
        let Some(id) = self.state.projects.opened().map(|p| p.id.clone()) else {
            return;
        };
        if self.state.chat_project().is_some_and(|p| p.id == id) {
            return;
        }
        self.remember_regular_chat();
        let previous = self.state.session_id.clone();
        if self.state.visit_project_chat(&id) {
            self.state.active_tab = NavTab::Projects;
            self.keep_text_draft(&previous, cx);
            self.pending_composer_text = Some(
                self.text_drafts
                    .remove(&self.state.session_id)
                    .unwrap_or_default(),
            );
            self.persist_thread(&previous, cx);
            self.chat.follow_latest();
            self.refresh_transcript(cx);
        }
    }

    /// Use the same draft handoff as history and New chat. A phone names a
    /// specific project and never falls back to the last chat in that project.
    pub(crate) fn open_phone_project_chat(
        &mut self,
        id: &str,
        chat: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, &'static str> {
        if self.state.route != ScreenRoute::MainWorkspace || window.has_active_dialog(cx) {
            return Err("Finish the open step on your computer before switching chats.");
        }
        if self.projects_view.read(cx).filing_chat() {
            return Err("Finish choosing a project on your computer before switching chats.");
        }
        let Some(project) = self.state.projects.book.get(id).filter(|p| p.is_active()) else {
            return Err("This project is no longer available. Refresh Projects and try again.");
        };
        if let Some(chat) = chat {
            if self
                .state
                .projects
                .book
                .of_chat(chat)
                .is_none_or(|owner| owner.id != id)
            {
                return Err(
                    "This chat is no longer in that project. Refresh Projects and try again.",
                );
            }
            let Some(thread) = self.state.threads.iter().find(|t| t.id == chat) else {
                self.project_command(ProjectCommand::LoadChats { id: id.to_owned() }, cx);
                return Err("That chat isn’t loaded yet. Try opening it again in a moment.");
            };
            if !thread.is_active() {
                return Err("This chat is no longer available. Refresh Projects and try again.");
            }
            self.remember_regular_chat();
            self.select_thread(chat, cx);
            self.select_tab(NavTab::Projects, cx);
        } else {
            if project.chats.len() >= sovra_core::projects::MAX_PROJECT_CHATS {
                return Err("This project is full. Open an existing chat instead.");
            }
            if !self.start_project_chat(id, window, cx) {
                return Err("Couldn’t start a project chat. Check the project on your computer.");
            }
        }
        self.studio.reset_panel();
        // The phone writes into the message box next, so nothing may cover it.
        self.show_message_box(cx);
        self.return_to_message_box(window, cx);
        cx.notify();
        Ok(self.state.session_id.clone())
    }

    pub(crate) fn link_project_draft(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(project) = self.state.chat_project() else {
            return true;
        };
        if !project.is_active() {
            return false;
        }
        if project.chats.contains(&self.state.session_id) {
            return true;
        }
        let id = project.id.clone();
        let Some(thread) = self.state.start_project_chat(&id) else {
            self.skill_menu.notice = self.state.projects.notice.clone();
            self.refresh(cx);
            return false;
        };
        self.state.active_tab = NavTab::Projects;
        let sent = self.project_command(
            ProjectCommand::AddChat {
                id,
                session_id: thread.id,
            },
            cx,
        );
        if !sent {
            self.refresh(cx);
        }
        sent
    }

    pub(crate) fn compact_project_header(&self) -> bool {
        self.history_compact || self.short_window
    }

    pub(crate) fn open_project_sources(&mut self, cx: &mut Context<Self>) {
        self.reveal_project_tools(cx);
        self.projects_view
            .update(cx, crate::projects_view::ProjectsView::sources_now);
        self.refresh(cx);
    }

    pub(crate) fn build_project_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.skills.find("build-ui").is_some_and(|s| s.enabled) {
            self.skill_menu.notice = Some("Turn on the build-ui skill in Skills first.".into());
            self.refresh(cx);
            return;
        }
        self.studio.reset_panel();
        if self.composer_input.read(cx).value().trim().is_empty() {
            self.stage_skill("build-ui", "", window, cx);
        } else {
            self.skill_menu.notice =
                Some("Finish this draft first. Then use /build-ui to describe your view.".into());
        }
        self.refresh(cx);
    }

    pub(crate) fn project_agents(&mut self, cx: &mut Context<Self>) {
        self.reveal_project_tools(cx);
        self.projects_view
            .update(cx, crate::projects_view::ProjectsView::agents_now);
        self.refresh(cx);
    }

    pub(super) fn choose_project_helpers(
        &mut self,
        ask: &crate::team_view::AskTeam,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.link_project_draft(cx) {
            return;
        }
        let room = ask
            .room
            .clone()
            .or_else(|| ask.member.clone().map(TeamRoom::direct))
            .unwrap_or_else(TeamRoom::all_helpers);
        self.state.set_room(room);
        self.persist_active_thread(cx);
        self.studio.reset_panel();
        self.return_to_message_box(window, cx);
        self.refresh(cx);
    }

    pub(super) fn render_studio(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(project) = self
            .state
            .projects
            .opened()
            .filter(|_| !self.projects_view.read(cx).filing_chat())
        else {
            return self.projects_view.clone().into_any_element();
        };
        let t = design::tokens(cx);
        let dock = self.side.docked();
        let compact = self.history_compact || self.short_window;
        let tools = self.studio.tools.unwrap_or(dock) && !self.side.in_use();
        let split = tools && dock && !self.studio.full;
        let show_chat = !tools || split;
        let id = project.id.clone();
        let title = project.name.clone();
        let tools_label = if !tools {
            "Tools"
        } else if split {
            "Hide tools"
        } else {
            "Back to chat"
        };
        let bar = h_flex()
            .id("project-workspace-header")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.compact)
            .px(t.space.small)
            .py(t.space.compact)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                design::button("project-back", "", cx)
                    .ghost()
                    .small()
                    .icon(IconName::ArrowLeft)
                    .accessibility_label("All projects")
                    .tooltip("All projects")
                    .on_click(cx.listener(|shell, _, _, cx| shell.close_project(cx))),
            )
            .child(
                div()
                    .id("project-title")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(title.clone())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child(title),
            )
            .when(!compact, |row| {
                row.child(
                    design::button("project-agents", "Agents", cx)
                        .ghost()
                        .small()
                        .icon(IconName::Bot)
                        .tooltip("Choose or create helpers for this conversation")
                        .on_click(cx.listener(|shell, _, _, cx| shell.project_agents(cx))),
                )
            })
            .child(
                design::button(
                    "project-new-chat",
                    if compact { "" } else { "New chat" },
                    cx,
                )
                .ghost()
                .small()
                .icon(IconName::Plus)
                .accessibility_label("New project chat")
                .tooltip("New project chat")
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.studio.reset_panel();
                    shell.start_project_chat(&id, window, cx);
                })),
            )
            .when(tools && dock, |row| {
                row.when(split, |row| {
                    row.child(
                        design::button(
                            "project-width",
                            if self.studio.wide {
                                "Narrower"
                            } else {
                                "Wider"
                            },
                            cx,
                        )
                        .ghost()
                        .small()
                        .tooltip("Change the width of project tools")
                        .on_click(cx.listener(|shell, _, _, cx| {
                            shell.studio.wide = !shell.studio.wide;
                            cx.notify();
                        })),
                    )
                })
                .child(
                    design::button(
                        "project-expand",
                        if split { "Expand" } else { "Split view" },
                        cx,
                    )
                    .ghost()
                    .small()
                    .on_click(cx.listener(|shell, _, _, cx| {
                        shell.studio.full = !shell.studio.full;
                        cx.notify();
                    })),
                )
            })
            .child(
                design::button(
                    "project-tools",
                    if self.short_window { "" } else { tools_label },
                    cx,
                )
                .small()
                .ghost()
                .icon(IconName::PanelRightOpen)
                .accessibility_label(tools_label)
                .tooltip(tools_label)
                .selected(tools)
                .toggled(tools)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    if tools {
                        shell.studio.tools = Some(false);
                    } else {
                        shell.reveal_project_tools(cx);
                    }
                    shell.studio.full = false;
                    if tools {
                        shell.return_to_message_box(window, cx);
                    }
                    cx.notify();
                })),
            );
        let body = h_flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .overflow_hidden()
            .when(show_chat, |row| {
                row.child(if let Some(picker) = &self.chat_model_picker {
                    picker.render(self, cx).into_any_element()
                } else {
                    render_chat_column(self, cx).into_any_element()
                })
            })
            .when(tools, |row| {
                row.child(
                    div()
                        .id("project-inspector")
                        .test_support()
                        .min_w_0()
                        .min_h_0()
                        .h_full()
                        .overflow_hidden()
                        .when(split, |pane| {
                            pane.w(relative(if self.studio.wide { 0.56 } else { 0.40 }))
                                .flex_shrink_0()
                                .border_l_1()
                                .border_color(cx.theme().border)
                        })
                        .when(!split, gpui_kit::Styled::flex_1)
                        .child(self.projects_view.clone()),
                )
            });
        v_flex()
            .id("project-workspace")
            .test_support()
            .role(Role::Group)
            .aria_label(format!("The project {}", project.name))
            .track_focus(&self.projects_view.read(cx).page_focus)
            .tab_stop(false)
            .on_key_down(cx.listener(|shell, event: &gpui_kit::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape"
                    && shell
                        .projects_view
                        .update(cx, crate::projects_view::ProjectsView::close_open_panel)
                {
                    cx.stop_propagation();
                }
            }))
            .flex_1()
            .min_h_0()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .child(bar)
            .child(body)
            .into_any_element()
    }
}
