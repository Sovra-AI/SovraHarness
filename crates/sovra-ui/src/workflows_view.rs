//! The Workflows page: where a person's workflows live.
//!
//! The page says what a workflow is, lists the person's workflows, starts an
//! empty one, and opens the chat to describe a task. The list is read from
//! [`sovra_core::workflow_desk::DeskState`], which the shell folds from
//! events; the page keeps only what a person is in the middle of here: a name
//! being typed, and which request it is waiting on.
//!
//! Describing a task is a message to Sovra's helper, wherever it starts
//! ([`Shell::describe_workflow`]). The helper answers with a plan on a card
//! (`workflow_plan_card.rs`), and the draft it makes once the person presses
//! **Build it** is shown beside that chat as it fills in.
//!
//! Opening a workflow is the pane beside the chat (`workflow_panel/pane.rs`).

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};
use gpui_kit::component::{Disableable as _, button::ButtonVariants as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window, div,
};
use sovra_core::models::SetupStage;
use sovra_core::skills::{SkillAction, SkillKind, WORKFLOW_EXAMPLE};
use sovra_core::workflow_builder::{BuildReply, PlanEvent, PlanStanding};
use sovra_core::workflow_chat::is_workflow_chat;
use sovra_core::workflow_desk::{DeskCommand, DeskEvent, Proposer, UNTITLED, WorkflowRow};
use sovra_core::workflow_runs::{RunAsked, StopWhat, WorkflowCommand, WorkflowEvent};
use sovra_core::workflows::{Definition, Edit, RunId};
use sovra_core::{AgUiWidget, Command, NavTab, WorkspaceState};

use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::shell::{PendingDelete, Shell};
use crate::side_pane::SidePane;
use crate::workflow_panel::builds::Builds;
use crate::workflow_panel::pane::Seen;
use crate::workflow_panel::pane::running::RESUMED;
use crate::workflow_panel::parts::{self, Tone};
use crate::workflow_panel::what_makes;
use crate::workflow_panel::words;

/// The built-in skill behind this page. Its shortcut is what the page's buttons
/// start in chat, so the page and `/workflows` go through the same checks.
const SKILL: &str = "workflows";

const WHAT: &str = "A workflow is a task Sovra does the same way every time. You describe it in your own words, the way you would tell a person.";
const HOW: &str = "Describe a task and Sovra's helper shows you a short plan. Press Build it on the plan and it makes a draft for you, or build one here by hand: its steps, what each one says and when it starts. Open one to try it, turn it on and run it. One with a set time starts by itself once it is on.";
const SKILL_OFF: &str = "The “Automate a task” skill is switched off, so there is nothing to start here. Turn it on in Skills to describe a task.";
const NOT_READY: &str = "Sovra is not ready yet. Try again shortly.";
const LOADING: &str = "Looking for your workflows…";
const EMPTY: &str = "You have no workflows yet. Describe a task in chat, or press Start an empty workflow to build one step by step.";
/// Said when a chat with files could not be used.
const NEW_CHAT: &str =
    "Started a new chat for this, because a workflow is planned in a chat without files.";

/// Whether the list was asked for, for what a plan's card in a chat says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ListForCards {
    NotAsked,
    Asked,
}

/// What the Workflows page keeps between frames.
pub(crate) struct WorkflowsPage {
    /// The box for a new workflow's name, shown in place when it is asked for.
    name_input: Entity<InputState>,
    naming: bool,
    /// The request a new workflow was asked for with, until it is answered.
    creating: Option<u64>,
    /// What goes into the new workflow, when it is a copy of another one.
    copying: Option<Vec<Edit>>,
    next_request: u64,
    /// Why the last new workflow was not made, beside the name that was typed.
    create_problem: Option<String>,
    /// Why the list could not be read.
    list_problem: Option<String>,
    for_cards: ListForCards,
    /// What Sovra's helper builds, and in which chats the pane shows it.
    pub(crate) builds: Builds,
    /// Something that happened to a workflow, said once at the top of the list.
    notice: Option<String>,
    /// **Stop everything** or **Let workflows run again** was pressed here
    /// and has no answer yet.
    asked_of_all: bool,
    /// Workflows were let run again here, and nothing was done since.
    resumed: bool,
    /// What could not be stopped, or why nothing was.
    stop_problem: Option<String>,
    /// The stop of everything that was to be lifted by the last press.
    lifting: Option<RunId>,
    /// The same, once Sovra said that it cannot read that stop any more. A
    /// second press lifts it all the same.
    unreadable: Option<RunId>,
    scroll: ScrollHandle,
    _events: Subscription,
}

