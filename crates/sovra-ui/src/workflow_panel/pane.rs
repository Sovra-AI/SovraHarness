//! The Workflow pane: one workflow open beside the chat.
//!
//! The pane shows what [`sovra_core::workflow_desk::DeskState`] holds about
//! the open workflow and keeps no copy of it. Everything a person does here
//! is sent as a [`DeskCommand`], and the pane draws again from the event that
//! answers. What it keeps is only what a person is looking at: which sheet is
//! open, which step is picked, a name being typed.
//!
//! Its parts: a header (`header.rs`), bands for a suggestion that waits and
//! for changes not in use yet (`bands.rs`), the picture ([`FlowCanvas`]), the
//! workflow read as steps (`steps_read.rs`), and the sheets that open inside
//! it (`sheets.rs`).

mod bands;
mod header;
mod sheets;
mod steps_read;

use std::cell::Cell;
use std::collections::BTreeMap;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, Role,
    ScrollHandle, StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _,
    WeakEntity, Window, div,
};
use sovra_core::workflow_chat::{workflow_chat_id, workflow_chat_thread};
use sovra_core::workflow_desk::{
    Asked, ChangeKind, DeskCommand, DeskEvent, DeskRefusal, DeskState, PersonAt, Proposer, Settled,
    WorkflowView,
};
use sovra_core::workflows::{
    ActionCatalogue, Definition, Edit, FlowScene, Mark, PickableAction, Place, Slot, Step, StepId,
    WorkflowId, apply_edits, builtin_actions, layout,
};
use sovra_core::{Command, LocalZone};

use super::new_step::{StepKind, new_step};
use super::parts::{self, Tone};
use super::{FlowCanvas, FlowCanvasEvent};
use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, Surface, TextRole, WidthClass};
use crate::shell::Shell;
use crate::side_pane::SidePane;

const NOT_READY: &str = "Sovra is not ready yet. Try again shortly.";

/// Where the pane is with the workflow it was asked to show.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stage {
    /// Asked for, not here yet.
    Opening,
    Open,
    /// It could not be read, and this is why.
    Failed(String),
}

/// What is open inside the pane besides the workflow itself. One at a time.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Sheet {
    None,
    /// The card: what this workflow can do.
    CanDo,
    /// The kept versions. `restore` is the one being asked about.
    Versions {
        restore: Option<u32>,
    },
    /// One step, read only. `removing` is set once Remove has been pressed
    /// on an If that holds other steps, and the person is asked.
    Step {
        step: StepId,
        removing: bool,
    },
    /// The When, read only.
    When,
    /// Choosing what kind of step goes in a gap. `actions` once Do is picked
    /// and the person is choosing what it does.
    AddStep {
        slot: Slot,
        place: String,
        actions: bool,
    },
    /// Delete, asked twice: `sure` after the first yes.
    Delete {
        sure: bool,
    },
    /// This version can do more than the one in use: show that, and ask once.
    UseVersion,
    /// Sovra's helper built parts of a workflow that has never been on, and
    /// nobody was asked about those changes one by one: show what it can do
    /// before it is turned on for the first time, and ask once.
    HelperBuilt,
}

impl Sheet {
    /// A sheet that is about one place in the picture sits above the picture
    /// and leaves it in view. The others take the picture's place.
    const fn beside_picture(&self) -> bool {
        matches!(self, Self::Step { .. } | Self::When | Self::AddStep { .. })
    }
}

/// Where the keyboard should go once the next frame is drawn. A listener
/// cannot focus what is not on screen yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keyboard {
    Sheet,
    Pane,
    Picture,
    Name,
}

/// A part of the pane that is scrolled into view when it appears, because
/// the person just did what makes it appear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reveal {
    /// The sheet that opened.
    Sheet,
    /// Why a change in the picture was refused.
    Refusal,
    /// What the step that was just added still needs.
    Picked,
}

/// What the picture says about each step, kept so a sheet does not lay the
/// picture out again to ask. It is of the picture last drawn, nothing more.
#[derive(Debug, Default)]
struct SceneFacts {
    marks: BTreeMap<StepId, Vec<Mark>>,
    /// "Put it back: …" for each step that can be put back.
    undo: BTreeMap<StepId, String>,
    /// Every gap a step can go into, with its name in plain words.
    gaps: Vec<(Slot, String)>,
}

