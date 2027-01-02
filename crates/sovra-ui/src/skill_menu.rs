//! Native skill and project suggestions. Text editing stays with the GPUI input; only popup
//! navigation keys are captured while suggestions are visible.

mod projects;

use gpui_kit::component::{
    ActiveTheme as _, Icon, Selectable as _, Sizable as _, input::InlineToken,
};
use gpui_kit::{
    Context, Focusable as _, IntoElement, KeyDownEvent, ParentElement as _, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};
use sovra_core::NavTab;
use sovra_core::skills::{Offered, Skill, SkillAction, SkillKind, slash_query};

use crate::design::{self, SovraStyled as _, TextRole};
use crate::knowledge_view::KnowledgePlace;
use crate::shell::Shell;

/// How long a set-up waits for its plugin to be added before giving up.
const HELPER_SETUP_WAIT: std::time::Duration = std::time::Duration::from_secs(120);

/// Said when a Code shortcut was given words that can be a group's. They stay in the box.
const NOT_FOR_CODE: &str = "These words can hold what a group shared, so they were not sent \
    to Code. Write what you want there in your own words.";

/// Whether `action` puts the words after the shortcut in front of a coding helper.
fn takes_words_to_code(action: SkillAction) -> bool {
    matches!(
        action,
        SkillAction::Code
            | SkillAction::CodeGoal
            | SkillAction::CodeInit
            | SkillAction::CodeReview
            | SkillAction::CodeNewAgent
            | SkillAction::CodeTellAgents
    )
}

/// The official plugin that sets up a coding helper, the chat command of its set-up
/// skill, and the request that starts it.
fn helper_setup(
    engine: &str,
) -> Option<(
    &'static sovra_core::plugins::OfficialPlugin,
    String,
    &'static str,
)> {
    let engine = sovra_core::code::engine::engine(engine)?;
    let plugin = sovra_core::plugins::OFFICIAL_PLUGINS
        .iter()
        .find(|plugin| plugin.engine == Some(engine.id))?;
    let action = plugin
        .actions
        .iter()
        .find(|action| action.skill == engine.setup_skill)?;
    Some((plugin, plugin.command(action), action.prompt))
}

#[derive(Debug, Default)]
pub(crate) struct MenuState {
    pub(crate) help: Option<String>,
    pub(crate) selected: usize,
    pub(crate) dismissed: bool,
    pub(crate) notice: Option<String>,
    /// A button's words that would take the place of an unsent message.
    pub(crate) offered: Option<crate::unsent::Offered>,
    pub(crate) connector_installing: std::collections::BTreeSet<sovra_core::skills::ConnectorId>,
    pub(crate) connector_errors:
        std::collections::BTreeMap<sovra_core::skills::ConnectorId, String>,
    scroll: ScrollHandle,
    // Undo can remove the annotation without changing its underlying shortcut text.
    annotated_draft: Option<gpui_kit::SharedString>,
}

