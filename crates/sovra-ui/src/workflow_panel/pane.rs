//! The Workflow pane: one workflow open beside the chat.
//!
//! The pane shows what [`sovra_core::workflow_desk::DeskState`] holds about
//! the open workflow and keeps no copy of it. Everything a person does here
//! is sent as a [`DeskCommand`], and the pane draws again from the event that
//! answers. What it keeps is only what a person is looking at: which sheet is
//! open, which step is picked, a name being typed.
//!
//! Its parts: a header (`header.rs`), bands for a suggestion that waits and
//! for changes not in use yet (`bands.rs`), a row of tabs with the picture
//! ([`FlowCanvas`]) under **Flow** and the step list ([`StepsList`]) under
//! **Steps**, the step editor ([`StepEditor`]) that opens beside them or in
//! their place (`editing.rs`), the sheets that open inside the pane
//! (`sheets.rs`), trying, running and stopping the workflow (`running.rs`), and a run on
//! screen, live or over (`run_view.rs`), and the list of its runs under
//! **Runs** (`runs_tab.rs`). While Sovra's helper is still making the workflow
//! the pane is only looked at, from the moment **Build it** is pressed
//! (`building.rs`).

mod bands;
mod building;
mod editing;
mod header;
mod run_view;
pub(crate) mod running;
mod runs_tab;
mod sheets;

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, Role,
    ScrollHandle, StatefulInteractiveElement as _, StyleRefinement, Styled as _, Subscription,
    Task, TestSupportExt as _, WeakEntity, Window, div,
};
use sovra_core::mcp::McpCommand;
use sovra_core::workflow_chat::{workflow_chat_id, workflow_chat_thread};
use sovra_core::workflow_desk::{
    Asked, ChangeKind, DeskCommand, DeskEvent, DeskRefusal, DeskState, PersonAt, ProposalId,
    Proposer, Settled, WorkflowView,
};
use sovra_core::workflow_runs::{MadeFrom, RunsState};
use sovra_core::workflows::{
    Definition, DefinitionHash, Edit, Place, StepId, WorkflowId, apply_edits, date_findings,
    layout, sentences,
};
use sovra_core::{Command, LocalZone};

use super::apps::uses_an_app;
use super::flow_canvas::PictureFor;
use super::parts::{self, Tone};
use super::words::visible;
use super::{
    EditorSubject, FlowCanvas, FlowCanvasEvent, StepEditor, StepEditorEvent, StepsList,
    StepsListEvent, Unfinished, WorkflowApps,
};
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
    /// Delete, asked twice: `sure` after the first yes.
    Delete {
        sure: bool,
    },
    /// This version can do more than the one in use: show that, and ask once.
    /// `read` is the version that is shown, and a yes counts for it alone.
    UseVersion {
        read: DefinitionHash,
    },
    /// Sovra's helper built parts of a workflow that has never been on, and
    /// nobody was asked about those changes one by one: show what it can do
    /// before it is turned on for the first time, and ask once.
    HelperBuilt {
        read: DefinitionHash,
    },
    /// Sovra's helper chose folders that a try would really read, and nobody
    /// was asked about them: name each, and ask once before the first try.
    TryReads {
        read: DefinitionHash,
    },
}

impl Sheet {
    /// Whether a yes on this sheet puts the workflow into use.
    const fn asks_to_turn_on(&self) -> bool {
        match self {
            Self::UseVersion { .. } | Self::HelperBuilt { .. } => true,
            Self::None
            | Self::CanDo
            | Self::Versions { .. }
            | Self::Delete { .. }
            | Self::TryReads { .. } => false,
        }
    }

    /// Whether a yes on this sheet counts only for the version it was read
    /// with.
    const fn is_about_what_was_read(&self) -> bool {
        self.asks_to_turn_on() || matches!(self, Self::TryReads { .. })
    }
}

/// Which version of the workflow each band on screen was first shown with. A
/// yes in a band counts for that version alone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct BandsRead {
    /// The suggestion that is shown, and the workflow it was shown beside.
    suggestion: Option<(ProposalId, DefinitionHash)>,
    /// The version the changes that are not in use yet were shown for.
    changes: Option<DefinitionHash>,
}

impl BandsRead {
    /// The person changed the workflow from `before` to `now` themselves, so
    /// what they read of it still holds for them.
    fn follow(&mut self, before: DefinitionHash, now: DefinitionHash) {
        if let Some((_, read)) = &mut self.suggestion
            && *read == before
        {
            *read = now;
        }
        if self.changes == Some(before) {
            self.changes = Some(now);
        }
    }
}

const LOOK_AGAIN: &str = "This workflow changed while you were reading. Look again.";

/// Where the reason a change was refused is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refused {
    /// In a line under the picture or the list, where the change was made.
    UnderTheTab,
    /// In the step editor, beside the field the change was made in.
    InTheEditor,
}

/// A folder the desk was asked to find the real location of, and the input
/// of the step it is for.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FolderLookup {
    request_id: u64,
    step: StepId,
    input: String,
    /// The file that was chosen in that folder.
    file: Option<ChosenFile>,
}

/// A file that was chosen in the computer's file window: which input its name
/// goes to, and the name.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ChosenFile {
    input: String,
    name: String,
}

/// A change that was sent to the desk and is not answered yet.
#[derive(Debug, Clone, PartialEq, Eq)]
struct InFlight {
    /// Whether it was made in the step editor, which then hears the answer.
    from_editor: bool,
    /// The step it adds, when it adds one from the editor's list.
    adds: Option<StepId>,
}

/// What a press of **Try it** does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FirstTry {
    /// It tries the workflow.
    AsPressed,
    /// Sovra's helper chose folders a try would read: it asks about them.
    AsksFirst,
}

/// What the pane has just heard about the workflow it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum News {
    /// It is as it was: its switch was turned, or a change was refused.
    Same,
    /// It may have changed.
    Changed,
    /// The oldest change the step editor sent was made.
    EditorsChange,
}