impl SceneFacts {
    fn of(scene: &FlowScene) -> Self {
        Self {
            marks: scene
                .boxes
                .iter()
                .filter_map(|one| Some((one.step.clone()?, one.marks.clone())))
                .collect(),
            undo: scene
                .undo_lane
                .iter()
                .flat_map(|lane| lane.items.iter())
                .map(|item| (item.step.clone(), item.text.clone()))
                .collect(),
            gaps: scene
                .drop_targets
                .iter()
                .map(|target| (target.slot.clone(), target.name.clone()))
                .collect(),
        }
    }
}

/// What the shell does after the pane has seen an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Seen {
    Nothing,
    /// The workflow the pane was showing is gone, and this was its name.
    Gone(String),
}

/// A workflow open beside the chat. See the module documentation.
pub(crate) struct WorkflowPane {
    shell: WeakEntity<Shell>,
    canvas: Entity<FlowCanvas>,
    catalogue: ActionCatalogue,
    zone: LocalZone,
    /// The workflow this pane is for. `None` while the pane is put away.
    wanted: Option<WorkflowId>,
    /// The chat the pane was opened beside. Another chat does not show it.
    beside: String,
    /// Its name, for the line that says it was deleted.
    title: String,
    stage: Stage,
    sheet: Sheet,
    facts: SceneFacts,
    selected: Option<StepId>,
    /// The step a new step is being added as, until the answer comes.
    adding: Option<StepId>,
    more_open: bool,
    renaming: bool,
    name_input: Entity<InputState>,
    /// Whether the workflow read as steps is unfolded. `None` until the
    /// person says: it then follows the pane's width.
    steps_open: Option<bool>,
    /// What just happened, said quietly: "Saved".
    happened: Option<String>,
    /// Something that could not be done here, until the next thing that is.
    problem: Option<String>,
    width_class: WidthClass,
    focus: FocusHandle,
    sheet_focus: FocusHandle,
    keyboard: Option<Keyboard>,
    scroll: ScrollHandle,
    /// The part to scroll into view on the next frame. Read while drawing.
    reveal: Cell<Option<Reveal>>,
    /// Held so the picture keeps reporting. Replaced with each new picture.
    picture_events: Subscription,
    _name_events: Subscription,
}