impl WorkflowsPage {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder(UNTITLED));
        let events = cx.subscribe(&name_input, |shell, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                shell.create_workflow(cx);
            }
        });
        Self {
            name_input,
            naming: false,
            creating: None,
            copying: None,
            next_request: 0,
            create_problem: None,
            list_problem: None,
            for_cards: ListForCards::NotAsked,
            builds: Builds::default(),
            notice: None,
            asked_of_all: false,
            resumed: false,
            stop_problem: None,
            lifting: None,
            unreadable: None,
            scroll: ScrollHandle::new(),
            _events: events,
        }
    }

    /// Signing out: what one person asked for is not shown to the next.
    pub(crate) fn forget(&mut self) {
        self.naming = false;
        self.creating = None;
        self.create_problem = None;
        self.list_problem = None;
        self.for_cards = ListForCards::NotAsked;
        self.builds.clear();
        self.notice = None;
        self.asked_of_all = false;
        self.resumed = false;
        self.stop_problem = None;
        self.lifting = None;
        self.unreadable = None;
    }

    /// Takes in what came of stopping everything, or of letting workflows
    /// run again.
    pub(crate) fn run_event(&mut self, event: &WorkflowEvent) {
        match event {
            WorkflowEvent::Stopped {
                what: StopWhat::Everything,
                stopped,
                not_stopped,
                not_remembered,
            } => {
                self.asked_of_all = false;
                self.notice = Some(match stopped.len() {
                    0 => "Nothing was running.".to_owned(),
                    1 => "1 run was stopped.".to_owned(),
                    many => format!("{many} runs were stopped."),
                });
                let mut wrong: Vec<String> = Vec::new();
                if let Some((_, why)) = not_stopped.first() {
                    let runs = match not_stopped.len() {
                        1 => "1 run".to_owned(),
                        many => format!("{many} runs"),
                    };
                    wrong.push(format!("{runs} could not be stopped. {why}"));
                }
                wrong.extend(not_remembered.clone());
                self.stop_problem = (!wrong.is_empty()).then(|| wrong.join(" "));
            }
            WorkflowEvent::Resumed => {
                self.resumed = std::mem::take(&mut self.asked_of_all);
                self.stop_problem = None;
                self.notice = None;
            }
            WorkflowEvent::Refused(refusal)
                if self.asked_of_all
                    && matches!(
                        refusal.asked,
                        RunAsked::StopEverything | RunAsked::ResumeEverything
                    ) =>
            {
                self.asked_of_all = false;
                self.stop_problem = Some(refusal.reason.clone());
                self.unreadable = self
                    .lifting
                    .take()
                    .filter(|_| parts::cannot_read_the_stop(refusal));
            }
            WorkflowEvent::Failed { message } if self.asked_of_all => {
                self.asked_of_all = false;
                self.stop_problem = Some(message.clone());
            }
            WorkflowEvent::StartAnswered { .. }
            | WorkflowEvent::TryAnswered { .. }
            | WorkflowEvent::Run { .. }
            | WorkflowEvent::Latest { .. }
            | WorkflowEvent::SetTimes { .. }
            | WorkflowEvent::Runs { .. }
            | WorkflowEvent::MoreRuns { .. }
            | WorkflowEvent::Followed { .. }
            | WorkflowEvent::Questions { .. }
            | WorkflowEvent::Standing(_)
            | WorkflowEvent::Stopped { .. }
            | WorkflowEvent::Answered { .. }
            | WorkflowEvent::FinishedNow { .. }
            | WorkflowEvent::Refused(_)
            | WorkflowEvent::Failed { .. } => {}
        }
    }
}

fn send(command: DeskCommand, cx: &App) -> bool {
    cx.global::<RuntimeClient>()
        .0
        .send(Command::WorkflowDesk(command))
        .is_ok()
}