/// How a change ends when it took away what the step editor was showing.
const STEP_GONE: &str = "The step you had open is no longer in it.";
const PLACE_GONE: &str = "The place you were adding a step to is no longer in it.";

/// The two ways to look at a workflow, and the list of its runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    /// The picture.
    Flow,
    /// The step list.
    Steps,
    /// Its runs and its tries.
    Runs,
}

/// Where the keyboard should go once the next frame is drawn. A listener
/// cannot focus what is not on screen yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keyboard {
    Sheet,
    Pane,
    Picture,
    Steps,
    Editor,
    Name,
}

/// A part of the pane that is scrolled into view when it appears, because
/// the person just did what makes it appear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reveal {
    /// The sheet that opened.
    Sheet,
    /// Why a change in the picture or the list was refused.
    Refusal,
    /// The step editor, which just opened or just said why not.
    Editor,
    /// The change Sovra's helper suggests.
    Suggestion,
    /// The changes that are not in use yet.
    Changes,
    /// How the run that just started stands.
    Run,
    /// A question the person came here to answer.
    Questions,
    /// The step of a run that was just picked in the picture.
    RunStep,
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
    list: Entity<StepsList>,
    editor: Entity<StepEditor>,
    /// Everything a step can use, Sovra's own and the connected apps'.
    apps: Rc<WorkflowApps>,
    zone: LocalZone,
    /// The workflow this pane is for. `None` while the pane is put away.
    wanted: Option<WorkflowId>,
    /// The chat the pane was opened beside. Another chat does not show it.
    beside: String,
    /// The build the pane shows, when it was opened for one.
    watch: Option<building::Watch>,
    reading: building::Reading,
    /// Its name, for the line that says it was deleted.
    title: String,
    stage: Stage,
    sheet: Sheet,
    /// The version of the workflow the pane last took in.
    shown: Option<DefinitionHash>,
    bands: BandsRead,
    /// The tab the person chose. `None` until they choose: the pane then
    /// shows the one that reads best at its width and text size. It is kept
    /// for as long as Sovra is open, whichever workflow is shown.
    tab: Option<Tab>,
    /// The way to look at it that was chosen before **Runs** was, which an
    /// opened run goes back to.
    before_runs: Option<Tab>,
    selected: Option<StepId>,
    /// Each change sent and not answered yet, oldest first. The desk answers
    /// them in that order, and a refusal is shown where its change was made.
    in_flight: VecDeque<InFlight>,
    /// Where the last refusal is shown, so that it is said once.
    refused: Refused,
    /// The part the step editor was showing went with the last change, and
    /// this says so.
    part_gone: Option<&'static str>,
    /// What was typed and not saved in a workflow another one took the place
    /// of. It is there again when that workflow is opened again.
    unfinished: HashMap<WorkflowId, Unfinished>,
    /// The folders being looked for on the disk, until the desk answers: at
    /// most one for each input of each step.
    looking: Vec<FolderLookup>,
    first_try: FirstTry,
    /// The workflows Sovra's helper is building right now.
    building: BTreeSet<WorkflowId>,
    /// How many folders this pane has asked the desk to look for.
    lookups: u64,
    /// Whether the computer's folder window is open.
    picking: bool,
    /// Held so the answer of the folder window is heard.
    picker: Option<Task<()>>,
    more_open: bool,
    renaming: bool,
    /// Trying and running it: the press that waits, the run on screen.
    running: running::Running,
    /// What the picture and the list show now.
    drawn: run_view::Drawn,
    name_input: Entity<InputState>,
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
    _list_events: Subscription,
    _editor_events: Subscription,
    _name_events: Subscription,
}

