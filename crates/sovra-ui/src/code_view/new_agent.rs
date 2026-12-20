//! **New agent**: say what it should do, and it starts. The project, who does the work
//! and whether it gets its own copy are chosen already and can be changed here.

use super::*;
use sovra_core::code::AgentStart;
use sovra_core::code::board;

impl CodeView {
    /// Opens New agent.
    pub(crate) fn show_new_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.new_agent.own_copy = None;
        self.new_agent.problem = None;
        self.new_agent.elsewhere = false;
        self.page = Page::New;
        self.panels.strip = Strip::None;
        if !self.rail_fits() {
            self.rail_open = None;
        }
        self.new_agent.refresh = true;
        self.new_agent
            .prompt
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
        cx.notify();
    }

    /// Puts words in New agent's box: `/new-agent fix the login page`.
    pub(crate) fn new_agent_with(
        &mut self,
        prompt: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !prompt.trim().is_empty() {
            self.new_agent.prompt.update(cx, |input, cx| {
                input.set_value(prompt.trim().to_owned(), window, cx);
            });
        }
        self.show_new_agent(window, cx);
    }

    fn known_projects(&self, cx: &App) -> Vec<String> {
        self.shell
            .upgrade()
            .map(|shell| shell.read(cx).state.code.board.projects())
            .unwrap_or_default()
    }

    /// The folder the new agent will work in.
    fn target(&self, cx: &App) -> Option<String> {
        if self.new_agent.elsewhere {
            let typed = self.new_agent.folder.read(cx).value().trim().to_owned();
            (!typed.is_empty()).then_some(typed)
        } else {
            self.new_agent.project.clone()
        }
    }

    /// A folder picked for the new agent.
    pub(super) fn new_agent_in(
        &mut self,
        folder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_agent.elsewhere = true;
        self.new_agent.own_copy = None;
        self.new_agent.folder.update(cx, |input, cx| {
            input.set_value(folder.to_owned(), window, cx);
        });
        cx.notify();
    }

    /// Whether the new agent gets its own copy: the person's choice, or yes when
    /// another agent is busy in that project and it is kept in git.
    fn wants_copy(&self, cx: &App) -> bool {
        self.new_agent
            .own_copy
            .unwrap_or_else(|| self.folder_busy(cx) && self.in_git(cx))
    }

    fn folder_busy(&self, cx: &App) -> bool {
        let Some(project) = self.target(cx) else {
            return false;
        };
        self.shell
            .upgrade()
            .is_some_and(|shell| shell.read(cx).state.code.board.folder_in_use(&project))
    }

    /// Whether an agent already told Sovra this project has branches.
    fn in_git(&self, cx: &App) -> bool {
        let Some(project) = self.target(cx) else {
            return false;
        };
        self.shell.upgrade().is_some_and(|shell| {
            shell
                .read(cx)
                .state
                .code
                .board
                .cards()
                .iter()
                .any(|card| card.project == project && card.branch.is_some())
        })
    }

    /// The pickers' items, rebuilt when the page opens or the helpers are found.
    pub(super) fn sync_new_agent(
        &mut self,
        snapshot: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.new_agent.refresh || self.page != Page::New {
            return;
        }
        if !snapshot.loaded {
            // The projects are still being read; they come with the next event.
            return;
        }
        self.new_agent.refresh = false;
        let known = self.known_projects(cx);
        if known.is_empty() {
            // The first project: its folder is asked for here.
            self.new_agent.elsewhere = true;
            self.new_agent.project = None;
        }
        if self
            .new_agent
            .project
            .as_ref()
            .is_none_or(|project| !known.contains(project))
        {
            self.new_agent.project = snapshot
                .active
                .as_ref()
                .map(board::project_of)
                .filter(|here| known.contains(here))
                .or_else(|| known.first().cloned());
        }
        let projects: Vec<Choice> = known
            .iter()
            .map(|folder| {
                Choice::new(
                    folder,
                    &format!("{} · {folder}", board::folder_name(folder)),
                )
            })
            .collect();
        let project = self.new_agent.project.clone().unwrap_or_default();
        self.new_agent.projects.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(projects), window, cx);
            select.set_selected_value(&project, window, cx);
        });
        let found = snapshot.engines_found.clone().unwrap_or_default();
        // The last agent here was set up the way this person works in this project.
        let last = self.shell.upgrade().and_then(|shell| {
            shell
                .read(cx)
                .state
                .code
                .sessions
                .iter()
                .find(|session| board::project_of(session) == project)
                .cloned()
        });
        let engine = self.new_agent.engine.clone().unwrap_or_else(|| {
            last.as_ref()
                .and_then(|session| session.engine.clone())
                .filter(|engine| found.contains(engine))
                .unwrap_or_else(|| BUILT_IN_HELPER.to_owned())
        });
        self.new_agent.engine = Some(engine);
        let mode = last.map_or(PermissionMode::Manual, |session| session.mode);
        let mode = if mode.available(snapshot.sandboxed) {
            mode
        } else {
            PermissionMode::Manual
        };
        self.new_agent.mode = mode;
        let modes: Vec<Choice> = PermissionMode::ALL
            .into_iter()
            .filter(|mode| mode.available(snapshot.sandboxed))
            .map(|mode| {
                Choice::new(
                    mode_slug(mode),
                    &format!("{} · {}", mode.label(), mode_hint(mode)),
                )
            })
            .collect();
        self.new_agent.modes.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(modes), window, cx);
            select.set_selected_value(&mode_slug(mode).to_owned(), window, cx);
        });
    }

    /// Starts it. `another` keeps the page open with an empty box for the next one.
    pub(super) fn start_agent(
        &mut self,
        another: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prompt = self.new_agent.prompt.read(cx).value().trim().to_owned();
        let Some(folder) = self.target(cx).filter(|_| !prompt.is_empty()) else {
            return;
        };
        let engine = self
            .new_agent
            .engine
            .clone()
            .filter(|engine| engine != BUILT_IN_HELPER);
        self.new_agent.problem = None;
        self.new_agent.started = Some(StartedAgent {
            title: board::title_for(&prompt),
            prompt: prompt.clone(),
            follow: !another,
        });
        let own_copy = self.wants_copy(cx);
        self.dispatch(
            CodeCommand::StartAgent(AgentStart {
                folder,
                prompt,
                engine,
                mode: self.new_agent.mode,
                own_copy,
            }),
            cx,
        );
        self.new_agent
            .prompt
            .update(cx, |input, cx| input.set_value("", window, cx));
        if another {
            // Two agents in one folder is the case a copy is for; decide it afresh.
            self.new_agent.own_copy = None;
        }
    }

    /// The agent opened: go to it, unless the person is already writing the next.
    pub(super) fn agent_started(&mut self, session: &CodeSessionSummary) {
        if let Some(started) = self
            .new_agent
            .started
            .take_if(|started| started.title == session.title)
        {
            // Its folder is one of the projects now.
            self.new_agent.elsewhere = false;
            self.new_agent.project = Some(board::project_of(session));
            self.new_agent.refresh = true;
            if started.follow && self.page == Page::New {
                self.page = Page::Session;
            }
        }
    }

    /// It could not start: the request goes back in the box, so nothing is lost.
    ///
    /// Only the request this page is waiting on: another start that failed (an
    /// earlier one, or one from a phone) must not hand back this one's words while
    /// its agent is in fact running. The bell says which agent could not start.
    pub(super) fn agent_not_started(&mut self, title: &str, message: &str) {
        if let Some(started) = self
            .new_agent
            .started
            .take_if(|started| started.title == title)
        {
            self.new_agent.problem = Some(message.to_owned());
            self.new_agent.give_back = Some(started.prompt);
        }
    }

    pub(super) fn new_agent_page(
        &mut self,
        snapshot: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        if let Some(prompt) = self.new_agent.give_back.take()
            && self.new_agent.prompt.read(cx).value().trim().is_empty()
        {
            self.new_agent
                .prompt
                .update(cx, |input, cx| input.set_value(prompt, window, cx));
        }
        let ready =
            self.target(cx).is_some() && !self.new_agent.prompt.read(cx).value().trim().is_empty();
        let busy = self.folder_busy(cx);
        let own_copy = self.wants_copy(cx);
        let body = v_flex()
            .w_full()
            .max_w(t.layout.reading_width)
            .min_w_0()
            .gap(t.space.large)
            .p(t.space.large)
            .child(
                div()
                    .id("code-new-agent-title")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label("What should it do?")
                    .whitespace_normal()
                    .sovra_text(TextRole::PageTitle, cx)
                    .child("What should it do?"),
            )
            .child(self.new_agent_box(cx))
            .children(self.new_agent.problem.clone().map(|problem| {
                div()
                    .id("code-new-agent-problem")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(problem.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .text_color(cx.theme().danger)
                    .child(problem)
            }))
            .child(self.new_agent_who(snapshot, cx))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_end()
                    .gap(t.space.small)
                    .child(if self.new_agent.elsewhere {
                        labelled(
                            "code-new-agent-project-field",
                            "Project folder",
                            Input::new(&self.new_agent.folder)
                                .id("code-new-agent-path")
                                .aria_label("Project folder, for example ~/Projects/my-app")
                                .size_full(),
                            cx,
                        )
                        .into_any_element()
                    } else {
                        labelled(
                            "code-new-agent-project-field",
                            "Project",
                            Select::new(&self.new_agent.projects)
                                .cursor_pointer()
                                .id("code-new-agent-project")
                                .accessibility_label(format!(
                                    "Project: {}",
                                    self.new_agent
                                        .project
                                        .as_deref()
                                        .map_or("none", board::folder_name)
                                ))
                                .size_full(),
                            cx,
                        )
                        .into_any_element()
                    })
                    .child(labelled(
                        "code-new-agent-mode-field",
                        "How much it asks first",
                        Select::new(&self.new_agent.modes)
                            .cursor_pointer()
                            .id("code-new-agent-mode")
                            .accessibility_label(format!(
                                "How much it asks first: {}",
                                self.new_agent.mode.label()
                            ))
                            .size_full(),
                        cx,
                    ))
                    .child(
                        design::button(
                            "code-new-agent-folder",
                            if self.new_agent.elsewhere {
                                "Choose a folder…"
                            } else {
                                "Another folder…"
                            },
                            cx,
                        )
                        .ghost()
                        .icon(IconName::FolderOpen)
                        .tooltip("Any folder on this computer; a new one is made if it isn't there")
                        .on_click(cx.listener(|view, _, window, cx| {
                            if view.new_agent.elsewhere {
                                view.choose_folder(window, cx);
                            } else {
                                view.new_agent.elsewhere = true;
                                view.new_agent.own_copy = None;
                                view.new_agent
                                    .folder
                                    .read(cx)
                                    .focus_handle(cx)
                                    .focus(window, cx);
                                cx.notify();
                            }
                        })),
                    )
                    .children(
                        (self.new_agent.elsewhere && self.new_agent.project.is_some()).then(|| {
                            design::button("code-new-agent-known", "My projects", cx)
                                .ghost()
                                .tooltip("Back to the projects you already use")
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.new_agent.elsewhere = false;
                                    view.new_agent.own_copy = None;
                                    cx.notify();
                                }))
                        }),
                    ),
            )
            .child(copy_choice(own_copy, busy, cx))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::primary_button("code-new-agent-start", "Start", cx)
                            .icon(IconName::Play)
                            .tooltip("Start it and watch it work (Enter)")
                            .disabled(!ready)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.start_agent(false, window, cx);
                            })),
                    )
                    .child(
                        design::button("code-new-agent-another", "Start and add another", cx)
                            .tooltip("Start it and stay here to write the next one")
                            .disabled(!ready)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.start_agent(true, window, cx);
                            })),
                    ),
            )
            .children(self.new_agent.started.as_ref().map(|started| {
                let words = format!("Starting “{}”…", started.title);
                div()
                    .id("code-new-agent-status")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(words.clone())
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(words)
            }));
        div()
            .id("code-new-agent")
            .test_support()
            .role(Role::Group)
            .aria_label("New agent")
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .child(h_flex().w_full().min_w_0().justify_center().child(body))
            .into_any_element()
    }

    fn new_agent_box(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        div()
            .id("code-new-agent-prompt")
            .test_support()
            .w_full()
            .min_w_0()
            .px(t.space.medium)
            .py(t.space.small)
            .bg(t.chat.composer_background)
            .rounded(t.chat.composer_radius)
            .border_1()
            .border_color(t.chat.composer_border)
            .child(
                Textarea::new(&self.new_agent.prompt)
                    .aria_label("What the new agent should do")
                    .appearance(false)
                    .bordered(false)
                    .w_full(),
            )
            .into_any_element()
    }

    /// Who does the work: Sovra, and every helper this computer has.
    fn new_agent_who(&self, snapshot: &Snapshot, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let found = snapshot.engines_found.clone().unwrap_or_default();
        let chosen = self
            .new_agent
            .engine
            .clone()
            .unwrap_or_else(|| BUILT_IN_HELPER.to_owned());
        let mut who = h_flex()
            .id("code-new-agent-who")
            .test_support()
            .role(Role::RadioGroup)
            .aria_label("Who does the work")
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap(t.space.compact);
        let helpers = std::iter::once((BUILT_IN_HELPER, BUILT_IN_NAME)).chain(
            ENGINES
                .iter()
                .filter(|engine| found.iter().any(|id| id == engine.id))
                .map(|engine| (engine.id, engine.name)),
        );
        for (id, name) in helpers {
            let current = chosen == id;
            who = who.child(
                design::button(format!("code-new-agent-who-{id}"), name, cx)
                    .selected(current)
                    .toggled(current)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.new_agent.engine = Some(id.to_owned());
                        cx.notify();
                    })),
            );
        }
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .child(
                div()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child("Who does the work"),
            )
            .child(who)
            .into_any_element()
    }
}

