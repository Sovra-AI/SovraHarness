//! The Workflows page: where a person's workflows live.
//!
//! The page asks what Sovra should do, lists the person's workflows and makes
//! an empty one (`workflows_view/page.rs` draws it). The list is read from
//! [`sovra_core::workflow_desk::DeskState`], which the shell folds from
//! events; the page keeps only what a person is in the middle of here: the
//! words being typed, and which request it is waiting on.
//!
//! Describing a task is a message to Sovra's helper, wherever it starts
//! ([`Shell::describe_workflow`]). The helper answers with a plan on a card
//! (`workflow_plan_card.rs`), and the draft it makes once the person presses
//! **Build it** is shown beside that chat as it fills in.
//!
//! Opening a workflow is the pane beside the chat (`workflow_panel/pane.rs`).

use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::{App, AppContext as _, Context, Entity, ScrollHandle, Subscription, Window};
use sovra_core::models::SetupStage;
use sovra_core::skills::{SkillAction, SkillKind};
use sovra_core::workflow_builder::{BuildReply, PlanEvent, PlanStanding};
use sovra_core::workflow_chat::is_workflow_chat;
use sovra_core::workflow_desk::{Asked, DeskCommand, DeskEvent, Proposer, WorkflowRow};
use sovra_core::workflow_runs::{RunAsked, StopWhat, WorkflowCommand, WorkflowEvent};
use sovra_core::workflows::{Definition, DefinitionHash, Edit, RunId, WorkflowId};
use sovra_core::{AgUiWidget, Command, NavTab, Pressed};

use crate::RuntimeClient;
use crate::shell::Shell;
use crate::side_pane::SidePane;
use crate::workflow_panel::builds::Builds;
use crate::workflow_panel::pane::{Seen, WorkflowPane};
use crate::workflow_panel::parts::cannot_read_the_stop;
use crate::workflow_panel::what_makes;

mod page;

pub(crate) use page::render;

/// The built-in skill behind this page. Its shortcut is what the page's buttons
/// start in chat, so the page and `/workflows` go through the same checks.
const SKILL: &str = "workflows";