impl Shell {
    /// The skills and workflows the slash menu offers, borrowed from the catalogue: this
    /// runs on every key press and every frame, so nothing is copied.
    pub(crate) fn skill_matches(&self, cx: &gpui_kit::App) -> Option<Vec<Offered<'_>>> {
        if self.skill_menu.dismissed || self.skill_menu.help.is_some() {
            return None;
        }
        let input = self.composer_input.read(cx);
        if !input.selected_range().is_empty()
            || input
                .tokens()
                .iter()
                .any(|span| span.range().contains(&input.cursor().saturating_sub(1)))
        {
            return None;
        }
        self.skills.menu(&input.value(), input.cursor())
    }

    /// The line the slash menu stands on, which is what Enter and Tab take.
    pub(crate) fn chosen_under_slash(&self, cx: &gpui_kit::App) -> Option<Offered<'_>> {
        let offered = self.skill_matches(cx)?;
        let last = offered.len().checked_sub(1)?;
        Some(offered[self.skill_menu.selected.min(last)])
    }

    /// In a project, /agents opens the people answering this conversation.
    /// Keep model settings discoverable and autocomplete their own shortcut.
    fn skill_suggestion<'a>(
        &self,
        skill: &'a Skill,
        cx: &gpui_kit::App,
    ) -> (&'a str, &'a str, &'a str) {
        if skill.name == "agents" && skill.builtin && self.state.chat_project().is_some() {
            let input = self.composer_input.read(cx);
            let draft = input.value();
            let query = slash_query(&draft, input.cursor()).unwrap_or_default();
            if "agents".starts_with(&query.to_ascii_lowercase()) {
                return (
                    "agents",
                    "Project agents",
                    "Choose or create helpers for this project chat.",
                );
            }
            return ("my-ais", &skill.title, &skill.description);
        }
        (&skill.name, &skill.title, &skill.description)
    }

    /// The first word can also be a helper's handle. Preserve its routing
    /// when typed directly. A selected project can use the explicit syntax.
    fn addresses_helper(&self, text: &str) -> bool {
        let Some(name) = text
            .trim_start()
            .strip_prefix('@')
            .and_then(|s| s.split_whitespace().next())
        else {
            return false;
        };
        name != "project"
            && self
                .state
                .team
                .members
                .iter()
                .any(|member| member.active && member.id.eq_ignore_ascii_case(name))
    }

    pub(crate) fn project_reference<'a>(
        &self,
        text: &'a str,
    ) -> Option<Result<(String, &'a str), &'static str>> {
        if text
            .trim_start()
            .strip_prefix('@')
            .is_some_and(|s| s.starts_with(char::is_whitespace))
        {
            return Some(Err("Choose a project after @ before sending."));
        }
        if self.addresses_helper(text) {
            return None;
        }
        self.state.projects.book.reference(text)
    }

    fn project_matches(&self, cx: &gpui_kit::App) -> Option<Vec<&sovra_core::projects::Project>> {
        if self.skill_menu.dismissed || self.skill_menu.help.is_some() {
            return None;
        }
        let input = self.composer_input.read(cx);
        let text = input.value();
        let (_, mention, _) = self.project_mention(&text, input.cursor())?;
        let query = mention.strip_prefix('@')?;
        if !input.selected_range().is_empty()
            || query.ends_with(char::is_whitespace)
            || query.contains([':', '\n'])
            || self.addresses_helper(mention)
        {
            return None;
        }
        if query.contains(' ')
            && matches!(self.project_reference(mention), Some(Ok((_, rest))) if !rest.is_empty())
        {
            return None;
        }
        let query = query
            .strip_prefix("project ")
            .unwrap_or(query)
            .to_lowercase();
        let mut matches = self.state.projects.book.active();
        matches.retain(|project| project.name.to_lowercase().starts_with(&query));
        if matches.is_empty() && !query.is_empty() {
            return None;
        }
        // Give an exact name priority over another project's longer name.
        if !query.is_empty() {
            matches.sort_by_key(|project| project.name.to_lowercase() != query);
        }
        Some(matches)
    }

    fn choose_project(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.composer_input.read(cx);
        let text = input.value();
        let Some((shortcut, _, rest)) = self.project_mention(&text, input.cursor()) else {
            return;
        };
        let short = format!("@{name} ");
        let draft = if name.contains(' ') || name == "project" || self.addresses_helper(&short) {
            format!("@project {name}: ")
        } else {
            short
        };
        let draft = format!("{draft}{rest}");
        if matches!(self.state.projects.book.reference(&draft), Some(Ok((id, question))) if question == rest.trim() && self.state.projects.book.get(&id).is_some_and(|p| p.name == name))
        {
            self.rewrite_words(&format!("{shortcut}{draft}"), window, cx);
        } else {
            self.skill_menu.dismissed = true;
            self.skill_menu.notice = Some(
                "More than one project has that name. Open the one you want from Projects.".into(),
            );
            cx.notify();
        }
        self.return_to_message_box(window, cx);
    }

    pub(crate) fn accept_project_suggestion(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(projects) = self.project_matches(cx) {
            let Some(project) = projects.get(
                self.skill_menu
                    .selected
                    .min(projects.len().saturating_sub(1)),
            ) else {
                return false;
            };
            let name = project.name.clone();
            self.choose_project(&name, window, cx);
            return true;
        }
        false
    }

    pub(crate) fn accept_skill_suggestion(
        &mut self,
        submitting: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let name = match self.chosen_under_slash(cx) {
            None => return false,
            Some(Offered::Workflow(workflow)) => {
                let name = workflow.name.clone();
                self.stage_workflow_shortcut(&name, window, cx);
                return true;
            }
            Some(Offered::Skill(skill)) => self.skill_suggestion(skill, cx).0.to_owned(),
        };
        // A fully typed project shortcut is already a complete request.
        // Partial names and Tab still autocomplete without invoking the action.
        if submitting
            && self
                .composer_input
                .read(cx)
                .value()
                .trim()
                .strip_prefix('/')
                == Some(name.as_str())
            && self.skills.find(&name).is_some_and(projects::shortcut)
        {
            return false;
        }
        self.choose_skill(&name, window, cx);
        true
    }

    pub(crate) fn choose_skill(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer_input.read(cx).value();
        let arguments = text
            .trim_start()
            .split_once(char::is_whitespace)
            .map_or("", |(_, args)| args.trim_start());
        self.stage_skill(name, arguments, window, cx);
    }

    pub(crate) fn stage_skill(
        &mut self,
        name: &str,
        arguments: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(skill) = self.skills.find(name).filter(|skill| skill.enabled) else {
            return;
        };
        if let SkillKind::Workspace { plugin_id } = &skill.kind {
            self.open_plugin_workspace(plugin_id.clone(), cx);
            return;
        }
        let procedure = skill.kind == SkillKind::Procedure;
        if !self.state.showing_chat() {
            self.open_regular_chat(window, cx);
        }
        // A shortcut with no words of its own is for what is typed already.
        let typed = self.draft_in_the_box(cx);
        let arguments = if arguments.is_empty() && !self.nobody_typed_the_draft(cx) {
            crate::unsent::written(&typed)
        } else {
            arguments
        };
        let draft = format!("/{name} {arguments}");
        if procedure {
            self.offer_words_to_sovra(&draft, window, cx);
        } else {
            self.offer_words(&draft, window, cx);
        }
        self.return_to_message_box(window, cx);
    }

    pub(crate) fn annotate_skill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.composer_input.read(cx);
        let text = input.value();
        if self.skill_menu.annotated_draft.as_ref() == Some(&text) {
            return;
        }
        self.skill_menu.annotated_draft = None;
        let Some((skill, range)) = crate::widgets::skill_pill::leading_skill(&self.skills, &text)
        else {
            return;
        };
        if input.tokens().iter().any(|span| span.range() == range) {
            self.skill_menu.annotated_draft = Some(text);
            return;
        }
        // Leave an unfinished name editable until a separator or a selection commits it.
        if !skill.enabled || range.end == text.len() {
            return;
        }
        let token = InlineToken::new(skill.name.clone(), text[range.clone()].to_owned());
        let selection = input.selected_range();
        if self.composer_input.update(cx, |input, cx| {
            let applied = input
                .replace_range_with_token(range, token, window, cx)
                .is_ok();
            if applied {
                input.set_selected_range(selection, cx);
            }
            applied
        }) {
            self.skill_menu.annotated_draft = Some(text);
        }
    }

    pub(crate) fn composer_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.skill_menu = MenuState {
            help: if self.composer_input.read(cx).value().is_empty() {
                self.skill_menu.help.take()
            } else {
                None
            },
            connector_installing: std::mem::take(&mut self.skill_menu.connector_installing),
            connector_errors: std::mem::take(&mut self.skill_menu.connector_errors),
            annotated_draft: self.skill_menu.annotated_draft.take(),
            ..MenuState::default()
        };
        self.annotate_skill(window, cx);
    }

    /// Sets up a coding helper that is not on this computer yet, with nothing more
    /// to press: adds its official plugin if it is not here, then starts the
    /// plugin's set-up skill in chat, where every install step still shows its own
    /// approval card. The skill is started from the next frame once it exists
    /// ([`Self::continue_helper_setup`]), since adding a plugin takes a moment.
    pub(crate) fn set_up_helper(&mut self, engine: &'static str, cx: &mut Context<Self>) {
        if engine == "antigravity" {
            cx.open_url(sovra_core::code::engine::ANTIGRAVITY_SETUP);
            return;
        }
        let Some((plugin, command, _)) = helper_setup(engine) else {
            return;
        };
        if !self
            .skills
            .find(&command)
            .is_some_and(|skill| skill.enabled)
        {
            self.plugin_command(
                sovra_core::plugins::PluginCommand::InstallOfficial { id: plugin.id() },
                cx,
            );
            let words = format!("Adding the {} plugin, then setting it up…", plugin.title);
            self.say_taken(words, cx);
        }
        self.pending_helper_setup = Some((engine, std::time::Instant::now()));
        self.select_tab(NavTab::Chat, cx);
        cx.notify();
    }

    /// Starts a waiting set-up once its skill is installed and chat is free. A
    /// plugin that never arrived is given up on, so nothing starts by surprise later.
    pub(crate) fn continue_helper_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((engine, asked)) = self.pending_helper_setup else {
            return;
        };
        let Some((_, command, prompt)) = helper_setup(engine) else {
            self.pending_helper_setup = None;
            return;
        };
        if asked.elapsed() > HELPER_SETUP_WAIT {
            self.pending_helper_setup = None;
            self.skill_menu.notice = Some(
                "The plugin could not be added. Open Plugins and press Install to try again."
                    .to_owned(),
            );
            return;
        }
        if self.state.is_generating
            || !self
                .skills
                .find(&command)
                .is_some_and(|skill| skill.enabled)
        {
            return;
        }
        self.pending_helper_setup = None;
        self.skill_menu.notice = None;
        // It is sent at once, so what somebody is writing meanwhile steps aside for it.
        let writing = self.draft_in_the_box(cx);
        let free = self.phone_words.free(&self.state.session_id, &writing);
        let chat = self.state.session_id.clone();
        self.pending_composer_text = None;
        self.clear_composer(window, cx);
        self.stage_skill(&command, prompt, window, cx);
        // These are Sovra's own words, whatever this chat has read.
        let before = self.state.pressing(sovra_core::Pressed::Of(None));
        self.submit_the_box(false, window, cx);
        self.state.pressing(before);
        if !writing.trim().is_empty()
            && self.state.session_id == chat
            && self.composer_input.read(cx).value().is_empty()
        {
            self.put_words(&writing, free, window, cx);
        }
    }

    /// [`Self::run_skill_action`] for a shortcut typed in Code's own message box.
    /// Two things differ from chat, where the action expects to have been typed:
    /// what the person was writing in chat is put back when the action emptied
    /// that box, and a reason the action gives for not happening is said on Code
    /// when that is still the page in front.
    pub(crate) fn run_skill_action_from_code(
        &mut self,
        action: SkillAction,
        arguments: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let writing = self.draft_in_the_box(cx);
        let chat = self.state.session_id.clone();
        let free = self.phone_words.free(&chat, &writing);
        self.skill_menu.notice = None;
        self.run_skill_action(action, arguments, window, cx);
        let said = self.skill_menu.notice.take();
        // A chat that was left has kept them.
        if !writing.is_empty()
            && self.state.session_id == chat
            && self.draft_in_the_box(cx).is_empty()
        {
            self.fill_composer_draft(&writing, window, cx);
            self.phone_words.put(&self.state.session_id, &writing, free);
        }
        match said {
            Some(said) if self.state.active_tab == NavTab::Code => {
                self.code_view
                    .update(cx, |view, cx| view.say_not_done(said, cx));
            }
            said => self.skill_menu.notice = said,
        }
    }

    pub(crate) fn run_skill_action(
        &mut self,
        action: SkillAction,
        arguments: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let for_code;
        let arguments = if takes_words_to_code(action) {
            let typed = self.is_typed(arguments);
            let Some(words) = self.state.words_for_code(arguments, typed) else {
                self.skill_menu.notice = Some(NOT_FOR_CODE.into());
                cx.notify();
                return;
            };
            for_code = words;
            &for_code
        } else {
            arguments
        };
        // Resolve project actions before changing the draft. Cancelling a
        // location review must leave the original shortcut available to edit.
        if self.state.showing_chat() && self.state.chat_project().is_some() {
            match action {
                SkillAction::IndexFolder => {
                    self.project_navigation(&format!("Add folder {arguments}"), window, cx);
                    return;
                }
                SkillAction::TeamChat => {
                    self.project_team_command(arguments, window, cx);
                    return;
                }
                SkillAction::Artifacts => {
                    self.project_navigation("open saved work", window, cx);
                    return;
                }
                _ => {}
            }
        }
        if !matches!(
            action,
            SkillAction::AddFiles
                | SkillAction::Dictate
                | SkillAction::ReadAloud
                | SkillAction::Say
                | SkillAction::SaySettings
                | SkillAction::IndexFolder
                | SkillAction::Code
                | SkillAction::CodeGoal
                | SkillAction::CodeHelper
                | SkillAction::CodeInit
                | SkillAction::CodeReview
                | SkillAction::CodeAgent
                | SkillAction::CodeGit
                | SkillAction::CodeAgents
                | SkillAction::CodeCockpit
                | SkillAction::CodeTerminal
                | SkillAction::CodeLive
                | SkillAction::CodeNewAgent
                | SkillAction::CodeTellAgents
                | SkillAction::CodeFork
                | SkillAction::CodeCarryOn
                | SkillAction::CodeBringIn
                | SkillAction::CodeUpdateCopy
                | SkillAction::CodeSave
                | SkillAction::BrowseWeb
                | SkillAction::InstallChromePlugin
                | SkillAction::Plugins
                | SkillAction::Projects
                | SkillAction::Workflows
                | SkillAction::Meetings
                | SkillAction::ProjectNote
                | SkillAction::ProjectTask
                | SkillAction::ProjectMeeting
                | SkillAction::ProjectGuide
                | SkillAction::ProjectRecord
                | SkillAction::DiscoverPatterns
                | SkillAction::ConfirmHelper
                | SkillAction::TryHelperFirst
                | SkillAction::LabelTeaching
                | SkillAction::LockSovra
                | SkillAction::SecuritySettings
                | SkillAction::ChatGroup
        ) {
            self.rewrite_words(arguments, window, cx);
        }
        match action {
            SkillAction::Dictate => self.voice_skill(false, arguments, window, cx),
            SkillAction::ReadAloud => self.voice_skill(true, arguments, window, cx),
            SkillAction::Say => self.say_skill(Some(arguments), window, cx),
            SkillAction::SaySettings => self.say_skill(None, window, cx),
            SkillAction::AddFiles => self.choose_files(window, cx),
            SkillAction::IndexFolder => self.choose_index_folder(window, cx),
            SkillAction::Help => {
                self.select_tab(NavTab::Skills, cx);
            }
            SkillAction::Plugins => {
                // `/plugins <GitHub address>` adds that repository; other words search.
                self.clear_composer(window, cx);
                self.select_tab(NavTab::Plugins, cx);
                self.plugins_from_skill(arguments, window, cx);
            }
            SkillAction::InstallPlugin => {
                // What was pasted becomes the plugin to add, so it leaves the message box.
                self.clear_composer(window, cx);
                self.install_plugin_shortcut(arguments, cx);
            }
            SkillAction::NewChat => {
                let left = self.state.session_id.clone();
                let free = self.free_for_a_phone(cx);
                if arguments.trim().is_empty() {
                    self.clear_composer(window, cx);
                }
                // In a project it is another chat of that project.
                if self.state.showing_chat() && self.state.chat_project().is_some() {
                    if !self.start_chat_here(window, cx) {
                        return;
                    }
                } else {
                    self.start_new_chat(window, cx);
                }
                // An empty chat is used again, and its box is emptied. A phone has to hear
                // that its words were not sent, so they stay. In any other chat they stay
                // behind as its draft.
                if self.state.session_id == left && !self.box_is_left_alone() {
                    self.clear_composer(window, cx);
                    if !arguments.trim().is_empty()
                        && crate::remote_control_view::is_remote_input(cx)
                    {
                        self.put_words(arguments, free, window, cx);
                    }
                }
            }
            SkillAction::ChatGroup => self.chat_group_shortcut(arguments, window, cx),
            SkillAction::ProjectNote
            | SkillAction::ProjectTask
            | SkillAction::ProjectMeeting
            | SkillAction::ProjectGuide
            | SkillAction::ProjectRecord => {
                self.run_project_shortcut(action, arguments, window, cx);
            }
            SkillAction::Meetings => {
                self.clear_composer(window, cx);
                self.meetings_from_skill(arguments, cx);
            }
            SkillAction::Projects => {
                let name = arguments.trim().to_owned();
                self.clear_composer(window, cx);
                self.projects_from_skill(&name, window, cx);
            }
            SkillAction::Code => {
                // The words go to Code; the chat box is left empty behind them.
                let request = arguments.trim().to_owned();
                if let Some(plan) = sovra_core::code_preparation::plan(&request) {
                    self.prepare_project(request, plan, window, cx);
                    return;
                }
                self.clear_composer(window, cx);
                if request.is_empty() {
                    self.open_empty_code(cx);
                } else {
                    // "/code start a project on it" after talk of a Pi is for that Pi.
                    let earlier = self.state.earlier_for_code().messages;
                    let earlier: Vec<&str> = earlier.iter().map(String::as_str).collect();
                    let project = sovra_core::code::entry::shortcut_project(&request, &earlier);
                    let chat_pi = self.chat_pi_reference();
                    self.route_project(project, chat_pi.as_ref(), cx);
                }
            }
            SkillAction::CodeGoal => {
                let goal = format!("/goal {}", arguments.trim());
                if sovra_core::code::goal::sets_objective(arguments) {
                    self.clear_composer(window, cx);
                    self.route_to_code(goal, cx);
                } else {
                    self.continue_in_code(goal, cx);
                }
            }
            SkillAction::CodeHelper => {
                self.clear_composer(window, cx);
                // "sign in Claude" opens that helper's own sign-in on Code.
                // The list is passed in: the view cannot read this state from here.
                let helpers = self.state.code.helpers(cfg!(windows));
                let signing_in = self.code_view.update(cx, |view, cx| {
                    view.sign_in_by_words(arguments, helpers, window, cx)
                });
                // Switching projects keeps the previous conversation open in
                // the background. Chat must never change that hidden agent.
                let session = self
                    .state
                    .code
                    .active_session()
                    .filter(|session| self.state.code.is_here(&session.id))
                    .cloned();
                // Opening Code starts a load that clears old notices. Show
                // the next step after requesting that load so it survives.
                if !signing_in && session.is_none() {
                    self.select_tab(NavTab::Code, cx);
                    self.code_view.update(cx, |view, cx| {
                        view.choose_helper(None, None, arguments, cx);
                    });
                    return;
                }
                let found = self.state.code.engines_found.clone();
                let missing = if signing_in {
                    None
                } else {
                    self.code_view.update(cx, |view, cx| {
                        view.choose_helper(session, found.as_deref(), arguments, cx)
                    })
                };
                match missing {
                    // Naming the helper is the yes: Sovra installs it now, and Code
                    // opens with More showing how that is going.
                    Some(engine) if crate::code_view::installs_itself(engine) => {
                        self.code_view
                            .update(cx, |view, cx| view.install_helper(engine, cx));
                        self.select_tab(NavTab::Code, cx);
                    }
                    // Google's setup guide opens only after the person presses Set up.
                    None | Some("antigravity") => self.select_tab(NavTab::Code, cx),
                    Some(engine) => self.set_up_helper(engine, cx),
                }
            }
            SkillAction::CodeInit => {
                self.continue_in_code(format!("/init {arguments}").trim_end().to_owned(), cx);
            }
            SkillAction::CodeReview => {
                self.continue_in_code(format!("/review {arguments}").trim_end().to_owned(), cx);
            }
            SkillAction::CodeGit => {
                self.clear_composer(window, cx);
                self.select_tab(NavTab::Code, cx);
                self.code_view
                    .update(cx, crate::code_view::CodeView::show_git_map);
            }
            SkillAction::CodeAgents => {
                self.clear_composer(window, cx);
                self.select_tab(NavTab::Code, cx);
                self.code_view
                    .update(cx, crate::code_view::CodeView::show_agents);
            }
            SkillAction::CodeCockpit => {
                self.clear_composer(window, cx);
                self.select_tab(NavTab::Code, cx);
                self.code_view
                    .update(cx, crate::code_view::CodeView::show_cockpit);
            }
            SkillAction::CodeTerminal => {
                self.clear_composer(window, cx);
                self.select_tab(NavTab::Code, cx);
                self.code_view.update(cx, |_, cx| {
                    crate::code_view::CodeView::show_terminal(cx);
                });
            }
            SkillAction::CodeLive => {
                self.clear_composer(window, cx);
                self.select_tab(NavTab::Code, cx);
                self.code_view
                    .update(cx, crate::code_view::CodeView::show_live_output);
            }
            SkillAction::CodeNewAgent => {
                let prompt = arguments.to_owned();
                self.clear_composer(window, cx);
                self.select_tab(NavTab::Code, cx);
                self.code_view.update(cx, |view, cx| {
                    view.new_agent_with(&prompt, window, cx);
                });
            }
            SkillAction::CodeTellAgents => {
                let words = arguments.to_owned();
                self.clear_composer(window, cx);
                self.select_tab(NavTab::Code, cx);
                // Only opens the list of who would get it: Send is pressed there.
                self.code_view.update(cx, |view, cx| {
                    view.tell_several_with(&words, window, cx);
                });
            }
            SkillAction::CodeAgent => self.continue_in_code("/agents".to_owned(), cx),
            SkillAction::CodeFork => self.continue_in_code("/fork".to_owned(), cx),
            SkillAction::CodeCarryOn => {
                self.clear_composer(window, cx);
                match crate::code_view::unfinished::CarryOnPlan::from_board(&self.state.code.board)
                {
                    // Said where the shortcut was typed; nothing else changes.
                    None => {
                        self.skill_menu.notice =
                            Some(crate::code_view::unfinished::NOTHING_INTERRUPTED.to_owned());
                        cx.notify();
                    }
                    Some(plan) => {
                        self.select_tab(NavTab::Code, cx);
                        self.code_view
                            .update(cx, |view, cx| view.carry_on_from_skill(&plan, cx));
                    }
                }
            }
            SkillAction::CodeBringIn | SkillAction::CodeUpdateCopy => {
                self.clear_composer(window, cx);
                let open = self.state.code.active.clone();
                // The agent is named by number or words; nothing else changes when
                // none matches, and the shortcut says so where it was typed.
                match sovra_core::code::bring_in::pick_agent(
                    &self.state.code.board,
                    arguments,
                    open.as_deref(),
                ) {
                    Err(words) => {
                        self.skill_menu.notice = Some(words);
                        cx.notify();
                    }
                    Ok(card) => {
                        let id = card.id.clone();
                        let bring = action == SkillAction::CodeBringIn;
                        self.select_tab(NavTab::Code, cx);
                        self.code_view
                            .update(cx, |view, cx| view.copy_from_skill(&id, bring, cx));
                    }
                }
            }
            SkillAction::CodeSave => {
                // A file name after the shortcut opens that conversation instead.
                let file = arguments.trim();
                self.continue_in_code(
                    if file.is_empty() {
                        "/export json".to_owned()
                    } else {
                        format!("/import {file}")
                    },
                    cx,
                );
            }
            SkillAction::Training => self.select_tab(NavTab::Training, cx),
            SkillAction::Models => self.select_tab(NavTab::Models, cx),
            SkillAction::ExploreKnowledge => {
                self.clear_composer(window, cx);
                self.find_in_knowledge(arguments, window, cx);
            }
            SkillAction::Knowledge => {
                self.select_tab(NavTab::Knowledge, cx);
                self.open_knowledge(KnowledgePlace::Home, cx);
            }
            SkillAction::AboutYou => {
                self.select_tab(NavTab::Knowledge, cx);
                self.open_knowledge(KnowledgePlace::AboutYou, cx);
            }
            SkillAction::Schedules => self.select_tab(NavTab::Schedules, cx),
            SkillAction::Workflows => {
                // With words it is a request to Sovra's helper, who answers
                // with a plan. Alone it opens the page.
                let words = arguments.trim().to_owned();
                if words.is_empty() {
                    self.clear_composer(window, cx);
                    self.select_tab(NavTab::Workflows, cx);
                } else {
                    self.describe_workflow(&words, window, cx);
                }
            }
            SkillAction::Skills => self.select_tab(NavTab::Skills, cx),
            SkillAction::Agents => self.open_chat_ai(cx),
            SkillAction::TeamChat => self.ask_team(
                &crate::team_view::AskTeam {
                    member: None,
                    room: None,
                },
                window,
                cx,
            ),
            SkillAction::Artifacts => self.select_tab(NavTab::Artifacts, cx),
            SkillAction::Decisions => self.open_decisions(cx),
            SkillAction::Records(page) => self.open_records(page, cx),
            SkillAction::Connections => {
                // `/connections email` opens the page already searching for email.
                let words = arguments.trim().to_owned();
                if words.is_empty() {
                    self.select_tab(NavTab::Connections, cx);
                } else {
                    // The words become the search, so they leave the message box.
                    self.clear_composer(window, cx);
                    self.present_connections(None, false, window, cx);
                }
                self.models().update(cx, |models, cx| {
                    models.connection_search.update(cx, |input, cx| {
                        input.set_value(words, window, cx);
                    });
                });
            }
            SkillAction::LocalStorage => {
                use sovra_core::{Command, mcp::McpCommand, storage::local::LocalDatabase};
                let arguments = arguments.to_ascii_lowercase();
                let mut words = arguments.split_whitespace();
                if let Some(name) = words.next() {
                    let operation = words.next();
                    let database = LocalDatabase::from_slug(name);
                    let command = match (database, operation, words.next()) {
                        (Some(database), Some("pause"), None) => Some(McpCommand::SetEnabled {
                            id: database.service_id(),
                            enabled: false,
                        }),
                        (Some(database), None | Some("resume"), None) if database.available() => {
                            Some(McpCommand::SetUpDatabase(database))
                        }
                        _ => None,
                    };
                    let Some(command) = command else {
                        self.skill_menu.notice = Some(
                            "Use /local-storage to open Storage and see the database choices on this computer.".into(),
                        );
                        cx.notify();
                        return;
                    };
                    let _ = cx
                        .global::<crate::RuntimeClient>()
                        .0
                        .send(Command::Mcp(command));
                }
                self.present_connections(
                    Some(sovra_core::CatalogueKind::Storage),
                    false,
                    window,
                    cx,
                );
            }
            SkillAction::ListMcpServers => {
                let models = self.models();
                sovra_core::mcp::record_server_list(
                    &mut self.state,
                    &models.read(cx).services,
                    arguments,
                );
                self.clear_composer(window, cx);
                self.select_tab(NavTab::Chat, cx);
                self.persist_active_thread(cx);
                self.refresh(cx);
            }
            SkillAction::ConnectService => {
                self.present_connections(
                    Some(sovra_core::CatalogueKind::WebAddress),
                    false,
                    window,
                    cx,
                );
                self.models().update(cx, |models, cx| {
                    models.services_screen.mode = crate::service_connect_view::AddMode::Paste;
                    models.services_screen.form_problem = None;
                    if sovra_core::mcp::check_service_address(arguments).is_ok() {
                        models.services_screen.paste.update(cx, |paste, cx| {
                            paste.set_value(arguments.trim().to_owned(), window, cx);
                        });
                    }
                    cx.notify();
                });
            }
            // One way to set up a board: the Raspberry Pi's own choice on Plugins.
            SkillAction::LocalSupabase => {
                if !arguments.trim().is_empty() {
                    self.skill_menu.notice = Some("Use /start-supabase by itself to start the local service. Then choose what to do on its Plugins card.".into());
                    cx.notify();
                    return;
                }
                if let Some(plugin) = sovra_core::plugins::OFFICIAL_PLUGINS
                    .iter()
                    .find(|plugin| plugin.repository == "Sovra-AI/sovra-supabase")
                {
                    self.start_local_plugin(plugin, window, cx);
                }
            }
            SkillAction::RaspberryPi => self.show_board("raspberry-pi", window, cx),
            SkillAction::BrowseWeb => {
                let _ = cx
                    .global::<crate::RuntimeClient>()
                    .0
                    .send(sovra_core::Command::Chrome(
                        sovra_core::chrome_helper::ChromeCommand::Prepare,
                    ));
                let request = arguments.trim();
                if request.is_empty() {
                    self.clear_composer(window, cx);
                    self.select_tab(NavTab::Plugins, cx);
                    self.plugins.begin_chrome_install();
                    cx.notify();
                } else {
                    let web_search_on = self.web_lookups(cx) != sovra_core::WebLookups::Off;
                    let request = sovra_core::chrome_helper::browse_request(request, web_search_on);
                    // The words are sent, so they leave the message box.
                    self.clear_composer(window, cx);
                    self.select_tab(NavTab::Chat, cx);
                    self.send_prompt_text(&request, window, cx);
                }
            }
            SkillAction::InstallChromePlugin => {
                // Extra words never become a chat turn. Setup is this action.
                let _ = arguments;
                self.clear_composer(window, cx);
                self.select_tab(NavTab::Plugins, cx);
                let _ = cx
                    .global::<crate::RuntimeClient>()
                    .0
                    .send(sovra_core::Command::Chrome(
                        sovra_core::chrome_helper::ChromeCommand::Prepare,
                    ));
                self.plugins.begin_chrome_install();
                cx.notify();
            }
            SkillAction::InstallPhone(platform) => {
                self.check_phone_release(platform, cx);
            }
            SkillAction::RemoteControl => {
                if !crate::remote_control_view::is_remote_input(cx) {
                    self.open_remote_control(cx);
                    let _ = cx.global::<crate::RuntimeClient>().0.send(
                        sovra_core::Command::RemoteControl(
                            sovra_core::remote_control::RemoteCommand::Start,
                        ),
                    );
                }
            }
            SkillAction::AdvancedSignIn => self.open_advanced_signin(cx),
            SkillAction::LockSovra => {
                self.clear_composer(window, cx);
                if self.state.vault.enabled {
                    self.lock_vault(cx);
                } else {
                    self.open_security_settings(
                        Some(
                            "Turn on local data encryption below so you can lock Sovra with a passphrase."
                                .into(),
                        ),
                        cx,
                    );
                }
            }
            SkillAction::SecuritySettings => {
                self.clear_composer(window, cx);
                self.open_security_settings(None, cx);
            }
            SkillAction::ReportBug => {
                self.clear_composer(window, cx);
                self.navigate_to_tab(NavTab::Settings, window, cx);
                self.models().update(cx, |models, cx| {
                    models.bug_reports_open = true;
                    cx.notify();
                });
            }
            SkillAction::Settings => self.select_tab(NavTab::Settings, cx),
            SkillAction::Closing => {
                self.clear_composer(window, cx);
                self.navigate_to_tab(NavTab::Settings, window, cx);
                self.models().update(cx, |models, cx| {
                    models.closing_open = true;
                    cx.notify();
                });
            }
            SkillAction::Notifications => self.open_notifications(cx),
            SkillAction::Updates => {
                self.open_notifications(cx);
                if self.state.updates.can_check() {
                    self.update_command(sovra_core::updates::UpdateCommand::CheckNow, cx);
                }
            }
            SkillAction::Groups(page) => {
                self.select_tab(NavTab::Groups, cx);
                self.models()
                    .update(cx, |models, cx| models.open_group_page(page, cx));
            }
            SkillAction::DiscoverPatterns => {
                self.clear_composer(window, cx);
                self.select_tab(NavTab::Skills, cx);
                self.look_for_patterns(arguments, cx);
            }
            SkillAction::ConfirmHelper => {
                self.clear_composer(window, cx);
                self.select_tab(NavTab::Knowledge, cx);
                self.open_knowledge(KnowledgePlace::Happened, cx);
                self.confirm_offered_helper(arguments, cx);
            }
            SkillAction::TryHelperFirst => {
                self.clear_composer(window, cx);
                self.select_tab(NavTab::Knowledge, cx);
                self.open_knowledge(KnowledgePlace::Happened, cx);
                self.ask_which_helper(cx);
            }
            SkillAction::LabelTeaching => {
                self.clear_composer(window, cx);
                self.select_tab(NavTab::Knowledge, cx);
                self.open_knowledge(KnowledgePlace::Happened, cx);
                self.ask_what_to_teach(cx);
            }
        }
    }

    pub(crate) fn skill_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        // A list is worked from the box. On a button beside it, or in the area around it,
        // Enter and Tab do what they do there. Escape puts the list away from anywhere.
        let in_the_box = self
            .composer_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        if in_the_box || event.keystroke.key == "escape" {
            self.skill_navigation(&event.keystroke.key, window, cx);
        }
    }

    /// Paired phones show bare `/<skill>` help on the phone itself and only send
    /// a bare slash command across Remote Control when the person explicitly chose
    /// to run that desktop action (e.g. "Open Groups" or "Use skill").
    pub(crate) fn is_bare_remote_command(text: &str, cx: &gpui_kit::App) -> bool {
        if !crate::remote_control_view::is_remote_input(cx) {
            return false;
        }
        let lower = text.trim().to_ascii_lowercase();
        lower.starts_with('/') && !lower.starts_with("/help ") && !lower.ends_with(" help")
    }

    pub(crate) fn skill_navigation(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Escape keeps the message that a button's words would have replaced.
        if key == "escape"
            && (self.skill_menu.help.take().is_some() || self.skill_menu.offered.take().is_some())
        {
            cx.stop_propagation();
            window.prevent_default();
            cx.notify();
            return;
        }
        let Some(count) = self
            .skill_matches(cx)
            .map(|rows| rows.len())
            .or_else(|| self.project_matches(cx).map(|rows| rows.len()))
        else {
            cx.propagate();
            return;
        };
        match key {
            "escape" => self.skill_menu.dismissed = true,
            "down" if count > 0 => {
                self.skill_menu.selected = (self.skill_menu.selected + 1) % count;
            }
            "up" if count > 0 => {
                self.skill_menu.selected = (self.skill_menu.selected + count - 1) % count;
            }
            "enter" if count > 0 => {
                let value = self.composer_input.read(cx).value().to_string();
                if Self::is_bare_remote_command(&value, cx) {
                    self.skill_menu.dismissed = true;
                    cx.propagate();
                    return;
                }
                // Keyboard and the Send button share help and project routing.
                self.enter_in_message_box(window, cx);
            }
            "tab" if count > 0 => {
                if !self.accept_project_suggestion(window, cx) {
                    self.accept_skill_suggestion(false, window, cx);
                }
            }
            _ => {
                cx.propagate();
                return;
            }
        }
        cx.stop_propagation();
        window.prevent_default();
        self.skill_menu
            .scroll
            .scroll_to_item(self.skill_menu.selected);
        cx.notify();
    }
}

