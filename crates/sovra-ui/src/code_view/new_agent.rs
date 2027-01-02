//! **New agent**: say what it should do, and it starts. The project, who does the work
//! and whether it gets its own copy are chosen already and can be changed here.

use super::*;
use crate::remote_control_view::decline_phone_action;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::prelude::FluentBuilder as _;
use sovra_core::code::AgentStart;
use sovra_core::code::board;
use sovra_core::code::feature::Feature;
use sovra_core::code::start_check::{
    NotReady, StartAnswer, StartForm, StartQuestion, copy_by_default, not_ready,
};
use sovra_core::code::{
    bring_in::PASSWORD_AT_THE_COMPUTER,
    starting_point::{SAVE_AT_THE_COMPUTER, StartingPoint},
    terminal_agents::Name,
};

const PROMPT_LABEL: &str = "What the new session should do";
/// Files with a password in them shown to choose from; the others are left out.
const MAX_SECRET_SHOWN: usize = 200;

impl CodeView {
    pub(crate) fn has_agent_draft(&self, cx: &App) -> bool {
        matches!(self.new_agent.brief, ProjectBrief::Pending(..))
            || self.new_agent.started.is_some()
            || self.new_agent.question.is_some()
            || self.new_agent.give_back.is_some()
            || !self.new_agent.prompt.read(cx).value().trim().is_empty()
            || !self.new_agent.goal.read(cx).value().trim().is_empty()
            || !self.new_agent.name.read(cx).value().trim().is_empty()
    }

    /// Keep the whole brief editable and use the same Start control and
    /// confirmations as a hand-written request. Opening Code alone runs nothing.
    pub(crate) fn review_chat_project(
        &mut self,
        folder: String,
        brief: String,
        cx: &mut Context<Self>,
    ) {
        self.new_agent.brief = ProjectBrief::Pending(folder, brief);
        cx.notify();
    }