impl WorkflowPane {
    pub(crate) fn new(
        shell: WeakEntity<Shell>,
        launch: u128,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Empty until the shell says which apps there are.
        let apps = Rc::new(WorkflowApps::default());
        let zone = LocalZone::utc();
        let empty = Definition::draft(WorkflowId::from("none"), "");
        let canvas = cx.new(|cx| FlowCanvas::new(layout(&empty, apps.actions(), &zone), cx));
        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        let picture_events = cx.subscribe(&canvas, |pane, _, event: &FlowCanvasEvent, cx| {
            pane.picture_event(event, cx);
        });
        let name_events = cx.subscribe(&name_input, |pane, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                pane.commit_name(cx);
            }
        });
        let list = cx.new(|cx| StepsList::new(window, cx));
        let list_events = cx.subscribe(&list, |pane, _, event: &StepsListEvent, cx| {
            pane.list_event(event, cx);
        });
        let scroll = ScrollHandle::new();
        let editor = cx.new(|cx| {
            let mut editor = StepEditor::new(apps.clone(), cx);
            editor.lies_in(scroll.clone());
            editor
        });
        let editor_events = cx.subscribe(&editor, |pane, _, event: &StepEditorEvent, cx| {
            pane.editor_event(event, cx);
        });
        Self {
            shell,
            canvas,
            list,
            editor,
            apps,
            zone,
            wanted: None,
            beside: String::new(),
            watch: None,
            reading: building::Reading::default(),
            title: String::new(),
            stage: Stage::Opening,
            sheet: Sheet::None,
            shown: None,
            bands: BandsRead::default(),
            tab: None,
            before_runs: None,
            selected: None,
            in_flight: VecDeque::new(),
            refused: Refused::UnderTheTab,
            part_gone: None,
            unfinished: HashMap::new(),
            first_try: FirstTry::AsPressed,
            building: BTreeSet::new(),
            looking: Vec::new(),
            lookups: 0,
            picking: false,
            picker: None,
            more_open: false,
            renaming: false,
            running: running::Running::new(launch),
            drawn: run_view::Drawn::default(),
            name_input,
            happened: None,
            problem: None,
            // Smallest first: the probe widens it on the first frame.
            width_class: WidthClass::Compact,
            focus: cx.focus_handle(),
            sheet_focus: cx.focus_handle(),
            keyboard: None,
            scroll,
            reveal: Cell::new(None),
            picture_events,
            _list_events: list_events,
            _editor_events: editor_events,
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

    /// What scrolls the pane, for a part of it that the keyboard moves through.
    pub(crate) fn scroll(&self) -> &ScrollHandle {
        &self.scroll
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
        self.show_as(id, (beside, None), sent, desk, zone, cx);
    }

    /// The same. `watch` is the build it is shown for, when there is one.
    fn show_as(
        &mut self,
        id: WorkflowId,
        (beside, watch): (String, Option<building::Watch>),
        sent: bool,
        desk: &DeskState,
        zone: &LocalZone,
        cx: &mut Context<Self>,
    ) {
        self.beside = beside;
        self.watch = watch;
        let another = self.wanted.as_ref() != Some(&id);
        if another {
            self.set_typed_aside(cx);
            self.reading.start_again();
            // A new picture starts from the top, at a size its words read at.
            let empty = Definition::draft(id.clone(), "");
            let scene = layout(&empty, self.apps.actions(), zone);
            let canvas = cx.new(|cx| FlowCanvas::new(scene, cx));
            self.picture_events = cx.subscribe(&canvas, |pane, _, event: &FlowCanvasEvent, cx| {
                pane.picture_event(event, cx);
            });
            self.canvas = canvas;
            self.sheet = Sheet::None;
            self.selected = None;
            self.in_flight.clear();
            self.refused = Refused::UnderTheTab;
            self.part_gone = None;
            self.shown = None;
            self.bands = BandsRead::default();
            self.looking.clear();
            self.more_open = false;
            self.renaming = false;
            self.happened = None;
            self.reveal.set(None);
            self.leave_runs_tab();
            self.running.start_over();
            self.title.clear();
            self.list.update(cx, |list, cx| list.set_selected(None, cx));
        }
        self.problem = None;
        self.wanted = Some(id);
        self.zone = zone.clone();
        self.stage = if self.follow(desk, News::Changed, cx) {
            Stage::Open
        } else if sent {
            Stage::Opening
        } else {
            Stage::Failed(NOT_READY.to_owned())
        };
        self.list_runs(another, cx);
        cx.notify();
    }

    /// The connected apps are now these. What is on screen is drawn again only when it
    /// uses one, and only when what the apps can do is different.
    pub(super) fn set_apps(
        &mut self,
        apps: Rc<WorkflowApps>,
        desk: &DeskState,
        runs: &RunsState,
        cx: &mut Context<Self>,
    ) {
        let same = self.apps.has_the_actions_of(&apps);
        self.apps = apps.clone();
        self.editor
            .update(cx, |editor, cx| editor.set_apps(apps, cx));
        // How an app is doing is only ever shown in the editor, which draws itself.
        if same {
            return;
        }
        cx.notify();
        if matches!(self.drawn, run_view::Drawn::Run { .. }) {
            let shown = runs.made_from().and_then(MadeFrom::definition);
            if shown.is_some_and(uses_an_app) {
                self.drawn = run_view::Drawn::Working;
                self.draw_run(runs, cx);
            }
        } else if desk
            .open
            .as_deref()
            .is_some_and(|view| uses_an_app(&view.definition))
        {
            self.follow(desk, News::Same, cx);
        }
    }

    /// What was typed about the workflow on screen is not about the next one.
    /// It is kept for when this one is opened again.
    fn set_typed_aside(&mut self, cx: &mut Context<Self>) {
        let typed = self.editor.update(cx, StepEditor::set_aside);
        if let (Some(before), Some(typed)) = (self.wanted.take(), typed) {
            self.unfinished.insert(before, typed);
        }
    }

    /// Puts the pane away. It shows nothing until it is asked again.
    pub(crate) fn clear(&mut self, cx: &mut Context<Self>) {
        self.wanted = None;
        self.watch = None;
        self.reading.start_again();
        self.sheet = Sheet::None;
        self.selected = None;
        self.in_flight.clear();
        self.refused = Refused::UnderTheTab;
        self.part_gone = None;
        self.looking.clear();
        self.editor.update(cx, StepEditor::shut);
        self.more_open = false;
        self.renaming = false;
        self.happened = None;
        self.problem = None;
        self.running.start_over();
        self.keyboard = None;
        cx.notify();
    }

    /// Lets go of what was typed and not saved in every workflow. For when
    /// the person signs out: the next one does not find their words.
    pub(crate) fn forget_typed(&mut self) {
        self.unfinished.clear();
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
        if let DeskEvent::Deleted { id } = event {
            self.unfinished.remove(id);
        }
        let Some(wanted) = self.wanted.clone() else {
            return Seen::Nothing;
        };
        self.zone = zone.clone();
        let about = |id: &WorkflowId| *id == wanted;
        match event {
            DeskEvent::Opened { view } | DeskEvent::Created { view, .. } if about(&view.id) => {
                self.stage = Stage::Open;
                self.problem = None;
                self.follow(desk, News::Changed, cx);
            }
            DeskEvent::Changed {
                view,
                change,
                by,
                widened,
            } if about(&view.id) => {
                self.problem = None;
                // The person's own change is the answer to the oldest one
                // sent. One by Sovra's helper can arrive before it.
                let own = (*change, *by) == (ChangeKind::Edited, Proposer::Person);
                let answered = if own {
                    self.in_flight.pop_front()
                } else {
                    None
                };
                self.refused = Refused::UnderTheTab;
                let from_editor = answered.as_ref().is_some_and(|sent| sent.from_editor);
                let news = if from_editor {
                    News::EditorsChange
                } else {
                    News::Changed
                };
                let before = self.shown;
                self.running.forget_refusal();
                self.follow(desk, news, cx);
                if let (Proposer::Person, Some(before)) = (by, before) {
                    self.bands.follow(before, view.hash);
                }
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
                // The person knows about the step they took out themselves.
                if let Some(gone) = self.part_gone.take().filter(|_| !own) {
                    said.push(' ');
                    said.push_str(gone);
                }
                // Whoever watches it being made sees every step as it comes. What
                // was new in the last of them would be all that is left of it
                // afterwards, and says nothing about the workflow.
                let watched = *by == Proposer::Helper && self.is_being_built();
                self.happened = (!watched).then_some(said);
                if let Some(step) = answered.and_then(|sent| sent.adds)
                    && self.editor.read(cx).subject() == Some(&EditorSubject::Step(step.clone()))
                {
                    // The new step is picked in the picture and the list. The
                    // editor already shows it, with what it still needs, and
                    // keeps the keyboard: the list it was chosen from is
                    // gone. A person who has gone on to another part since is
                    // left where they are.
                    self.select(Some(step), cx);
                    self.keyboard = Some(Keyboard::Editor);
                    self.reveal.set(Some(Reveal::Editor));
                }
                // A press that waited for this to be saved.
                self.send_press(view.hash, cx);
            }
            DeskEvent::ProposalWaiting { view, .. } if about(&view.id) => {
                self.follow(desk, News::Same, cx);
            }
            DeskEvent::ProposalSettled { view, outcome, .. } if about(&view.id) => {
                self.problem = None;
                let before = self.shown;
                self.follow(desk, News::Changed, cx);
                if let (Settled::Accepted, Some(before)) = (outcome, before) {
                    self.bands.follow(before, view.hash);
                }
                let mut said = match outcome {
                    Settled::Accepted => "Change accepted. Saved.".to_owned(),
                    Settled::Declined => "Change declined. Nothing was changed.".to_owned(),
                    Settled::NoLongerFits { reason } => format!(
                        "A change Sovra's helper suggested no longer fits this workflow, so it \
                         was taken away. {reason}"
                    ),
                };
                if let Some(gone) = self.part_gone.take() {
                    said.push(' ');
                    said.push_str(gone);
                }
                self.happened = Some(said);
            }
            DeskEvent::Tried { view } | DeskEvent::CheckedAgain { view } if about(&view.id) => {
                // What the workflow needs next follows from it. How the try went
                // is said where the try is shown, and what an app no longer
                // allows is said beside the step.
                self.follow(desk, News::Same, cx);
            }
            DeskEvent::TryAllowed { view } if about(&view.id) => {
                self.problem = None;
                self.follow(desk, News::Same, cx);
                // The press that waited for this yes to be written down.
                self.send_press(view.hash, cx);
            }
            DeskEvent::TurnedOn { view } if about(&view.id) => {
                self.problem = None;
                self.running.forget_refusal();
                self.follow(desk, News::Same, cx);
                self.happened = Some("On. This version is the one in use.".to_owned());
            }
            DeskEvent::TurnedOff { view } if about(&view.id) => {
                self.problem = None;
                self.follow(desk, News::Same, cx);
                self.happened = Some("Off.".to_owned());
            }
            DeskEvent::Refused {
                id: Some(id),
                refusal,
                ..
            } if about(id) => {
                // Whatever was tried is not so: the picture and the list
                // show the workflow as it is.
                if self.sheet.asks_to_turn_on() {
                    self.sheet = Sheet::None;
                }
                let edit = refusal.asked == Asked::Edit && refusal.by == Proposer::Person;
                if edit || refusal.asked == Asked::LetTryRead {
                    self.running.not_saved();
                }
                let answered = if edit {
                    self.in_flight.pop_front()
                } else {
                    None
                };
                if answered.is_some_and(|sent| sent.from_editor) {
                    // Why it was refused is beside the field it was made in,
                    // and the field is put back. A step that was being added
                    // is not coming, and is chosen again.
                    self.editor
                        .update(cx, |editor, cx| editor.show_refusal(refusal, cx));
                    self.refused = if self.editing(cx) {
                        Refused::InTheEditor
                    } else {
                        Refused::UnderTheTab
                    };
                } else {
                    self.refused = Refused::UnderTheTab;
                }
                self.follow(desk, News::Same, cx);
                if self.refused == Refused::InTheEditor {
                    // The editor brings the reason itself into view. Where it
                    // scrolls inside the pane, it has to be in view first.
                    if self.has_room_beside() {
                        self.reveal.set(Some(Reveal::Editor));
                    }
                } else if edit {
                    // It is under the picture or the list, which a short pane
                    // has to scroll to.
                    self.reveal.set(Some(Reveal::Refusal));
                }
            }
            DeskEvent::Failed {
                id: Some(id),
                message,
                ..
            } if about(id) => {
                // Nothing that was sent will be answered now. What was typed
                // stays in its box, for another try.
                self.in_flight.clear();
                self.running.not_saved();
                self.editor.update(cx, StepEditor::unanswered);
                if self.stage == Stage::Opening {
                    self.stage = Stage::Failed(message.clone());
                } else {
                    self.problem = Some(message.clone());
                    self.follow(desk, News::Same, cx);
                }
            }
            DeskEvent::FolderResolved { request_id, folder } => {
                self.folder_found(*request_id, folder.as_ref().map_err(String::as_str), cx);
            }
            // The desk could not look for the folder at all.
            DeskEvent::Failed {
                request_id: Some(request_id),
                message,
                ..
            } if self
                .looking
                .iter()
                .any(|lookup| lookup.request_id == *request_id) =>
            {
                self.folder_found(*request_id, Err(message.as_str()), cx);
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
            | DeskEvent::PutToUse { .. }
            | DeskEvent::Tried { .. }
            | DeskEvent::CheckedAgain { .. }
            | DeskEvent::TryAllowed { .. }
            | DeskEvent::Deleted { .. }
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

    /// Draws the open workflow as the desk has it, in the picture and in the
    /// list, and drops what the pane held about steps that are no longer
    /// there. The step editor is given the workflow again when `news` says it
    /// may have changed. Returns whether the desk has this pane's workflow
    /// open.
    fn follow(&mut self, desk: &DeskState, news: News, cx: &mut Context<Self>) -> bool {
        let Some(view) = desk
            .open
            .as_deref()
            .filter(|view| Some(&view.id) == self.wanted.as_ref())
        else {
            return false;
        };
        desk.called(view).clone_into(&mut self.title);
        self.shown = Some(view.hash);
        self.first_try = if view.ask_before_try.is_empty() {
            FirstTry::AsPressed
        } else {
            FirstTry::AsksFirst
        };
        self.note_progress(view, cx);
        let scene = layout(&view.definition, self.apps.actions(), &self.zone);
        let there = |step: &StepId| view.definition.find(step).is_some();
        match &self.sheet {
            Sheet::Versions {
                restore: Some(version),
            } if !view.versions.iter().any(|row| row.version == *version) => {
                self.sheet = Sheet::Versions { restore: None };
            }
            // Answered, or the folder went away again: nothing is left to ask.
            Sheet::TryReads { .. } if view.ask_before_try.is_empty() => {
                self.sheet = Sheet::None;
            }
            Sheet::None
            | Sheet::CanDo
            | Sheet::Versions { .. }
            | Sheet::Delete { .. }
            | Sheet::UseVersion { .. }
            | Sheet::HelperBuilt { .. }
            | Sheet::TryReads { .. } => {}
        }
        let places = scene
            .drop_targets
            .iter()
            .map(|target| (target.slot.clone(), target.name.clone()))
            .collect();
        // A run that is looked at stays where it is: it shows the workflow it
        // was made from.
        if self.drawn == run_view::Drawn::Working {
            self.draw_working(view, scene, cx);
        }
        let zone = self.zone.clone();
        let unfinished = self.unfinished.remove(&view.id);
        let taken_up = unfinished.is_some();
        let in_flight = &self.in_flight;
        let on_its_way = |step: &StepId| {
            in_flight
                .iter()
                .any(|sent| sent.adds.as_ref() == Some(step))
        };
        let gone = self.editor.update(cx, |editor, cx| {
            editor.set_places(places, cx);
            editor.set_clock(zone, crate::shell::wall_time(), cx);
            match news {
                News::Same => {}
                News::Changed => editor.set_workflow(&view.definition, &view.report, cx),
                News::EditorsChange => editor.change_made(&view.definition, &view.report, cx),
            }
            if let Some(unfinished) = unfinished {
                editor.take_up(unfinished, cx);
            }
            // A step that was removed, or a gap that is no longer there, has
            // nothing left to fill in. A step that is on its way is waited for.
            let gone = match editor.subject() {
                Some(EditorSubject::Step(step)) if !there(step) && !on_its_way(step) => {
                    Some(STEP_GONE)
                }
                Some(EditorSubject::NewStep(slot)) if !view.definition.has_slot(slot) => {
                    Some(PLACE_GONE)
                }
                Some(
                    EditorSubject::Step(_)
                    | EditorSubject::NewStep(_)
                    | EditorSubject::When
                    | EditorSubject::Limits,
                )
                | None => None,
            };
            if gone.is_some() {
                editor.part_gone(cx);
            }
            gone
        });
        if gone.is_some() {
            self.part_gone = gone;
            self.keyboard = Some(self.tab_keyboard(cx));
        }
        if taken_up && let Some(EditorSubject::Step(step)) = self.editor.read(cx).subject().cloned()
        {
            // The step that is open again is marked again.
            self.select(Some(step), cx);
        }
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

    /// What the open workflow is called wherever two could be mixed up: the
    /// second of a name has a number, as in the list it was opened from.
    fn called(&self, view: &WorkflowView, cx: &App) -> String {
        self.shell.upgrade().map_or_else(
            || view.definition.title.clone(),
            |shell| {
                let desk = &shell.read(cx).workspace().workflow_desk;
                desk.called(view).to_owned()
            },
        )
    }

    /// Whether Sovra's helper is still writing the reply that builds this
    /// workflow, which is then only looked at (`building.rs`).
    fn is_being_built(&self) -> bool {
        self.wanted
            .as_ref()
            .is_some_and(|workflow| self.knows_as_being_built(workflow))
    }

    /// The same of any workflow, for the list of them.
    pub(crate) fn knows_as_being_built(&self, workflow: &WorkflowId) -> bool {
        self.building.contains(workflow)
    }

    /// Whether the helper is at it, as the plan `workflow` was made from says
    /// now. The open workflow is drawn again when that is news.
    pub(crate) fn building_heard(
        &mut self,
        workflow: &WorkflowId,
        going: bool,
        desk: &DeskState,
        cx: &mut Context<Self>,
    ) {
        let news = if going {
            self.building.insert(workflow.clone())
        } else {
            self.building.remove(workflow)
        };
        if news && self.wanted.as_ref() == Some(workflow) && self.stage == Stage::Open {
            if going {
                self.make_way();
            }
            self.follow(desk, News::Same, cx);
            cx.notify();
        }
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

    /// Asks something of a connected app, as the Connections page does. The answer comes
    /// to the whole window, and here with [`Self::set_apps`].
    pub(super) fn ask_app(&mut self, command: McpCommand, cx: &mut Context<Self>) {
        // What was last said about connecting is about something else. The shell tells
        // this pane so in turn, once the pane's own update is over.
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            shell
                .update(cx, |shell, cx| {
                    let said = shell
                        .models
                        .update(cx, |models, _| models.services.notice.take());
                    if said.is_some() {
                        shell.workflow_apps_follow(cx);
                    }
                })
                .ok();
        });
        let sent = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Mcp(command))
            .is_ok();
        if !sent {
            self.problem = Some(NOT_READY.to_owned());
        }
        cx.notify();
    }

    /// Sends a command about the open workflow.
    fn ask(&mut self, command: impl FnOnce(WorkflowId) -> DeskCommand, cx: &mut Context<Self>) {
        if let Some(id) = self.wanted.clone() {
            self.send(command(id), cx);
        }
    }

    /// Makes a change the person asked for. The picture and the list show it
    /// at once, so a dropped box does not jump back while the change is being
    /// saved. The desk still decides: its answer draws them again, and a
    /// refusal puts everything back. `from_editor` is whether the step editor
    /// asked, which is where a refusal is then shown.
    fn edit(&mut self, edits: Vec<Edit>, from_editor: bool, cx: &mut Context<Self>) {
        let Some(view) = self.open_view(cx) else {
            if from_editor {
                self.editor.update(cx, StepEditor::not_sent);
            }
            return;
        };
        // A step chosen from the editor's list is picked in the picture and
        // the list once the workflow holds it.
        let adds = match edits.last() {
            Some(Edit::AddStep { step, .. }) if from_editor => Some(step.id().clone()),
            Some(_) | None => None,
        };
        let id = view.id.clone();
        let ahead = apply_edits(&view.definition, &edits, self.apps.actions())
            .ok()
            .map(|mut applied| {
                let clock = self.clock();
                let dates = date_findings(&applied.definition, clock.now, clock.zone);
                applied.report.findings.extend(dates);
                let scene = layout(&applied.definition, self.apps.actions(), &self.zone);
                let lines = sentences(&applied.definition, self.apps.actions(), &self.zone);
                (applied, lines, scene)
            });
        self.problem = None;
        self.refused = Refused::UnderTheTab;
        let from = self.person_at(cx);
        let sent = self.send(
            DeskCommand::ApplyEdits {
                id,
                edits,
                by: Proposer::Person,
                from,
            },
            cx,
        );
        if !sent {
            if from_editor {
                // The editor would wait for an answer that is not coming.
                self.editor.update(cx, StepEditor::not_sent);
            }
            return;
        }
        self.in_flight.push_back(InFlight { from_editor, adds });
        if let Some((applied, lines, scene)) =
            ahead.filter(|_| self.drawn == run_view::Drawn::Working)
        {
            self.list.update(cx, |list, cx| {
                list.set_workflow(&applied.definition, &lines, &applied.report, &scene, cx);
            });
            let read = self.reading.calm.then(|| self.drawing(&applied.definition));
            self.canvas.update(cx, |canvas, cx| match read {
                Some(drawing) => canvas.set_drawing(drawing, PictureFor::FirstLook, None, cx),
                None => canvas.set_scene(scene, cx),
            });
        }
    }

    fn picture_event(&mut self, event: &FlowCanvasEvent, cx: &mut Context<Self>) {
        if self.is_being_built() {
            // It is only watched until the helper is done with it.
            return;
        }
        if self.looking_at_a_run() {
            // A run is looked at and not worked on: a step says what it did.
            if let FlowCanvasEvent::OpenStep { step } = event {
                self.select(Some(step.clone()), cx);
                self.reveal.set(Some(Reveal::RunStep));
            }
            return;
        }
        match event {
            FlowCanvasEvent::MoveStep { step, to } => self.edit(
                vec![Edit::MoveStep {
                    step: step.clone(),
                    to: to.clone(),
                }],
                false,
                cx,
            ),
            FlowCanvasEvent::PlaceBox { step, x, y } => self.edit(
                vec![Edit::PlaceBox {
                    step: step.clone(),
                    place: Place { x: *x, y: *y },
                }],
                false,
                cx,
            ),
            FlowCanvasEvent::Tidy => self.edit(vec![Edit::Tidy], false, cx),
            FlowCanvasEvent::AddStepAt { slot } => {
                self.open_editor(EditorSubject::NewStep(slot.clone()), cx);
            }
            FlowCanvasEvent::OpenStep { step } => {
                self.select(Some(step.clone()), cx);
                self.open_editor(EditorSubject::Step(step.clone()), cx);
            }
            FlowCanvasEvent::OpenWhen => {
                self.select(None, cx);
                self.open_editor(EditorSubject::When, cx);
            }
        }
    }

    fn select(&mut self, step: Option<StepId>, cx: &mut Context<Self>) {
        self.selected.clone_from(&step);
        self.list
            .update(cx, |list, cx| list.set_selected(step.clone(), cx));
        self.canvas
            .update(cx, |canvas, cx| canvas.set_selected(step, cx));
        cx.notify();
    }

    fn open_sheet(&mut self, sheet: Sheet, cx: &mut Context<Self>) {
        self.running.stay();
        self.sheet = sheet;
        self.more_open = false;
        self.renaming = false;
        self.keyboard = Some(Keyboard::Sheet);
        self.reveal.set(Some(Reveal::Sheet));
        cx.notify();
    }

    fn close_sheet(&mut self, cx: &mut Context<Self>) {
        self.keyboard = Some(Keyboard::Pane);
        self.sheet = Sheet::None;
        cx.notify();
    }

    /// Escape: closes the innermost thing that is open. Returns whether
    /// there was one.
    fn back_out(&mut self, cx: &mut Context<Self>) -> bool {
        if self.renaming {
            self.renaming = false;
            self.keyboard = Some(Keyboard::Pane);
        } else if self.sheet != Sheet::None {
            self.close_sheet(cx);
        } else if self.more_open {
            self.more_open = false;
        } else if self.running.shown.is_some() {
            self.leave_run(cx);
        } else if self.editing(cx) {
            // The editor closes what is open inside it first, saves what can
            // be saved, and asks before it drops anything typed.
            self.editor.update(cx, StepEditor::back_out);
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
        self.running.stay();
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
            false,
            cx,
        );
    }

    /// Puts the version of the workflow the person `read` into use. Two
    /// things are shown first, and the person asked once: what Sovra's helper
    /// built into a workflow that has never been on, and what a version can
    /// do that the one in use cannot. When the one in use cannot be read,
    /// nobody knows what is more, so all it can do is shown. `asked` is
    /// whether that was done.
    fn turn_on(&mut self, read: DefinitionHash, asked: bool, cx: &mut Context<Self>) {
        let Some(view) = self.open_view(cx) else {
            return;
        };
        if view.hash != read {
            self.look_again(cx);
            return;
        }
        if !view.turn_on_blockers.is_empty() {
            return;
        }
        let sheet = if asked {
            None
        } else if view.helper_built {
            Some(Sheet::HelperBuilt { read })
        } else if view.widened_since_on.is_empty() && !matches!(view.in_use_reads, Some(Err(_))) {
            None
        } else {
            Some(Sheet::UseVersion { read })
        };
        let id = view.id.clone();
        self.problem = None;
        if let Some(sheet) = sheet {
            self.open_sheet(sheet, cx);
            return;
        }
        if self.sheet.asks_to_turn_on() {
            self.close_sheet(cx);
        }
        let by = self.person_at(cx);
        self.send(
            DeskCommand::TurnOn {
                id,
                seen: read,
                by,
                agreed: true,
            },
            cx,
        );
    }

    /// **Use this version** in the band of changes that are not in use yet:
    /// it puts the version the band was shown with into use.
    fn use_this_version(&mut self, cx: &mut Context<Self>) {
        if let Some(read) = self.bands.changes {
            self.turn_on(read, false, cx);
        }
    }

    /// The workflow is not the one the person read when they pressed yes.
    /// Nothing is done. What they were reading is put away, or drawn again as
    /// it is now, and a line says to look again.
    fn look_again(&mut self, cx: &mut Context<Self>) {
        if self.sheet.is_about_what_was_read() {
            self.close_sheet(cx);
        }
        // The bands are read anew from here on.
        self.bands = BandsRead::default();
        self.problem = Some(LOOK_AGAIN.to_owned());
        cx.notify();
    }

    /// The person says yes to the suggestion `proposal`. It counts only when
    /// the workflow is the one the suggestion was shown beside.
    fn accept(&mut self, proposal: ProposalId, cx: &mut Context<Self>) {
        let Some(now) = self.open_view(cx).map(|view| view.hash) else {
            return;
        };
        if self.bands.suggestion != Some((proposal, now)) {
            self.look_again(cx);
            return;
        }
        self.problem = None;
        let by = self.person_at(cx);
        self.ask(
            |id| DeskCommand::AcceptProposal {
                id,
                proposal,
                seen: now,
                by,
            },
            cx,
        );
    }

    /// Where the person who is pressing something is
    /// ([`crate::workflow_panel::person_at`]).
    fn person_at(&self, cx: &App) -> PersonAt {
        self.shell
            .upgrade()
            .map_or(PersonAt::ThisComputer, |shell| {
                crate::workflow_panel::person_at(shell.read(cx).workspace(), cx)
            })
    }

    /// The last yes to **Delete**.
    fn delete_now(&mut self, cx: &mut Context<Self>) {
        let by = self.person_at(cx);
        self.ask(|id| DeskCommand::Delete { id, by }, cx);
    }

    /// **Turn off**, from wherever it was pressed.
    fn turn_off(&mut self, cx: &mut Context<Self>) {
        let by = self.person_at(cx);
        self.ask(|id| DeskCommand::TurnOff { id, by }, cx);
    }

    /// Notes which version of the workflow each band is first shown with. A
    /// band that is not on screen is read anew when it is there again.
    fn note_bands(&mut self, cx: &App) {
        let shown = if self.sheet == Sheet::None {
            self.open_view(cx)
        } else {
            None
        };
        let (suggestion, changes) = shown.map_or((None, None), |view| {
            (
                view.proposals.first().map(|first| (first.id, view.hash)),
                view.changes_not_in_use.then_some(view.hash),
            )
        });
        self.bands.suggestion = match (self.bands.suggestion, suggestion) {
            (Some(read), Some(now)) if read.0 == now.0 => Some(read),
            (Some(_) | None, now) => now,
        };
        self.bands.changes = match (self.bands.changes, changes) {
            (Some(read), Some(_)) => Some(read),
            (Some(_) | None, now) => now,
        };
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
            Some(Keyboard::Steps) => self.list.read(cx).focus_handle(cx).focus(window, cx),
            Some(Keyboard::Editor) => self.editor.read(cx).focus_handle(cx).focus(window, cx),
            Some(Keyboard::Name) => self.name_input.read(cx).focus_handle(cx).focus(window, cx),
            // The slot took the keyboard for the pane as a whole. The pane
            // holds it itself, so its own keys (Undo, Escape) work at once.
            None if slot_itself => self.focus.focus(window, cx),
            None => {}
        }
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
                column.child(
                    div().child(
                        design::button("workflow-open-again", "Try again", cx)
                            .on_click(cx.listener(|pane, _, _, cx| {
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
                            }))
                            .map(design::in_sight),
                    ),
                )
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
        if self.sheet != Sheet::None {
            parts.push((Some(Reveal::Sheet), self.sheet(view, cx)));
            return parts;
        }
        parts.extend(
            self.questions(cx)
                .map(|questions| (Some(Reveal::Questions), questions)),
        );
        parts.extend(
            self.run_card(view, cx)
                .map(|card| (Some(Reveal::Run), card)),
        );
        // What waits for an answer about the workflow itself waits until the
        // run on screen is over.
        if !self.watching_one_go(cx) {
            parts
                .extend(Self::proposal_band(view, cx).map(|band| (Some(Reveal::Suggestion), band)));
            parts.extend(
                self.changes_band(view, cx)
                    .map(|band| (Some(Reveal::Changes), band)),
            );
        }
        let editing = self.editing(cx);
        if self.has_steps_to_show(cx) {
            parts.push((None, self.tab_row(cx)));
            parts.push((editing.then_some(Reveal::Editor), self.tab_body(cx)));
            // Beside the picture where there is room, and under it here.
            if !self.has_room_beside() {
                parts.extend(self.run_step(cx).map(|step| (Some(Reveal::RunStep), step)));
            }
        }
        // A refusal the editor shows beside its field is not said twice.
        if let Some(refusal) = refusal
            .filter(|refusal| refusal.asked == Asked::Edit && self.refused == Refused::UnderTheTab)
        {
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
        parts
    }
}

impl Render for WorkflowPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        super::redraws::note(super::redraws::Built::Pane);
        self.settle_drawing(cx);
        self.place_keyboard(window, cx);
        self.fit_editor(cx);
        self.note_bands(cx);
        let this = &*self;
        let cx = &*cx;
        let t = design::tokens(cx);
        let view = this.open_view(cx).filter(|_| this.stage == Stage::Open);
        let refusal = this.refusal(cx);
        let build = this
            .build_shown(cx)
            .filter(|_| !matches!(this.stage, Stage::Failed(_)));
        let is_open = view.is_some() && build.is_none();
        let parts = match (&build, view) {
            (Some(build), _) => this
                .building_parts(build, cx)
                .into_iter()
                .map(|part| (None, part))
                .collect(),
            (None, Some(view)) => this.parts(view, refusal, cx),
            (None, None) => vec![(None, this.opening(cx))],
        };
        // What the person just caused to appear is brought into view: a line
        // under the picture is out of sight in a short pane, and a sheet is
        // above the fold once the pane has been scrolled down. The probe and
        // the header are the pane's first two children. While the workflow is
        // still being read there is nothing to bring, and the wish is kept.
        if is_open
            && let Some(wanted) = this.reveal.take()
            && let Some(at) = parts.iter().position(|(mark, _)| *mark == Some(wanted))
        {
            this.scroll.scroll_to_item(at + 2);
        }
        let pane = v_flex()
            .id("workflow-pane")
            .test_support()
            // A phone reaches what is below the pane's edge by scrolling this.
            .role(Role::ScrollView)
            .aria_label("Workflow")
            .track_focus(&this.focus)
            // Holds the keyboard for the pane's own keys without being a stop.
            .tab_stop(false)
            .relative()
            .w_full()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .sovra_surface(Surface::Canvas, cx)
            .p(t.space.small)
            .gap(t.space.small)
            .child(
                // As wide as the pane and no taller than nothing: what fills a
                // scrolling box from edge to edge counts as content beside its
                // padding, and the pane could then be scrolled when all of it
                // is in sight.
                div()
                    .absolute()
                    .top(t.space.small)
                    .left_0()
                    .right_0()
                    .h_0()
                    .child(design::width_probe(cx, |pane: &mut Self| {
                        &mut pane.width_class
                    })),
            )
            .children(build.is_none().then(|| this.header(view, refusal, cx)))
            .children(parts.into_iter().map(|(_, part)| part))
            // Says in one short line what the pane is, for a first look. A run
            // and the list of runs are not changed here.
            .children(
                (build.is_none() && !this.looking_at_a_run() && this.tab(cx) != Tab::Runs).then(
                    || {
                        parts::words(
                            "workflow-saved-as-you-go",
                            "Every change here is saved as you make it.",
                            Role::Note,
                            TextRole::Caption,
                            Tone::Quiet,
                            cx,
                        )
                        .flex_shrink_0()
                    },
                ),
            )
            // Reading on is something the person did: a question that comes
            // later does not take them away from it.
            .on_scroll(cx.listener(|pane, _: &gpui_kit::ScrollEvent, _, _| {
                pane.running.read_on();
            }))
            .map(|pane| design::follows_keyboard(&this.scroll, pane));
        v_flex()
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .child(design::low_pane_probe(cx, |pane: &mut Self| {
                &mut pane.reading.low
            }))
            // The pane's keys work from the bar over it as well.
            .on_key_down(cx.listener(|pane, event: &KeyDownEvent, _, cx| {
                pane.running.read_on();
                let held = event.keystroke.modifiers;
                let key = event.keystroke.key.as_str();
                if key == "escape" && !held.modified() {
                    if pane.escape_leads_back(cx) {
                        let shell = pane.shell.clone();
                        cx.defer(move |cx| {
                            shell.update(cx, Shell::leave_workflow).ok();
                        });
                        cx.stop_propagation();
                    } else if pane.back_out(cx) {
                        cx.stop_propagation();
                    }
                    return;
                }
                if pane.is_being_built() {
                    return;
                }
                // A name being typed has its own Undo.
                if pane.renaming || pane.looking_at_a_run() || held.alt || !held.secondary(cx) {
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
            // Over the pane and not in it: it stays in sight while the pane
            // is scrolled.
            .children(build.is_none().then(|| this.run_bar(cx)).flatten())
            .child(pane)
            .children(this.foot(build.is_some(), cx))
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
        if self.workflow_pane.read(cx).wanted() != Some(&id) {
            // What is kept about runs is about the workflow that was open.
            self.state.workflow_runs.close_run();
            self.state.workflow_runs.close_runs();
        }
        // The person opens it to work on it.
        self.not_about = None;
        // What the person opens takes the place of a build in the same chat.
        self.workflows.builds.put_away(&self.state.session_id);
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
        self.workflow_questions
            .update(cx, |questions, _| questions.opened(&id));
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
            let title = visible(&title);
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

    /// Close and Back to chat: puts the workflow away, now or once what the
    /// person typed is saved or let go by them.
    pub(crate) fn leave_workflow(&mut self, cx: &mut Context<Self>) {
        if self.workflow_pane.update(cx, WorkflowPane::may_leave) {
            self.close_workflow(cx);
        }
    }

    /// Puts the workflow away at once. Every change was saved when it was
    /// made. Text that was not is asked about before
    /// ([`Self::leave_workflow`]).
    pub(crate) fn close_workflow(&mut self, cx: &mut Context<Self>) {
        let beside = self.workflow_pane.read(cx).beside().to_owned();
        self.workflows.builds.put_away(&beside);
        self.not_about = None;
        self.state.workflow_desk.close();
        self.state.workflow_runs.close_run();
        self.state.workflow_runs.close_runs();
        self.side.close(SidePane::Workflow);
        self.workflow_pane.update(cx, WorkflowPane::clear);
        cx.notify();
    }

    /// The pane, when a workflow is open beside the chat on screen, or is being
    /// built for it. Another chat does not show it; it is there again when its
    /// own chat is.
    pub(crate) fn render_workflow(&self, cx: &App) -> Option<AnyElement> {
        let pane = self.workflow_pane.read(cx);
        (pane.beside() == self.state.session_id
            && (pane.shows() || pane.shows_a_build(&self.state)))
        .then(|| {
            // Not for each letter typed or word that arrives beside it.
            crate::shell::drawn_when_told(
                &self.workflow_pane,
                StyleRefinement::default().size_full().min_w_0().min_h_0(),
                self.read_aloud,
            )
        })
    }
}