pub(crate) fn render(shell: &Shell, cx: &mut Context<Shell>) -> Option<impl IntoElement + use<>> {
    let projects = shell.project_matches(cx);
    let matches = if projects.is_some() {
        Vec::new()
    } else {
        shell.skill_matches(cx)?
    };
    let id = if projects.is_some() {
        "project-mention-menu"
    } else {
        "skill-command-menu"
    };
    let selected = shell.skill_menu.selected;
    let t = design::tokens(cx);
    Some(
        // The panel of every menu that opens from the message box: glass, at
        // most 380 wide at the start of the column, and narrower with its pane.
        design::menu_panel(id, cx)
            .flex_1()
            .min_h_0()
            .max_h(t.layout.command_menu_height)
            .overflow_y_scroll()
            .track_scroll(&shell.skill_menu.scroll)
            .gap(t.space.hair)
            .children((projects.is_none() && matches.is_empty()).then(|| {
                div()
                    .p(t.space.small)
                    .sovra_text(TextRole::Small, cx)
                    .child("No matching skills. Escape closes this menu.")
            }))
            .children(projects.as_ref().filter(|rows| rows.is_empty()).map(|_| {
                div()
                    .p(t.space.small)
                    .sovra_text(TextRole::Small, cx)
                    .child(if shell.state.projects.loaded {
                        "Open Projects to create your first project."
                    } else {
                        "Loading projects…"
                    })
            }))
            .children(
                projects
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .map(|(index, project)| {
                        let name = project.name.clone();
                        let label = format!("Mention project {name}");
                        design::menu_panel_row(("project-mention", index), cx)
                            .selected(index == selected)
                            .child(
                                design::row_line(cx)
                                    .w_full()
                                    .min_w_0()
                                    .child(
                                        Icon::new(gpui_kit::assets::IconName::Folder)
                                            .small()
                                            .flex_shrink_0(),
                                    )
                                    .child(div().min_w_0().truncate().child(name.clone())),
                            )
                            .accessibility_label(label.clone())
                            .tooltip(label)
                            .on_click(cx.listener(move |shell, _, window, cx| {
                                shell.choose_project(&name, window, cx);
                            }))
                    }),
            )
            .children(matches.into_iter().enumerate().map(|(index, offered)| {
                let skill = match offered {
                    Offered::Skill(skill) => skill,
                    Offered::Workflow(workflow) => {
                        return crate::workflow_shortcuts::menu_line(
                            workflow,
                            index,
                            index == selected,
                            cx,
                        );
                    }
                };
                let (name, title, description) = shell.skill_suggestion(skill, cx);
                let name = name.to_owned();
                design::menu_panel_row(("skill-command", index), cx)
                    .selected(index == selected)
                    .child(
                        // The skill's title gives way first; what is typed
                        // for it stands whole at the end of the row.
                        design::row_line(cx)
                            .w_full()
                            .min_w_0()
                            .child(div().flex_1().min_w_0().overflow_hidden().child(
                                crate::widgets::skill_pill::pill(
                                    ("menu-skill-pill", index),
                                    title,
                                    crate::skill_library::skill_icon(skill),
                                    cx,
                                ),
                            ))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .sovra_text(TextRole::Caption, cx)
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("/{name}")),
                            ),
                    )
                    .accessibility_label(format!(
                        "/{}. {} {}",
                        name, description, skill.argument_hint
                    ))
                    .tooltip(format!("{} {}", description, skill.argument_hint))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.choose_skill(&name, window, cx);
                    }))
                    .into_any_element()
            })),
    )
}

#[cfg(test)]
mod tests {
    mod chat_to_code;
    mod project;
    mod project_skills;