    pub(super) fn show_prepared_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.new_agent.brief, ProjectBrief::Pending(..))
            && let ProjectBrief::Pending(folder, brief) = std::mem::take(&mut self.new_agent.brief)
        {
            self.carried = None;
            self.forget_suggestion();
            self.new_agent_with(&brief, window, cx);
            self.new_agent_in(&folder, window, cx);
            self.new_agent.brief = ProjectBrief::Reviewing;
        }
    }

    /// Opens New agent.
    pub(crate) fn show_new_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A request from Chat and its proposed destination are a single draft.
        // Browsing Git or another agent must not redirect it to that project.
        if !matches!(self.new_agent.brief, ProjectBrief::Reviewing)
            || self.new_agent.prompt.read(cx).value().trim().is_empty()
        {
            self.new_agent.brief = ProjectBrief::Manual;
            self.new_agent.reset_project_defaults();
            self.new_agent.problem = None;
            self.new_agent.elsewhere = false;
            self.new_agent.nudged = false;
            self.new_agent.saved = None;
            self.new_agent.project = None;
        }
        self.page = Page::New;
        self.panels.strip = Strip::None;
        if !self.rail_fits() {
            self.rail_open = None;
        }
        self.keyboard_to_prompt(window, cx);
        // Who is here and signed in may have changed since the page was last open.
        self.look_for_helpers(cx);
        cx.notify();
    }

    /// Starts a session from words typed outside this form (the Cockpit's own
    /// line), with what the form would choose by itself for a fresh request,
    /// and says how that went. The page the person is on stays.
    ///
    /// The form's own request, name, goal and choices are set aside for the
    /// start and put back after it: a sentence typed elsewhere must neither be
    /// started under a name or into a goal that cannot be seen from there, nor
    /// cost the request someone left in the form.
    ///
    /// When something has to be said or asked first (nothing to work in, a
    /// helper that is not ready, a folder someone else works in) the form is
    /// opened with the words in place and its own reason showing. When the form
    /// already holds a request, neither is touched and the reason is returned.
    pub(super) fn start_from_words(
        &mut self,
        words: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Outside {
        let aside = self.set_form_aside(window, cx);
        self.new_agent.prompt.update(cx, |input, cx| {
            input.set_value(words.trim().to_owned(), window, cx);
        });
        let snapshot = self.snapshot(cx);
        self.fill_new_agent(&snapshot, window, cx);
        let in_the_way = self
            .missing(cx)
            .map(|missing| match missing {
                NotReady::Question => {
                    "New session is waiting for your answer about another session.".to_owned()
                }
                NotReady::NoRequest | NotReady::NoFolder | NotReady::Helper { .. } => {
                    missing.words()
                }
            })
            .or_else(|| {
                (!self.wants_copy(cx) && self.folder_busy(cx)).then(|| {
                    "Another session is working in this folder, and Sovra could not give a new one its own copy."
                        .to_owned()
                })
            });
        let Some(why) = in_the_way else {
            let own_copy = self.wants_copy(cx);
            self.launch(true, own_copy, window, cx);
            let title = self.new_agent.started.as_mut().map(|started| {
                started.outside = true;
                started.title.clone()
            });
            self.put_form_back(aside, window, cx);
            // Nothing stood in the way, so it went out.
            return title.map_or_else(
                || Outside::Kept("Sovra could not start that session.".to_owned()),
                Outside::Started,
            );
        };
        if aside.holds_a_request() {
            self.put_form_back(aside, window, cx);
            return Outside::Kept(format!(
                "{why} Open New session to sort that out. What you typed here stays."
            ));
        }
        // The form takes over. What it is called and the goal it joins are
        // seen there, so they are the form's again.
        let Aside { name, goal, .. } = aside;
        self.new_agent
            .name
            .update(cx, |input, cx| input.set_value(name, window, cx));
        self.new_agent
            .goal
            .update(cx, |input, cx| input.set_value(goal, window, cx));
        // Says the reason under Start, or asks its question, as a press there.
        self.start_agent(true, window, cx);
        self.page = Page::New;
        self.panels.strip = Strip::None;
        self.new_agent.refresh = true;
        self.keyboard_to_prompt(window, cx);
        self.look_for_helpers(cx);
        cx.notify();
        Outside::Form
    }

    /// Takes the form's request and choices out of it and leaves it as it is
    /// for a fresh request. [`Self::put_form_back`] undoes it.
    fn set_form_aside(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Aside {
        let form = &mut self.new_agent;
        let aside = Aside {
            brief: std::mem::take(&mut form.brief),
            prompt: form.prompt.read(cx).value().to_string(),
            name: form.name.read(cx).value().to_string(),
            goal: form.goal.read(cx).value().to_string(),
            project: form.project.take(),
            elsewhere: std::mem::take(&mut form.elsewhere),
            engine: form.engine.take(),
            mode: form.mode.take(),
            own_copy: form.own_copy.take(),
            problem: form.problem.take(),
            nudged: std::mem::take(&mut form.nudged),
            saved: form.saved.take(),
            given_back: form.give_back.is_some(),
        };
        form.refresh = true;
        for field in [&form.name, &form.goal] {
            field.update(cx, |input, cx| input.set_value("", window, cx));
        }
        aside
    }

    fn put_form_back(&mut self, aside: Aside, window: &mut Window, cx: &mut Context<Self>) {
        let form = &mut self.new_agent;
        form.brief = aside.brief;
        form.project = aside.project;
        form.elsewhere = aside.elsewhere;
        form.engine = aside.engine;
        form.mode = aside.mode;
        form.own_copy = aside.own_copy;
        form.problem = aside.problem;
        form.nudged = aside.nudged;
        form.saved = aside.saved;
        // Its pickers were filled for the start: they are filled again for
        // what the form holds the next time it is opened.
        form.refresh = true;
        form.prompt
            .update(cx, |input, cx| input.set_value(aside.prompt, window, cx));
        form.name
            .update(cx, |input, cx| input.set_value(aside.name, window, cx));
        form.goal
            .update(cx, |input, cx| input.set_value(aside.goal, window, cx));
    }

    /// Who does the new agent's work: Sovra's own helper, or an engine by its id.
    pub(super) fn choose_new_agent_helper(&mut self, helper: &str) {
        // A model's name belongs to the program it was typed for.
        if self.new_agent.engine.as_deref() != Some(helper) {
            self.new_agent.model_next = Some(String::new());
        }
        self.new_agent.engine = Some(helper.to_owned());
    }

    /// Puts words in New agent's box: `/new-agent fix the login page`.
    pub(crate) fn new_agent_with(
        &mut self,
        prompt: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !prompt.trim().is_empty() {
            self.new_agent.brief = ProjectBrief::Manual;
            self.new_agent.prompt.update(cx, |input, cx| {
                input.set_value(prompt.trim().to_owned(), window, cx);
            });
        }
        self.show_new_agent(window, cx);
    }

    /// The project in front, as New agent's picker names it.
    fn project_here(&self, known: &[String], cx: &App) -> Option<String> {
        let here = self
            .shell
            .upgrade()?
            .read(cx)
            .state
            .code
            .current_project()?;
        known
            .iter()
            .find(|project| sovra_core::code::projects::same(project, &here))
            .cloned()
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
        if self.target(cx).is_some_and(|previous| previous != folder) {
            self.new_agent.reset_project_defaults();
        }
        self.new_agent.elsewhere = true;
        self.new_agent.own_copy = None;
        self.new_agent.folder.update(cx, |input, cx| {
            input.set_value(folder.to_owned(), window, cx);
        });
        cx.notify();
    }

    /// Whether the new agent gets its own copy: the person's choice, or yes when
    /// another agent is busy in that folder. A folder with nothing saved yet is
    /// asked about when it starts.
    fn wants_copy(&self, cx: &App) -> bool {
        self.new_agent.own_copy.unwrap_or_else(|| {
            let refused = self
                .target(cx)
                .is_some_and(|folder| self.new_agent.refused.contains(&folder));
            copy_by_default(self.folder_busy(cx), refused)
        })
    }

    fn folder_busy(&self, cx: &App) -> bool {
        let Some(project) = self.target(cx) else {
            return false;
        };
        self.shell
            .upgrade()
            .is_some_and(|shell| shell.read(cx).state.code.board.folder_in_use(&project))
    }

    /// What Start still needs, if anything.
    fn missing(&self, cx: &App) -> Option<NotReady> {
        let chosen = self.new_agent.engine.as_deref();
        let rows = self.helper_rows(cx);
        let helper = rows.as_ref().and_then(|rows| {
            rows.iter().find(|row| match chosen {
                Some(id) if id != BUILT_IN_HELPER => row.id == Some(id),
                Some(_) | None => row.id.is_none(),
            })
        });
        let folder = self.target(cx);
        not_ready(&StartForm {
            prompt: self.new_agent.prompt.read(cx).value().as_ref(),
            folder: folder.as_deref(),
            helper,
            question_open: self.new_agent.question.is_some(),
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
        self.fill_new_agent(snapshot, window, cx);
    }

    /// Chooses what the person has not: the project in front, who did the last
    /// session's work there and how much that one asked.
    fn fill_new_agent(&mut self, snapshot: &Snapshot, window: &mut Window, cx: &mut Context<Self>) {
        if !snapshot.loaded {
            // The projects are still being read; they come with the next event.
            return;
        }
        let known: Vec<_> = snapshot
            .projects
            .iter()
            .map(|entry| entry.folder.clone())
            .collect();
        if self
            .new_agent
            .project
            .as_ref()
            .is_some_and(|old| !known.contains(old))
        {
            self.new_agent.reset_project_defaults();
            self.new_agent.project = None;
        }
        if known.is_empty() {
            // The first project: its folder is asked for here.
            self.new_agent.elsewhere = true;
            self.new_agent.project = None;
        }
        if self.new_agent.project.is_none() {
            // A new agent starts in the project in front.
            self.new_agent.project = self
                .project_here(&known, cx)
                .or_else(|| {
                    snapshot
                        .active
                        .as_ref()
                        .map(board::project_of)
                        .filter(|here| known.contains(here))
                })
                .or_else(|| known.first().cloned());
        }
        self.new_agent.refresh = false;
        // Keep the distinguishing part visible even in a narrow picker. Only
        // the label is shortened, never the folder used to start the agent.
        let projects: Vec<Choice> = snapshot
            .projects
            .iter()
            .map(|entry| {
                Choice::new(
                    &entry.folder,
                    &format!("{} · {}", entry.heading(), entry.folder),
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
            // While browsing another folder the picker still remembers the
            // previous project, so the person can go back to it.
            if self.new_agent.elsewhere {
                return None;
            }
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
        let mode = self
            .new_agent
            .mode
            .or_else(|| last.map(|session| session.mode))
            .unwrap_or_default()
            .effective(snapshot.sandboxed);
        self.new_agent.mode = Some(mode);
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
    /// When something is missing the reason is said under Start instead.
    pub(super) fn start_agent(
        &mut self,
        another: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.missing(cx).is_some() {
            self.new_agent.nudged = true;
            cx.notify();
            return;
        }
        let own_copy = self.wants_copy(cx);
        if !own_copy && self.folder_busy(cx) {
            // Two agents in one folder: asked, never only remarked on.
            self.ask(
                Asked {
                    question: StartQuestion::Busy { reason: None },
                    start: None,
                    another,
                    unfocused: true,
                },
                cx,
            );
            return;
        }
        self.launch(another, own_copy, window, cx);
    }

    fn launch(
        &mut self,
        another: bool,
        own_copy: bool,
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
        let name = match Name(self.new_agent.name.read(cx).value().to_string()).checked() {
            Ok(name) => name,
            Err(reason) => {
                self.new_agent.problem = Some(reason.into());
                self.new_agent
                    .name
                    .read(cx)
                    .focus_handle(cx)
                    .focus(window, cx);
                cx.notify();
                return;
            }
        };
        self.new_agent.problem = None;
        self.new_agent.nudged = false;
        self.new_agent.saved = None;
        // Kept in its box: the next agent started here joins the same goal.
        let feature = Feature::new(self.new_agent.goal.read(cx).value().as_ref());
        let surface = if engine.as_deref().is_some_and(has_own_screen)
            && self.new_agent.own_screen.unwrap_or(true)
        {
            sovra_core::code::Surface::Terminal
        } else {
            sovra_core::code::Surface::Transcript
        };
        let engine_model = (surface == sovra_core::code::Surface::Terminal
            && engine
                .as_deref()
                .is_some_and(sovra_core::code::engine::tui_takes_model))
        .then(|| {
            self.new_agent
                .engine_model
                .read(cx)
                .value()
                .trim()
                .to_owned()
        })
        .filter(|model| !model.is_empty());
        let start = AgentStart {
            name,
            create_folder: false,
            feature,
            folder,
            prompt,
            engine,
            mode: self.new_agent.mode.unwrap_or_default(),
            own_copy,
            // The person is asked before a starting point is saved.
            starting_point: StartingPoint::Ask,
            surface,
            engine_model,
        };
        self.new_agent.started = Some(StartedAgent {
            title: start.title(),
            words: Words::of(&start),
            follow: !another,
            outside: false,
        });
        self.dispatch(CodeCommand::StartAgent(start), cx);
        // A request and a name are for one session.
        self.new_agent
            .prompt
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.new_agent
            .name
            .update(cx, |input, cx| input.set_value("", window, cx));
        if another {
            // Two agents in one folder is the case a copy is for; decide it afresh.
            self.new_agent.own_copy = None;
        }
    }

    /// Opens a question and gives it the keyboard. The keyboard goes to the
    /// question, not to one of its answers, so a second Enter answers nothing.
    /// While another question is open this one waits its turn: neither start's
    /// words may be dropped.
    fn ask(&mut self, asked: Asked, cx: &mut Context<Self>) {
        if self.new_agent.question.is_some() {
            self.new_agent.waiting.push_back(asked);
        } else {
            self.new_agent.question = Some(asked);
        }
        cx.notify();
    }

    /// A start that was sent came back with a question. It is asked on New agent,
    /// which comes forward when the person has gone elsewhere in Code: otherwise
    /// nothing would say that the agent they asked for has not started.
    fn ask_about_start(&mut self, asked: Asked, cx: &mut Context<Self>) {
        if self.page != Page::New {
            self.page = Page::New;
            self.panels.strip = Strip::None;
        }
        self.ask(asked, cx);
    }

    /// Whether New agent waits for the person's answer about an agent that has not started.
    pub(super) fn asking_about_start(&self) -> bool {
        self.new_agent.question.is_some()
    }

    /// The next question that was waiting, if any, now that one is settled.
    fn next_question(&mut self) {
        self.new_agent.question = self.new_agent.waiting.pop_front().map(|mut asked| {
            asked.unfocused = true;
            asked
        });
    }

    /// Questions about the agent called `title` are settled: it started, or it
    /// said itself why it could not.
    fn settle_questions_about(&mut self, title: &str) {
        let about = |asked: &Asked| asked.start.as_ref().map(AgentStart::title);
        self.new_agent
            .waiting
            .retain(|asked| about(asked).as_deref() != Some(title));
        if self
            .new_agent
            .question
            .as_ref()
            .is_some_and(|asked| about(asked).as_deref() == Some(title))
        {
            self.next_question();
        }
    }

    /// Sovra has to ask before this agent can start, or cannot give it a copy.
    pub(super) fn start_asks(
        &mut self,
        event: &CodeEvent,
        state: &CodeState,
        cx: &mut Context<Self>,
    ) {
        match event {
            CodeEvent::AgentFolderMissing { start } => {
                self.ask_about_start(
                    Asked {
                        question: StartQuestion::CreateFolder {
                            folder: start.folder.clone(),
                        },
                        start: Some(start.clone()),
                        another: false,
                        unfocused: true,
                    },
                    cx,
                );
            }
            CodeEvent::StartingPointNeeded {
                start,
                files,
                private,
                secret,
            } => {
                let busy = state.board.folder_in_use(&start.folder);
                // With a yes still in it, the folder changed after that yes.
                let before = match &start.starting_point {
                    StartingPoint::Save(agreed) => Some(agreed),
                    StartingPoint::Ask | StartingPoint::Never => None,
                };
                self.ask_about_start(
                    Asked {
                        question: StartQuestion::about_starting_point(
                            *files, busy, *private, secret, before,
                        ),
                        start: Some(start.clone()),
                        another: false,
                        unfocused: true,
                    },
                    cx,
                );
            }
            CodeEvent::CopyNotPossible { start, reason } => {
                self.new_agent.refused.insert(start.folder.clone());
                // Said in the question; the page's own banner need not repeat it.
                self.new_agent.problem = Some(reason.clone());
                let question = if state.board.folder_in_use(&start.folder) {
                    StartQuestion::Busy {
                        reason: Some(reason.clone()),
                    }
                } else {
                    StartQuestion::NoCopy {
                        reason: reason.clone(),
                    }
                };
                self.ask_about_start(
                    Asked {
                        question,
                        start: Some(start.clone()),
                        another: false,
                        unfocused: true,
                    },
                    cx,
                );
            }
            CodeEvent::StartingPointSaved { folder, files } => {
                self.new_agent.refused.remove(folder);
                let holds = match files {
                    1 => "1 file".to_owned(),
                    files => format!("{files} files"),
                };
                self.new_agent.saved = Some(format!(
                    "Saved a starting point of {} ({holds}). Each session can have its own copy now.",
                    board::folder_name(folder)
                ));
            }
            _ => {}
        }
    }

    /// The person answered the open question. Saving a starting point is not for a phone
    /// to say yes to: the question stays open for the person at the computer.
    fn answer_start(&mut self, answer: StartAnswer, window: &mut Window, cx: &mut Context<Self>) {
        if answer == StartAnswer::Save && decline_phone_action(SAVE_AT_THE_COMPUTER, cx) {
            return;
        }
        let Some(asked) = self.new_agent.question.take() else {
            return;
        };
        let agreed = asked.question.agreed();
        match (answer, asked.start) {
            // Nothing was sent yet: the words are still in the box.
            (StartAnswer::Wait | StartAnswer::Save | StartAnswer::Create, None) => {}
            (StartAnswer::Create, Some(start)) => {
                self.dispatch(
                    CodeCommand::StartAgent(AgentStart {
                        create_folder: true,
                        ..start
                    }),
                    cx,
                );
            }
            (StartAnswer::Wait, Some(start)) => {
                // Another start may be on its way: only this one is given up.
                let title = start.title();
                self.new_agent
                    .started
                    .take_if(|started| started.title == title);
                self.new_agent.give_back = Some(Words::of(&start));
            }
            (StartAnswer::WithoutCopy, None) => {
                self.launch(asked.another, false, window, cx);
            }
            (StartAnswer::WithoutCopy, Some(start)) => {
                self.dispatch(
                    CodeCommand::StartAgent(AgentStart {
                        own_copy: false,
                        ..start
                    }),
                    cx,
                );
            }
            (StartAnswer::Save, Some(start)) => {
                self.dispatch(
                    CodeCommand::StartAgent(AgentStart {
                        starting_point: StartingPoint::Save(agreed),
                        ..start
                    }),
                    cx,
                );
            }
        }
        self.next_question();
        if self.new_agent.question.is_none() {
            self.keyboard_to_prompt(window, cx);
        }
        cx.notify();
    }

    /// Gives the box the keyboard after a press somewhere else. Enter in it starts a
    /// session, and a person may press Enter twice. So with a request in it the area around
    /// it gets the keyboard then, as in the chat: `Shell::return_to_message_box`.
    fn keyboard_to_prompt(&self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = self.new_agent.prompt.read(cx);
        let field = prompt.focus_handle(cx);
        let empty = prompt.value().trim().is_empty() && self.new_agent.give_back.is_none();
        let was_there = field.is_focused(window);
        field.focus(window, cx);
        if empty || was_there {
            return;
        }
        let area = self.new_agent.prompt_area.clone();
        // The shell may be in the middle of the press itself, as with `/new-agent`.
        let shell = self.shell.clone();
        window.defer(cx, move |window, cx| {
            let by_key = shell
                .upgrade()
                .is_some_and(|shell| shell.read(cx).keyboard.by_key());
            if by_key {
                area.focus(window, cx);
            }
        });
    }

    /// The agent opened: go to it, unless the person is already writing the next.
    pub(super) fn agent_started(&mut self, session: &CodeSessionSummary) {
        self.settle_questions_about(&session.title);
        if let Some(started) = self
            .new_agent
            .started
            .take_if(|started| started.title == session.title)
            // One started from outside the form leaves the form as it is.
            .filter(|started| !started.outside)
        {
            // Its folder is one of the projects now.
            self.new_agent.elsewhere = false;
            self.new_agent.brief = ProjectBrief::Manual;
            self.new_agent.problem = None;
            self.new_agent.project = Some(board::project_of(session));
            self.new_agent.refresh = true;
            // The next session chooses its own model.
            self.new_agent.model_next = Some(String::new());
            // A question still open is about another start: the page stays for it.
            if started.follow && self.page == Page::New && self.new_agent.question.is_none() {
                self.page = Page::Session;
            }
            // "Start" was the last agent of its goal; "Start and add another" keeps
            // the goal for the next one.
            if started.follow {
                self.new_agent.goal_next = Some(String::new());
            }
        }
    }

    /// It could not start: the request goes back in the box, so nothing is lost.
    ///
    /// Only the request this page is waiting on: another start that failed (an
    /// earlier one, or one from a phone) must not hand back this one's words while
    /// its agent is in fact running. The bell says which agent could not start.
    ///
    /// Returns the request when it was typed outside the form and the form
    /// holds another: the form would have no room to give it back, so the
    /// caller does, where it was typed.
    pub(super) fn agent_not_started(
        &mut self,
        title: &str,
        message: &str,
        cx: &App,
    ) -> Option<String> {
        self.settle_questions_about(title);
        let started = self
            .new_agent
            .started
            .take_if(|started| started.title == title)?;
        let form = &self.new_agent;
        let holds = !form.prompt.read(cx).value().trim().is_empty()
            || !matches!(form.brief, ProjectBrief::Manual)
            || form.give_back.is_some();
        if started.outside && holds {
            return Some(started.words.prompt);
        }
        self.new_agent.problem = Some(message.to_owned());
        self.new_agent.give_back = Some(started.words);
        None
    }

    pub(super) fn new_agent_page(
        &mut self,
        snapshot: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        if let Some(words) = self.new_agent.give_back.take()
            && self.new_agent.prompt.read(cx).value().trim().is_empty()
        {
            self.new_agent
                .prompt
                .update(cx, |input, cx| input.set_value(words.prompt, window, cx));
            if self.new_agent.name.read(cx).value().trim().is_empty() {
                self.new_agent
                    .name
                    .update(cx, |input, cx| input.set_value(words.name, window, cx));
            }
        }
        if let Some(model) = self.new_agent.model_next.take() {
            self.new_agent
                .engine_model
                .update(cx, |input, cx| input.set_value(model, window, cx));
        }
        if let Some(goal) = self.new_agent.goal_next.take() {
            self.new_agent
                .goal
                .update(cx, |input, cx| input.set_value(goal, window, cx));
        }
        let missing = self.missing(cx);
        let ready = missing.is_none();
        // Said once the person has typed something, or pressed Enter to start.
        let typed = self.new_agent.nudged
            || !self.new_agent.prompt.read(cx).value().trim().is_empty()
            || (self.new_agent.elsewhere
                && !self.new_agent.folder.read(cx).value().trim().is_empty());
        let reason = missing.filter(|_| typed).map(NotReady::words);
        let busy = self.folder_busy(cx);
        let own_copy = self.wants_copy(cx);
        let chosen = self
            .new_agent
            .engine
            .clone()
            .unwrap_or_else(|| BUILT_IN_HELPER.to_owned());
        let question = self
            .new_agent
            .question
            .clone()
            .map(|asked| self.start_question(&asked, window, cx));
        let asking = question.is_some();
        let own_screen = has_own_screen(&chosen) && self.new_agent.own_screen.unwrap_or(true);
        let reviewing = matches!(self.new_agent.brief, ProjectBrief::Reviewing);
        let title = if reviewing {
            "Review your project"
        } else {
            "What should it do?"
        };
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
                    .aria_label(title)
                    .whitespace_normal()
                    .sovra_text(TextRole::PageTitle, cx)
                    .child(title),
            )
            .children(reviewing.then(|| {
                let folder = self
                    .target(cx)
                    .unwrap_or_else(|| "Choose a project folder".into());
                let path = sovra_core::code::visible::visible(&folder).into_owned();
                let hint =
                    "Edit the request from Chat below. Nothing starts until you choose Start.";
                v_flex()
                    .id("code-project-brief")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(format!("Project folder · {path}. {hint}"))
                    .w_full()
                    .min_w_0()
                    .gap(t.space.small)
                    .child(
                        div()
                            .whitespace_normal()
                            .sovra_text(TextRole::Body, cx)
                            .child(format!("Project folder · {path}")),
                    )
                    .child(
                        div()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .child(hint),
                    )
            }))
            .child(self.new_agent_box(ready, window, cx))
            // While a question is open it says the reason itself.
            .children(
                self.new_agent
                    .problem
                    .clone()
                    .filter(|_| !asking)
                    .map(|problem| {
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
                    }),
            )
            .child(self.helper_list(&chosen, window, cx))
            .children(self.screen_choice(&chosen, cx))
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
                                    snapshot
                                        .projects
                                        .iter()
                                        .find(|entry| Some(&entry.folder)
                                            == self.new_agent.project.as_ref())
                                        .map_or_else(
                                            || "none".to_owned(),
                                            sovra_core::code::projects::ProjectEntry::heading
                                        )
                                ))
                                .size_full(),
                            cx,
                        )
                        .into_any_element()
                    })
                    .child(labelled(
                        "code-new-agent-name-field",
                        "Name (optional)",
                        Input::new(&self.new_agent.name)
                            .id("code-new-agent-name")
                            .aria_label("Name of the session, optional")
                            .size_full(),
                        cx,
                    ))
                    .children((!own_screen).then(|| {
                        labelled(
                            "code-new-agent-mode-field",
                            "How much it asks first",
                            Select::new(&self.new_agent.modes)
                                .cursor_pointer()
                                .id("code-new-agent-mode")
                                .accessibility_label(format!(
                                    "How much it asks first: {}",
                                    self.new_agent.mode.unwrap_or_default().label()
                                ))
                                .size_full(),
                            cx,
                        )
                    }))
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
                        .tooltip("Choose a folder on this computer")
                        .on_click(cx.listener(
                            |view, press: &ClickEvent, window, cx| {
                                if !view.new_agent.elsewhere {
                                    // The folder box stays behind the chooser, so a path
                                    // can be typed if nothing is picked there.
                                    view.new_agent.elsewhere = true;
                                    view.new_agent.reset_project_defaults();
                                    // With all there that a session needs, Enter in the folder
                                    // box starts it. After a key the button keeps the keyboard.
                                    let starts = view.missing(cx).is_none();
                                    if !(starts && matches!(press, ClickEvent::Keyboard(_))) {
                                        view.new_agent
                                            .folder
                                            .read(cx)
                                            .focus_handle(cx)
                                            .focus(window, cx);
                                    }
                                    cx.notify();
                                }
                                view.choose_folder(window, cx);
                            },
                        )),
                    )
                    .children(
                        (self.new_agent.elsewhere && self.new_agent.project.is_some()).then(|| {
                            design::button("code-new-agent-known", "My projects", cx)
                                .ghost()
                                .tooltip("Back to the projects you already use")
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.new_agent.elsewhere = false;
                                    view.new_agent.reset_project_defaults();
                                    cx.notify();
                                }))
                        }),
                    ),
            )
            .child(copy_choice(own_copy, busy, cx))
            .child(self.goal_field(cx))
            .children(question)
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
            .children(reason.map(|reason| {
                div()
                    .id("code-new-agent-reason")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(reason.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(reason)
            }))
            .children(self.new_agent.saved.clone().map(|saved| {
                div()
                    .id("code-new-agent-saved")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(saved.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(saved)
            }))
            .children(
                self.new_agent
                    .started
                    .as_ref()
                    .filter(|_| !asking)
                    .map(|started| {
                        let words = format!("Starting “{}”…", started.title);
                        div()
                            .id("code-new-agent-status")
                            .test_support()
                            .role(Role::Status)
                            .aria_label(words.clone())
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(words)
                    }),
            );
        div()
            .id("code-new-agent")
            .test_support()
            .role(Role::Group)
            .aria_label("New session")
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .child(h_flex().w_full().min_w_0().justify_center().child(body))
            .into_any_element()
    }

    /// The overall goal several agents share: optional, and kept while more agents
    /// are added. The goals already in this project are offered to join.
    fn goal_field(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let project = self.target(cx);
        let mut known: Vec<Feature> = Vec::new();
        if let Some(shell) = self.shell.upgrade() {
            for card in shell.read(cx).state.code.board.by_number() {
                if let Some(feature) = card.feature.as_ref()
                    && Some(&card.project) == project.as_ref()
                    && known.len() < MAX_GOALS
                    && !known.iter().any(|one| one.id == feature.id)
                {
                    known.push(feature.clone());
                }
            }
        }
        let mut field = v_flex()
            .id("code-new-agent-goal-field")
            .test_support()
            .w_full()
            .min_w_0()
            .gap(t.space.hair)
            .child(
                div()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child("Overall goal (optional)"),
            )
            .child(
                div().w_full().min_w_0().h(t.layout.control_height).child(
                    Input::new(&self.new_agent.goal)
                        .id("code-new-agent-goal")
                        .aria_label(
                            "Overall goal, optional. For example: Let people sign up from their phone",
                        )
                        .size_full(),
                ),
            )
            .child(
                agents::caption(GOAL_HINT, cx)
                    .id("code-new-agent-goal-hint")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(GOAL_HINT),
            );
        if !known.is_empty() {
            let mut joins = h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.compact)
                .child(
                    div()
                        .flex_shrink_0()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child("Join a goal in this project:"),
                );
            for (index, feature) in known.into_iter().enumerate() {
                let heading = feature.heading();
                joins = joins.child(
                    design::button(format!("code-new-agent-join-{index}"), "", cx)
                        .small()
                        .ghost()
                        .max_w_full()
                        .min_w_0()
                        .accessibility_label(format!("Join the goal: {heading}"))
                        .tooltip("Put this goal in the box above")
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .sovra_text(TextRole::Caption, cx)
                                .child(heading),
                        )
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.new_agent.goal.update(cx, |input, cx| {
                                input.set_value(feature.goal.clone(), window, cx);
                            });
                            cx.notify();
                        })),
                );
            }
            field = field.child(joins);
        }
        field.into_any_element()
    }

    /// The box the request is written in: the drawing's pill with its "New
    /// session" chip and the round arrow that starts it. The arrow is ready by
    /// the same rule as **Start** under the form, which stays for someone who
    /// reads the choices first.
    fn new_agent_box(&self, ready: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let area = &self.new_agent.prompt_area;
        let focused = self
            .new_agent
            .prompt
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        let chip = design::message_chip(
            "code-new-agent-chip",
            design::ChipKind::New,
            None,
            "New session",
            cx,
        );
        // The words keep their own id and their place for the keyboard; a
        // press on the arrow beside them is the arrow's alone.
        let field = div()
            .id("code-new-agent-prompt")
            .test_support()
            .map(|this| {
                let name = area.is_focused(window).then_some(PROMPT_LABEL);
                crate::keyboard::around_box(this, area, name, &self.new_agent.prompt)
            })
            .w_full()
            .min_w_0()
            .child(
                Textarea::new(&self.new_agent.prompt)
                    .aria_label(PROMPT_LABEL)
                    // The pill is the box: the words have no edge of their own.
                    .appearance(false)
                    .bordered(false)
                    .w_full(),
            );
        let send = design::send_button("code-new-agent-send", ready, cx)
            .accessibility_label("Start")
            .tooltip("Start it and watch it work (Enter)")
            .on_click(cx.listener(|view, _, window, cx| {
                view.start_agent(false, window, cx);
            }));
        talk_rows::pill("code-new-agent-box", focused, chip, field, Some(send), cx)
            .into_any_element()
    }

    /// The open question: what is asked, what to know first, and its answers.
    /// Tab reaches the answers and Enter presses one; Escape starts nothing.
    fn start_question(
        &mut self,
        asked: &Asked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let focus = self.new_agent.question_focus.clone();
        if let Some(open) = self.new_agent.question.as_mut()
            && std::mem::take(&mut open.unfocused)
        {
            let focus = focus.clone();
            cx.defer_in(window, move |_, window, cx| window.focus(&focus, cx));
        }
        let words = asked.question.words();
        let about = asked
            .start
            .as_ref()
            .map(|start| format!("For “{}”.", start.title()));
        let mut answers = h_flex().w_full().min_w_0().flex_wrap().gap(t.space.small);
        for (index, (answer, label)) in asked.question.answers().into_iter().enumerate() {
            let id = format!("code-new-agent-answer-{}", answer.slug());
            let button = if index == 0 {
                design::primary_button(id, label, cx)
            } else if answer == StartAnswer::Wait {
                design::button(id, label, cx).ghost()
            } else {
                design::button(id, label, cx)
            };
            answers = answers.child(button.on_click(cx.listener(move |view, _, window, cx| {
                view.answer_start(answer, window, cx);
            })));
        }
        v_flex()
            .id("code-new-agent-question")
            .test_support()
            .role(Role::Group)
            .aria_label(words.clone())
            .track_focus(&focus)
            // Esc is Code's own key for stepping back: here it answers "start nothing".
            .on_action(cx.listener(|view, _: &ClosePanel, window, cx| {
                view.answer_start(StartAnswer::Wait, window, cx);
            }))
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .rounded(t.radius.card)
            .border_1()
            .border_color(if focus.is_focused(window) {
                cx.theme().ring
            } else {
                design::unseen()
            })
            .sovra_surface(Surface::Subtle, cx)
            .children(about.map(|about| agents::caption(about, cx)))
            .child(
                div()
                    .id("code-new-agent-question-words")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(words.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .child(words),
            )
            .children(asked.question.note().map(|note| {
                agents::caption(note.clone(), cx)
                    .id("code-new-agent-question-note")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(note)
            }))
            .children(asked.question.left_out().map(|left_out| {
                agents::caption(left_out.clone(), cx)
                    .id("code-new-agent-question-left-out")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(left_out)
            }))
            .children(Self::secret_files(&asked.question, cx))
            .child(answers)
            .into_any_element()
    }

    /// The files a starting point leaves out for what is in them, each with a tick
    /// that includes it all the same.
    fn secret_files(question: &StartQuestion, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let note = question.secret_note()?;
        let files = question.secret();
        let ticks = files
            .iter()
            .take(MAX_SECRET_SHOWN)
            .enumerate()
            .map(|(index, file)| {
                let path = sovra_core::code::visible::visible(&file.path).into_owned();
                Checkbox::new(("code-new-agent-secret", index))
                    .cursor_pointer()
                    .accessibility_label(format!("Include {path} anyway"))
                    .label(path)
                    .checked(file.include)
                    .on_click(cx.listener(move |view, checked: &bool, _, cx| {
                        if decline_phone_action(PASSWORD_AT_THE_COMPUTER, cx) {
                            return;
                        }
                        if let Some(asked) = &mut view.new_agent.question {
                            asked.question.include(index, *checked);
                        }
                        cx.notify();
                    }))
            })
            .collect::<Vec<_>>();
        let more = files.len().saturating_sub(MAX_SECRET_SHOWN);
        Some(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .child(
                    agents::caption(note.clone(), cx)
                        .id("code-new-agent-secret-note")
                        .test_support()
                        .role(Role::Note)
                        .aria_label(note)
                        .text_color(cx.theme().warning),
                )
                .child(
                    v_flex()
                        .id("code-new-agent-secret-files")
                        .test_support()
                        .role(Role::Group)
                        .aria_label("Files left out for what is in them. Tick one to include it")
                        .w_full()
                        .min_w_0()
                        .max_h(t.chat.thinking_max_height)
                        .overflow_y_scroll()
                        .gap(t.space.compact)
                        .children(ticks)
                        .children((more > 0).then(|| {
                            agents::caption(
                                format!("{more} more are left out. They are not listed here."),
                                cx,
                            )
                        })),
                )
                .into_any_element(),
        )
    }
}