impl Shell {
    /// The chat of the person's own that was open last, for a new workflow. A project's
    /// chat is no place to begin one from another page: the project would have it, and
    /// nobody asked for that. Nor is another workflow's own chat. What was typed in
    /// either stays there.
    fn open_a_chat_to_plan_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_regular_chat(window, cx);
        if is_workflow_chat(&self.state.session_id) {
            self.open_empty_chat(window, cx);
        }
    }

    /// The one way a described task reaches Sovra's helper: `/workflows` and
    /// its other names with words after them, the example on Skills, and
    /// **Describe a task in chat** all end here. The words go to chat as the
    /// person's own message, and the helper answers with a plan on a card.
    ///
    /// With no AI ready the task waits like any other message: it stands in the
    /// chat, over the way to choose one, and is sent by itself after that.
    pub(crate) fn describe_workflow(
        &mut self,
        words: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let message = format!("/{SKILL} {}", words.trim());
        // From another page it goes to an ordinary chat, as every skill does. In a
        // project's chat it stays there.
        if !self.state.showing_chat() {
            self.open_a_chat_to_plan_in(window, cx);
        }
        // From chat the box holds the words, as they were typed.
        let typed = self.draft_in_the_box(cx);
        let holds_them = self.skills.resolve(&typed).is_ok_and(|found| {
            found.is_some_and(|found| {
                found.skill.kind == SkillKind::Action(SkillAction::Workflows)
                    && found.arguments == words.trim()
            })
        });
        // The AI is chosen and only its key is missing. As for any other
        // message, the page where the key goes opens and the words stay in the
        // message box.
        if crate::chat_view::needs_setup(&self.state)
            && matches!(self.state.setup_stage, SetupStage::NeedsModelKey { .. })
        {
            // From another page they go in, in front of what was being written.
            if !holds_them {
                let draft = if typed.trim().is_empty() {
                    message
                } else {
                    format!("{message}\n{typed}")
                };
                self.offer_words(&draft, window, cx);
            }
            self.handle_llm_setup_action("selected-key", window, cx);
            return;
        }
        // A project's chat belongs to it before anything is written there. Where that
        // cannot be, the words stay in the message box.
        if !self.link_project_draft(cx) {
            return;
        }
        // Questions about a chat's files are answered from the files, by an
        // answer that has no workflow tools, so the plan gets a chat of its own.
        let session = &self.state.session_id;
        let with_files = self
            .state
            .messages
            .iter()
            .any(|message| !message.attachments.is_empty())
            || self
                .state
                .file_drafts
                .get(session)
                .is_some_and(|draft| !draft.files.is_empty());
        let left = self.state.session_id.clone();
        if with_files && !self.start_chat_here(window, cx) {
            // It said why, and the words are still in the message box.
            return;
        }
        if self.state.session_id == left {
            self.clear_composer(window, cx);
        } else if holds_them {
            // The words go to the new chat, so the one that was left does not keep them.
            self.forget_draft_of(&left);
        }
        // Sovra's own helper plans it, also in a chat with other helpers.
        self.state.set_room(sovra_core::teams::TeamRoom::ordinary());
        self.send_prompt_text(&message, window, cx);
        if with_files {
            self.say_taken(NEW_CHAT, cx);
        }
    }

    /// Takes in where a plan stands, after the state has folded it into the
    /// plan's card. From **Build it** on the pane shows how it is built, in the
    /// chat it was asked for in and in no other.
    pub(crate) fn workflow_plan_event(&mut self, event: &PlanEvent, cx: &mut Context<Self>) {
        self.plan_heard(&event.plan, &event.standing);
        let session = &event.session_id;
        match &event.standing {
            PlanStanding::Approved => {
                self.workflows.builds.begin(session, &event.plan);
                if self.state.session_id == *session {
                    // The person has just asked for it, so it comes in front of
                    // another pane. Beside the chat the keyboard stays there.
                    self.side.bring(SidePane::Workflow);
                }
            }
            PlanStanding::Built { workflow, reply } => {
                let going = *reply == BuildReply::Going;
                self.workflows
                    .builds
                    .made(session, &event.plan, workflow, going);
                let desk = &self.state.workflow_desk;
                self.workflow_pane.update(cx, |pane, cx| {
                    pane.building_heard(workflow, going, desk, cx);
                });
            }
            PlanStanding::Waiting => {}
            PlanStanding::Declined | PlanStanding::Replaced | PlanStanding::Forgotten => {
                self.workflows.builds.dropped(&event.plan);
            }
        }
        self.follow_builds(cx);
        cx.notify();
    }

    /// A plan's card says how many steps the workflow made from it has, and
    /// whether it is on. After Sovra was closed only the list knows that, so
    /// the list is asked for once when a chat with such a card is open. Looked
    /// at on each render, so that no way of opening a chat can forget it.
    pub(crate) fn list_for_plan_cards(&mut self, cx: &mut Context<Self>) {
        let started = !self.state.updates.current.is_empty();
        if self.state.workflow_desk.loaded
            || self.workflows.for_cards == ListForCards::Asked
            || !started
        {
            return;
        }
        let made = |widget: &AgUiWidget| {
            matches!(widget, AgUiWidget::WorkflowPlan(card)
                if matches!(card.standing, PlanStanding::Built { .. }))
        };
        if self
            .state
            .messages
            .iter()
            .any(|message| message.widgets.iter().any(made))
            && send(DeskCommand::List, cx)
        {
            self.workflows.for_cards = ListForCards::Asked;
        }
    }

    /// Asks for the list of workflows. The page shows what it has meanwhile.
    pub(crate) fn list_workflows(&mut self, cx: &mut Context<Self>) {
        self.workflows.resumed = false;
        self.workflows.list_problem = (!send(DeskCommand::List, cx)).then(|| NOT_READY.to_owned());
        cx.notify();
    }

    /// Shows the box for a new workflow's name, in place, with the keyboard in it.
    fn name_workflow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workflows
            .name_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.workflows.naming = true;
        self.workflows.create_problem = None;
        self.workflows.notice = None;
        self.workflows
            .name_input
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
        cx.notify();
    }

    /// Makes the empty workflow the person named. It opens when the desk says
    /// it is saved.
    fn create_workflow(&mut self, cx: &mut Context<Self>) {
        if !self.workflows.naming || self.workflows.creating.is_some() {
            return;
        }
        let title = self.workflows.name_input.read(cx).value().trim().to_owned();
        self.workflows.next_request += 1;
        let request_id = self.workflows.next_request;
        let sent = send(
            DeskCommand::CreateDraft {
                request_id,
                title,
                description: String::new(),
                by: Proposer::Person,
                chat: None,
            },
            cx,
        );
        if sent {
            self.workflows.creating = Some(request_id);
            self.workflows.create_problem = None;
        } else {
            self.workflows.create_problem = Some(NOT_READY.to_owned());
        }
        cx.notify();
    }

    /// **Make a copy**: a new workflow with the same steps. It opens when the
    /// desk says it is saved. It has not run, and nobody has agreed to it.
    pub(crate) fn copy_workflow(&mut self, of: &Definition, cx: &mut Context<Self>) {
        if self.workflows.creating.is_some() {
            return;
        }
        self.workflows.next_request += 1;
        let request_id = self.workflows.next_request;
        let sent = send(
            DeskCommand::CreateDraft {
                request_id,
                title: format!("Copy of {}", of.title),
                description: of.description.clone(),
                by: Proposer::Person,
                chat: None,
            },
            cx,
        );
        if sent {
            self.workflows.creating = Some(request_id);
            self.workflows.copying = Some(what_makes(of));
        }
        cx.notify();
    }

    /// **Stop everything** and **Let workflows run again**.
    fn ask_of_all_workflows(&mut self, command: WorkflowCommand, cx: &mut Context<Self>) {
        self.workflows.notice = None;
        self.workflows.stop_problem = None;
        self.workflows.resumed = false;
        self.workflows.lifting = None;
        self.workflows.unreadable = None;
        self.workflows.asked_of_all = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Workflow(command))
            .is_ok();
        if !self.workflows.asked_of_all {
            self.workflows.stop_problem = Some(NOT_READY.to_owned());
        }
        cx.notify();
    }

    /// **Let workflows run again**. `unreadable_too` is the press after Sovra
    /// said that it cannot read that stop any more.
    fn let_workflows_run_again(
        &mut self,
        stop: RunId,
        unreadable_too: bool,
        cx: &mut Context<Self>,
    ) {
        let by = crate::workflow_panel::person_at(self.workspace(), cx);
        self.ask_of_all_workflows(
            WorkflowCommand::ResumeEverything {
                stop: stop.clone(),
                by,
                unreadable_too,
            },
            cx,
        );
        self.workflows.lifting = Some(stop);
    }

    /// **Delete** on a row whose workflow cannot be opened, and the yes after
    /// it. It asks twice, like every delete.
    fn delete_unreadable_workflow(&mut self, row: &WorkflowRow, cx: &mut Context<Self>) {
        if self.confirm_delete(format!("workflow:{}", row.id), cx) {
            let by = crate::workflow_panel::person_at(self.workspace(), cx);
            let id = row.id.clone();
            send(DeskCommand::Delete { id, by }, cx);
        }
    }

    /// Takes in one thing that happened at the workflow desk, after the state
    /// has folded it: the page's own requests are answered here, and the pane
    /// beside the chat follows its workflow.
    pub(crate) fn workflow_desk_event(&mut self, event: &DeskEvent, cx: &mut Context<Self>) {
        let page = &mut self.workflows;
        let mut open = None;
        let mut filled = None;
        let mut not_copied = None;
        match event {
            DeskEvent::Listed { .. } => page.list_problem = None,
            DeskEvent::Created {
                request_id, view, ..
            } if page.creating == Some(*request_id) => {
                page.creating = None;
                page.naming = false;
                page.create_problem = None;
                filled = page
                    .copying
                    .take()
                    .filter(|edits| !edits.is_empty())
                    .map(|edits| (view.id.clone(), edits));
                open = Some(view.id.clone());
            }
            DeskEvent::Refused {
                request_id: Some(request_id),
                refusal,
                ..
            } if page.creating == Some(*request_id) => {
                page.creating = None;
                not_copied = page.copying.take().map(|_| refusal.words());
                page.create_problem = not_copied.is_none().then(|| refusal.words());
            }
            DeskEvent::Failed {
                request_id: Some(request_id),
                message,
                ..
            } if page.creating == Some(*request_id) => {
                page.creating = None;
                not_copied = page.copying.take().map(|_| message.clone());
                page.create_problem = not_copied.is_none().then(|| message.clone());
            }
            // Nothing was named: it was the list that could not be read.
            DeskEvent::Failed {
                id: None,
                request_id: None,
                message,
                ..
            } => page.list_problem = Some(message.clone()),
            // A row's own Turn off or Delete was refused, or failed. What
            // Sovra's helper was refused is the helper's to read, not the page's.
            DeskEvent::Refused {
                id: Some(id),
                refusal,
                ..
            } if refusal.by == Proposer::Person
                && self.workflow_pane.read(cx).wanted() != Some(id) =>
            {
                page.notice = Some(refusal.words());
            }
            DeskEvent::Failed {
                id: Some(id),
                message,
                ..
            } if self.workflow_pane.read(cx).wanted() != Some(id) => {
                page.notice = Some(message.clone());
            }
            DeskEvent::Deleted { id } if self.workflow_pane.read(cx).wanted() != Some(id) => {
                page.notice = Some("Deleted.".to_owned());
            }
            DeskEvent::Opened { .. }
            | DeskEvent::Created { .. }
            | DeskEvent::Changed { .. }
            | DeskEvent::Refused { .. }
            | DeskEvent::ProposalWaiting { .. }
            | DeskEvent::ProposalSettled { .. }
            | DeskEvent::TurnedOn { .. }
            | DeskEvent::TurnedOff { .. }
            | DeskEvent::PutToUse { .. }
            | DeskEvent::Tried { .. }
            | DeskEvent::CheckedAgain { .. }
            | DeskEvent::TryAllowed { .. }
            | DeskEvent::Deleted { .. }
            | DeskEvent::FolderResolved { .. }
            | DeskEvent::Failed { .. } => {}
        }
        if let Some((id, edits)) = filled {
            let from = crate::workflow_panel::person_at(&self.state, cx);
            send(
                DeskCommand::ApplyEdits {
                    id,
                    edits,
                    by: Proposer::Person,
                    from,
                },
                cx,
            );
        }
        if let Some(why) = not_copied {
            self.workflow_pane
                .update(cx, |pane, cx| pane.could_not(why, cx));
        }
        let zone = self.state.local_zone_or_utc();
        let desk = &self.state.workflow_desk;
        // Read before the pane takes the event in: a pane that is gone no
        // longer says where it was.
        let beside = self.workflow_pane.read(cx).beside().to_owned();
        let showing = self.state.showing_chat() && beside == self.state.session_id;
        if let DeskEvent::Deleted { id } = event {
            self.workflows.builds.gone(id);
        }
        let seen = self
            .workflow_pane
            .update(cx, |pane, cx| pane.desk_event(event, desk, &zone, cx));
        if let Seen::Gone(title) = seen {
            // The pane has nothing left to show. Where it was on screen the
            // person is taken to the list, which says what happened.
            self.state.workflow_desk.close();
            self.side.close(SidePane::Workflow);
            self.workflows.builds.forget(&beside);
            self.workflows.notice = Some(if title.is_empty() {
                "That workflow was deleted.".to_owned()
            } else {
                format!("“{title}” was deleted.")
            });
            if showing {
                self.select_tab(NavTab::Workflows, cx);
            }
        }
        if let Some(id) = open {
            self.open_workflow(id, cx);
        } else if let Some(wanted) = self.workflow_pane.read(cx).wanted().cloned()
            && matches!(event, DeskEvent::Opened { .. } | DeskEvent::Created { .. })
            && self
                .state
                .workflow_desk
                .open
                .as_ref()
                .is_some_and(|open| open.id != wanted)
        {
            // The desk's state holds one open workflow, and something else
            // just took that place. The pane asks for its own again.
            send(DeskCommand::Open { id: wanted }, cx);
        }
        cx.notify();
    }
}

