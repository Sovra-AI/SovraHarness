//! One conversation, one composer. The tools beside it can take the full
//! window on demand or yield the space when the window gets smaller.
use super::*;
use gpui_kit::{AnyElement, assets::IconName, prelude::FluentBuilder as _, relative};
use sovra_core::{projects::ProjectCommand, teams::TeamRoom};

#[derive(Default)]
pub(super) struct Studio {
    regular: Option<String>,
    tools: Option<bool>,
    full: bool,
    /// The person made the list wide.
    wide: bool,
    /// The person made what has more room than the list narrow.
    slim: bool,
}

/// Where a project's list stands, for what offers to change it.
#[derive(Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "where the list stands, whether the bar is narrow and what the person chose are separate"
)]
pub(crate) struct ProjectPlace {
    /// There is room for the list beside a chat.
    pub(crate) dock: bool,
    /// The list is showing, beside the chat or in its place.
    pub(crate) tools: bool,
    /// It is beside the chat.
    pub(crate) split: bool,
    /// It has the page to itself because the person asked for that.
    pub(crate) full: bool,
    /// The bar has no room for words.
    pub(crate) compact: bool,
    wide: bool,
    slim: bool,
}

impl ProjectPlace {
    /// Whether it has the larger share of the page. What wants `roomy`, such as
    /// the board, starts with that and the list does not.
    pub(crate) fn wide(self, roomy: bool) -> bool {
        if roomy { !self.slim } else { self.wide }
    }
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
    pub(crate) fn reveal_project_tools(&mut self, cx: &mut Context<Self>) {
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
            cx.defer(move |cx| shell.update(cx, Self::refresh));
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

    pub(crate) fn project_place(&self) -> ProjectPlace {
        let dock = self.side.docked();
        let tools = self.studio.tools.unwrap_or(dock) && !self.side.in_use();
        ProjectPlace {
            dock,
            tools,
            split: tools && dock && !self.studio.full,
            full: tools && dock && self.studio.full,
            compact: self.history_compact || self.short_window,
            wide: self.studio.wide,
            slim: self.studio.slim,
        }
    }

    /// Changes how much of the page the list has beside the chat.
    pub(crate) fn widen_project_tools(&mut self, roomy: bool, cx: &mut Context<Self>) {
        if roomy {
            self.studio.slim = !self.studio.slim;
        } else {
            self.studio.wide = !self.studio.wide;
        }
        cx.notify();
    }

    /// Gives the list the whole page, or puts the chat back beside it.
    pub(crate) fn fill_project_page(&mut self, cx: &mut Context<Self>) {
        let fill = !self.project_place().full;
        self.reveal_project_tools(cx);
        self.studio.full = fill;
        cx.notify();
    }

    /// An empty chat in the open project, with the list out of its way.
    pub(crate) fn new_project_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.state.projects.opened().map(|p| p.id.clone()) else {
            return;
        };
        self.studio.reset_panel();
        self.start_project_chat(&id, window, cx);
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
        let place = self.project_place();
        let show_chat = !place.tools || place.split;
        let title = project.name.clone();
        let buttons = self
            .projects_view
            .update(cx, |view, cx| view.bar(self, project, place.compact, cx));
        let bar = h_flex()
            .id("project-workspace-header")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .items_center()
            .gap(t.space.compact)
            .px(t.space.small)
            .py(t.space.compact)
            .child(
                design::quiet_icon_button(
                    "project-back",
                    IconName::ChevronLeft,
                    "All projects",
                    cx,
                )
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
                    .sovra_text(TextRole::Title, cx)
                    .child(title),
            )
            .when(!place.compact, |row| {
                row.child(
                    design::quiet_icon_button(
                        "project-new-chat",
                        IconName::MessageCirclePlus,
                        "New project chat",
                        cx,
                    )
                    .on_click(cx.listener(|shell, _, window, cx| {
                        shell.new_project_chat(window, cx);
                    })),
                )
            })
            .children(buttons)
            .child(Self::list_button(place, cx));
        // While the list shows, it says this itself, where the person pressed.
        let notice = (!place.tools)
            .then(|| self.state.projects.notice.clone())
            .flatten()
            .filter(|_| self.project_drop.is_none());
        let roomy = self.projects_view.read(cx).wants_room();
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
            .when(place.tools, |row| {
                row.child(
                    div()
                        .id("project-inspector")
                        .test_support()
                        .min_w_0()
                        .min_h_0()
                        .h_full()
                        .overflow_hidden()
                        .when(place.split, |pane| {
                            if place.wide(roomy) {
                                // The chat keeps its least width in the smallest
                                // window that has room for both.
                                pane.w(relative(0.56))
                            } else {
                                pane.w(t.layout.detail_width)
                            }
                            .flex_shrink_0()
                        })
                        .when(!place.split, gpui_kit::Styled::flex_1)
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
            .children(notice.map(|message| {
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(t.space.medium)
                    .pb(t.space.small)
                    .child(crate::projects_view::notice_line(
                        message,
                        cx.listener(|shell, _: &gpui_kit::ClickEvent, _, cx| {
                            shell.state.projects.notice = None;
                            shell.refresh(cx);
                        }),
                        cx,
                    ))
            }))
            .child(body)
            .into_any_element()
    }

    /// Shows what is in the project, or puts it away for the chat.
    fn list_button(place: ProjectPlace, cx: &Context<Self>) -> AnyElement {
        let words = if !place.tools {
            "Show what is in the project"
        } else if place.split {
            "Hide what is in the project"
        } else {
            "Back to chat"
        };
        let icon = if place.split {
            IconName::PanelRightClose
        } else if place.tools {
            IconName::MessageCircle
        } else {
            IconName::PanelRightOpen
        };
        design::quiet_icon_button("project-tools", icon, words, cx)
            .toggled(place.tools)
            .on_click(cx.listener(move |shell, _, window, cx| {
                if place.tools {
                    shell.studio.tools = Some(false);
                } else {
                    shell.reveal_project_tools(cx);
                }
                shell.studio.full = false;
                if place.tools {
                    shell.return_to_message_box(window, cx);
                }
                cx.notify();
            }))
            .into_any_element()
    }
}