/// Its own copy, or the project's own folder, with what that means.
/// Whether Sovra can run this helper's own screen.
fn has_own_screen(engine: &str) -> bool {
    sovra_core::code::engine::tui_command(engine, None, None, None).is_some()
}

impl CodeView {
    /// For another company's program: whether it runs in its own screen, and the
    /// model it should use there. Sovra's own helper has neither.
    fn screen_choice(&self, chosen: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !has_own_screen(chosen) {
            return None;
        }
        let t = design::tokens(cx);
        let name = sovra_core::code::engine::engine_name(Some(chosen));
        let own_screen = self.new_agent.own_screen.unwrap_or(true);
        let takes_model = sovra_core::code::engine::tui_takes_model(chosen);
        let hint = if own_screen {
            let model_hint = if takes_model {
                String::new()
            } else {
                format!(" Choose its model inside {name}.")
            };
            format!(
                "{name} runs here as it does in your own terminal. It uses its own permissions \
                 and can change files or run commands without asking Sovra.{model_hint}"
            )
        } else {
            format!("{name} answers in Sovra's conversation, like Sovra's own helper.")
        };
        Some(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap(t.space.hair)
                        .child(
                            gpui_kit::component::switch::Switch::new("code-new-agent-screen")
                                .label("Use its own screen")
                                .checked(own_screen)
                                .on_click(cx.listener(|view, checked: &bool, _, cx| {
                                    view.new_agent.own_screen = Some(*checked);
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("code-new-agent-screen-hint")
                                .test_support()
                                .role(Role::Note)
                                .aria_label(hint.clone())
                                .whitespace_normal()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(t.text_secondary)
                                .child(hint),
                        ),
                )
                .children((own_screen && takes_model).then(|| {
                    // `labelled` grows along its row: a row of its own keeps that
                    // growth sideways.
                    h_flex().w_full().min_w_0().child(labelled(
                        "code-new-agent-engine-model-field",
                        "Its model (optional)",
                        Input::new(&self.new_agent.engine_model)
                            .id("code-new-agent-engine-model")
                            .aria_label(format!(
                                "The model {name} should use, as {name} names it, optional"
                            ))
                            .size_full(),
                        cx,
                    ))
                }))
                .into_any_element(),
        )
    }
}

fn copy_choice(own_copy: bool, busy: bool, cx: &mut Context<CodeView>) -> AnyElement {
    let t = design::tokens(cx);
    let hint = match (own_copy, busy) {
        (true, _) => {
            "It works in a separate copy, so it can't disturb other sessions. Bring its changes into the project when you're happy with them."
        }
        (false, true) => {
            "Another session is working in this folder. Sovra asks before this one starts there too."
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

/// Goals of the project offered to join on New agent.
const MAX_GOALS: usize = 3;
const GOAL_HINT: &str = "Helpers in sessions with the same goal know about each other. Press Start and add another to keep the goal for the next session. Later, choose it again under Join a goal in this project.";

/// What the person typed for a session, given back when it does not start.
pub(super) struct Words {
    prompt: String,
    name: String,
}

impl Words {
    fn of(start: &AgentStart) -> Self {
        Self {
            prompt: start.prompt.clone(),
            name: start.name.clone().unwrap_or_default(),
        }
    }
}

/// The agent asked for last, until it opens or fails to.
pub(super) struct StartedAgent {
    title: String,
    /// Given back to the page if it cannot start.
    words: Words,
    /// Go to it once it is there.
    follow: bool,
    /// Asked for outside the form, which is left as it is when it opens.
    outside: bool,
}

/// How a start asked for outside the form went ([`CodeView::start_from_words`]).
pub(super) enum Outside {
    /// Sent, under this title.
    Started(String),
    /// The form has the words and says what it needs first.
    Form,
    /// Nothing started and the form was not touched, for this reason.
    Kept(String),
}

/// What the form held while a session was started from outside it.
struct Aside {
    brief: ProjectBrief,
    prompt: String,
    name: String,
    goal: String,
    project: Option<String>,
    elsewhere: bool,
    engine: Option<String>,
    mode: Option<PermissionMode>,
    own_copy: Option<bool>,
    problem: Option<String>,
    nudged: bool,
    saved: Option<String>,
    /// A request that did not start is still on its way back to the box.
    given_back: bool,
}

impl Aside {
    /// Whether the form holds a request of the person's own: then it is not
    /// the place to hand another one to.
    fn holds_a_request(&self) -> bool {
        !self.prompt.trim().is_empty()
            || !matches!(self.brief, ProjectBrief::Manual)
            || self.given_back
    }
}

/// A question open on the page, and the start it is about.
#[derive(Clone)]
struct Asked {
    question: StartQuestion,
    /// What was sent and came back with the question. `None` while nothing has
    /// been sent: the answer then starts what the page holds.
    start: Option<AgentStart>,
    another: bool,
    /// The keyboard has not been given to it yet.
    unfocused: bool,
}

#[derive(Default)]
enum ProjectBrief {
    #[default]
    Manual,
    Pending(String, String),
    Reviewing,
}

/// The New agent page's own state: nothing here is saved.
pub(super) struct NewAgent {
    brief: ProjectBrief,
    pub(super) prompt: Entity<TextareaState>,
    /// What the session is called; empty to have it named after its request.
    name: Entity<InputState>,
    /// The overall goal the next agents share; empty for none.
    goal: Entity<InputState>,
    /// What the goal's box holds from the next frame on: nothing, once the last
    /// agent of a goal has started.
    goal_next: Option<String>,
    pub(super) projects: Entity<Selector>,
    pub(super) modes: Entity<Selector>,
    pub(super) project: Option<String>,
    /// A folder that is not one of the projects yet, and the box it is typed in.
    elsewhere: bool,
    pub(super) folder: Entity<InputState>,
    engine: Option<String>,
    /// Whether another company's program runs in its own screen (the usual way)
    /// or answers in Sovra's conversation. `None` is the usual way.
    own_screen: Option<bool>,
    /// The program's own name for the model it should use, when the person gave one.
    engine_model: Entity<InputState>,
    /// Empties that box on the next frame: another program was chosen, or a session
    /// has started with what it held.
    model_next: Option<String>,
    mode: Option<PermissionMode>,
    /// The person's own choice; `None` decides from who else is working there.
    pub(super) own_copy: Option<bool>,
    pub(super) refresh: bool,
    started: Option<StartedAgent>,
    pub(super) problem: Option<String>,
    give_back: Option<Words>,
    question: Option<Asked>,
    /// Questions that arrived while another was open, in the order they came.
    waiting: std::collections::VecDeque<Asked>,
    /// Where the keyboard goes when a question opens.
    question_focus: gpui_kit::FocusHandle,
    /// The area around the box, for when the box itself is no safe place for the
    /// keyboard. It is no tab stop, and Tab goes on from it to the box.
    prompt_area: gpui_kit::FocusHandle,
    /// Enter was pressed while Start was not available: say why.
    nudged: bool,
    /// Folders Sovra found it cannot copy; a new agent there is not given one.
    refused: BTreeSet<String>,
    /// A starting point was just saved, in plain words.
    saved: Option<String>,
}

impl NewAgent {
    /// A new destination gets its own defaults. A refresh of the helper list
    /// within one project must leave the person's choices alone.
    fn reset_project_defaults(&mut self) {
        self.engine = None;
        self.mode = None;
        self.own_copy = None;
        self.refresh = true;
    }

    pub(super) fn new(window: &mut Window, cx: &mut Context<CodeView>) -> Self {
        Self {
            brief: ProjectBrief::Manual,
            prompt: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder("Make the sign-up page work on phones…")
                    .submit_on_enter(true)
                    .auto_grow(3, 12)
            }),
            name: cx.new(|cx| InputState::new(window, cx).placeholder("Named after your request")),
            goal: cx.new(|cx| {
                InputState::new(window, cx).placeholder("Let people sign up from their phone")
            }),
            goal_next: None,
            projects: selector(Vec::new(), window, cx),
            modes: selector(Vec::new(), window, cx),
            project: None,
            elsewhere: false,
            folder: cx.new(|cx| InputState::new(window, cx).placeholder("~/Projects/my-app")),
            engine: None,
            own_screen: None,
            model_next: None,
            engine_model: cx
                .new(|cx| InputState::new(window, cx).placeholder("The program's usual model")),
            mode: None,
            own_copy: None,
            refresh: true,
            started: None,
            problem: None,
            give_back: None,
            question: None,
            waiting: std::collections::VecDeque::new(),
            question_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            prompt_area: cx.focus_handle(),
            nudged: false,
            refused: BTreeSet::new(),
            saved: None,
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
                &self.name,
                window,
                |view, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => view.start_agent(false, window, cx),
                    _ => cx.notify(),
                },
            ),
            cx.subscribe_in(
                &self.goal,
                window,
                |view, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => view.start_agent(false, window, cx),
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
                if let SelectEvent::Confirm(Some(value)) = event
                    && view.new_agent.project.as_ref() != Some(value)
                {
                    view.new_agent.project = Some(value.clone());
                    view.new_agent.reset_project_defaults();
                    cx.notify();
                }
            }),
            cx.subscribe(&self.modes, |view, _, event, cx| {
                if let SelectEvent::Confirm(Some(value)) = event
                    && let Some(mode) = PermissionMode::ALL
                        .into_iter()
                        .find(|mode| mode_slug(*mode) == value)
                {
                    view.new_agent.mode = Some(mode);
                    cx.notify();
                }
            }),
        ]
    }
}