pub(crate) fn render(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    // A skill switched off on the Skills page cannot be started from here either.
    let skill_on = shell.skills.find(SKILL).is_some_and(|skill| skill.enabled);
    let example = format!("For example: “{WORKFLOW_EXAMPLE}”");
    let column = v_flex()
        .id("workflows-column")
        .test_support()
        .w_full()
        .min_w_0()
        .max_w(t.layout.reading_width)
        .mx_auto()
        .gap(t.space.large)
        .child(intro(cx))
        .child(note("workflows-example", example, Surface::Subtle, cx))
        .child(start(shell, skill_on, cx))
        .child(list(shell, cx));
    v_flex()
        .id("sovra-workflows-view")
        // A phone reaches what is below the window's edge by scrolling this.
        .role(Role::ScrollView)
        .aria_label("Workflows")
        .test_support()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scroll()
        .p(t.space.large)
        .child(column)
        .map(|page| design::follows_keyboard(&shell.workflows.scroll, page))
}

/// The page's title and what a workflow is. It has the look of
/// `design::page_header`, with each part named so a paired phone and a test can
/// read it, which the shared header's parts are not.
fn intro(cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let mut intro = v_flex()
        .id("workflows-intro")
        .test_support()
        .w_full()
        .min_w_0()
        .max_w_full()
        .gap(t.space.small);
    if design::is_rtl(cx) {
        intro = intro.text_right();
    }
    intro
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::PageTitle, cx)
                .child(
                    design::paragraph("Workflows")
                        .id("workflows-title")
                        .test_support()
                        .role(Role::Heading)
                        .aria_label("Workflows"),
                ),
        )
        .child(parts::words(
            "workflows-what",
            WHAT,
            Role::Note,
            TextRole::Body,
            Tone::Quiet,
            cx,
        ))
}