const NOT_READY: &str = "Sovra is not ready yet. Try again shortly.";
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
    /// The field a workflow is asked for in.
    say: Entity<TextareaState>,
    /// How wide the page is, in rems.
    room: u16,
    /// The one whose switch was turned here, until the desk has answered.
    switching: Option<WorkflowId>,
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
        let say = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 6)
                .submit_on_enter(true)
                .placeholder(page::FOR_EXAMPLE)
        });
        let events =
            cx.subscribe_in(
                &say,
                window,
                |shell, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => shell.say_it(window, cx),
                    // What can be sent is drawn beside the words.
                    InputEvent::Change => cx.notify(),
                    InputEvent::Focus | InputEvent::Blur => {}
                },
            );
        Self {
            say,
            room: 0,
            switching: None,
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
        self.switching = None;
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
                    .filter(|_| cannot_read_the_stop(refusal));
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
    /// the field on the page all end here. The words go to chat as the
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
        // What the box does not hold is Sovra's own example, or was typed on the page.
        let from = (holds_them.then(|| self.state.mark_of_sent(words))).flatten();
        let project = self.state.chat_project().map(|project| project.id.clone());
        let choice = self.state.chat_for();
        let left = self.state.session_id.clone();
        if with_files
            && !(self.may_go_to_new_chat(project.as_deref(), choice, from, window, cx)
                && self.start_chat_here(choice, window, cx))
        {
            // It said why, and the words are still in the message box.
            return;
        }
        // Something else that is being written there is kept: the words may come from
        // the page or from a phone.
        if holds_them && self.state.session_id == left {
            self.clear_composer(window, cx);
        } else if holds_them {
            // The words go to the new chat, so the one that was left does not keep them.
            self.forget_draft_of(&left);
        }
        // Sovra's own helper plans it, also in a chat with other helpers.
        self.state.set_room(sovra_core::teams::TeamRoom::ordinary());
        // No answer in a new chat says whose words they are.
        self.state.put_in_the_box(&message, from);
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

    /// What is written in the field goes to Sovra's helper, which builds it in
    /// a chat of its own.
    fn say_it(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let words = self.workflows.say.read(cx).value().trim().to_owned();
        if words.is_empty() {
            // It is pressed to begin: the words are written here.
            self.workflows
                .say
                .update(cx, |say, cx| say.focus(window, cx));
            return;
        }
        self.workflows
            .say
            .update(cx, |say, cx| say.set_value("", window, cx));
        self.workflows.notice = None;
        // The person wrote them here, whatever the chat they go to has read.
        let before = self.state.pressing(Pressed::Of(None));
        self.describe_workflow(&words, window, cx);
        self.state.pressing(before);
    }

    /// An example's words go into the field, for the person to send or to
    /// change first. They take the place of another example, and stand under
    /// what the person has written.
    fn begin_with(&self, words: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.workflows.say.update(cx, |say, cx| {
            let typed = say.value().trim().to_owned();
            let begins = if typed.is_empty() || page::is_an_example(&typed) {
                words.to_owned()
            } else {
                format!("{typed}\n{words}")
            };
            say.set_value(begins, window, cx);
            say.focus(window, cx);
        });
        cx.notify();
    }

    /// **Run** on a row: its picture opens, and the run is on it.
    fn run_from_the_page(
        &mut self,
        id: &WorkflowId,
        version: DefinitionHash,
        cx: &mut Context<Self>,
    ) {
        self.workflows.notice = None;
        self.start_workflow(id, version, cx);
    }

    /// The switch on a row. One that lets a workflow start by itself for the
    /// first time asks on its picture, where what it does can be read.
    fn switch_from_the_page(
        &mut self,
        id: &WorkflowId,
        version: DefinitionHash,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        self.workflows.notice = None;
        let by = crate::workflow_panel::person_at(&self.state, cx);
        let id = id.clone();
        let command = if on {
            self.workflows.switching = Some(id.clone());
            DeskCommand::TurnOn {
                id,
                seen: version,
                agreed: false,
                by,
            }
        } else {
            DeskCommand::TurnOff { id, by }
        };
        if !send(command, cx) {
            self.workflows.switching = None;
            self.workflows.create_problem = Some(NOT_READY.to_owned());
        }
        cx.notify();
    }

    /// Makes an empty workflow. It opens when the desk says it is saved, and
    /// its name is changed there.
    fn create_workflow(&mut self, cx: &mut Context<Self>) {
        if self.workflows.creating.is_some() {
            return;
        }
        self.workflows.next_request += 1;
        let request_id = self.workflows.next_request;
        let sent = send(
            DeskCommand::CreateDraft {
                request_id,
                title: String::new(),
                description: String::new(),
                by: Proposer::Person,
                // No chat is open on this page for it to be at home in.
                chat: None,
            },
            cx,
        );
        self.workflows.creating = sent.then_some(request_id);
        self.workflows.create_problem = (!sent).then(|| NOT_READY.to_owned());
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
                // It opens in a chat of its own. The one beside the workflow it
                // was made from is about that one.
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
        let mut asks_first = None;
        match event {
            DeskEvent::Listed { .. } => page.list_problem = None,
            DeskEvent::Created {
                request_id, view, ..
            } if page.creating == Some(*request_id) => {
                page.creating = None;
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
            DeskEvent::Refused {
                id: Some(id),
                refusal,
                ..
            } if page.switching.as_ref() == Some(id) && refusal.asked == Asked::TurnOn => {
                page.switching = None;
                asks_first = Some(id.clone());
            }
            DeskEvent::TurnedOn { view } if page.switching.as_ref() == Some(&view.id) => {
                page.switching = None;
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
            self.went_back.take_if(|left| left.is_from(id));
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
        if let Some(id) = asks_first {
            self.open_workflow(id, cx);
            self.workflow_pane.update(cx, WorkflowPane::switch_on_here);
        } else if let Some(id) = open {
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