impl WorkflowPane {
    pub(crate) fn new(
        shell: WeakEntity<Shell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let catalogue = builtin_actions();
        let zone = LocalZone::utc();
        let empty = Definition::draft(WorkflowId::from("none"), "");
        let canvas = cx.new(|cx| FlowCanvas::new(layout(&empty, &catalogue, &zone), cx));
        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        let picture_events = cx.subscribe(&canvas, |pane, _, event: &FlowCanvasEvent, cx| {
            pane.picture_event(event, cx);
        });
        let name_events = cx.subscribe(&name_input, |pane, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                pane.commit_name(cx);
            }
        });
        Self {
            shell,
            canvas,
            catalogue,
            zone,
            wanted: None,
            beside: String::new(),
            title: String::new(),
            stage: Stage::Opening,
            sheet: Sheet::None,
            facts: SceneFacts::default(),
            selected: None,
            adding: None,
            more_open: false,
            renaming: false,
            name_input,
            steps_open: None,
            happened: None,
            problem: None,
            // Smallest first: the probe widens it on the first frame.
            width_class: WidthClass::Compact,
            focus: cx.focus_handle(),
            sheet_focus: cx.focus_handle(),
            keyboard: None,
            scroll: ScrollHandle::new(),
            reveal: Cell::new(None),
            picture_events,
            _name_events: name_events,
        }
    }

    /// Whether the pane has a workflow to show.
    pub(crate) fn shows(&self) -> bool {
        self.wanted.is_some()
    }

    /// The chat the pane was opened beside.
    pub(crate) fn beside(&self) -> &str {
        &self.beside
    }

    /// The workflow the pane is for.
    pub(crate) fn wanted(&self) -> Option<&WorkflowId> {
        self.wanted.as_ref()
    }

    // -----------------------------------------------------------------------
    // What the shell tells the pane
    // -----------------------------------------------------------------------

    /// Shows `id`. `desk` is read for the case where it is already open there.
    /// `sent` is whether asking the desk for it could be sent at all.
    pub(crate) fn show(
        &mut self,
        id: WorkflowId,
        beside: String,
        sent: bool,
        desk: &DeskState,
        zone: &LocalZone,
        cx: &mut Context<Self>,
    ) {
        self.beside = beside;
        let another = self.wanted.as_ref() != Some(&id);
        if another {
            // A new picture starts from the top, at a size its words read at.
            let empty = Definition::draft(id.clone(), "");
            let scene = layout(&empty, &self.catalogue, zone);
            let canvas = cx.new(|cx| FlowCanvas::new(scene, cx));
            self.picture_events = cx.subscribe(&canvas, |pane, _, event: &FlowCanvasEvent, cx| {
                pane.picture_event(event, cx);
            });
            self.canvas = canvas;
            self.sheet = Sheet::None;
            self.selected = None;
            self.adding = None;
            self.more_open = false;
            self.renaming = false;
            self.happened = None;
            self.steps_open = None;
            self.title.clear();
        }
        self.problem = None;
        self.wanted = Some(id);
        self.zone = zone.clone();
        self.stage = if self.follow(desk, cx) {
            Stage::Open
        } else if sent {
            Stage::Opening
        } else {
            Stage::Failed(NOT_READY.to_owned())
        };
        cx.notify();
    }

    /// Puts the pane away. It shows nothing until it is asked again.
    pub(crate) fn clear(&mut self, cx: &mut Context<Self>) {
        self.wanted = None;
        self.sheet = Sheet::None;
        self.selected = None;
        self.adding = None;
        self.more_open = false;
        self.renaming = false;
        self.happened = None;
        self.problem = None;
        self.keyboard = None;
        cx.notify();
    }

    /// Takes in one thing that happened at the desk. `desk` is the state with
    /// that event already folded in.
    pub(crate) fn desk_event(
        &mut self,
        event: &DeskEvent,
        desk: &DeskState,
        zone: &LocalZone,
        cx: &mut Context<Self>,
    ) -> Seen {
        let Some(wanted) = self.wanted.clone() else {
            return Seen::Nothing;
        };
        self.zone = zone.clone();
        let about = |id: &WorkflowId| *id == wanted;
        match event {
            DeskEvent::Opened { view } | DeskEvent::Created { view, .. } if about(&view.id) => {
                self.stage = Stage::Open;
                self.problem = None;
                self.follow(desk, cx);
            }
            DeskEvent::Changed {
                view,
                change,
                by,
                widened,
            } if about(&view.id) => {
                self.problem = None;
                self.follow(desk, cx);
                let mut said = match (change, by) {
                    (ChangeKind::Edited, Proposer::Person) => "Saved.".to_owned(),
                    (ChangeKind::Edited, Proposer::Helper) => {
                        "Sovra's helper changed this workflow. Saved.".to_owned()
                    }
                    (ChangeKind::Undone, _) => "Undone. Saved.".to_owned(),
                    (ChangeKind::Redone, _) => "Done again. Saved.".to_owned(),
                    (ChangeKind::VersionKept { version }, _) => {
                        format!("Kept as version {}.", u64::from(*version) + 1)
                    }
                    (ChangeKind::Restored { version }, _) => format!(
                        "Version {} is the working copy again. What is in use has not changed.",
                        u64::from(*version) + 1
                    ),
                };
                for more in widened {
                    said.push(' ');
                    said.push_str(&more.words);
                }
                self.happened = Some(said);
                if let Some(step) = self.adding.take()
                    && view.definition.find(&step).is_some()
                {
                    // The new step is picked, what it still needs is brought
                    // into view, and the keyboard goes back to the picture
                    // the step was added from.
                    self.sheet = Sheet::None;
                    self.select(Some(step), cx);
                    self.keyboard = Some(Keyboard::Picture);
                    self.reveal.set(Some(Reveal::Picked));
                }
            }
            DeskEvent::ProposalWaiting { view, .. } if about(&view.id) => {
                self.follow(desk, cx);
            }
            DeskEvent::ProposalSettled { view, outcome, .. } if about(&view.id) => {
                self.problem = None;
                self.follow(desk, cx);
                self.happened = Some(match outcome {
                    Settled::Accepted => "Change accepted. Saved.".to_owned(),
                    Settled::Declined => "Change declined. Nothing was changed.".to_owned(),
                    Settled::NoLongerFits { reason } => format!(
                        "A change Sovra's helper suggested no longer fits this workflow, so it \
                         was taken away. {reason}"
                    ),
                });
            }
            DeskEvent::TurnedOn { view } if about(&view.id) => {
                self.problem = None;
                self.follow(desk, cx);
                self.happened = Some("On. This version is the one in use.".to_owned());
            }
            DeskEvent::TurnedOff { view } if about(&view.id) => {
                self.problem = None;
                self.follow(desk, cx);
                self.happened = Some("Off.".to_owned());
            }
            DeskEvent::Refused {
                id: Some(id),
                refusal,
                ..
            } if about(id) => {
                // Whatever was tried is not so: the picture shows the
                // workflow as it is, and a step being added is not there.
                self.adding = None;
                if matches!(
                    self.sheet,
                    Sheet::AddStep { .. } | Sheet::UseVersion | Sheet::HelperBuilt
                ) {
                    self.sheet = Sheet::None;
                }
                self.follow(desk, cx);
                // Why a change in the picture was refused is under the
                // picture, which a short pane has to scroll to.
                if refusal.asked == Asked::Edit && refusal.by == Proposer::Person {
                    self.reveal.set(Some(Reveal::Refusal));
                }
            }
            DeskEvent::Failed {
                id: Some(id),
                message,
                ..
            } if about(id) => {
                self.adding = None;
                if self.stage == Stage::Opening {
                    self.stage = Stage::Failed(message.clone());
                } else {
                    self.problem = Some(message.clone());
                    self.follow(desk, cx);
                }
            }
            DeskEvent::Deleted { id } if about(id) => return self.gone(cx),
            // A list without this workflow: it was deleted somewhere else.
            DeskEvent::Listed { .. }
                if self.stage == Stage::Open && desk.row(&wanted).is_none() =>
            {
                return self.gone(cx);
            }
            DeskEvent::Listed { .. }
            | DeskEvent::Opened { .. }
            | DeskEvent::Created { .. }
            | DeskEvent::Changed { .. }
            | DeskEvent::Refused { .. }
            | DeskEvent::ProposalWaiting { .. }
            | DeskEvent::ProposalSettled { .. }
            | DeskEvent::TurnedOn { .. }
            | DeskEvent::TurnedOff { .. }
            | DeskEvent::Tried { .. }
            | DeskEvent::Deleted { .. }
            | DeskEvent::FolderResolved { .. }
            | DeskEvent::Failed { .. } => return Seen::Nothing,
        }
        cx.notify();
        Seen::Nothing
    }

    fn gone(&mut self, cx: &mut Context<Self>) -> Seen {
        let title = std::mem::take(&mut self.title);
        self.clear(cx);
        Seen::Gone(title)
    }

    /// Draws the picture of the open workflow as the desk has it, and drops
    /// what the pane held about steps that are no longer there. Returns
    /// whether the desk has this pane's workflow open.
    fn follow(&mut self, desk: &DeskState, cx: &mut Context<Self>) -> bool {
        let Some(view) = desk
            .open
            .as_deref()
            .filter(|view| Some(&view.id) == self.wanted.as_ref())
        else {
            return false;
        };
        self.title.clone_from(&view.definition.title);
        let scene = layout(&view.definition, &self.catalogue, &self.zone);
        self.facts = SceneFacts::of(&scene);
        let there = |step: &StepId| view.definition.find(step).is_some();
        if self.selected.as_ref().is_some_and(|step| !there(step)) {
            self.selected = None;
        }
        match &self.sheet {
            Sheet::Step { step, .. } if !there(step) => self.sheet = Sheet::None,
            Sheet::AddStep { slot, .. } if !view.definition.has_slot(slot) => {
                self.sheet = Sheet::None;
            }
            Sheet::Versions {
                restore: Some(version),
            } if !view.versions.iter().any(|row| row.version == *version) => {
                self.sheet = Sheet::Versions { restore: None };
            }
            Sheet::None
            | Sheet::CanDo
            | Sheet::Versions { .. }
            | Sheet::Step { .. }
            | Sheet::When
            | Sheet::AddStep { .. }
            | Sheet::Delete { .. }
            | Sheet::UseVersion
            | Sheet::HelperBuilt => {}
        }
        let selected = self.selected.clone();
        self.canvas.update(cx, |canvas, cx| {
            canvas.set_scene(scene, cx);
            canvas.set_selected(selected, cx);
        });
        true
    }

    // -----------------------------------------------------------------------
    // Reading the desk
    // -----------------------------------------------------------------------

    /// The open workflow as the desk has it, when it is this pane's.
    fn open_view<'a>(&self, cx: &'a App) -> Option<&'a WorkflowView> {
        let shell = self.shell.upgrade()?;
        let view = shell.read(cx).workspace().workflow_desk.open.as_deref()?;
        (Some(&view.id) == self.wanted.as_ref()).then_some(view)
    }

    /// The last thing the person was refused about this pane's workflow. What
    /// Sovra's helper was refused is the helper's to read and act on.
    fn refusal<'a>(&self, cx: &'a App) -> Option<&'a DeskRefusal> {
        self.open_view(cx)?;
        let shell = self.shell.upgrade()?;
        shell
            .read(cx)
            .workspace()
            .workflow_desk
            .open_refusal()
            .filter(|refusal| refusal.by == Proposer::Person)
    }

    // -----------------------------------------------------------------------
    // What the person does
    // -----------------------------------------------------------------------

    fn send(&mut self, command: DeskCommand, cx: &mut Context<Self>) -> bool {
        let sent = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::WorkflowDesk(command))
            .is_ok();
        if !sent {
            self.problem = Some(NOT_READY.to_owned());
        }
        cx.notify();
        sent
    }

    /// Sends a command about the open workflow.
    fn ask(&mut self, command: impl FnOnce(WorkflowId) -> DeskCommand, cx: &mut Context<Self>) {
        if let Some(id) = self.wanted.clone() {
            self.send(command(id), cx);
        }
    }

    /// Makes a change the person asked for. The picture shows it at once, so
    /// a dropped box does not jump back while the change is being saved. The
    /// desk still decides: its answer draws the picture again, and a refusal
    /// puts everything back.
    fn edit(&mut self, edits: Vec<Edit>, cx: &mut Context<Self>) {
        let Some(view) = self.open_view(cx) else {
            return;
        };
        let id = view.id.clone();
        let ahead = apply_edits(&view.definition, &edits, &self.catalogue)
            .ok()
            .map(|applied| layout(&applied.definition, &self.catalogue, &self.zone));
        self.problem = None;
        let sent = self.send(
            DeskCommand::ApplyEdits {
                id,
                edits,
                by: Proposer::Person,
            },
            cx,
        );
        if let (true, Some(scene)) = (sent, ahead) {
            self.canvas
                .update(cx, |canvas, cx| canvas.set_scene(scene, cx));
        }
    }

    fn picture_event(&mut self, event: &FlowCanvasEvent, cx: &mut Context<Self>) {
        match event {
            FlowCanvasEvent::MoveStep { step, to } => self.edit(
                vec![Edit::MoveStep {
                    step: step.clone(),
                    to: to.clone(),
                }],
                cx,
            ),
            FlowCanvasEvent::PlaceBox { step, x, y } => self.edit(
                vec![Edit::PlaceBox {
                    step: step.clone(),
                    place: Place { x: *x, y: *y },
                }],
                cx,
            ),
            FlowCanvasEvent::Tidy => self.edit(vec![Edit::Tidy], cx),
            FlowCanvasEvent::AddStepAt { slot } => {
                let place = self
                    .facts
                    .gaps
                    .iter()
                    .find(|(gap, _)| gap == slot)
                    .map(|(_, name)| name.clone())
                    .unwrap_or_default();
                self.open_sheet(
                    Sheet::AddStep {
                        slot: slot.clone(),
                        place,
                        actions: false,
                    },
                    cx,
                );
            }
            FlowCanvasEvent::OpenStep { step } => {
                self.select(Some(step.clone()), cx);
                self.open_sheet(
                    Sheet::Step {
                        step: step.clone(),
                        removing: false,
                    },
                    cx,
                );
            }
            FlowCanvasEvent::OpenWhen => {
                self.select(None, cx);
                self.open_sheet(Sheet::When, cx);
            }
        }
    }

    fn select(&mut self, step: Option<StepId>, cx: &mut Context<Self>) {
        self.selected.clone_from(&step);
        self.canvas
            .update(cx, |canvas, cx| canvas.set_selected(step, cx));
        cx.notify();
    }

    fn open_sheet(&mut self, sheet: Sheet, cx: &mut Context<Self>) {
        self.sheet = sheet;
        self.more_open = false;
        self.renaming = false;
        self.keyboard = Some(Keyboard::Sheet);
        self.reveal.set(Some(Reveal::Sheet));
        cx.notify();
    }

    fn close_sheet(&mut self, cx: &mut Context<Self>) {
        // A sheet about a place in the picture hands the keyboard back to it.
        self.keyboard = Some(if self.sheet.beside_picture() {
            Keyboard::Picture
        } else {
            Keyboard::Pane
        });
        self.sheet = Sheet::None;
        cx.notify();
    }

    /// Escape: closes the innermost thing that is open. Returns whether
    /// there was one.
    fn back_out(&mut self, cx: &mut Context<Self>) -> bool {
        if self.renaming {
            self.renaming = false;
            self.keyboard = Some(Keyboard::Pane);
        } else if let Sheet::AddStep { actions, .. } = &mut self.sheet
            && *actions
        {
            // Back from choosing what a Do does to choosing the kind.
            *actions = false;
            self.keyboard = Some(Keyboard::Sheet);
        } else if self.sheet != Sheet::None {
            self.close_sheet(cx);
        } else if self.more_open {
            self.more_open = false;
        } else {
            return false;
        }
        cx.notify();
        true
    }

    fn begin_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(title) = self.open_view(cx).map(|view| view.definition.title.clone()) else {
            return;
        };
        self.name_input
            .update(cx, |input, cx| input.set_value(title, window, cx));
        self.renaming = true;
        self.more_open = false;
        self.keyboard = Some(Keyboard::Name);
        cx.notify();
    }

    fn commit_name(&mut self, cx: &mut Context<Self>) {
        if !self.renaming {
            return;
        }
        let typed = self.name_input.read(cx).value().trim().to_owned();
        self.renaming = false;
        self.keyboard = Some(Keyboard::Pane);
        let same = self
            .open_view(cx)
            .is_none_or(|view| view.definition.title == typed);
        // A name with no letters is not a name: the workflow keeps its own.
        if typed.is_empty() || same {
            cx.notify();
            return;
        }
        self.edit(
            vec![Edit::Rename {
                title: Some(typed),
                description: None,
            }],
            cx,
        );
    }

    /// Puts the workflow as it is on screen into use. Two things are shown
    /// first, and the person asked once: what Sovra's helper built into a
    /// workflow that has never been on, and what a version can do that the
    /// one in use cannot.
    fn turn_on(&mut self, asked: bool, cx: &mut Context<Self>) {
        let Some(view) = self.open_view(cx) else {
            return;
        };
        if !view.turn_on_blockers.is_empty() {
            return;
        }
        if !asked && view.helper_built {
            self.open_sheet(Sheet::HelperBuilt, cx);
            return;
        }
        if !asked && !view.widened_since_on.is_empty() {
            self.open_sheet(Sheet::UseVersion, cx);
            return;
        }
        let (id, seen) = (view.id.clone(), view.hash);
        if matches!(self.sheet, Sheet::UseVersion | Sheet::HelperBuilt) {
            self.close_sheet(cx);
        }
        self.send(
            DeskCommand::TurnOn {
                id,
                seen,
                by: PersonAt::ThisComputer,
            },
            cx,
        );
    }

    fn add_step(&mut self, kind: StepKind, action: Option<PickableAction>, cx: &mut Context<Self>) {
        let Sheet::AddStep { slot, .. } = &self.sheet else {
            return;
        };
        let slot = slot.clone();
        let Some(view) = self.open_view(cx) else {
            return;
        };
        let Some(step) = new_step(&view.definition, &self.catalogue, kind, action, &slot) else {
            return;
        };
        self.adding = Some(step.id().clone());
        self.edit(vec![Edit::AddStep { at: slot, step }], cx);
    }

    fn remove_step(&mut self, step: &StepId, cx: &mut Context<Self>) {
        let Some(view) = self.open_view(cx) else {
            return;
        };
        let inside = match view.definition.find(step) {
            Some(Step::If(branch)) => branch.then.len() + branch.otherwise.len(),
            Some(Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_)) | None => 0,
        };
        let asked = matches!(&self.sheet, Sheet::Step { removing: true, .. });
        if inside > 0 && !asked {
            self.sheet = Sheet::Step {
                step: step.clone(),
                removing: true,
            };
            self.keyboard = Some(Keyboard::Sheet);
            cx.notify();
            return;
        }
        self.close_sheet(cx);
        self.select(None, cx);
        self.edit(vec![Edit::RemoveStep { step: step.clone() }], cx);
    }

    // -----------------------------------------------------------------------
    // Drawing
    // -----------------------------------------------------------------------

    /// Moves the keyboard to what the last thing the person did opened.
    fn place_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let slot_itself = self
            .shell
            .upgrade()
            .is_some_and(|shell| shell.read(cx).side.holds_keyboard_itself(window));
        match self.keyboard.take() {
            Some(Keyboard::Sheet) => self.sheet_focus.focus(window, cx),
            Some(Keyboard::Pane) => self.focus.focus(window, cx),
            Some(Keyboard::Picture) => self.canvas.read(cx).focus_handle(cx).focus(window, cx),
            Some(Keyboard::Name) => self.name_input.read(cx).focus_handle(cx).focus(window, cx),
            // The slot took the keyboard for the pane as a whole. The pane
            // holds it itself, so its own keys (Undo, Escape) work at once.
            None if slot_itself => self.focus.focus(window, cx),
            None => {}
        }
    }

    /// Whether the workflow read as steps is unfolded. Until the person says,
    /// it is in a pane too narrow to read the picture comfortably.
    fn steps_unfolded(&self) -> bool {
        self.steps_open
            .unwrap_or(self.width_class < WidthClass::Expanded)
    }

    fn opening(&self, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let (words, failed) = match &self.stage {
            Stage::Failed(message) => (message.clone(), true),
            Stage::Opening | Stage::Open => ("Opening this workflow…".to_owned(), false),
        };
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .p(t.space.medium)
            .child(parts::said(
                "workflow-opening",
                words,
                if failed { Role::Alert } else { Role::Status },
                Tone::Plain,
                cx,
            ))
            .when(failed, |column| {
                column.child(div().child(
                    design::button("workflow-open-again", "Try again", cx).on_click(cx.listener(
                        |pane, _, _, cx| {
                            let Some(id) = pane.wanted.clone() else {
                                return;
                            };
                            pane.stage = if pane.send(DeskCommand::Open { id }, cx) {
                                Stage::Opening
                            } else {
                                Stage::Failed(NOT_READY.to_owned())
                            };
                            // The line above already says it could not be sent.
                            pane.problem = None;
                        },
                    )),
                ))
            })
            .into_any_element()
    }

    /// Everything under the header while a workflow is open, from the top
    /// down. Each part is a child of the pane itself, so the pane can scroll
    /// to the one that just appeared; those are marked.
    fn parts(
        &self,
        view: &WorkflowView,
        refusal: Option<&DeskRefusal>,
        cx: &Context<Self>,
    ) -> Vec<(Option<Reveal>, AnyElement)> {
        let t = design::tokens(cx);
        let mut parts = Vec::new();
        if !self.sheet.beside_picture() && self.sheet != Sheet::None {
            parts.push((Some(Reveal::Sheet), self.sheet(view, cx)));
            return parts;
        }
        parts.extend(Self::proposal_band(view, cx).map(|band| (None, band)));
        parts.extend(Self::changes_band(view, cx).map(|band| (None, band)));
        if self.sheet.beside_picture() {
            parts.push((Some(Reveal::Sheet), self.sheet(view, cx)));
        }
        // The Steps tab mounts here, beside the picture, once its list and
        // its editor exist (`steps_list.rs`, `step_editor.rs`): a row of tabs
        // as the part before this one, and the tab's content in place of the
        // picture. The Runs tab mounts the same way. Until then there is one
        // way to look at a workflow, so no row of tabs is drawn.
        parts.push((
            None,
            div()
                .id("workflow-picture")
                .test_support()
                .w_full()
                .min_w_0()
                // Its height is what is left in the pane, and never less than
                // the least a picture can be read at. Without the zero
                // minimum it would take the height the picture asks for, and
                // push what is under it out of the pane.
                .min_h_0()
                .flex_grow_1()
                .flex_shrink_0()
                .flex_basis(t.workflow.pane_picture_min_height)
                .child(self.canvas.clone())
                .into_any_element(),
        ));
        if let Some(refusal) = refusal.filter(|refusal| refusal.asked == Asked::Edit) {
            parts.push((
                Some(Reveal::Refusal),
                parts::said(
                    "workflow-refusal",
                    refusal.words(),
                    Role::Alert,
                    Tone::Plain,
                    cx,
                )
                .flex_shrink_0()
                .p(t.space.small)
                .sovra_surface(Surface::Subtle, cx)
                .into_any_element(),
            ));
        }
        parts.extend(
            self.picked_line(view, cx)
                .map(|line| (Some(Reveal::Picked), line)),
        );
        parts.push((None, self.steps_read(view, cx)));
        parts
    }
}