/// A paragraph a screen reader and a paired phone can read by its own name.
fn note(id: &'static str, text: impl Into<SharedString>, surface: Surface, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    parts::words(id, text, Role::Note, TextRole::Body, Tone::Plain, cx)
        .p(t.space.medium)
        .sovra_surface(surface, cx)
        .into_any_element()
}

/// The two ways to begin, and what each of them does.
fn start(shell: &Shell, skill_on: bool, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let action = if skill_on {
        // Chat opens with the shortcut in the message box, in front of words
        // that were already there, and the keyboard after it.
        design::primary_button("workflows-describe", "Describe a task in chat", cx)
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.open_a_chat_to_plan_in(window, cx);
                shell.start_composer_command(&format!("/{SKILL} "), window, cx);
            }))
            .map(design::in_sight)
    } else {
        // A button that started nothing would look like it worked.
        design::primary_button("workflows-open-skills", "Open Skills", cx)
            .accessibility_label("Open Skills to turn on Automate a task")
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.navigate_to_tab(NavTab::Skills, window, cx);
            }))
            .map(design::in_sight)
    };
    let page = &shell.workflows;
    let mut actions = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .gap(t.space.small)
        .child(action);
    if !page.naming {
        actions = actions.child(
            design::button("workflows-new", "Start an empty workflow", cx)
                .on_click(cx.listener(|shell, _, window, cx| shell.name_workflow(window, cx)))
                .map(design::in_sight),
        );
    }
    v_flex()
        .id("workflows-start")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .child(actions)
        .children(page.naming.then(|| new_workflow(shell, cx)))
        .children((!skill_on).then(|| {
            parts::words(
                "workflows-skill-off",
                SKILL_OFF,
                Role::Note,
                TextRole::Body,
                Tone::Quiet,
                cx,
            )
        }))
        .child(parts::words(
            "workflows-status",
            HOW,
            Role::Note,
            TextRole::Body,
            Tone::Quiet,
            cx,
        ))
}