/// Its own copy, or the project's own folder, with what that means.
fn copy_choice(own_copy: bool, busy: bool, cx: &mut Context<CodeView>) -> AnyElement {
    let t = design::tokens(cx);
    let hint = match (own_copy, busy) {
        (true, _) => {
            "It works in a separate copy, so it can't disturb other agents. Bring its changes into the project when you're happy with them."
        }
        (false, true) => {
            "Another agent is working in this folder. They could change the same files at the same time."
        }
        (false, false) => "It works directly in the project folder.",
    };
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.hair)
        .child(
            gpui_kit::component::switch::Switch::new("code-new-agent-copy")
                .label("Give it its own copy of the project")
                .checked(own_copy)
                .on_click(cx.listener(|view, checked: &bool, _, cx| {
                    view.new_agent.own_copy = Some(*checked);
                    cx.notify();
                })),
        )
        .child(
            div()
                .id("code-new-agent-copy-hint")
                .test_support()
                .role(Role::Note)
                .aria_label(hint)
                .whitespace_normal()
                .sovra_text(TextRole::Caption, cx)
                .text_color(if busy && !own_copy {
                    cx.theme().warning
                } else {
                    t.text_secondary
                })
                .child(hint),
        )
        .into_any_element()
}

/// The agent asked for last, until it opens or fails to.
pub(super) struct StartedAgent {
    title: String,
    /// Given back to the box if it cannot start.
    prompt: String,
    /// Go to it once it is there.
    follow: bool,
}