impl Render for WorkflowPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.place_keyboard(window, cx);
        let this = &*self;
        let cx = &*cx;
        let t = design::tokens(cx);
        let view = this.open_view(cx).filter(|_| this.stage == Stage::Open);
        let refusal = this.refusal(cx);
        let parts = match view {
            Some(view) => this.parts(view, refusal, cx),
            None => vec![(None, this.opening(cx))],
        };
        // What the person just caused to appear is brought into view: a line
        // under the picture is out of sight in a short pane, and a sheet is
        // above the fold once the pane has been scrolled down. The probe and
        // the header are the pane's first two children.
        if let Some(wanted) = this.reveal.take()
            && let Some(at) = parts.iter().position(|(mark, _)| *mark == Some(wanted))
        {
            this.scroll.scroll_to_item(at + 2);
        }
        v_flex()
            .id("workflow-pane")
            .test_support()
            // A phone reaches what is below the pane's edge by scrolling this.
            .role(Role::ScrollView)
            .aria_label("Workflow")
            .track_focus(&this.focus)
            // Holds the keyboard for the pane's own keys without being a stop.
            .tab_stop(false)
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&this.scroll)
            .sovra_surface(Surface::Canvas, cx)
            .p(t.space.small)
            .gap(t.space.small)
            .on_key_down(cx.listener(|pane, event: &KeyDownEvent, _, cx| {
                let held = event.keystroke.modifiers;
                let key = event.keystroke.key.as_str();
                if key == "escape" && !held.modified() {
                    if pane.back_out(cx) {
                        cx.stop_propagation();
                    }
                    return;
                }
                // A name being typed has its own Undo.
                if pane.renaming || held.alt || !held.secondary(cx) {
                    return;
                }
                let can = pane
                    .open_view(cx)
                    .map(|view| (view.can_undo, view.can_redo));
                match (key, held.shift, can) {
                    ("z", false, Some((true, _))) => {
                        pane.ask(|id| DeskCommand::Undo { id }, cx);
                        cx.stop_propagation();
                    }
                    ("z", true, Some((_, true))) | ("y", false, Some((_, true))) => {
                        pane.ask(|id| DeskCommand::Redo { id }, cx);
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }))
            .child(design::width_probe(cx, |pane: &mut Self| {
                &mut pane.width_class
            }))
            .child(this.header(view, refusal, cx))
            .children(parts.into_iter().map(|(_, part)| part))
            .child(
                // Says in one short line what the pane is, for a first look.
                div()
                    .flex_shrink_0()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .whitespace_normal()
                    .child("Every change here is saved as you make it."),
            )
    }
}