/// The name of a new workflow, asked for in place: a box, Create and Cancel.
fn new_workflow(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let page = &shell.workflows;
    let busy = page.creating.is_some();
    v_flex()
        .id("workflows-new-form")
        .test_support()
        .role(Role::Group)
        .aria_label("A new workflow")
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .p(t.space.medium)
        .sovra_surface(Surface::Matte, cx)
        // Enter makes it (the box's own event); Escape backs out.
        .capture_action(cx.listener(|shell, _: &Escape, _, cx| {
            if shell.workflows.creating.is_none() {
                shell.workflows.naming = false;
                shell.workflows.create_problem = None;
                cx.notify();
            }
        }))
        .child(parts::words(
            "workflows-new-label",
            "What should it be called? You can change the name later.",
            Role::Note,
            TextRole::Body,
            Tone::Plain,
            cx,
        ))
        .child(
            Input::new(&page.name_input)
                .id("workflows-new-name")
                .aria_label("Name for the new workflow")
                .disabled(busy),
        )
        .child(design::label_in_sight())
        .children(page.create_problem.as_ref().map(|problem| {
            parts::said(
                "workflows-new-problem",
                problem.clone(),
                Role::Alert,
                Tone::Plain,
                cx,
            )
        }))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.small)
                .child(
                    design::primary_button(
                        "workflows-new-create",
                        if busy { "Creating…" } else { "Create" },
                        cx,
                    )
                    .accessibility_label("Create the workflow and open it")
                    .disabled(busy)
                    .on_click(cx.listener(|shell, _, _, cx| shell.create_workflow(cx)))
                    .map(design::in_sight),
                )
                .child(
                    design::button("workflows-new-cancel", "Cancel", cx)
                        .disabled(busy)
                        .on_click(cx.listener(|shell, _, _, cx| {
                            shell.workflows.naming = false;
                            shell.workflows.create_problem = None;
                            cx.notify();
                        }))
                        .map(design::in_sight),
                ),
        )
        .into_any_element()
}

/// The person's workflows, or what stands in for them: looking, none yet, or
/// why they could not be read.
fn list(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let (desk, page) = (&shell.state.workflow_desk, &shell.workflows);
    let mut list = v_flex()
        .id("workflows-list")
        .test_support()
        .role(Role::Group)
        .aria_label("Your workflows")
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        // Stopping them all stands beside the heading, apart from the button
        // that lets them run again: a second press there would stop them.
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .child(
                    // In a narrow window the button goes under the heading,
                    // before the heading breaks inside a word.
                    parts::heading("workflows-list-title", "Your workflows", cx)
                        .w_auto()
                        .flex_grow_1()
                        .flex_shrink_0(),
                )
                .children(stop_everything(shell, cx)),
        )
        .children(all_of_them(shell, cx))
        .children(page.notice.as_ref().map(|notice| {
            parts::said(
                "workflows-notice",
                notice.clone(),
                Role::Status,
                Tone::Plain,
                cx,
            )
        }));
    if let Some(problem) = &page.list_problem {
        list = list
            .child(parts::said(
                "workflows-list-failed",
                problem.clone(),
                Role::Alert,
                Tone::Plain,
                cx,
            ))
            .child(
                h_flex().w_full().min_w_0().child(
                    design::button("workflows-list-retry", "Try again", cx)
                        .accessibility_label("Look for your workflows again")
                        .on_click(cx.listener(|shell, _, _, cx| shell.list_workflows(cx)))
                        .map(design::in_sight),
                ),
            );
    } else if !desk.loaded {
        list = list.child(parts::said(
            "workflows-loading",
            LOADING,
            Role::Status,
            Tone::Quiet,
            cx,
        ));
    } else if desk.workflows.is_empty() {
        list = list.child(parts::words(
            "workflows-empty",
            EMPTY,
            Role::Note,
            TextRole::Body,
            Tone::Quiet,
            cx,
        ));
    }
    for (at, one) in desk.workflows.iter().enumerate() {
        let being_built = shell.workflow_pane.read(cx).knows_as_being_built(&one.id);
        let runs = RunLines::of(one, being_built, &shell.state);
        list = list.child(row(at, one, &runs, cx));
    }
    list.into_any_element()
}