/// The New agent page's own state: nothing here is saved.
pub(super) struct NewAgent {
    pub(super) prompt: Entity<TextareaState>,
    pub(super) projects: Entity<Selector>,
    pub(super) modes: Entity<Selector>,
    pub(super) project: Option<String>,
    /// A folder that is not one of the projects yet, and the box it is typed in.
    elsewhere: bool,
    pub(super) folder: Entity<InputState>,
    engine: Option<String>,
    pub(super) mode: PermissionMode,
    /// The person's own choice; `None` decides from who else is working there.
    pub(super) own_copy: Option<bool>,
    pub(super) refresh: bool,
    started: Option<StartedAgent>,
    pub(super) problem: Option<String>,
    give_back: Option<String>,
}

impl NewAgent {
    pub(super) fn new(window: &mut Window, cx: &mut Context<CodeView>) -> Self {
        Self {
            prompt: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder("Make the sign-up page work on phones…")
                    .submit_on_enter(true)
                    .auto_grow(3, 12)
            }),
            projects: selector(Vec::new(), window, cx),
            modes: selector(Vec::new(), window, cx),
            project: None,
            elsewhere: false,
            folder: cx.new(|cx| InputState::new(window, cx).placeholder("~/Projects/my-app")),
            engine: None,
            mode: PermissionMode::Manual,
            own_copy: None,
            refresh: true,
            started: None,
            problem: None,
            give_back: None,
        }
    }

    pub(super) fn events(
        &self,
        window: &mut Window,
        cx: &mut Context<CodeView>,
    ) -> Vec<Subscription> {
        vec![
            cx.subscribe_in(
                &self.prompt,
                window,
                |view, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { shift: false, .. } => {
                        view.start_agent(false, window, cx);
                    }
                    _ => cx.notify(),
                },
            ),
            cx.subscribe_in(
                &self.folder,
                window,
                |view, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => view.start_agent(false, window, cx),
                    _ => cx.notify(),
                },
            ),
            cx.subscribe(&self.projects, |view, _, event, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    view.new_agent.project = Some(value.clone());
                    view.new_agent.own_copy = None;
                    cx.notify();
                }
            }),
            cx.subscribe(&self.modes, |view, _, event, cx| {
                if let SelectEvent::Confirm(Some(value)) = event
                    && let Some(mode) = PermissionMode::ALL
                        .into_iter()
                        .find(|mode| mode_slug(*mode) == value)
                {
                    view.new_agent.mode = mode;
                    cx.notify();
                }
            }),
        ]
    }
}