impl Shell {
    /// Opens a workflow: its own chat, with the workflow beside it as a
    /// picture, what it can do, its versions and its switch.
    pub(crate) fn open_workflow(&mut self, id: WorkflowId, cx: &mut Context<Self>) {
        self.select_tab(sovra_core::NavTab::Chat, cx);
        self.open_workflow_chat(&id, cx);
        // The person pressed its row, so the keyboard goes to the workflow.
        self.side.ask(SidePane::Workflow);
        let sent = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::WorkflowDesk(DeskCommand::Open { id: id.clone() }))
            .is_ok();
        let zone = self.state.local_zone_or_utc();
        let desk = &self.state.workflow_desk;
        // The chat that is open now is the one the pane sits beside. That is
        // the workflow's own, unless the person deleted that chat.
        let beside = self.state.session_id.clone();
        self.workflow_pane
            .update(cx, |pane, cx| pane.show(id, beside, sent, desk, &zone, cx));
        cx.notify();
    }

    /// Opens the chat a workflow writes its own lines into, which is also
    /// where it is built and talked about. Which chat that is comes from
    /// `sovra_core::workflow_chat`, the same rule the action that writes a
    /// line uses, so both always find the one thread.
    fn open_workflow_chat(&mut self, id: &WorkflowId, cx: &mut Context<Self>) {
        let chat = workflow_chat_id(id);
        if !self.state.threads.iter().any(|thread| thread.id == chat) {
            // Nothing has been written into it yet, so this window has never
            // heard of it. It is made known the way the runtime makes it
            // known when the workflow writes its first line.
            let title = self
                .state
                .workflow_desk
                .row(id)
                .map(|row| row.title.clone())
                .unwrap_or_default();
            let thread = workflow_chat_thread(id, &title, crate::shell::wall_time());
            let _ = self
                .state
                .apply_event(&sovra_core::Event::ChatHistoryLoaded {
                    threads: vec![thread],
                });
        }
        // A chat the person deleted stays deleted: the workflow then opens
        // beside the chat they are already in.
        self.select_thread(&chat, cx);
    }

    /// Close and Back to chat: puts the workflow away. Nothing is lost, since
    /// every change was saved when it was made.
    pub(crate) fn close_workflow(&mut self, cx: &mut Context<Self>) {
        self.state.workflow_desk.close();
        self.side.close(SidePane::Workflow);
        self.workflow_pane.update(cx, WorkflowPane::clear);
        cx.notify();
    }

    /// The pane, when a workflow is open beside the chat on screen. Another
    /// chat does not show it; it is there again when its own chat is.
    pub(crate) fn render_workflow(&self, cx: &App) -> Option<AnyElement> {
        let pane = self.workflow_pane.read(cx);
        (pane.shows() && pane.beside() == self.state.session_id)
            .then(|| self.workflow_pane.clone().into_any_element())
    }
}
