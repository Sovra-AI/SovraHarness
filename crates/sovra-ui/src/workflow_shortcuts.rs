//! Workflows as skills: their group on Skills, their lines in the menu under `/`, and
//! what `/<name>` does when a person sends it, here or from their paired phone.
//!
//! All of it opens the workflow and presses the same **Run** as its button does. A name
//! that was sent opens it beside the chat it was sent in, and a card on Skills in the
//! workflow's own chat. For a name that was sent, what came of it is also said in that
//! chat: one line, drawn by [`line_about_a_run`], that `sovra_core` writes and keeps true
//! (`workspace/workflow_lines.rs`).

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Selectable as _, Sizable as _, button::ButtonVariants as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
};
use sovra_core::skills::{Offered, Standing, WorkflowSkill};
use sovra_core::workflow_chat::{RunByName, workflow_chat_id};
use sovra_core::workflows::{DefinitionHash, WorkflowId, in_quotes};
use sovra_core::{ChatMessage, Speaker, WorkspaceState};

use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::shell::Shell;
use crate::skill_library::tile;
use crate::workflow_panel::words::visible;
use crate::workflow_panel::{look, person_at};

/// The word that says what it is, wherever a workflow stands among skills. Its title is
/// somebody's own, and could be that of a skill of Sovra's.
const MARK: &str = "Workflow";

/// Said when a workflow's name is sent while the press before it is still on its way.
const STILL_STARTING: &str = "Nothing new was started, because Sovra is still starting this workflow from the time before. Look at it first, and send its name again only if it is still needed.";

impl Shell {
    /// Takes a message that starts with a workflow's name, or that stands on a workflow in
    /// the menu under `/`. Says whether it did.
    pub(crate) fn submit_workflow(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // The menu is what the person sees: Enter takes the line it stands on.
        match self.chosen_under_slash(cx) {
            Some(Offered::Skill(_)) => return false,
            Some(Offered::Workflow(workflow)) => {
                let name = workflow.name.clone();
                if !is_shortcut(text, &name) {
                    self.stage_workflow_shortcut(&name, window, cx);
                    return true;
                }
            }
            None => {}
        }
        let files = self
            .state
            .file_drafts
            .get(&self.state.session_id)
            .is_some_and(|draft| !draft.files.is_empty());
        let runs = match self.skills.workflow_call(text) {
            None => return false,
            Some(Err(refused)) => Err(refused.reason),
            Some(Ok(workflow)) if files => Err(format!(
                "Nothing was started. The workflow {} takes no files. Remove them to run it.",
                in_quotes(&workflow.title)
            )),
            Some(Ok(workflow)) => Ok(Runs::of(workflow)),
        };
        match runs {
            Ok(runs) => {
                // A line about the run is kept in this chat. A project's chat belongs to
                // it before anything is written there.
                if !self.link_project_draft(cx) {
                    return true;
                }
                // It runs and talks here, with its picture beside this chat.
                let chat = self.state.session_id.clone();
                self.clear_composer(window, cx);
                if let Some(press) = self.run_workflow(&runs, cx) {
                    self.state
                        .workflow_named_in(&chat, press, runs.id, runs.title);
                } else {
                    self.skill_menu.notice = Some(STILL_STARTING.to_owned());
                }
            }
            Err(reason) => {
                self.skill_menu.notice = Some(reason);
                cx.notify();
            }
        }
        true
    }

    /// `/help <name>` and `/<skill>` say what something is before it does anything. For a
    /// workflow that is its own page, and nothing is started.
    pub(crate) fn show_named_workflow(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut words = text.split_whitespace();
        let (Some(help), Some(name), None) = (words.next(), words.next(), words.next()) else {
            return false;
        };
        if !help.eq_ignore_ascii_case("/help") {
            return false;
        }
        let name = name.trim_start_matches('/');
        let Some(workflow) = self
            .skills
            .find_workflow(name)
            .filter(|workflow| workflow.standing != Standing::Deleted)
        else {
            return false;
        };
        let id = workflow.id.clone();
        self.clear_composer(window, cx);
        self.open_workflow(id, cx);
        true
    }

    /// Puts a workflow's shortcut in the place of what was typed to find it. It runs when
    /// it is sent. Words that stand after it stay, and sending them says that it takes none.
    pub(crate) fn stage_workflow_shortcut(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = self.composer_input.read(cx);
        let text = input.value();
        let after = text.get(input.cursor()..).unwrap_or_default();
        self.rewrite_words(&format!("/{name}{after}"), window, cx);
        self.return_to_message_box(window, cx);
    }