/// **Stop everything**, while there is anything that runs or could. It keeps
/// its place at the end of the heading while everything is stopped, and
/// cannot be pressed then.
fn stop_everything(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let (page, standing) = (&shell.workflows, &shell.state.workflow_runs.standing);
    let stopped = standing.everything_stopped.is_some();
    let could_run =
        standing.in_progress > 0 || shell.state.workflow_desk.workflows.iter().any(|one| one.on);
    if !stopped && !could_run {
        return None;
    }
    Some(
        design::button(
            "workflows-stop-everything",
            if page.asked_of_all && !stopped {
                "Stopping…"
            } else {
                "Stop everything"
            },
            cx,
        )
        .icon(IconName::Square)
        .disabled(page.asked_of_all || stopped)
        .accessibility_label("Stop everything: every run, and no new ones until you say so")
        .tooltip("Stops every run, and starts none until you let them run again")
        .on_click(cx.listener(|shell, _, _, cx| {
            let by = crate::workflow_panel::person_at(shell.workspace(), cx);
            shell.ask_of_all_workflows(WorkflowCommand::StopEverything { by }, cx);
        }))
        .map(design::in_sight)
        .into_any_element(),
    )
}

/// Over the list: that everything is stopped, by whom, with the button that
/// lets workflows run again, and what could not be stopped. The button comes
/// first and stays where it is once it was pressed, so nothing takes its
/// place under the pointer.
fn all_of_them(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let t = design::tokens(cx);
    let page = &shell.workflows;
    let stopped = shell
        .state
        .workflow_runs
        .standing
        .everything_stopped
        .as_ref();
    let resumed = page.resumed && stopped.is_none();
    if stopped.is_none() && !resumed && page.stop_problem.is_none() {
        return None;
    }
    let line =
        |id: &'static str, words: String, role: Role| parts::said(id, words, role, Tone::Plain, cx);
    let words = match stopped {
        Some(stopped) => Some(line("workflows-stopped", stopped.words(), Role::Status)),
        None => resumed.then(|| line("workflows-resumed", RESUMED.to_owned(), Role::Status)),
    };
    let stop = stopped.map(|stopped| stopped.stop.clone());
    let again = words.map(|words| {
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_start()
            .gap(t.space.small)
            .child(
                parts::run_again("workflows-run-again", page.asked_of_all, cx)
                    .disabled(page.asked_of_all || stop.is_none())
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        let Some(stop) = stop.clone() else {
                            return;
                        };
                        shell.let_workflows_run_again(stop, false, cx);
                    }))
                    .map(design::in_sight),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex_basis(t.layout.card_min_width)
                    .child(words),
            )
    });
    Some(
        v_flex()
            .id("workflows-all")
            .test_support()
            .role(Role::Group)
            .aria_label("All workflows")
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.compact)
            .p(t.space.medium)
            .sovra_surface(Surface::Matte, cx)
            .children(again)
            .children(
                page.stop_problem
                    .clone()
                    .map(|problem| line("workflows-stop-problem", problem, Role::Alert)),
            )
            .children(
                page.unreadable
                    .clone()
                    // Everything was stopped again since: that is another stop.
                    .filter(|stop| stopped.is_some_and(|stopped| stopped.stop == *stop))
                    .map(|stop| {
                        parts::run_without_the_stop("workflows-run-again-anyway", cx)
                            .on_click(cx.listener(move |shell, _, _, cx| {
                                shell.let_workflows_run_again(stop.clone(), true, cx);
                            }))
                            .map(design::in_sight)
                    }),
            )
            .into_any_element(),
    )
}