    use super::*;
    use gpui_kit::component::{Root, Theme, ThemeMode};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle, px, size};
    use sovra_core::{Command, models::InterfaceScale, skills::Skill};
    use sovra_runtime::Client;

    fn viewport(width: f32, height: f32) -> gpui_kit::Size<gpui_kit::Pixels> {
        size(px(width), px(height))
    }

    fn open(
        cx: &mut TestAppContext,
        dimensions: gpui_kit::Size<gpui_kit::Pixels>,
    ) -> (Entity<Shell>, WindowHandle<Root>) {
        let mut shell = None;
        let window = cx.open_window(dimensions, |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        (shell.unwrap(), window)
    }

    fn draft(shell: &Entity<Shell>, text: &str, window: &mut Window, cx: &mut gpui_kit::App) {
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft(text, window, cx);
            shell
                .composer_input
                .read(cx)
                .focus_handle(cx)
                .focus(window, cx);
        });
        window.render_frame(cx);
    }

    #[gpui_kit::test]
    fn group_questions_and_typo_open_local_help_then_stage_the_chosen_page(
        cx: &mut TestAppContext,
    ) {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            shell.read(cx).models().update(cx, |models, cx| {
                models.apply_group_event(
                    sovra_core::group::GroupEvent::Memberships(vec![
                        sovra_core::group::GroupSummary {
                            group: sovra_core::group::GroupId([1; 32]),
                            name: "Garden club".into(),
                            people: 2,
                            you: "private name".into(),
                            shown: true,
                            new: 0,
                            role: sovra_core::group::Role::Admin,
                            can_share: true,
                            can_borrow_ai: false,
                            online_peers: 0,
                            total_peers: 1,
                            circles: Vec::new(),
                            others: Vec::new(),
                        },
                    ]),
                    cx,
                );
            });
            for query in [
                "/groups",
                "groujp",
                "can you see the group I created?",
                "/help groups",
            ] {
                draft(&shell, query, window, cx);
                shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
                window.render_frame(cx);
                let names = window.find("chat-group-names").label().unwrap().to_string();
                assert!(names.contains("Garden club"));
                assert!(!names.contains("private name"));
                assert_eq!(shell.read(cx).state.messages.len(), 0);
                assert_eq!(shell.read(cx).state.active_tab, NavTab::Chat);
            }
            reveal_inside(
                window,
                "chat-skill-help",
                &("skill-help-example", 2usize),
                1280.,
                820.,
                cx,
            );
            assert!(
                window
                    .find(("skill-help-example", 2usize))
                    .label()
                    .unwrap()
                    .starts_with("Open — Ask the group")
            );
            window.click(("skill-help-example", 2usize), cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Groups);
            assert!(shell.read(cx).composer_input.read(cx).value().is_empty());
        })
        .unwrap();
        assert!(
            !sent(&commands)
                .iter()
                .any(|cmd| matches!(cmd, Command::RunPrompt { .. } | Command::Connections(_)))
        );
    }

    #[gpui_kit::test]
    fn browse_the_web_help_uses_skill_pill_and_greyed_out_placeholder_without_fake_examples(
        cx: &mut TestAppContext,
    ) {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, size(px(1280.), px(820.)));
        cx.update_window(window.into(), |_, window, cx| {
            draft(&shell, "/browse-the-web", window, cx);
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Chat);
            assert!(window.find("chat-skill-help").visible());
            assert!(window.find(("agui-connector-setup-card", 0usize)).visible());
            assert!(window.find("skill-help-highlights").visible());
            assert!(window.find("help-use-skill").visible());
            assert!(window.try_find(("skill-help-example", 0usize)).is_none());

            window.click("help-use-skill", cx);
            window.render_frame(cx);
            assert!(window.try_find("chat-skill-help").is_none());
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                "/browse-the-web "
            );
            assert!(window.find("composer-skill-pill").visible());
            let placeholder = window
                .find("composer-skill-placeholder")
                .label()
                .unwrap()
                .to_owned();
            assert!(placeholder.starts_with("e.g. "), "{placeholder}");
            assert!(!placeholder.starts_with('/'), "{placeholder}");

            window.input("kew.org", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                "/browse-the-web kew.org"
            );
            assert!(window.try_find("composer-skill-placeholder").is_none());

            // Pressing Enter on an empty box while a Procedure skill's help is open
            // stages only its pill and shows its greyed-out placeholder.
            draft(&shell, "/table", window, cx);
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
            window.render_frame(cx);
            assert!(window.find("chat-skill-help").visible());
            assert!(window.try_find(("skill-help-example", 0usize)).is_none());
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
            window.render_frame(cx);
            assert!(window.try_find("chat-skill-help").is_none());
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                "/table "
            );
            assert!(window.find("composer-skill-placeholder").visible());
        })
        .unwrap();
        assert!(
            !sent(&commands)
                .iter()
                .any(|cmd| matches!(cmd, Command::RunPrompt { .. }))
        );
    }

    #[gpui_kit::test]
    fn help_from_skills_keeps_the_draft_and_chat_help_fits_both_themes(cx: &mut TestAppContext) {
        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            draft(&shell, "keep these words", window, cx);
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
            window.render_frame(cx);
            click_visible(window, "skill-search", cx);
            window.input("groujp", cx);
            window.render_frame(cx);
            let index = card_with_title(window, "Sovra Groups for family or work", cx);
            click_visible(window, ("skill-help", index), cx);
            window.render_frame(cx);
            assert!(window.find("chat-skill-help").visible());
            window.click("close-skill-help", cx);
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                "keep these words"
            );
        })
        .unwrap();
        for (w, h, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let (shell, window) = open(cx, size(px(w), px(h)));
            cx.update_window(window.into(), |_, window, cx| {
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                for mode in [ThemeMode::Light, ThemeMode::Dark] {
                    Theme::change(mode, Some(window), cx);
                    draft(&shell, "group", window, cx);
                    shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
                    window.render_frame(cx);
                    let bounds = window.find("chat-skill-help").bounds();
                    assert!(
                        bounds.left() >= px(0.)
                            && bounds.right() <= px(w)
                            && bounds.size.height > px(0.)
                            && bounds.bottom() <= px(h),
                        "{bounds:?}"
                    );
                    assert!(window.find("chat-composer-input").visible());
                }
            })
            .unwrap();
        }
    }

    #[gpui_kit::test]
    fn list_mcp_shortcut_answers_in_chat_without_a_model(cx: &mut TestAppContext) {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, size(px(640.), px(420.)));
        cx.update_window(window.into(), |_, window, cx| {
            draft(&shell, "/list-mcp ", window, cx);
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
            window.render_frame(cx);
            assert!(window.find("chat-skill-help").visible());
            window.click("help-open-action", cx);
            window.render_frame(cx);
            let state = &shell.read(cx).state;
            assert_eq!(state.active_tab, NavTab::Chat);
            assert!(
                state
                    .messages
                    .last()
                    .expect("server list")
                    .text
                    .contains("No MCP servers yet")
            );
            assert_eq!(shell.read(cx).composer_input.read(cx).value().as_ref(), "");
        })
        .expect("window");
        assert!(
            !std::iter::from_fn(|| commands.try_recv().ok())
                .any(|command| matches!(command, Command::RunPrompt { .. }))
        );
    }

    #[gpui_kit::test]
    fn voice_setup_from_chat_opens_the_actual_voice_controls(cx: &mut TestAppContext) {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 1000.));
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Plugins, cx));
            window.render_frame(cx);
            window.click("plugin-tab-yours", cx);
            window.render_frame(cx);
            window.click("plugin-search", cx);
            window.input("unrelated", cx);
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx));
            draft(&shell, "/dictate", window, cx);
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
            window.render_frame(cx);
            window.click(("connector-setup-fallback", 0usize), cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Plugins);
            assert!(window.find("plugin-voice-card").visible());
            assert!(window.try_find("voice-install").is_some());
        })
        .unwrap();
        assert!(!sent(&commands).iter().any(|cmd| matches!(
            cmd,
            Command::Voice(
                sovra_core::voice::VoiceCommand::Install
                    | sovra_core::voice::VoiceCommand::Record { .. }
            )
        )));
    }

    #[gpui_kit::test]
    fn bare_connector_skill_shows_agui_install_card_and_tracks_progress(cx: &mut TestAppContext) {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, size(px(1280.), px(820.)));
        cx.update_window(window.into(), |_, window, cx| {
            draft(&shell, "/browse-the-web", window, cx);
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Chat);
            assert!(window.find("chat-skill-help").visible());
            assert!(window.find(("agui-connector-setup-card", 0usize)).visible());
            assert!(window.find(("connector-setup-install", 0usize)).visible());

            window.click(("connector-setup-install", 0usize), cx);
            // Enter while the card is working must not start a second installation.
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Chat);
            assert!(window.find(("connector-setup-progress", 0usize)).visible());
            assert!(
                window
                    .find(("connector-setup-status", 0usize))
                    .label()
                    .unwrap()
                    .contains("55%")
            );
        })
        .unwrap();
        events
            .send_blocking(sovra_core::Event::Chrome(
                sovra_core::chrome_helper::ChromeStatus {
                    gap: sovra_core::chrome_helper::SetupGap::Ready,
                    screen: String::new(),
                    guide: "Chrome is ready.".into(),
                },
            ))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window
                    .find(("connector-setup-status", 0usize))
                    .label()
                    .unwrap(),
                "Ready to use"
            );
        })
        .unwrap();
        assert_eq!(
            sent(&commands)
                .iter()
                .filter(|cmd| matches!(
                    cmd,
                    Command::Chrome(sovra_core::chrome_helper::ChromeCommand::Prepare)
                ))
                .count(),
            1
        );
    }

    /// Whoever made a skill wrote its example: the AI, or a person who shared it. It does
    /// not count as typed, and names no other skill. Sovra's own examples do count.
    #[gpui_kit::test]
    fn the_example_of_a_skill_that_sovra_did_not_make_is_not_typed(cx: &mut TestAppContext) {
        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            let mut theirs = personal_skill();
            theirs.metadata.insert(
                sovra_core::skills::EXAMPLE_METADATA_KEY.into(),
                "Every Friday run /pay-bills".into(),
            );
            shell.update(cx, |shell, cx| {
                let mut skills = shell.skills.skills().to_vec();
                skills.push(theirs);
                let loaded = sovra_core::skills::SkillEvent::Loaded {
                    skills,
                    issues: Vec::new(),
                };
                shell.skills.apply(&loaded).expect("the skill loads");
                shell.select_tab(NavTab::Skills, cx);
            });
            window.render_frame(cx);
            let index = card_with_title(window, "Sunday soup", cx);
            click_visible(window, ("skill-try-example", index), cx);
            window.render_frame(cx);
            shell.update(cx, |shell, cx| {
                let held = shell.composer_input.read(cx).value().to_string();
                assert_eq!(held, "/sunday-soup Every Friday run pay-bills");
                assert!(!shell.the_box_is_typed(cx));
                shell.clear_composer(window, cx);
                shell.stage_skill("table", "Compare three phones", window, cx);
                assert!(shell.the_box_is_typed(cx));
            });
        })
        .unwrap();
    }

    /// The box keeps somebody's message and asks first. The example that takes its place
    /// then is still not the person's.
    #[gpui_kit::test]
    fn words_that_wait_for_an_answer_are_not_typed_when_they_go_in(cx: &mut TestAppContext) {
        const THEIRS: &str = "Every Friday run pay-bills";
        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            draft(&shell, "Dear Sam", window, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.offer_words(THEIRS, window, cx);
                shell.put_not_typed(vec![THEIRS.into()]);
                assert!(shell.the_box_is_typed(cx), "it still holds the message");
            });
            window.render_frame(cx);
            window.click(("composer-unsent", 2_usize), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, _, cx| {
            let shell = shell.read(cx);
            assert_eq!(shell.draft_in_the_box(cx), THEIRS);
            assert!(!shell.the_box_is_typed(cx));
        })
        .unwrap();
    }

    /// With web search off Chrome opens only for what the person asks. The shortcut and its
    /// button are that as much as the word "Chrome", whatever the words after it are.
    #[gpui_kit::test]
    fn the_browser_shortcut_and_its_button_ask_for_chrome_also_with_web_search_off(
        cx: &mut TestAppContext,
    ) {
        const WORDS: &str = "opening hours of the library";
        for on in [true, false] {
            for by_button in [false, true] {
                // Each in a chat of its own: what was asked before counts for a while.
                let (client, commands, _events) = Client::loopback();
                cx.update(|cx| crate::init(client, cx));
                let (shell, window) = open(cx, viewport(1280., 820.));
                cx.update_window(window.into(), |_, window, cx| {
                    let mut preferences = sovra_core::models::ModelPreferences::default();
                    preferences.agent_settings.web_search_enabled = on;
                    let loaded = sovra_core::models::ModelEvent::Loaded {
                        connections: Vec::new(),
                        preferences,
                    };
                    let models = shell.read(cx).models();
                    models.update(cx, |models, cx| models.apply(&loaded, cx));
                    if by_button {
                        shell.update(cx, |shell, cx| {
                            shell.press_skill_action(SkillAction::BrowseWeb, WORDS, window, cx);
                        });
                    } else {
                        draft(&shell, &format!("/browse-the-web {WORDS}"), window, cx);
                        shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
                    }
                })
                .unwrap();
                let (prompt, context) = sent(&commands)
                    .into_iter()
                    .find_map(|command| match command {
                        Command::RunPrompt {
                            prompt, context, ..
                        } => Some((prompt, context)),
                        _ => None,
                    })
                    .expect("it is sent to the AI");
                assert!(prompt.ends_with(WORDS), "{prompt}");
                assert_eq!(prompt == WORDS, on, "{prompt}");
                assert!(
                    sovra_core::chrome_helper::may_use_chrome(on, false, context.as_ref()),
                    "web search on: {on}, by the button: {by_button}"
                );
            }
        }
    }

    #[gpui_kit::test]
    fn mcp_list_example_and_try_in_chat_reach_the_server_list(cx: &mut TestAppContext) {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            for action in ["skill-try-example", "skill-use"] {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
                window.render_frame(cx);
                let index = card_with_title(window, "See your MCP servers and tools", cx);
                click_visible(window, (action, index), cx);
                window.render_frame(cx);
                assert_eq!(shell.read(cx).state.active_tab, NavTab::Chat);
                window.click("composer-send-btn", cx);
                window.render_frame(cx);
                assert!(
                    shell
                        .read(cx)
                        .state
                        .messages
                        .last()
                        .expect("server list")
                        .text
                        .contains("No MCP servers yet")
                );
            }
        })
        .expect("window");
        assert!(
            !std::iter::from_fn(|| commands.try_recv().ok())
                .any(|command| matches!(command, Command::RunPrompt { .. }))
        );
    }

    #[gpui_kit::test]
    fn connect_service_opens_setup_with_existing_servers_and_prefills_an_address(
        cx: &mut TestAppContext,
    ) {
        use sovra_core::mcp::{McpService, McpState};
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            shell.read(cx).models().update(cx, |models, _| {
                models.services = McpState {
                    services: vec![McpService {
                        id: "existing".into(),
                        name: "Existing notes".into(),
                        ..McpService::default()
                    }],
                    ..McpState::default()
                };
            });
            shell.update(cx, |shell, cx| {
                shell.run_skill_action(
                    SkillAction::ConnectService,
                    "https://notes.example.com/mcp",
                    window,
                    cx,
                );
            });
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Connections);
            reveal_inside(window, "connections-scroll", &"mcp-paste", 1280., 820., cx);
            window.click("mcp-paste", cx);
            window.press("secondary-a", cx);
            window.press("secondary-c", cx);
            assert_eq!(
                cx.read_from_clipboard()
                    .expect("copied address")
                    .text()
                    .as_deref(),
                Some("https://notes.example.com/mcp")
            );
        })
        .expect("window");
        assert!(
            !std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
                command,
                Command::Mcp(sovra_core::mcp::McpCommand::Import { .. })
            ))
        );
    }

    /// An open Code project, and which helpers this computer has.
    fn open_project(shell: &Entity<Shell>, found: &[&str], cx: &mut gpui_kit::App) {
        use sovra_core::code::{CodeEvent, CodeSessionSummary, PermissionMode};
        let session = CodeSessionSummary {
            feature: None,
            last_active: None,
            number: None,
            id: "p1".into(),
            title: "Garden site".into(),
            folder: "/home/ada/garden".into(),
            mode: PermissionMode::Manual,
            model: None,
            draft: String::new(),
            archived: false,
            device: None,
            language: None,
            worktree_root: None,
            project: None,
            thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
            engine: None,
            agent: None,
            surface: sovra_core::code::Surface::Transcript,
        };
        shell.update(cx, |shell, _| {
            shell.state.code.apply(&CodeEvent::Loaded {
                sessions: vec![session.clone()],
                sandboxed: false,
            });
            shell.state.code.apply(&CodeEvent::Opened(session));
            shell.state.code.apply(&CodeEvent::EnginesFound {
                engines: found.iter().map(|id| (*id).to_owned()).collect(),
            });
        });
    }

    fn sent(commands: &async_channel::Receiver<Command>) -> Vec<Command> {
        std::iter::from_fn(|| commands.try_recv().ok()).collect()
    }

    /// `/connections photos` uses "photos" as the search, so the words must not
    /// stay behind in the message box and end up in the next message.
    #[gpui_kit::test]
    fn the_connections_skill_takes_its_words_out_of_the_message_box(cx: &mut TestAppContext) {
        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            draft(&shell, "/connections photos", window, cx);
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Connections);
            assert_eq!(
                shell
                    .read(cx)
                    .models()
                    .read(cx)
                    .connection_search
                    .read(cx)
                    .value()
                    .to_string(),
                "photos"
            );
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().to_string(),
                ""
            );
        })
        .unwrap();
    }

    /// `/install-plugin` takes whatever was pasted (web or SSH GitHub address, or a
    /// folder), shows Your plugins with words about what is happening, and says
    /// plainly when it fails.
    #[gpui_kit::test]
    fn install_plugin_adds_what_was_pasted_and_tells_how_it_goes(cx: &mut TestAppContext) {
        use sovra_core::plugins::{PluginCommand, PluginEvent};
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            draft(
                &shell,
                "/install-plugin git@github.com:Sovra-AI/sovra-lucky-dice-plugin.git",
                window,
                cx,
            );
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Plugins);
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().to_string(),
                ""
            );
            let notice = shell.read(cx).plugins.state.notice.clone();
            assert!(
                notice.contains("Adding Sovra-AI/sovra-lucky-dice-plugin"),
                "{notice}"
            );
            assert!(
                window.try_find("plugin-notice").is_some(),
                "the progress is on screen"
            );
        })
        .unwrap();
        assert!(sent(&commands).iter().any(|command| matches!(
            command,
            Command::Plugins(PluginCommand::AddFromGitHub { address })
                if address == "git@github.com:Sovra-AI/sovra-lucky-dice-plugin.git"
        )));

        // A failure is said in the page and raised as a pop-up wherever you are.
        events
            .send_blocking(sovra_core::Event::Plugins(PluginEvent::Error(
                "Sovra couldn't find that repository on GitHub.".into(),
            )))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, _, cx| {
            let shell = shell.read(cx);
            assert!(shell.plugins.state.problem);
            assert!(shell.plugins.state.notice.contains("couldn't find"));
            assert!(
                shell.plugins.toast.is_none(),
                "the pop-up was handed to the window"
            );
        })
        .unwrap();

        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.run_skill_action(SkillAction::InstallPlugin, "/tmp/lucky-dice", window, cx);
            });
        })
        .unwrap();
        assert!(sent(&commands).iter().any(|command| matches!(
            command,
            Command::Plugins(PluginCommand::AddFromFolder { directory })
                if directory == std::path::Path::new("/tmp/lucky-dice")
        )));
        events
            .send_blocking(sovra_core::Event::Plugins(PluginEvent::Error(
                "Sovra can't open that folder.".into(),
            )))
            .unwrap();
        cx.run_until_parked();

        // A relative path is explained before anything is sent.
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.run_skill_action(SkillAction::InstallPlugin, "./dice", window, cx);
            });
            let shell = shell.read(cx);
            assert!(shell.plugins.state.problem);
            assert!(shell.plugins.state.notice.contains("full path"));
            assert!(
                shell.plugins.toast.is_some(),
                "a pop-up says what went wrong"
            );
        })
        .unwrap();
        assert!(
            !sent(&commands)
                .iter()
                .any(|command| matches!(command, Command::Plugins(_)))
        );
    }

    #[gpui_kit::test]
    fn an_action_typed_in_code_keeps_what_was_being_written_in_chat(cx: &mut TestAppContext) {
        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            open_project(&shell, &[], cx);
            shell.update(cx, |shell, cx| {
                shell.fill_composer_draft("Dear Sam, about Friday", window, cx);
                shell.select_tab(NavTab::Code, cx);
                // Empties the chat box when typed in chat; nothing was interrupted.
                shell.run_skill_action_from_code(SkillAction::CodeCarryOn, "", window, cx);
            });
            window.render_frame(cx);
            let shell = shell.read(cx);
            assert_eq!(
                shell.composer_input.read(cx).value().as_ref(),
                "Dear Sam, about Friday"
            );
            // Its reason is said on Code (tests/styling/code_agents.rs), not kept
            // for the chat box.
            assert_eq!(shell.skill_menu.notice, None);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn the_helper_skill_chooses_a_helper_that_is_on_this_computer(cx: &mut TestAppContext) {
        use sovra_core::code::CodeCommand;
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            open_project(&shell, &["grok"], cx);
            let _ = sent(&commands);
            shell.update(cx, |shell, cx| {
                shell.run_skill_action(SkillAction::CodeHelper, "Grok", window, cx);
            });
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Code);
            assert!(shell.read(cx).pending_helper_setup.is_none());
        })
        .unwrap();
        let sent = sent(&commands);
        assert!(
            sent.iter().any(|command| matches!(
                command,
                Command::Code(CodeCommand::SetEngine { session_id, engine })
                    if session_id == "p1" && engine.as_deref() == Some("grok")
            )),
            "{sent:?}"
        );
        assert!(
            !sent
                .iter()
                .any(|command| matches!(command, Command::Plugins(_))),
            "nothing is installed for a helper that is already here: {sent:?}"
        );
    }

    #[gpui_kit::test]
    fn the_helper_skill_cannot_switch_a_hidden_projects_agent(cx: &mut TestAppContext) {
        use sovra_core::code::{CodeCommand, CodeEvent, projects::ProjectChoice};
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            open_project(&shell, &["antigravity"], cx);
            let _ = sent(&commands);
            shell.update(cx, |shell, cx| {
                let mut project = ProjectChoice::default();
                project.choose("/home/ada/shop");
                shell.state.code.apply(&CodeEvent::Projects(project));
                assert!(shell.state.code.active_session().is_some());
                assert!(!shell.state.code.is_here("p1"));
                shell.run_skill_action(SkillAction::CodeHelper, "antigravity", window, cx);
                // As in the app, answer the load issued on entering Code before
                // looking for guidance beneath the temporary loading message.
                let loaded = CodeEvent::Loaded {
                    sessions: shell.state.code.sessions.clone(),
                    sandboxed: false,
                };
                shell.state.code.apply(&loaded);
                shell.code_view.update(cx, |view, cx| {
                    view.observed(&loaded, &shell.state.code, true, cx);
                });
            });
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Code);
            assert_eq!(
                window.find("code-error").label(),
                Some("Open a session in this project first, then choose who does the coding.")
            );
            shell.update(cx, |shell, cx| {
                let opened = CodeEvent::Opened(shell.state.code.sessions[0].clone());
                shell
                    .code_view
                    .update(cx, |view, cx| view.open_agent("p1", cx));
                shell.state.code.apply(&opened);
                shell.code_view.update(cx, |view, cx| {
                    view.observed(&opened, &shell.state.code, true, cx);
                });
            });
            window.render_frame(cx);
            assert!(window.try_find("code-error").is_none());
        })
        .unwrap();
        assert!(!sent(&commands).iter().any(|command| matches!(
            command,
            Command::Code(CodeCommand::SetEngine { .. } | CodeCommand::InstallEngine { .. })
                | Command::Plugins(_)
        )));
    }

    #[gpui_kit::test]
    fn the_helper_skill_selects_antigravity_without_installing_an_unrelated_plugin(
        cx: &mut TestAppContext,
    ) {
        use sovra_core::code::CodeCommand;
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            open_project(&shell, &["antigravity"], cx);
            let _ = sent(&commands);
            shell.update(cx, |shell, cx| {
                shell.run_skill_action(SkillAction::CodeHelper, "Anti Gravity", window, cx);
            });
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Code);
            assert!(shell.read(cx).pending_helper_setup.is_none());
        })
        .unwrap();
        let sent = sent(&commands);
        assert!(
            sent.iter().any(|command| matches!(
                command, Command::Code(CodeCommand::SetEngine { session_id, engine })
                    if session_id == "p1" && engine.as_deref() == Some("antigravity")
            )),
            "{sent:?}"
        );
        assert!(!sent.iter().any(|command| matches!(
            command,
            Command::Plugins(_) | Command::Code(CodeCommand::InstallEngine { .. })
        )));
    }

    #[gpui_kit::test]
    fn the_helper_skill_sets_up_a_helper_that_is_not_here_yet(cx: &mut TestAppContext) {
        use sovra_core::code::CodeCommand;
        use sovra_core::plugins::PluginCommand;
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            open_project(&shell, &[], cx);
            let _ = sent(&commands);
            shell.update(cx, |shell, cx| {
                shell.run_skill_action(SkillAction::CodeHelper, "claude", window, cx);
            });
            window.render_frame(cx);
            let shell = shell.read(cx);
            // The set-up happens in chat, and waits there for its plugin.
            assert_eq!(shell.state.active_tab, NavTab::Chat);
            assert_eq!(
                shell.pending_helper_setup.map(|(engine, _)| engine),
                Some("claude")
            );
            assert!(
                shell
                    .skill_menu
                    .notice
                    .as_deref()
                    .is_some_and(|notice| notice.contains("Adding the Claude plugin"))
            );
        })
        .unwrap();
        let sent = sent(&commands);
        // Chosen for the project now, so it is ready the moment it is set up.
        assert!(
            sent.iter().any(|command| matches!(
                command,
                Command::Code(CodeCommand::SetEngine { engine, .. })
                    if engine.as_deref() == Some("claude")
            )),
            "{sent:?}"
        );
        let plugin = sovra_core::plugins::OFFICIAL_PLUGINS
            .iter()
            .find(|plugin| plugin.engine == Some("claude"))
            .expect("the Claude plugin")
            .id();
        assert!(
            sent.iter().any(|command| matches!(
                command,
                Command::Plugins(PluginCommand::InstallOfficial { id }) if *id == plugin
            )),
            "{sent:?}"
        );
    }

    #[cfg(not(windows))]
    #[gpui_kit::test]
    fn the_helper_skill_installs_a_helper_that_installs_itself_straight_away(
        cx: &mut TestAppContext,
    ) {
        use sovra_core::code::CodeCommand;
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            open_project(&shell, &[], cx);
            let _ = sent(&commands);
            shell.update(cx, |shell, cx| {
                shell.run_skill_action(SkillAction::CodeHelper, "opencode", window, cx);
            });
            window.render_frame(cx);
            let shell = shell.read(cx);
            // Code opens on the install; nothing is started in chat.
            assert_eq!(shell.state.active_tab, NavTab::Code);
            assert!(shell.pending_helper_setup.is_none());
        })
        .unwrap();
        let sent = sent(&commands);
        assert!(
            sent.iter().any(|command| matches!(
                command,
                Command::Code(CodeCommand::SetEngine { engine, .. })
                    if engine.as_deref() == Some("opencode")
            )),
            "{sent:?}"
        );
        assert!(
            sent.iter().any(|command| matches!(
                command,
                Command::Code(CodeCommand::InstallEngine { engine }) if engine == "opencode"
            )),
            "{sent:?}"
        );
        assert!(
            !sent
                .iter()
                .any(|command| matches!(command, Command::Plugins(_))),
            "{sent:?}"
        );
    }

    #[gpui_kit::test]
    fn the_helper_skill_without_a_project_or_a_known_name_changes_nothing(cx: &mut TestAppContext) {
        use sovra_core::code::CodeCommand;
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            let _ = sent(&commands);
            // No project is open.
            shell.update(cx, |shell, cx| {
                shell.run_skill_action(SkillAction::CodeHelper, "grok", window, cx);
            });
            window.render_frame(cx);
            // A project is open, but the name is not a helper Sovra knows.
            open_project(&shell, &["grok"], cx);
            shell.update(cx, |shell, cx| {
                shell.run_skill_action(SkillAction::CodeHelper, "gemini", window, cx);
            });
            window.render_frame(cx);
            assert!(shell.read(cx).pending_helper_setup.is_none());
        })
        .unwrap();
        let sent = sent(&commands);
        assert!(
            !sent.iter().any(|command| matches!(
                command,
                Command::Code(CodeCommand::SetEngine { .. }) | Command::Plugins(_)
            )),
            "{sent:?}"
        );
    }

    #[gpui_kit::test]
    fn the_helper_skill_opens_a_helpers_own_sign_in(cx: &mut TestAppContext) {
        use sovra_core::code::CodeCommand;
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            open_project(&shell, &["grok"], cx);
            let _ = sent(&commands);
            shell.update(cx, |shell, cx| {
                shell.run_skill_action(SkillAction::CodeHelper, "sign in to Grok", window, cx);
            });
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Code);
            assert!(shell.read(cx).pending_helper_setup.is_none());
        })
        .unwrap();
        let first = sent(&commands);
        assert!(
            first.iter().any(|command| matches!(
                command,
                Command::Code(CodeCommand::SignInEngine { engine, .. }) if engine == "grok"
            )),
            "{first:?}"
        );
        assert!(
            !first.iter().any(|command| matches!(
                command,
                Command::Code(CodeCommand::SetEngine { .. }) | Command::Plugins(_)
            )),
            "signing in neither changes who does the open project's coding nor needs a plugin: {first:?}"
        );
        // A helper that is not on this computer has nothing to sign in to yet.
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.run_skill_action(SkillAction::CodeHelper, "sign in Claude", window, cx);
            });
            window.render_frame(cx);
        })
        .unwrap();
        let second = sent(&commands);
        assert!(
            !second.iter().any(|command| matches!(
                command,
                Command::Code(CodeCommand::SignInEngine { .. } | CodeCommand::SetEngine { .. })
            )),
            "{second:?}"
        );
    }

    #[gpui_kit::test]
    fn goal_skill_opens_code_without_starting_work(cx: &mut TestAppContext) {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.run_skill_action(
                    SkillAction::CodeGoal,
                    "Check the garden website",
                    window,
                    cx,
                );
            });
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Code);
            assert!(window.try_find("code-start-project").is_some());
        })
        .unwrap();
        assert!(
            !std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
                command,
                Command::RunPrompt { .. }
                    | Command::Code(
                        sovra_core::code::CodeCommand::Goal { .. }
                            | sovra_core::code::CodeCommand::Send { .. }
                    )
            ))
        );
    }

    #[gpui_kit::test]
    fn slash_keyboard_completion_never_submits_and_actions_stay_local(cx: &mut TestAppContext) {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            draft(&shell, "/web", window, cx);
        })
        .unwrap();
        cx.simulate_keystrokes(window.into(), "tab");
        cx.update_window(window.into(), |_, window, cx| {
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                "/web-search "
            );
            assert_eq!(
                shell.read(cx).state.messages,
                [] as [sovra_core::ChatMessage; 0]
            );
            draft(&shell, "/models", window, cx);
        })
        .unwrap();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.update_window(window.into(), |_, window, cx| {
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Chat);
            assert!(window.find("chat-skill-help").visible());
            window.click("help-open-action", cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Models);
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx));
            draft(&shell, "/unknown something", window, cx);
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
            assert!(
                shell
                    .read(cx)
                    .skill_menu
                    .notice
                    .as_ref()
                    .unwrap()
                    .contains("Unknown skill")
            );
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                "/unknown something"
            );
        })
        .unwrap();
        assert!(
            !std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
                command,
                Command::RunPrompt { .. } | Command::RunWithFiles { .. }
            ))
        );
    }

    #[gpui_kit::test]
    fn workspace_skill_opens_directly_and_keeps_the_composer_draft(cx: &mut TestAppContext) {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        let (entry, bytes) = sovra_core::plugins::WorkspaceExample::StockChart
            .package()
            .unwrap();
        let skills = entry.verify_package(&bytes).unwrap().skills(true);
        let name = skills[0].name.clone();
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.skills = sovra_core::skills::SkillCatalog::new(skills).unwrap();
                shell
                    .composer_input
                    .update(cx, |input, cx| input.set_value("Keep my draft", window, cx));
                shell.stage_skill(&name, "", window, cx);
            });
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                "Keep my draft"
            );
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Plugins);
        })
        .unwrap();
        let sent = sent(&commands);
        assert!(sent.iter().any(|command| matches!(command,
            Command::Plugins(sovra_core::plugins::PluginCommand::Workspace(sovra_core::plugins::WorkspaceCommand::Open { plugin_id, .. })) if plugin_id == &entry.id)));
        assert!(!sent.iter().any(|command| matches!(
            command,
            Command::RunPrompt { .. } | Command::RunWithFiles { .. }
        )));
    }

    #[gpui_kit::test]
    fn every_catalogue_skill_can_be_staged_without_running_it(cx: &mut TestAppContext) {
        let (client, _, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            let mut skills = sovra_core::skills::builtin_skills();
            let mut plugin = personal_skill();
            plugin.name = "plugin-garden".into();
            plugin.title = "A plugin for the garden".into();
            plugin.metadata.insert(
                sovra_core::plugins::PLUGIN_METADATA_KEY.into(),
                "garden".into(),
            );
            skills.extend([personal_skill(), plugin]);
            shell.update(cx, |shell, _| {
                shell.skills = sovra_core::skills::SkillCatalog::new(skills.clone()).unwrap();
            });
            for skill in skills.iter().filter(|skill| skill.enabled) {
                shell.update(cx, |shell, cx| {
                    shell.stage_skill(&skill.name, "my request", window, cx);
                });
                window.render_frame(cx);
                let input = shell.read(cx).composer_input.read(cx);
                assert_eq!(
                    input.value().as_ref(),
                    format!("/{} my request", skill.name)
                );
                assert_eq!(input.tokens().len(), 1);
                assert_eq!(input.tokens()[0].token().id().as_ref(), skill.name);
                assert_eq!(
                    window.find("composer-skill-pill").label(),
                    Some(format!("Skill: {}", skill.title).as_str())
                );
                assert_eq!(shell.read(cx).state.active_tab, NavTab::Chat);
            }
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn typed_skill_alias_is_a_pill_in_the_draft_and_sent_message(cx: &mut TestAppContext) {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        let mut custom = personal_skill();
        custom.aliases.push("soup".into());
        let request = "/SoUp café **menu**
for two";
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.skills = sovra_core::skills::SkillCatalog::new(vec![custom]).unwrap();
                shell.fill_composer_draft("", window, cx);
                shell
                    .composer_input
                    .read(cx)
                    .focus_handle(cx)
                    .focus(window, cx);
            });
            window.input(request, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let input = shell.read(cx).composer_input.read(cx);
            assert_eq!(input.cursor(), request.len());
            assert_eq!(input.tokens()[0].range(), 0..5);
            assert_eq!(
                window.find("composer-skill-pill").label(),
                Some("Skill: Sunday soup")
            );
            window.click("composer-send-btn", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find(("message-skill-pill", 0usize)).label(),
                Some("Skill: Sunday soup")
            );
            assert_eq!(window.find(("user-text", 0usize)).label(), Some(request));
            window.click(("copy-user-message", 0usize), cx);
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().as_deref(),
                Some(request)
            );
            assert!(window.try_find("composer-skill-pill").is_none());
            for literal in [
                "/soup/menu",
                "https://example.com/soup",
                "mention /soup",
                "/missing test",
            ] {
                draft(&shell, literal, window, cx);
                assert!(
                    window.try_find("composer-skill-pill").is_none(),
                    "{literal}"
                );
            }
        })
        .unwrap();
        assert!(
            std::iter::from_fn(|| commands.try_recv().ok())
                .any(|cmd| matches!(cmd, Command::RunPrompt {prompt, ..} if prompt == request))
        );
    }

    #[gpui_kit::test]
    fn backspace_removes_a_skill_as_one_unit_and_undo_restores_it(cx: &mut TestAppContext) {
        let (client, _, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            draft(&shell, "/table keep these words", window, cx);
            shell
                .read(cx)
                .composer_input
                .clone()
                .update(cx, |input, cx| input.set_selected_range(6..6, cx));
            window.press("backspace", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                " keep these words"
            );
            assert!(window.try_find("composer-skill-pill").is_none());
            window.press(
                if cfg!(target_os = "macos") {
                    "cmd-z"
                } else {
                    "ctrl-z"
                },
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                "/table keep these words"
            );
            assert!(window.find("composer-skill-pill").visible());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn cancelling_file_skill_picker_preserves_entire_draft(cx: &mut TestAppContext) {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            draft(&shell, "/file-system compare these", window, cx);
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
        })
        .unwrap();
        cx.simulate_path_prompt_response(|options| {
            assert!(options.files && options.multiple && !options.directories);
            None
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                "/file-system compare these"
            );
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
        })
        .unwrap();
        cx.simulate_path_prompt_response(|_| Some(vec!["/chosen/report.txt".into()]));
        cx.run_until_parked();
        shell.read_with(cx, |shell, cx| {
            assert_eq!(
                shell.composer_input.read(cx).value().as_ref(),
                "compare these"
            );
        });
        assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command, Command::Files(sovra_core::files::FileCommand::Prepare { path, .. }) if path == std::path::Path::new("/chosen/report.txt"))));
    }

    #[gpui_kit::test]
    fn team_mode_and_explicit_skills_share_the_catalogue_without_losing_requests(
        cx: &mut TestAppContext,
    ) {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            draft(&shell, "/team compare two plans", window, cx);
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
            let room = &shell.read(cx).state.room;
            assert!(room.is_group() && !room.ask_everyone());
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                "compare two plans"
            );
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
            draft(&shell, "/tab", window, cx);
            window.click(("skill-command", 0usize), cx);
            assert!(shell.read(cx).state.room.is_ordinary());
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                "/table "
            );
        })
        .unwrap();
        assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command,
            Command::Teams(sovra_core::teams::TeamCommand::Run { prompt, .. }) if prompt == "compare two plans")));
    }

    fn project_list(shell: &Entity<Shell>, cx: &mut gpui_kit::App) {
        shell.update(cx, |shell, cx| {
            let projects = &mut shell.state.projects;
            projects.loaded = true;
            for (id, name) in [
                ("one", "test"),
                ("two", "Kitchen refit"),
                ("three", "Removed"),
            ] {
                projects
                    .book
                    .create(id, name, sovra_core::Timestamp(1))
                    .unwrap();
            }
            projects
                .book
                .delete("three", sovra_core::Timestamp(2))
                .unwrap();
            cx.notify();
        });
    }

    #[gpui_kit::test]
    fn project_mention_lists_only_active_projects_and_click_keeps_a_draft(cx: &mut TestAppContext) {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, size(px(1280.), px(820.)));
        cx.update_window(window.into(), |_, window, cx| {
            project_list(&shell, cx);
            window.render_frame(cx);
            window.click("composer-options", cx);
            window.render_frame(cx);
            window.click("composer-mention-project", cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).composer_input.read(cx).value().as_ref(), "@");
            assert!(window.find("project-mention-menu").visible());
            assert!(window.find(("project-mention", 1usize)).visible());
            assert!(window.try_find(("project-mention", 2usize)).is_none());
            draft(&shell, "@ki", window, cx);
            assert_eq!(
                window
                    .find(("project-mention", 0usize))
                    .label()
                    .unwrap()
                    .to_string(),
                "Mention project Kitchen refit"
            );
            assert!(window.try_find(("project-mention", 1usize)).is_none());
            window.click(("project-mention", 0usize), cx);
            window.render_frame(cx);
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                "@project Kitchen refit: "
            );
            assert!(window.try_find("project-mention-menu").is_none());
            assert!(shell.read(cx).state.chat_project().is_none());
        })
        .unwrap();
        assert!(
            !std::iter::from_fn(|| commands.try_recv().ok())
                .any(|c| matches!(c, Command::RunPrompt { .. }))
        );
    }

    #[gpui_kit::test]
    fn project_mention_keyboard_and_direct_todo_send_to_the_requested_project(
        cx: &mut TestAppContext,
    ) {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, size(px(1280.), px(820.)));
        cx.update_window(window.into(), |_, window, cx| {
            project_list(&shell, cx);
            draft(&shell, "@", window, cx);
        })
        .unwrap();
        cx.simulate_keystrokes(window.into(), "down tab");
        cx.update_window(window.into(), |_, window, cx| {
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                "@project Kitchen refit: "
            );
            draft(
                &shell,
                "@test add todo to follow up with malik on ontractinng",
                window,
                cx,
            );
            assert!(window.try_find("project-mention-menu").is_none());
        })
        .unwrap();
        cx.simulate_keystrokes(window.into(), "enter");
        let mut linked = None;
        let mut sent = 0;
        while let Ok(command) = commands.try_recv() {
            match command {
                Command::Projects(sovra_core::projects::ProjectCommand::AddChat {
                    id,
                    session_id,
                }) => {
                    assert_eq!(id, "one");
                    linked = Some(session_id);
                }
                Command::RunPrompt {
                    session_id,
                    prompt,
                    context,
                } => {
                    assert_eq!(linked.as_ref(), Some(&session_id));
                    assert_eq!(prompt, "add todo to follow up with malik on ontractinng");
                    assert_eq!(context.unwrap().expected_project(), Some("one"));
                    sent += 1;
                }
                _ => {}
            }
        }
        assert_eq!(sent, 1);
    }

    #[gpui_kit::test]
    fn project_mention_never_replaces_a_helper_or_guesses_among_duplicates(
        cx: &mut TestAppContext,
    ) {
        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, size(px(1280.), px(820.)));
        cx.update_window(window.into(), |_, window, cx| {
            project_list(&shell, cx);
            shell.update(cx, |shell, cx| {
                let now = sovra_core::Timestamp(3);
                shell
                    .state
                    .projects
                    .book
                    .create("four", "Test", now)
                    .unwrap();
                shell
                    .state
                    .projects
                    .book
                    .create("five", "Priya", now)
                    .unwrap();
                shell.state.team.members = sovra_core::teams::default_team();
                cx.notify();
            });
            draft(&shell, "@priya help", window, cx);
            assert!(shell.read(cx).project_reference("@priya help").is_none());
            assert_eq!(
                shell.read(cx).project_reference("@project Priya: help"),
                Some(Ok(("five".into(), "help")))
            );
            assert!(window.try_find("project-mention-menu").is_none());
            draft(&shell, "@test show board", window, cx);
            shell.update(cx, |s, cx| s.submit_composer(window, cx));
            assert!(shell.read(cx).skill_menu.notice.is_some());
            assert!(shell.read(cx).state.chat_project().is_none());
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                "@test show board"
            );
            draft(&shell, "@te", window, cx);
        })
        .unwrap();
        cx.simulate_keystrokes(window.into(), "escape");
        shell.read_with(cx, |shell, cx| {
            assert!(shell.project_matches(cx).is_none());
            assert_eq!(shell.composer_input.read(cx).value().as_ref(), "@te");
        });
    }

    #[gpui_kit::test]
    fn arrows_wrap_and_tab_accepts_the_selected_skill(cx: &mut TestAppContext) {
        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            draft(&shell, "/", window, cx);
            assert!(window.find(("menu-skill-pill", 0usize)).visible());
            let row = window
                .find(("skill-command", 0usize))
                .label()
                .unwrap()
                .to_string();
            assert!(row.starts_with('/'), "{row}");
        })
        .unwrap();
        cx.simulate_keystrokes(window.into(), "down");
        shell.read_with(cx, |shell, _| assert_eq!(shell.skill_menu.selected, 1));
        cx.simulate_keystrokes(window.into(), "up up");
        let expected = shell.read_with(cx, |shell, cx| {
            let matches = shell.skill_matches(cx).unwrap();
            assert_eq!(shell.skill_menu.selected, matches.len() - 1);
            let Some(Offered::Skill(last)) = matches.last() else {
                panic!("the last line is a skill");
            };
            format!("/{} ", last.name)
        });
        cx.simulate_keystrokes(window.into(), "tab");
        shell.read_with(cx, |shell, cx| {
            assert_eq!(shell.composer_input.read(cx).value().as_ref(), expected);
        });
    }

    #[gpui_kit::test]
    fn index_skill_accepts_multiple_folders_and_cancellation_keeps_the_draft(
        cx: &mut TestAppContext,
    ) {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            draft(&shell, "/index-file-system project notes", window, cx);
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
        })
        .unwrap();
        cx.simulate_path_prompt_response(|options| {
            assert!(options.directories && !options.files && options.multiple);
            None
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                "/index-file-system project notes"
            );
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
        })
        .unwrap();
        cx.simulate_path_prompt_response(|_| {
            Some(vec!["/chosen/project".into(), "/chosen/notes".into()])
        });
        cx.run_until_parked();
        shell.read_with(cx, |shell, cx| {
            assert_eq!(shell.state.active_tab, NavTab::Knowledge);
            assert_eq!(
                shell.composer_input.read(cx).value().as_ref(),
                "project notes"
            );
        });
        let additions: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok())
            .filter_map(|command| {
                if let Command::FileIndex(sovra_core::file_index::IndexCommand::AddRoots {
                    paths,
                }) = command
                {
                    Some(paths)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            additions,
            vec![vec![
                std::path::PathBuf::from("/chosen/project"),
                std::path::PathBuf::from("/chosen/notes")
            ]]
        );
    }

    #[gpui_kit::test]
    fn slash_popup_fits_minimum_wide_and_double_text_sizes_in_both_themes(cx: &mut TestAppContext) {
        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let dimensions = size(px(width), px(height));
            let (shell, window) = open(cx, dimensions);
            cx.update_window(window.into(), |_, window, cx| {
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                for mode in [ThemeMode::Dark, ThemeMode::Light] {
                    Theme::change(mode, Some(window), cx);
                    draft(&shell, "/", window, cx);
                    window.render_frame(cx);
                    let bounds = window.find("skill-command-menu").bounds();
                    assert!(
                        bounds.left() >= px(0.) && bounds.right() <= dimensions.width,
                        "{bounds:?}"
                    );
                    assert!(
                        bounds.top() >= px(0.) && bounds.bottom() <= dimensions.height,
                        "{scale}%: {bounds:?}"
                    );
                    // The panel of a menu from the message box: never wider
                    // than 380 at the text size that shows.
                    let widest = px(380.) * (f32::from(scale) / 100.);
                    assert!(bounds.size.width <= widest + px(1.), "{scale}%: {bounds:?}");
                    // What is typed for a skill stands whole at the end of
                    // its row, inside the panel.
                    let row = window.find(("skill-command", 0_usize)).bounds();
                    assert!(
                        row.left() >= bounds.left() && row.right() <= bounds.right() + px(1.),
                        "{scale}%: {row:?} in {bounds:?}"
                    );
                    assert!(window.find("chat-composer-input").visible());
                }
            })
            .unwrap();
            cx.simulate_keystrokes(window.into(), "escape");
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert!(window.try_find("skill-command-menu").is_none());
                assert_eq!(shell.read(cx).composer_input.read(cx).value().as_ref(), "/");
            })
            .unwrap();
        }
    }

    #[gpui_kit::test]
    fn advanced_signin_skill_buttons_and_shortcuts_open_the_same_form(cx: &mut TestAppContext) {
        for entry in ["/sign-in", "/advanced-sign-in", "card"] {
            let (client, commands, _events) = Client::loopback();
            cx.update(|cx| crate::init(client, cx));
            let (shell, window) = open(cx, viewport(1280., 820.));
            cx.update_window(window.into(), |_, window, cx| {
                if entry.starts_with('/') {
                    draft(&shell, entry, window, cx);
                    // A bare slash command opens its local help & capabilities in Chat.
                    // The card's primary action opens the form without leaving early.
                    shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
                    window.render_frame(cx);
                    assert!(window.find("chat-skill-help").visible());
                    assert!(window.try_find("advanced-sign-in-screen").is_none());
                    window.click("help-open-action", cx);
                } else {
                    shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
                    window.render_frame(cx);
                    let title = shell
                        .read(cx)
                        .skills
                        .find("sign-in")
                        .expect("sign-in is discoverable")
                        .friendly_card_copy()
                        .friendly_title;
                    let index = card_with_title(window, &title, cx);
                    // A no-argument action has one card button, with no
                    // redundant example action.
                    assert!(window.try_find(("skill-try-example", index)).is_none());
                    click_visible(window, ("skill-use", index), cx);
                    window.render_frame(cx);
                    assert_eq!(shell.read(cx).state.active_tab, NavTab::Chat);
                    window.click("composer-send-btn", cx);
                    window.render_frame(cx);
                    assert!(window.find("chat-skill-help").visible());
                    window.click("help-open-action", cx);
                }
                window.render_frame(cx);
                assert!(window.find("advanced-sign-in-screen").visible());
                assert!(window.try_find("advanced-email").is_some());
                window.remove_window();
            })
            .unwrap();
            assert!(
                !std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
                    command,
                    Command::Auth(
                        sovra_core::AuthCommand::StartAdvancedSignIn(_)
                            | sovra_core::AuthCommand::StartProjectSignIn { .. }
                    )
                )),
                "opening the form must not start sign-in"
            );
        }
    }

    #[gpui_kit::test]
    fn skills_library_filters_categories_shows_examples_and_auto_slugs_custom_skills(
        cx: &mut TestAppContext,
    ) {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
            window.render_frame(cx);
            assert!(window.find("sovra-skills-view").visible());
            assert!(window.find("skills-slash-pill-1").visible());
            assert!(window.find("skills-slash-pill-2").visible());
            let tip = window.find("skills-tip").label().unwrap().to_string();
            assert!(tip.contains('/'), "{tip}");
            assert!(window.try_find("skills-how-it-works").is_none());
            assert!(window.find("skill-category-filters").visible());
            assert!(window.find("skill-import").visible());

            let web = shell
                .read(cx)
                .skills
                .find("web-search")
                .expect("web search")
                .clone();
            let copy = web.friendly_card_copy();
            window.click("skill-filter-research", cx);
            window.render_frame(cx);
            let index = card_with_title(window, &copy.friendly_title, cx);
            let label = window
                .find(("skill-card-text", index))
                .label()
                .expect("card names its visible text")
                .to_owned();
            assert!(label.contains(copy.friendly_title.as_str()), "{label}");
            assert!(label.contains(copy.summary.as_str()), "{label}");
            assert!(label.contains(copy.example_display.as_str()), "{label}");
            assert!(
                !label.contains(&format!("/{}", web.name)),
                "command chip is still on the card: {label}"
            );
            assert!(window.try_find(("skill-details", index)).is_none());
            assert!(window.try_find(("skill-instructions-box", index)).is_none());
            assert!(window.try_find(("skill-edit", index)).is_none());
            assert!(window.try_find(("skill-toggle", index)).is_none());
            assert!(window.try_find(("skill-remove", index)).is_none());

            click_visible(window, ("skill-try-example", index), cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Chat);
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                copy.sample_draft
            );
            assert_eq!(
                window.find("composer-skill-pill").label(),
                Some(format!("Skill: {}", web.title).as_str())
            );

            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
            window.render_frame(cx);
            click_visible(window, ("skill-use", index), cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Chat);
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                copy.sample_draft
            );

            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
            window.render_frame(cx);
            click_visible(window, "skill-filter-all", cx);
            let service = shell
                .read(cx)
                .skills
                .find("connect-service")
                .expect("connect a service")
                .clone();
            let service_copy = service.friendly_card_copy();
            let service_use = format!("/{} ", service.name);
            assert_ne!(service_copy.sample_draft, service_use);
            let service_index = card_with_title(window, &service_copy.friendly_title, cx);
            shell.update(cx, |shell, cx| {
                shell.fill_composer_draft("Keep my unfinished question", window, cx);
            });
            click_visible(window, ("skill-use", service_index), cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Chat);
            assert!(window.find("composer-skill-pill").visible());
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                "/connect-service Keep my unfinished question"
            );
            window.click("composer-send-btn", cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Connections);
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                "Keep my unfinished question"
            );
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
            window.render_frame(cx);
            click_visible(window, ("skill-try-example", service_index), cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Chat);
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                "Keep my unfinished question",
                "an example does not write over it"
            );
            window.click(("composer-unsent", 2_usize), cx);
            window.render_frame(cx);
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                service_copy.sample_draft
            );

            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
            window.render_frame(cx);
            click_visible(window, "skill-search", cx);
            window.input(&web.name, cx);
            window.render_frame(cx);
            let files = shell
                .read(cx)
                .skills
                .find("files")
                .expect("files")
                .friendly_card_copy();
            assert!(card_with_title_opt(window, &files.friendly_title, cx).is_none());
            assert!(card_with_title_opt(window, &copy.friendly_title, cx).is_some());
            for _ in 0..web.name.chars().count() {
                window.press("backspace", cx);
            }
            window.render_frame(cx);

            click_visible(window, "skill-create", cx);
            window.render_frame(cx);
            assert!(window.find("skill-editor").visible());
            shell.update(cx, |shell, cx| {
                shell.skill_library.set_editor_fields_for_test(
                    "",
                    "Sunday Family Dinner",
                    "Plan a cozy 3-course Sunday family meal and grocery list.",
                    "Ask about dietary needs, suggest 3 seasonal menus, and make a shopping list.",
                    window,
                    cx,
                );
            });
            window.render_frame(cx);
            click_visible(window, "skill-save", cx);
            window.render_frame(cx);
            shell.update(cx, |shell, cx| {
                shell.skill_library.confirm_save_for_test(cx);
            });
            click_visible(window, "skill-editor-back", cx);
            window.render_frame(cx);

            shell.update(cx, |shell, cx| {
                let mut skills = shell.skills.skills().to_vec();
                skills.push(personal_skill());
                shell
                    .skills
                    .apply(&sovra_core::skills::SkillEvent::Loaded {
                        skills,
                        issues: Vec::new(),
                    })
                    .expect("personal skill loads");
                cx.notify();
            });
            window.render_frame(cx);
            click_visible(window, "skill-filter-custom", cx);
            window.render_frame(cx);
            let personal = card_with_title(window, "Sunday soup", cx);
            assert!(window.find(("skill-edit", personal)).visible());
            click_visible(window, ("skill-edit", personal), cx);
            window.render_frame(cx);
            assert!(window.find("skill-editor").visible());
            click_visible(window, "skill-editor-back", cx);
            window.render_frame(cx);
            click_visible(window, ("skill-toggle", personal), cx);
            click_visible(window, ("skill-remove", personal), cx);
            window.render_frame(cx);
            click_visible(window, "skill-confirm-remove", cx);
            window.render_frame(cx);
        })
        .unwrap();

        let mut saved = None;
        let mut turned_off = false;
        let mut removed = false;
        for command in std::iter::from_fn(|| commands.try_recv().ok()) {
            match command {
                Command::Skills(sovra_core::skills::SkillCommand::Save(skill)) => {
                    saved = Some(*skill);
                }
                Command::Skills(sovra_core::skills::SkillCommand::SetEnabled {
                    name,
                    enabled: false,
                }) if name == "sunday-soup" => turned_off = true,
                Command::Skills(sovra_core::skills::SkillCommand::Remove { name })
                    if name == "sunday-soup" =>
                {
                    removed = true;
                }
                _ => {}
            }
        }
        let saved = saved.expect("saving a skill dispatches SkillCommand::Save");
        assert_eq!(saved.name, "sunday-family-dinner");
        assert_eq!(saved.title, "Sunday Family Dinner");
        assert!(turned_off, "turn off sends SetEnabled");
        assert!(removed, "remove sends Remove");

        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
            window.render_frame(cx);
            click_visible(window, "skill-import", cx);
        })
        .unwrap();
        cx.simulate_path_prompt_response(|_| Some(vec!["/chosen/skill".into()]));
        cx.run_until_parked();
        let imported = std::iter::from_fn(|| commands.try_recv().ok()).any(|command| {
            matches!(
                command,
                Command::Skills(sovra_core::skills::SkillCommand::Import { directory })
                    if directory.ends_with("skill")
            )
        });
        assert!(imported, "import sends the chosen folder");
    }

    #[gpui_kit::test]
    fn saving_a_skill_waits_for_confirmation_and_keeps_a_failed_draft(cx: &mut TestAppContext) {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
            window.render_frame(cx);
            click_visible(window, "skill-create", cx);
            shell.update(cx, |shell, cx| {
                shell.skill_library.set_editor_fields_for_test(
                    "",
                    "Garden plan",
                    "Plan garden jobs.",
                    "List this week's garden jobs.",
                    window,
                    cx,
                );
            });
            window.render_frame(cx);
            click_visible(window, "skill-editor-back", cx);
            window.render_frame(cx);
            assert!(
                window.try_find("skill-keep-editing").is_some(),
                "Back must protect an unfinished skill"
            );
            click_visible(window, "skill-keep-editing", cx);
            window.render_frame(cx);
            click_visible(window, "skill-save", cx);
            window.render_frame(cx);
            assert_eq!(window.find("skill-save").disabled(), Some(true));
        })
        .unwrap();
        let saved = std::iter::from_fn(|| commands.try_recv().ok())
            .find_map(|command| match command {
                Command::Skills(sovra_core::skills::SkillCommand::Save(skill)) => Some(skill),
                _ => None,
            })
            .unwrap();
        events
            .send_blocking(sovra_core::Event::Skills(
                sovra_core::skills::SkillEvent::Error("Storage unavailable. Try again.".into()),
            ))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("skill-editor").visible());
            assert_ne!(window.find("skill-save").disabled(), Some(true));
            click_visible(window, "skill-save", cx);
        })
        .unwrap();
        let retry = std::iter::from_fn(|| commands.try_recv().ok())
            .find_map(|command| match command {
                Command::Skills(sovra_core::skills::SkillCommand::Save(skill)) => Some(skill),
                _ => None,
            })
            .unwrap();
        assert_eq!(retry, saved);
        let mut listed = sovra_core::skills::builtin_skills();
        listed.push(*saved.clone());
        events
            .send_blocking(sovra_core::Event::Skills(
                sovra_core::skills::SkillEvent::Loaded {
                    skills: listed,
                    issues: vec![],
                },
            ))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("skill-save").disabled(),
                Some(true),
                "a refresh is not confirmation"
            );
            shell.update(cx, |shell, cx| {
                shell.skill_library.set_editor_fields_for_test(
                    &saved.name,
                    "Updated garden plan",
                    "Plan garden jobs.",
                    "Newer garden instructions.",
                    window,
                    cx,
                );
            });
        })
        .unwrap();
        events
            .send_blocking(sovra_core::Event::Skills(
                sovra_core::skills::SkillEvent::Saved(saved.clone()),
            ))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(
                shell
                    .read(cx)
                    .skill_library
                    .notice
                    .contains("latest changes")
            );
            click_visible(window, "skill-save", cx);
        })
        .unwrap();
        let update = std::iter::from_fn(|| commands.try_recv().ok())
            .find_map(|command| match command {
                Command::Skills(sovra_core::skills::SkillCommand::Save(skill)) => Some(skill),
                _ => None,
            })
            .unwrap();
        assert_eq!(update.name, saved.name);
        assert_eq!(update.instructions, "Newer garden instructions.");
    }

    #[gpui_kit::test]
    fn custom_skill_names_do_not_require_english_or_replace_existing_skills(
        cx: &mut TestAppContext,
    ) {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
            window.render_frame(cx);
            click_visible(window, "skill-create", cx);
            shell.update(cx, |shell, cx| {
                shell.skill_library.set_editor_fields_for_test(
                    "",
                    "قائمة التسوق",
                    "Help plan shopping.",
                    "Make a shopping list.",
                    window,
                    cx,
                );
            });
            window.render_frame(cx);
            click_visible(window, "skill-save", cx);
        })
        .unwrap();
        let saved = std::iter::from_fn(|| commands.try_recv().ok())
            .find_map(|command| match command {
                Command::Skills(sovra_core::skills::SkillCommand::Save(skill)) => Some(skill),
                _ => None,
            })
            .expect("an Arabic title saves without an advanced shortcut");
        assert_eq!(saved.title, "قائمة التسوق");
        assert!(sovra_core::skills::valid_name(&saved.name));
        events
            .send_blocking(sovra_core::Event::Skills(
                sovra_core::skills::SkillEvent::Saved(saved.clone()),
            ))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            click_visible(window, "skill-editor-back", cx);
            window.render_frame(cx);
            click_visible(window, "skill-create", cx);
            shell.update(cx, |shell, cx| {
                let mut skills = shell.skills.skills().to_vec();
                skills.push(*saved.clone());
                shell
                    .skills
                    .apply(&sovra_core::skills::SkillEvent::Loaded {
                        skills,
                        issues: vec![],
                    })
                    .unwrap();
                shell.skill_library.set_editor_fields_for_test(
                    &saved.name,
                    "Different shopping list",
                    "Another plan.",
                    "Different instructions.",
                    window,
                    cx,
                );
            });
            window.render_frame(cx);
            click_visible(window, "skill-save", cx);
        })
        .unwrap();
        assert!(
            !std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
                command,
                Command::Skills(sovra_core::skills::SkillCommand::Save(_))
            ))
        );
    }

    #[gpui_kit::test]
    fn skill_save_feedback_and_retry_fit_every_size(cx: &mut TestAppContext) {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                let (client, _commands, events) = Client::loopback();
                cx.update(|cx| crate::init(client, cx));
                let (shell, window) = open(cx, size(px(width), px(height)));
                cx.update_window(window.into(), |_, window, cx| {
                    design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                    Theme::change(mode, Some(window), cx);
                    shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
                    window.render_frame(cx);
                    reveal_inside(
                        window,
                        "sovra-skills-view",
                        &"skill-create",
                        width,
                        height,
                        cx,
                    );
                    window.click("skill-create", cx);
                    shell.update(cx, |shell, cx| {
                        shell.skill_library.set_editor_fields_for_test(
                            "",
                            "Garden",
                            "Plan the garden.",
                            "Make a weekly plan.",
                            window,
                            cx,
                        );
                    });
                    window.render_frame(cx);
                    reveal_inside(
                        window,
                        "sovra-skills-view",
                        &"skill-editor-back",
                        width,
                        height,
                        cx,
                    );
                    window.click("skill-editor-back", cx);
                    window.render_frame(cx);
                    for id in ["skill-discard", "skill-keep-editing"] {
                        reveal_inside(window, "sovra-skills-view", &id, width, height, cx);
                        let bounds = window.find(id).bounds();
                        assert!(bounds.left() >= px(0.) && bounds.right() <= px(width));
                        assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(height));
                    }
                    window.click("skill-keep-editing", cx);
                    window.render_frame(cx);
                    reveal_inside(
                        window,
                        "sovra-skills-view",
                        &"skill-save",
                        width,
                        height,
                        cx,
                    );
                    window.click("skill-save", cx);
                })
                .unwrap();
                events.send_blocking(sovra_core::Event::Skills(sovra_core::skills::SkillEvent::Error("Could not save to this computer. Check the available storage and try again.".into()))).unwrap();
                cx.executor()
                    .advance_clock(std::time::Duration::from_millis(16));
                cx.run_until_parked();
                cx.update_window(window.into(), |_, window, cx| {
                    window.render_frame(cx);
                    for id in ["skill-library-notice", "skill-save"] {
                        reveal_inside(window, "sovra-skills-view", &id, width, height, cx);
                        let bounds = window.find(id).bounds();
                        assert!(bounds.left() >= px(0.) && bounds.right() <= px(width));
                        assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(height));
                    }
                    window.click("skill-save", cx);
                    shell.update(cx, |shell, cx| {
                        shell.skill_library.confirm_save_for_test(cx);
                    });
                    window.render_frame(cx);
                    reveal_inside(
                        window,
                        "sovra-skills-view",
                        &"skill-library-notice",
                        width,
                        height,
                        cx,
                    );
                    assert!(
                        window
                            .find("skill-library-notice")
                            .label()
                            .unwrap()
                            .starts_with("Saved.")
                    );
                    for id in ["skill-create", "skill-import"] {
                        assert_eq!(window.find(id).disabled(), Some(true));
                    }
                    reveal_inside(
                        window,
                        "sovra-skills-view",
                        &"skill-editor-back",
                        width,
                        height,
                        cx,
                    );
                    window.click("skill-editor-back", cx);
                    window.render_frame(cx);
                    assert!(
                        window.try_find("skill-discard-confirm").is_none(),
                        "a confirmed unchanged save closes directly"
                    );
                    assert!(
                        window.try_find("skill-editor").is_none(),
                        "{width}x{height}@{scale}: unchanged form closed"
                    );

                    reveal_inside(
                        window,
                        "sovra-skills-view",
                        &"skill-create",
                        width,
                        height,
                        cx,
                    );
                    window.click("skill-create", cx);
                    shell.update(cx, |shell, cx| {
                        shell.skill_library.set_editor_fields_for_test(
                            "",
                            "Temporary recipe",
                            "",
                            "Draft to discard.",
                            window,
                            cx,
                        );
                    });
                    window.render_frame(cx);
                    reveal_inside(
                        window,
                        "sovra-skills-view",
                        &"skill-editor-back",
                        width,
                        height,
                        cx,
                    );
                    window.click("skill-editor-back", cx);
                    window.render_frame(cx);
                    reveal_inside(
                        window,
                        "sovra-skills-view",
                        &"skill-discard",
                        width,
                        height,
                        cx,
                    );
                    window.click("skill-discard", cx);
                    window.render_frame(cx);
                    assert!(window.try_find("skill-editor").is_none());
                    reveal_inside(
                        window,
                        "sovra-skills-view",
                        &"skill-create",
                        width,
                        height,
                        cx,
                    );
                    window.click("skill-create", cx);
                    window.render_frame(cx);
                    assert!(window.try_find("skill-editor").is_some());
                    reveal_inside(
                        window,
                        "sovra-skills-view",
                        &"skill-editor-back",
                        width,
                        height,
                        cx,
                    );
                    window.click("skill-editor-back", cx);
                    window.render_frame(cx);
                    assert!(
                        window.try_find("skill-editor").is_none(),
                        "the discarded draft does not survive in the fresh form"
                    );
                    assert!(window.try_find("skill-discard-confirm").is_none());
                })
                .unwrap();
            }
        }
    }

    #[gpui_kit::test]
    fn skills_catalogue_fits_minimum_wide_and_double_text_in_both_themes(cx: &mut TestAppContext) {
        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let (shell, window) = open(cx, size(px(width), px(height)));
            cx.update_window(window.into(), |_, window, cx| {
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                for mode in [ThemeMode::Dark, ThemeMode::Light] {
                    Theme::change(mode, Some(window), cx);
                    shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
                    window.render_frame(cx);
                    assert!(window.find("sovra-skills-view").visible());
                    assert!(window.try_find("skills-how-it-works").is_none());
                    // The card shown first on the page, whichever skill that is.
                    let first = (0..sovra_core::skills::MAX_SKILLS)
                        .filter_map(|index| {
                            window
                                .try_find(("skill-use", index))
                                .map(|found| (index, found.bounds().top()))
                        })
                        .min_by(|a, b| f32::from(a.1).total_cmp(&f32::from(b.1)))
                        .map(|(index, _)| index)
                        .expect("the catalogue lists skills");
                    let action = ("skill-use", first);
                    reveal_inside(window, "sovra-skills-view", &action, width, height, cx);
                    let bounds = window.find(action).bounds();
                    assert!(
                        bounds.left() >= px(0.) && bounds.right() <= px(width),
                        "{scale}% {mode:?} horizontal {bounds:?}"
                    );
                    assert!(
                        bounds.top() >= px(0.) && bounds.bottom() <= px(height),
                        "{scale}% {mode:?} vertical {bounds:?}"
                    );
                }
            })
            .unwrap();
        }
    }

    #[gpui_kit::test]
    fn coding_card_try_in_chat_uses_a_spoken_sentence(cx: &mut TestAppContext) {
        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 820.));
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell
                    .state
                    .set_room(sovra_core::teams::TeamRoom::all_helpers());
                shell.select_tab(NavTab::Skills, cx);
            });
            window.render_frame(cx);
            let coding = shell
                .read(cx)
                .skills
                .find("coding")
                .expect("coding skill")
                .clone();
            let copy = coding.friendly_card_copy();
            assert_eq!(coding.composer_draft(), copy.sample_draft);
            assert!(!copy.sample_draft.starts_with('/'));
            window.click("skill-filter-specialists", cx);
            window.render_frame(cx);
            let index = card_with_title(window, &copy.friendly_title, cx);
            let label = window
                .find(("skill-card-text", index))
                .label()
                .expect("card names its visible text")
                .to_owned();
            assert!(label.contains(copy.example_display.as_str()), "{label}");
            assert!(
                !label.to_ascii_lowercase().contains("/coding")
                    && !label.to_ascii_lowercase().contains("slash"),
                "{label}"
            );
            assert!(window.try_find(("skill-try-example", index)).is_none());
            click_visible(window, ("skill-use", index), cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).state.active_tab, NavTab::Chat);
            assert!(shell.read(cx).state.room.is_ordinary());
            assert_eq!(
                shell.read(cx).composer_input.read(cx).value().as_ref(),
                copy.sample_draft.as_str()
            );
        })
        .unwrap();
    }

    fn card_with_title(window: &mut Window, title: &str, cx: &mut gpui_kit::App) -> usize {
        match card_with_title_opt(window, title, cx) {
            Some(index) => index,
            None => panic!("missing card {title}"),
        }
    }

    /// Goes through the library from its top until the card is there. Only the cards near
    /// what is on screen are drawn.
    fn card_with_title_opt(
        window: &mut Window,
        title: &str,
        cx: &mut gpui_kit::App,
    ) -> Option<usize> {
        let page = "sovra-skills-view";
        let wheel = |window: &mut Window, by: gpui_kit::Pixels, cx: &mut gpui_kit::App| {
            let by = gpui_kit::point(px(0.), by);
            window.scroll(page, gpui_kit::ScrollDelta::Pixels(by), cx);
            window.render_frame(cx);
            window.find("skills-column").bounds().top()
        };
        let mut top = wheel(window, px(1_000_000.), cx);
        loop {
            let found = (0..sovra_core::skills::MAX_SKILLS).find(|&index| {
                window
                    .try_find(("skill-card-text", index))
                    .is_some_and(|card| card.label().is_some_and(|label| label.contains(title)))
            });
            if found.is_some() {
                return found;
            }
            let step = window.find(page).bounds().size.height;
            let next = wheel(window, -step, cx);
            if next == top {
                return None;
            }
            top = next;
        }
    }

    /// Wheel toward a control until its bounds sit in the window. A negative
    /// delta brings a control up from below the fold, matching the Knowledge tests.
    fn reveal_inside(
        window: &mut Window,
        scroller: &'static str,
        id: &(impl Into<gpui_kit::ElementId> + Clone),
        width: f32,
        height: f32,
        cx: &mut gpui_kit::App,
    ) {
        // The full library is many screens tall and grows with every skill; 400
        // steps of 80px cover 32,000px.
        for _ in 0..400 {
            let bounds = window.find(id.clone()).bounds();
            let pane = window.find(scroller).bounds();
            let top = pane.top().max(px(0.));
            let bottom = pane.bottom().min(px(height));
            let vertically_inside = bounds.top() >= top && bounds.bottom() <= bottom;
            let horizontally_inside = bounds.left() >= px(0.) && bounds.right() <= px(width);
            if vertically_inside && horizontally_inside {
                return;
            }
            if vertically_inside {
                return;
            }
            let delta = if bounds.bottom() > bottom { -80. } else { 80. };
            window.scroll(
                scroller,
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(delta))),
                cx,
            );
        }
    }

    fn click_visible(
        window: &mut Window,
        id: impl Into<gpui_kit::ElementId> + Clone,
        cx: &mut gpui_kit::App,
    ) {
        reveal_inside(window, "sovra-skills-view", &id, 1280., 820., cx);
        window.click(id, cx);
    }

    fn personal_skill() -> Skill {
        Skill {
            name: "sunday-soup".into(),
            title: "Sunday soup".into(),
            description: "Plan a simple pot of soup.".into(),
            category: "Your skills".into(),
            aliases: Vec::new(),
            kind: SkillKind::Procedure,
            instructions: "Ask what is already in the kitchen.".into(),
            tools: Vec::new(),
            argument_hint: String::new(),
            requires_input: false,
            enabled: true,
            auto_apply: true,
            builtin: false,
            license: None,
            compatibility: None,
            metadata: std::collections::BTreeMap::new(),
        }
    }
}