    /// Opens the workflow beside the chat its name was sent in and presses **Run** there,
    /// for the person whose press this is. It runs as it is now, on or off, and asks what
    /// **Run** asks: that is said in the chat too, in the line about this press. Gives back
    /// the name of the press, when there was one.
    fn run_workflow(&mut self, runs: &Runs, cx: &mut Context<Self>) -> Option<String> {
        let by = person_at(&self.state, cx);
        self.open_workflow_here(runs.id.clone(), cx);
        let chat = self.saved_chat_on_screen(cx);
        let named = Some(runs.title.clone());
        self.workflow_pane
            .update(cx, |pane, cx| pane.run(runs.version, (by, chat), named, cx))
    }

    /// Opens a workflow in its own chat and runs it as if **Run** was pressed there.
    pub(crate) fn start_workflow(
        &mut self,
        id: &WorkflowId,
        version: DefinitionHash,
        cx: &mut Context<Self>,
    ) {
        let by = person_at(&self.state, cx);
        self.open_workflow(id.clone(), cx);
        let chat = self.saved_chat_on_screen(cx);
        self.workflow_pane
            .update(cx, |pane, cx| pane.run(version, (by, chat), None, cx));
    }

    /// The workflows that fit what is searched for on Skills.
    pub(crate) fn workflows_on_skills(&self, query: &str) -> Vec<&WorkflowSkill> {
        self.skills.search_workflows(query)
    }
}

/// What a press of **Run** here starts.
struct Runs {
    id: WorkflowId,
    title: String,
    version: DefinitionHash,
}

impl Runs {
    fn of(workflow: &WorkflowSkill) -> Self {
        Self {
            id: workflow.id.clone(),
            title: workflow.title.clone(),
            version: workflow.version,
        }
    }
}

/// Whether `text` is this shortcut and nothing else.
fn is_shortcut(text: &str, name: &str) -> bool {
    text.trim()
        .strip_prefix('/')
        .is_some_and(|typed| typed.eq_ignore_ascii_case(name))
}

/// A small label that says that this is a workflow.
fn mark(cx: &gpui_kit::App) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    div()
        .flex_shrink_0()
        .px(t.space.small)
        .rounded(t.radius.pill)
        .bg(t.tiles.neutral.background)
        .sovra_text(TextRole::Caption, cx)
        .text_color(t.tiles.neutral.foreground)
        .child(MARK)
}

/// A workflow's line in the menu under `/`.
pub(crate) fn menu_line(
    workflow: &WorkflowSkill,
    index: usize,
    selected: bool,
    cx: &Context<Shell>,
) -> AnyElement {
    let name = workflow.name.clone();
    let title = in_quotes(&workflow.title);
    let label = format!("/{name}. {MARK} {title}. Runs when you send it");
    let t = design::tokens(cx);
    design::button(("skill-command", index), "", cx)
        .ghost()
        .selected(selected)
        .w_full()
        .justify_start()
        .icon(IconName::Workflow)
        // The title tells two workflows apart, so it has the room first. What stands after
        // it goes below it where both do not fit.
        .h_auto()
        .py(t.space.hair)
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .flex_wrap()
                .gap_x(t.space.small)
                .child(
                    div()
                        .id(("skill-command-title", index))
                        .test_support()
                        .min_w_0()
                        .max_w_full()
                        .whitespace_normal()
                        .line_clamp(3)
                        .child(title),
                )
                .child(
                    h_flex()
                        .min_w_0()
                        .max_w_full()
                        .gap(t.space.small)
                        .child(mark(cx))
                        .child(
                            div()
                                .id(("skill-command-name", index))
                                .test_support()
                                .min_w_0()
                                .truncate()
                                .child(format!("/{name}")),
                        ),
                ),
        )
        .accessibility_label(label.clone())
        .tooltip(label)
        .on_click(cx.listener(move |shell, _, window, cx| {
            shell.stage_workflow_shortcut(&name, window, cx);
        }))
        .into_any_element()
}

/// What the workflow is called whose line `speaker` wrote. The line itself does not say:
/// its workflow can have another name by now.
pub(crate) fn called(state: &WorkspaceState, speaker: &Speaker) -> String {
    state
        .workflow_desk
        .workflows
        .iter()
        .find(|row| speaker.member_id.ends_with(&workflow_chat_id(&row.id)))
        .map_or_else(
            || MARK.to_owned(),
            |row| visible(&row.shown_as).into_owned(),
        )
}