/// What a row says about what is going on with its workflow, and about its runs.
struct RunLines {
    /// Sovra's helper is still building it.
    being_built: bool,
    /// "Running", while one is.
    going: Option<&'static str>,
    /// When it starts next by itself, how it ran last, and the newest set time
    /// it did not start at: each a line of its own, by what it is called on
    /// screen.
    lines: Vec<(&'static str, String)>,
}

impl RunLines {
    fn of(one: &WorkflowRow, being_built: bool, state: &WorkspaceState) -> Self {
        let (runs, zone, now) = (&state.workflow_runs, state.local_zone_or_utc(), state.now());
        let latest = runs.latest.get(&one.id);
        // The desk says whether it is on before the times are worked out anew.
        let next = runs.next_start(&one.id).filter(|_| one.on);
        let not_started = runs
            .set_times
            .get(&one.id)
            .filter(|_| one.on)
            .and_then(|row| row.not_started);
        let lines = [
            (
                "workflows-row-next",
                next.map(|next| next.words(&zone, now)),
            ),
            (
                "workflows-row-last",
                latest.and_then(|latest| words::last_run_words(latest, &zone)),
            ),
            (
                "workflows-row-not-started",
                not_started.map(|one| one.words(&zone, now)),
            ),
        ];
        Self {
            being_built,
            going: latest.and_then(words::going_word),
            lines: lines
                .into_iter()
                .filter_map(|(id, line)| Some((id, line?)))
                .collect(),
        }
    }
}

/// One workflow: its name, On or Off in a word, and where it stands. The whole
/// row opens it. A workflow whose file cannot be read says why instead, and
/// offers the two things that still work.
fn row(at: usize, one: &WorkflowRow, runs: &RunLines, cx: &mut Context<Shell>) -> AnyElement {
    let t = design::tokens(cx);
    let marks = words::row_marks(one, runs.being_built);
    let going = runs.going;
    let called = words::visible(&one.shown_as);
    let mut read = words::row_name(one, runs.being_built);
    if let Some(going) = going {
        read = format!("{read} {going}.");
    }
    for (_, line) in &runs.lines {
        read = format!("{read} {line}");
    }
    let about = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.small)
        .child(parts::tag(
            ("workflows-row-state", at),
            words::on_word(one.on),
            one.on,
            cx,
        ))
        .children(going.map(|going| parts::tag(("workflows-row-running", at), going, true, cx)))
        .children(marks.iter().enumerate().map(|(mark, words)| {
            div()
                .id(gpui_kit::ElementId::Name(
                    format!("workflows-row-mark-{at}-{mark}").into(),
                ))
                .test_support()
                .min_w_0()
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child(*words)
        }));
    let name = div()
        .w_full()
        .min_w_0()
        .text_left()
        .whitespace_normal()
        .sovra_text(TextRole::SectionTitle, cx)
        .child(
            // A name can hold a line break or characters that do not show.
            // What goes through `parts` is made fit to read there; the rest is
            // made so here.
            called.to_string(),
        );
    let lines: Vec<_> = runs
        .lines
        .iter()
        .map(|(id, line)| {
            parts::words(
                (*id, at),
                line.clone(),
                Role::Note,
                TextRole::Caption,
                Tone::Quiet,
                cx,
            )
            .text_left()
        })
        .collect();
    let Some(problem) = &one.problem else {
        let id = one.id.clone();
        return design::button(("workflows-row", at), "", cx)
            .ghost()
            .accessibility_label(format!("{read} Open this workflow"))
            .w_full()
            .h_auto()
            .p(t.space.medium)
            .items_start()
            .justify_start()
            .whitespace_normal()
            .sovra_surface(Surface::Matte, cx)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.compact)
                    .child(name)
                    .child(about)
                    .children(lines),
            )
            .on_click(cx.listener(move |shell, _, _, cx| {
                // What happened last has been read by now.
                shell.workflows.notice = None;
                shell.open_workflow(id.clone(), cx);
            }))
            .map(design::in_sight)
            .into_any_element();
    };
    let delete_key = format!("workflow:{}", one.id);
    let armed = PendingDelete::is(cx, &delete_key);
    let (off, gone) = (one.id.clone(), one.clone());
    let deletes = cx.listener(move |shell: &mut Shell, _: &ClickEvent, _, cx| {
        shell.delete_unreadable_workflow(&gone, cx);
    });
    // Asked, **Delete** itself becomes **Keep it**: the same control, so the
    // keyboard stays on it and Enter pressed twice deletes nothing.
    let answers: Vec<AnyElement> = if armed {
        parts::keep_or_delete(
            ("workflows-row-delete", at),
            ("workflows-row-delete-yes", at),
            Some(&called),
            cx.listener(|shell, _, _, cx| {
                shell.forget_pending_delete(cx);
                cx.notify();
            }),
            deletes,
            cx,
        )
        .into()
    } else {
        vec![
            design::button(("workflows-row-delete", at), "Delete", cx)
                .accessibility_label(format!("Delete {called}"))
                .on_click(deletes)
                .map(design::in_sight)
                .into_any_element(),
        ]
    };
    v_flex()
        .id(("workflows-row", at))
        .test_support()
        .role(Role::Group)
        .aria_label(read)
        .w_full()
        .min_w_0()
        .p(t.space.medium)
        .gap(t.space.compact)
        .sovra_surface(Surface::Matte, cx)
        .child(name)
        .child(about)
        .children(lines)
        .child(parts::words(
            ("workflows-row-problem", at),
            format!("This workflow cannot be opened. {problem}"),
            Role::Note,
            TextRole::Body,
            Tone::Plain,
            cx,
        ))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.small)
                .children(one.on.then(|| {
                    design::button(("workflows-row-off", at), "Turn off", cx)
                        .accessibility_label(format!("Turn off {called}"))
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            let by = crate::workflow_panel::person_at(shell.workspace(), cx);
                            let id = off.clone();
                            send(DeskCommand::TurnOff { id, by }, cx);
                        }))
                        .map(design::in_sight)
                }))
                .children(answers),
        )
        .children(armed.then(|| {
            parts::said(
                ("workflows-row-history", at),
                format!("{} {}", words::what_goes(&called), words::WHAT_STAYS),
                Role::Note,
                Tone::Plain,
                cx,
            )
        }))
        .into_any_element()
}