/// The line in a chat about a workflow whose name was sent there, with the way to its run.
///
/// It is drawn as plain text: the workflow's title is in it, and no title makes a link.
pub(crate) fn line_about_a_run(
    message: &ChatMessage,
    about: &RunByName,
    index: usize,
    cx: &Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let words = visible(&message.text).into_owned();
    let to_open = about.run.clone().map(|run| (about.workflow.clone(), run));
    h_flex()
        .w_full()
        .items_start()
        .gap(t.chat.row_gap)
        .child(look::speaker(cx).mt(t.space.compact))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .items_start()
                .gap(t.space.small)
                .child(
                    v_flex()
                        .id(("workflow-line", index))
                        .test_support()
                        .role(gpui_kit::Role::Article)
                        .aria_label(format!("{MARK}: {words}"))
                        .w_full()
                        .min_w_0()
                        .gap(t.space.compact)
                        .child(
                            div()
                                .mt(t.space.compact)
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(t.text_secondary)
                                .child(MARK),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .sovra_text(TextRole::Reading, cx)
                                .child(words),
                        ),
                )
                .children(to_open.map(|(workflow, run)| {
                    design::text_button(("workflow-line-open", index), "Show the run", cx)
                        .mx_0()
                        .accessibility_label(format!("Show the run of {}", in_quotes(&about.title)))
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.open_run(workflow.clone(), run.clone(), false, cx);
                        }))
                        .map(design::in_sight)
                })),
        )
        .into_any_element()
}

/// A workflow on Skills: what it does in the words of its own page, and **Run**.
pub(crate) fn card(
    workflow: &WorkflowSkill,
    index: usize,
    tone: design::TileTone,
    cx: &Context<Shell>,
) -> AnyElement {
    let t = design::tokens(cx);
    let title = in_quotes(&workflow.title);
    let cannot = if let Standing::CannotRun(why) = &workflow.standing {
        Some(why.clone())
    } else {
        None
    };
    let more = match workflow.more {
        0 => None,
        1 => Some("And 1 more line. Open it to see everything.".to_owned()),
        more => Some(format!("And {more} more lines. Open it to see everything.")),
    };
    let mut lines: Vec<String> = workflow
        .does
        .iter()
        .map(|line| visible(line).into_owned())
        .collect();
    lines.extend(more);
    let shortcut = format!("In chat, send /{}", workflow.name);
    let read = format!("{MARK} {title}\n{}\n{shortcut}", lines.join("\n"));
    // The same word as on the workflow's own page.
    let run = if workflow.by_itself { "Run now" } else { "Run" };
    let (to_run, to_open) = (Runs::of(workflow), workflow.id.clone());
    v_flex()
        .id(("workflow-card", index))
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .p(t.space.medium)
        .sovra_surface(Surface::Matte, cx)
        .child(
            h_flex()
                .id(("workflow-card-text", index))
                .test_support()
                .role(gpui_kit::Role::Note)
                .aria_label(read)
                .w_full()
                .min_w_0()
                .items_center()
                .gap(t.space.small)
                .child(tile(IconName::Workflow, tone, cx))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child(title.clone()),
                )
                .child(mark(cx)),
        )
        .children(lines.into_iter().map(|line| {
            div()
                .w_full()
                .min_w_0()
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child(line)
        }))
        .children(cannot.clone().map(|why| {
            div()
                .id(("workflow-card-problem", index))
                .test_support()
                .aria_label(why.clone())
                .w_full()
                .min_w_0()
                .sovra_text(TextRole::Body, cx)
                .child(why)
        }))
        .child(
            div()
                .w_full()
                .min_w_0()
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(shortcut),
        )
        // Pushes the buttons to the bottom so cards in a row line up.
        .child(div().flex_1())
        // The list of cards learns from this which one the keyboard is at.
        .child(design::group_in_sight(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .pt(t.space.compact)
                .child(
                    design::primary_button(("workflow-card-run", index), run, cx)
                        .small()
                        .icon(IconName::Play)
                        .map(|button| design::resting(button, cannot.is_some(), cx))
                        .accessibility_label(format!("{run}: {title}"))
                        .on_click(cx.listener(move |shell, event: &ClickEvent, _, cx| {
                            // A double click is one press.
                            if event.click_count() == 1 {
                                shell.start_workflow(&to_run.id, to_run.version, cx);
                            }
                        })),
                )
                .child(
                    design::button(("workflow-card-open", index), "Open", cx)
                        .small()
                        .accessibility_label(format!("Open: {title}"))
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.open_workflow(to_open.clone(), cx);
                        })),
                ),
        ))
        .into_any_element()
}
