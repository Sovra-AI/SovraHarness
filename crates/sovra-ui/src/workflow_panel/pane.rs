//! The Workflow pane: one workflow open beside the chat.
//!
//! The pane shows what [`sovra_core::workflow_desk::DeskState`] holds about
//! the open workflow and keeps no copy of it. Everything a person does here
//! is sent as a [`DeskCommand`], and the pane draws again from the event that
//! answers. What it keeps is only what a person is looking at: which sheet is
//! open, a name being typed, the run on screen.
//!
//! From the top down: the header with the name, one line that says how it
//! stands, **Run** and **⋯** (`header.rs`, `status.rs`, `menu.rs`); what has to
//! be said before anything else (`notices.rs`); and the board ([`BoardView`]),
//! where the workflow is read, changed and watched (`editing.rs`,
//! `run_view.rs`). What is behind **⋯** opens in the board's place
//! (`sheets.rs`, `past_runs.rs`). What **Run** does is in `running.rs`. While
//! Sovra's helper is still making the workflow the same board fills in, card
//! by card (`building.rs`).

mod building;
mod editing;
mod header;
mod menu;
mod notices;
mod past_runs;
mod run_view;
pub(crate) mod running;
mod sheets;
pub(crate) mod status;
mod to_read;

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::rc::Rc;
use std::time::Duration;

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
    Asked, ChangeKind, DeskCommand, DeskEvent, DeskRefusal, DeskState, NewToAgree, PersonAt,
    ProposalId, Proposer, Settled, WorkflowView,
};
use sovra_core::workflow_runs::{MadeFrom, RunsState};
use sovra_core::workflows::{DefinitionHash, Edit, StepId, WorkflowId, apply_edits, date_findings};
use sovra_core::{Command, LocalZone};

use self::to_read::ToRead;
use super::apps::uses_an_app;
use super::parts::{self, Tone};
use super::words::visible;
use super::{
    BoardEvent, BoardView, EditorSubject, Fresh, StepEditor, StepEditorEvent, Unfinished,
    WorkflowApps,
};
use crate::RuntimeClient;
use crate::design::{self, Spot, WidthClass};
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

/// What is open in the place of the board. One at a time.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Sheet {
    None,
    /// What this workflow can do.
    CanDo,
    /// Every run of it, the newest first.
    PastRuns,
    /// The kept versions. `restore` is the one being asked about, and
    /// `looked_into` the one whose details are open.
    Versions {
        restore: Option<u32>,
        looked_into: Option<u32>,
    },
    /// Delete, asked twice: `sure` after the first yes.
    Delete {
        sure: bool,
    },
}

/// The one question asked under **Run** or the switch before it goes on. Each
/// is about the version that is shown with it, and a yes counts for that
/// version alone.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Asking {
    /// **Run**, or the workflow's name in a chat, which is `named` then.
    Run {
        read: DefinitionHash,
        before: BeforeRun,
        named: Option<String>,
    },
    /// The switch: this is new to the person.
    Switch {
        read: DefinitionHash,
        new: NewToAgree,
    },
    /// **Test run**: it would really look something up, read a folder or give
    /// the AI what it read, and the person has not agreed to that.
    TryReads { read: DefinitionHash },
}

/// What a person says yes to before a workflow runs.
#[derive(Debug, Clone, PartialEq, Eq)]
enum BeforeRun {
    /// This is new to them.
    New(NewToAgree),
    /// It starts by itself too. These are the words that ask.
    NowToo(String),
}

impl Asking {
    const fn read(&self) -> DefinitionHash {
        match self {
            Self::Run { read, .. } | Self::Switch { read, .. } | Self::TryReads { read } => *read,
        }
    }
}

const LOOK_AGAIN: &str = "This workflow changed while you were reading. Look again.";

/// How long a line over the foot of the board stays.
const SAID_FOR: Duration = Duration::from_secs(8);

/// Something that just happened, said over the foot of the board for a moment.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Said {
    words: String,
    /// Whether **Undo** beside it takes it back.
    undo: bool,
}

/// Where the reason a change was refused is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refused {
    /// In a line over the board.
    OverTheBoard,
    /// On the open card, beside the field the change was made in.
    OnTheCard,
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
    /// A try would really do something the person has not agreed to: it asks.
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

/// How a change ends when it took away the card that was open.
const STEP_GONE: &str = "The step you had open is no longer in it.";
const PLACE_GONE: &str = "The place you were adding a step to is no longer in it.";

/// Where the keyboard should go once the next frame is drawn. A listener
/// cannot focus what is not on screen yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keyboard {
    Sheet,
    /// The question under **Run**.
    Asking,
    Menu,
    Pane,
    Board,
    Name,
}

/// What the shell does after the pane has seen an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Seen {
    Nothing,
    /// The workflow the pane was showing is gone, and this was its name.
    Gone(String),
}

/// What the pane does by itself once its workflow is open here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WhenOpen {
    Nothing,
    /// Its switch was turned on in the list, and there is something to agree
    /// to or to fill in first.
    SwitchOn,
}

/// A workflow open beside the chat. See the module documentation.
pub(crate) struct WorkflowPane {
    shell: WeakEntity<Shell>,
    board: Entity<BoardView>,
    editor: Entity<StepEditor>,
    /// Everything a step can use, Sovra's own and the connected apps'.
    apps: Rc<WorkflowApps>,
    when_open: WhenOpen,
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
    asking: Option<Asking>,
    /// The version of the workflow the pane last took in.
    shown: Option<DefinitionHash>,
    /// The suggestion that is on the board, and the workflow it was shown
    /// beside. A yes counts for those alone.
    suggested: Option<(ProposalId, DefinitionHash)>,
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
    menu_open: bool,
    renaming: bool,
    /// Running it: the press that waits, the run on screen.
    running: running::Running,
    /// What the board shows now.
    drawn: run_view::Drawn,
    /// The cards that were made or changed since the last press.
    fresh: HashMap<StepId, Fresh>,
    name_input: Entity<InputState>,
    /// What just happened.
    happened: Option<Said>,
    /// Held so that it goes again.
    happened_for: Option<Task<()>>,
    /// Something that could not be done here, until the next thing that is.
    problem: Option<String>,
    width_class: WidthClass,
    focus: FocusHandle,
    sheet_focus: FocusHandle,
    menu_focus: FocusHandle,
    keyboard: Option<Keyboard>,
    asking_focus: FocusHandle,
    /// Scrolls what stands over the board, and the sheet in its place.
    scroll: ScrollHandle,
    /// Why something was refused is scrolled into view on the next frame: the person just
    /// did what was. Read while drawing.
    to_refusal: Cell<bool>,
    /// How far the words over **Keep**, and those of the question under **Run**, were read.
    bar_read: ToRead,
    asking_read: ToRead,
    /// Where the pane, **Run** and **⋯** are drawn, for what opens there.
    whole: Spot,
    run_at: Spot,
    menu_at: Spot,
    _board_events: Subscription,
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
        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        let name_events = cx.subscribe(&name_input, |pane, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                pane.commit_name(cx);
            }
        });
        let editor = cx.new(|cx| StepEditor::new(apps.clone(), cx));
        let editor_events = cx.subscribe_in(
            &editor,
            window,
            |pane, _, event: &StepEditorEvent, window, cx| {
                pane.editor_event(event, window, cx);
            },
        );
        let whole = Spot::default();
        let board = {
            let (editor, whole) = (editor.clone(), whole.clone());
            cx.new(|cx| {
                let mut board = BoardView::new(editor, window, cx);
                board.lies_in(whole);
                board
            })
        };
        let board_events = cx.subscribe(&board, |pane, _, event: &BoardEvent, cx| {
            pane.board_event(event, cx);
        });
        Self {
            shell,
            board,
            editor,
            apps,
            when_open: WhenOpen::Nothing,
            zone: LocalZone::utc(),
            wanted: None,
            beside: String::new(),
            watch: None,
            reading: building::Reading::default(),
            title: String::new(),
            stage: Stage::Opening,
            sheet: Sheet::None,
            asking: None,
            shown: None,
            suggested: None,
            in_flight: VecDeque::new(),
            refused: Refused::OverTheBoard,
            part_gone: None,
            unfinished: HashMap::new(),
            first_try: FirstTry::AsPressed,
            building: BTreeSet::new(),
            looking: Vec::new(),
            lookups: 0,
            picking: false,
            picker: None,
            menu_open: false,
            renaming: false,
            running: running::Running::new(launch),
            drawn: run_view::Drawn::default(),
            fresh: HashMap::new(),
            name_input,
            happened: None,
            happened_for: None,
            problem: None,
            // Smallest first: the probe widens it on the first frame.
            width_class: WidthClass::Compact,
            focus: cx.focus_handle(),
            sheet_focus: cx.focus_handle(),
            menu_focus: cx.focus_handle(),
            asking_focus: cx.focus_handle(),
            keyboard: None,
            scroll: ScrollHandle::new(),
            to_refusal: Cell::new(false),
            bar_read: ToRead::new(cx),
            asking_read: ToRead::new(cx),
            whole,
            run_at: Spot::default(),
            menu_at: Spot::default(),
            _board_events: board_events,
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
            self.sheet = Sheet::None;
            self.asking = None;
            self.in_flight.clear();
            self.refused = Refused::OverTheBoard;
            self.part_gone = None;
            self.shown = None;
            self.suggested = None;
            self.fresh.clear();
            self.looking.clear();
            self.menu_open = false;
            self.renaming = false;
            self.happened = None;
            self.to_refusal.set(false);
            self.running.start_over();
            self.drawn = run_view::Drawn::default();
            self.board.update(cx, BoardView::start_over);
            self.title.clear();
        }
        self.problem = None;
        self.when_open = WhenOpen::Nothing;
        self.wanted = Some(id);
        self.zone = zone.clone();
        self.stage = if self.follow(desk, News::Changed, cx) {
            Stage::Open
        } else if sent {
            Stage::Opening
        } else {
            Stage::Failed(NOT_READY.to_owned())
        };
        self.list_runs(cx);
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
        if matches!(self.drawn, run_view::Drawn::Past { .. }) {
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
        self.sheet = Sheet::None;
        self.asking = None;
        self.suggested = None;
        self.fresh.clear();
        self.in_flight.clear();
        self.refused = Refused::OverTheBoard;
        self.part_gone = None;
        self.looking.clear();
        self.editor.update(cx, StepEditor::shut);
        self.menu_open = false;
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
                self.switch_if_open(cx);
            }
            DeskEvent::Changed {
                view, change, by, ..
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
                self.refused = Refused::OverTheBoard;
                let from_editor = answered.as_ref().is_some_and(|sent| sent.from_editor);
                let news = if from_editor {
                    News::EditorsChange
                } else {
                    News::Changed
                };
                self.running.forget_refusal();
                self.note_what_is_new(view, *by, cx);
                self.follow(desk, news, cx);
                // One the helper made to a workflow that stands already. While it
                // builds one, the cards say enough.
                let by_the_helper = (*change, *by) == (ChangeKind::Edited, Proposer::Helper)
                    && !self.is_being_built();
                let mut said = match (change, by) {
                    // A person's own change is on the board as they make it.
                    (ChangeKind::Edited, _) => {
                        by_the_helper.then(|| "Sovra changed this.".to_owned())
                    }
                    (ChangeKind::Undone, _) => Some("Undone.".to_owned()),
                    (ChangeKind::Redone, _) => Some("Done again.".to_owned()),
                    (ChangeKind::VersionKept { version }, _) => {
                        Some(format!("Kept as version {}.", u64::from(*version) + 1))
                    }
                    (ChangeKind::Restored { version }, _) => Some(format!(
                        "Version {} is back. What you had before is kept as a version too.",
                        u64::from(*version) + 1
                    )),
                };
                // The person knows about the step they took out themselves.
                if let Some(gone) = self.part_gone.take().filter(|_| !own) {
                    said = Some(match said {
                        Some(said) => format!("{said} {gone}"),
                        None => format!("Sovra changed this. {gone}"),
                    });
                }
                if let Some(said) = said {
                    self.say(said, by_the_helper, cx);
                }
                if let Some(step) = answered.and_then(|sent| sent.adds)
                    && self.editor.read(cx).subject() == Some(&EditorSubject::Step(step.clone()))
                {
                    // The new card is open already, with what it still needs. A
                    // person who has gone on to another one since is left there.
                    self.board
                        .update(cx, |board, cx| board.show_step(&step, cx));
                }
                // A press that waited for this to be saved.
                self.send_press(view.hash, cx);
            }
            DeskEvent::ProposalWaiting { view, .. } if about(&view.id) => {
                self.follow(desk, News::Same, cx);
            }
            DeskEvent::ProposalSettled { view, outcome, .. } if about(&view.id) => {
                self.problem = None;
                self.follow(desk, News::Changed, cx);
                let mut said = match outcome {
                    Settled::Accepted => "Kept.".to_owned(),
                    Settled::Declined => "The workflow is as it was.".to_owned(),
                    Settled::NoLongerFits { reason } => format!(
                        "A change Sovra's helper suggested no longer fits this workflow, so it \
                         was taken away. {reason}"
                    ),
                };
                if let Some(gone) = self.part_gone.take() {
                    said.push(' ');
                    said.push_str(gone);
                }
                self.say(said, false, cx);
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
            DeskEvent::TurnedOn { view }
            | DeskEvent::TurnedOff { view }
            | DeskEvent::PutToUse { view }
                if about(&view.id) =>
            {
                self.problem = None;
                self.running.forget_refusal();
                self.follow(desk, News::Same, cx);
            }
            DeskEvent::Refused {
                id: Some(id),
                refusal,
                ..
            } if about(id) => {
                // Whatever was tried is not so: the board shows the workflow as
                // it is.
                self.asking = None;
                if let (Asked::TurnOn, Some(new), Some(read)) =
                    (refusal.asked, &refusal.new_to_agree, self.shown)
                {
                    // All that is missing is the person's yes.
                    let new = new.clone();
                    self.ask_first(Asking::Switch { read, new }, cx);
                    return Seen::Nothing;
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
                        Refused::OnTheCard
                    } else {
                        Refused::OverTheBoard
                    };
                } else {
                    self.refused = Refused::OverTheBoard;
                }
                self.follow(desk, News::Same, cx);
                if self.refused == Refused::OverTheBoard {
                    // The card brings the reason itself into view.
                    self.to_refusal.set(true);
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

    /// The connected apps, for what else names them.
    pub(crate) fn apps(&self) -> Rc<WorkflowApps> {
        self.apps.clone()
    }

    /// The switch was turned on away from here, and something has to be
    /// agreed to or filled in first. It goes on here once the workflow is.
    pub(crate) fn switch_on_here(&mut self, cx: &mut Context<Self>) {
        self.when_open = WhenOpen::SwitchOn;
        self.switch_if_open(cx);
    }

    fn switch_if_open(&mut self, cx: &mut Context<Self>) {
        if self.when_open == WhenOpen::Nothing {
            return;
        }
        let pane = cx.weak_entity();
        // The workflow is read through the shell, which is busy until then.
        cx.defer(move |cx| {
            pane.update(cx, |pane, cx| {
                let Some(read) = pane.open_view(cx).map(|view| view.hash) else {
                    return;
                };
                pane.when_open = WhenOpen::Nothing;
                pane.turn_on(read, false, cx);
            })
            .ok();
        });
    }

    /// Something that was asked for here, and is not the desk's to answer,
    /// could not be done.
    pub(crate) fn could_not(&mut self, why: String, cx: &mut Context<Self>) {
        self.problem = Some(why);
        self.to_refusal.set(true);
        cx.notify();
    }

    fn gone(&mut self, cx: &mut Context<Self>) -> Seen {
        let title = std::mem::take(&mut self.title);
        self.clear(cx);
        Seen::Gone(title)
    }

    /// Draws the open workflow as the desk has it, and drops what the pane held
    /// about steps that are no longer there. The step editor is given the
    /// workflow again when `news` says it may have changed. Returns whether the
    /// desk has this pane's workflow open.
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
        if let Sheet::Versions {
            restore: Some(version),
            looked_into,
        } = self.sheet
            && !view.versions.iter().any(|row| row.version == version)
        {
            self.sheet = Sheet::Versions {
                restore: None,
                looked_into,
            };
        }
        if let Some(asking) = &self.asking {
            let answered =
                matches!(asking, Asking::TryReads { .. }) && view.ask_before_try.is_empty();
            if answered {
                self.asking = None;
            } else if asking.read() != view.hash {
                // It is not the workflow the person was asked about any more.
                self.look_again(cx);
            }
        }
        let zone = self.zone.clone();
        let unfinished = self.unfinished.remove(&view.id);
        let there = |step: &StepId| view.definition.find(step).is_some();
        let in_flight = &self.in_flight;
        let on_its_way = |step: &StepId| {
            in_flight
                .iter()
                .any(|sent| sent.adds.as_ref() == Some(step))
        };
        let gone = self.editor.update(cx, |editor, cx| {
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
            self.keyboard = Some(Keyboard::Board);
        }
        // An older run that is looked at stays where it is: it shows the
        // workflow it was made from.
        if !matches!(self.drawn, run_view::Drawn::Past { .. }) {
            self.draw_working(view, cx);
        }
        true
    }

    /// What `by` made new or changed, until the next press. A person knows what
    /// they did themselves, and a workflow that is being made is new all over:
    /// then only the card that came last is marked.
    fn note_what_is_new(&mut self, now: &WorkflowView, by: Proposer, cx: &App) {
        if by == Proposer::Person {
            self.fresh.clear();
            return;
        }
        let before = self.editor.read(cx).workflow();
        if before.id != now.id {
            return;
        }
        let new = run_view::what_is_new(before, &now.definition);
        if self.is_being_built() || before.steps.is_empty() {
            self.fresh.clear();
        }
        self.fresh.extend(new);
    }

    /// Says something for a moment over the foot of the board.
    fn say(&mut self, words: impl Into<String>, undo: bool, cx: &mut Context<Self>) {
        self.happened = Some(Said {
            words: words.into(),
            undo,
        });
        self.happened_for = Some(cx.spawn(async move |pane, cx| {
            cx.background_executor().timer(SAID_FOR).await;
            // The pane may be gone by then, and what it said with it.
            let _ = pane.update(cx, |pane, cx| {
                pane.happened = None;
                cx.notify();
            });
        }));
        cx.notify();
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
                self.make_way(cx);
            } else {
                self.board.update(cx, BoardView::no_more_come);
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

    /// Makes a change the person asked for. The board shows it at once, so a
    /// card that was let go does not jump back while the change is being
    /// saved. The desk still decides: its answer draws the board again, and a
    /// refusal puts everything back. `from_editor` is whether it was made on
    /// the open card, which is where a refusal is then shown.
    fn edit(&mut self, edits: Vec<Edit>, from_editor: bool, cx: &mut Context<Self>) {
        let Some(view) = self.open_view(cx) else {
            if from_editor {
                self.editor.update(cx, StepEditor::not_sent);
            }
            return;
        };
        let adds = match edits.first() {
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
                applied
            });
        self.problem = None;
        self.refused = Refused::OverTheBoard;
        self.fresh.clear();
        self.leave_ended_run(cx);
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
        if let Some(applied) = ahead.filter(|_| self.drawn.is_working()) {
            self.lay_out(&applied.definition, &applied.report, cx);
        }
    }

    fn board_event(&mut self, event: &BoardEvent, cx: &mut Context<Self>) {
        self.fresh.clear();
        self.menu_open = false;
        self.asking = None;
        match event {
            BoardEvent::Open(subject) => self.open_editor(subject.clone(), cx),
            BoardEvent::Close => self.editor.update(cx, StepEditor::request_close),
            BoardEvent::Edits(edits) => self.edit(edits.clone(), false, cx),
            BoardEvent::Answer(_) => self.go_to_the_question(cx),
            BoardEvent::Remove {
                edits,
                title,
                inside,
            } => {
                self.edit(edits.clone(), false, cx);
                let inside = match inside {
                    0 => String::new(),
                    1 => " and the step inside it".to_owned(),
                    more => format!(" and the {more} steps inside it"),
                };
                self.say(
                    format!("Removed \u{201c}{title}\u{201d}{inside}."),
                    true,
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn open_sheet(&mut self, sheet: Sheet, cx: &mut Context<Self>) {
        self.running.stay();
        self.sheet = sheet;
        self.asking = None;
        self.menu_open = false;
        self.renaming = false;
        self.keyboard = Some(Keyboard::Sheet);
        self.scroll.set_offset(gpui_kit::Point::default());
        cx.notify();
    }

    fn close_sheet(&mut self, cx: &mut Context<Self>) {
        self.keyboard = Some(Keyboard::Board);
        self.sheet = Sheet::None;
        cx.notify();
    }

    /// Escape: closes the innermost thing that is open. Returns whether
    /// there was one.
    fn back_out(&mut self, cx: &mut Context<Self>) -> bool {
        if self.renaming {
            self.renaming = false;
            self.keyboard = Some(Keyboard::Pane);
        } else if self.asking.take().is_some() {
            self.keyboard = Some(Keyboard::Pane);
        } else if self.menu_open {
            self.menu_open = false;
            self.keyboard = Some(Keyboard::Pane);
        } else if self.sheet != Sheet::None {
            self.close_sheet(cx);
        } else if self.drawn.is_working() && self.editor.read(cx).subject().is_some() {
            // The card closes what is open inside it first, saves what can be
            // saved, and asks before it drops anything typed.
            let inside = self.editor.update(cx, StepEditor::step_back);
            if !inside {
                self.editor.update(cx, StepEditor::request_close);
            }
        } else if self.running.shown.is_some() && self.looking_at_the_past() {
            // Back to the workflow as it is now, as its button says. The run the person
            // has just had stays on the cards: it is theirs to look at.
            self.leave_run(cx);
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
        self.menu_open = false;
        self.keyboard = Some(Keyboard::Name);
        cx.notify();
    }

    fn commit_name(&mut self, cx: &mut Context<Self>) {
        if !self.renaming {
            return;
        }
        let typed = self.name_input.read(cx).value().trim().to_owned();
        self.renaming = false;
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

    /// The switch was turned on. What is new to the person is shown first, and
    /// they are asked once: `agreed` is whether they said yes to it.
    fn turn_on(&mut self, read: DefinitionHash, agreed: bool, cx: &mut Context<Self>) {
        let Some(view) = self.open_view(cx) else {
            return;
        };
        if view.hash != read {
            self.look_again(cx);
            return;
        }
        if view.report.errors().next().is_some() {
            self.go_to_what_is_left(cx);
            return;
        }
        let id = view.id.clone();
        let new = view.new_to_agree.clone().filter(|_| !agreed);
        self.problem = None;
        if let Some(new) = new {
            self.ask_first(Asking::Switch { read, new }, cx);
            return;
        }
        self.asking = None;
        let by = self.person_at(cx);
        self.send(
            DeskCommand::TurnOn {
                id,
                seen: read,
                agreed,
                by,
            },
            cx,
        );
    }

    /// **Make it live**: runs start with the workflow as it is on the board. The
    /// person read what is new beside the button.
    fn make_it_live(&mut self, read: DefinitionHash, cx: &mut Context<Self>) {
        let Some(view) = self.open_view(cx) else {
            return;
        };
        if view.hash != read {
            self.look_again(cx);
            return;
        }
        let id = view.id.clone();
        self.problem = None;
        let by = self.person_at(cx);
        self.send(
            DeskCommand::PutToUse {
                id,
                seen: read,
                agreed: true,
                chat: None,
                by,
            },
            cx,
        );
    }

    /// Opens the question under **Run**.
    fn ask_first(&mut self, asking: Asking, cx: &mut Context<Self>) {
        self.asking = Some(asking);
        self.menu_open = false;
        self.keyboard = Some(Keyboard::Asking);
        cx.notify();
    }

    /// The workflow is not the one the person read when they pressed yes.
    /// Nothing is done. What they were reading is put away, or drawn again as
    /// it is now, and a line says to look again.
    fn look_again(&mut self, cx: &mut Context<Self>) {
        self.asking = None;
        self.suggested = None;
        self.problem = Some(LOOK_AGAIN.to_owned());
        cx.notify();
    }

    /// The person says yes to the suggestion `proposal`. It counts only when
    /// the workflow is the one the suggestion was shown beside.
    fn accept(&mut self, proposal: ProposalId, cx: &mut Context<Self>) {
        let Some(now) = self.open_view(cx).map(|view| view.hash) else {
            return;
        };
        if self.suggested != Some((proposal, now)) {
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

    /// Takes back the last change.
    fn undo(&mut self, cx: &mut Context<Self>) {
        self.happened = None;
        self.ask(|id| DeskCommand::Undo { id }, cx);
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
            Some(Keyboard::Asking) => self.asking_focus.focus(window, cx),
            Some(Keyboard::Menu) => self.menu_focus.focus(window, cx),
            Some(Keyboard::Pane) => self.focus.focus(window, cx),
            Some(Keyboard::Board) => self.board.read(cx).focus_handle(cx).focus(window, cx),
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

    /// Everything under the header: what has to be said first, and the board; or
    /// the sheet that is open, in their place.
    fn body(&self, view: Option<&WorkflowView>, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = design::tokens(cx);
        let Some(view) = view else {
            return vec![if self.build_shown(cx).is_some() {
                // It has no workflow yet while the helper is about to begin.
                self.first_steps(cx)
            } else {
                self.opening(cx)
            }];
        };
        if self.sheet != Sheet::None {
            return vec![
                div()
                    .id("workflow-sheet")
                    .test_support()
                    .role(Role::ScrollView)
                    .aria_label("Workflow")
                    .w_full()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(self.sheet(view, cx))
                    .map(|area| design::follows_keyboard(&self.scroll, area))
                    .into_any_element(),
            ];
        }
        // The helper has made the workflow, and nothing in it yet.
        let begins = view.definition.steps.is_empty()
            && self.is_being_built()
            && self.build_shown(cx).is_some();
        let mut parts = Vec::new();
        let asks = self.questions(cx);
        let is_asked = asks.is_some();
        parts.extend(asks);
        parts.extend(self.notices(view, cx));
        if begins {
            parts.push(self.first_steps(cx));
            return parts;
        }
        // Where there is room for little else, one thing is asked at a time.
        let waiting = self
            .waiting_change(view, cx)
            .filter(|_| !(self.is_tight() && self.has_a_question(cx)));
        let least = t.board.board_least;
        let goes_on = self
            .runs(cx)
            .and_then(|runs| self.shown_in(runs))
            .is_some_and(|run| run.in_progress);
        parts.push(
            div()
                .relative()
                .w_full()
                .flex_1()
                .min_w_0()
                // With hardly room for one step nothing is promised to it: what
                // waits for an answer over or under it stays in the window.
                // Half of it is, while a run goes on and nothing waits: the
                // steps are what the person watches then.
                .min_h(if !self.is_tight() {
                    least
                } else if goes_on && waiting.is_none() && !is_asked {
                    least * 0.5
                } else {
                    gpui_kit::rems(0.)
                })
                .child(self.board.clone())
                .children(self.said_now(cx))
                .into_any_element(),
        );
        parts.extend(waiting);
        parts
    }
}

impl Render for WorkflowPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        super::redraws::note(super::redraws::Built::Pane);
        self.settle_drawing(cx);
        self.place_keyboard(window, cx);
        let this = &*self;
        let cx = &*cx;
        let t = design::tokens(cx);
        let view = this.open_view(cx).filter(|_| this.stage == Stage::Open);
        let header = this.header(view, cx);
        let body = this.body(view, cx);
        let asking = view.and_then(|view| this.asked_first(view, window, cx));
        let menu = view.and_then(|view| this.menu(view, window, cx));
        v_flex()
            .id("workflow-pane")
            .test_support()
            .role(Role::Group)
            .aria_label("Workflow")
            .track_focus(&this.focus)
            // Holds the keyboard for the pane's own keys without being a stop.
            .tab_stop(false)
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(t.board.canvas)
            // A soft light at the top, behind everything.
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(t.board.glow_height)
                    .bg(t.board.glow),
            )
            .child(this.whole.probe())
            .child(design::width_probe(cx, |pane: &mut Self| {
                &mut pane.width_class
            }))
            .child(design::narrow_pane_probe(cx, |pane: &mut Self| {
                &mut pane.reading.narrow
            }))
            .child(design::low_pane_probe(cx, |pane: &mut Self| {
                &mut pane.reading.low
            }))
            .on_key_down(cx.listener(|pane, event: &KeyDownEvent, _, cx| {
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
                // A name being typed has its own Undo.
                if pane.renaming || !pane.drawn.is_working() || held.alt || !held.secondary(cx) {
                    return;
                }
                let can = pane
                    .open_view(cx)
                    .map(|view| (view.can_undo, view.can_redo));
                match (key, held.shift, can) {
                    ("z", false, Some((true, _))) => {
                        pane.undo(cx);
                        cx.stop_propagation();
                    }
                    ("z", true, Some((_, true))) | ("y", false, Some((_, true))) => {
                        pane.ask(|id| DeskCommand::Redo { id }, cx);
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }))
            .child(header)
            .children(body)
            .children(this.foot(cx))
            .children(asking)
            .children(menu)
    }
}

impl Shell {
    /// Opens a workflow: its own chat, with the workflow beside it as a
    /// picture, what it can do, its versions and its switch.
    pub(crate) fn open_workflow(&mut self, id: WorkflowId, cx: &mut Context<Self>) {
        self.select_tab(sovra_core::NavTab::Chat, cx);
        self.open_workflow_chat(&id, cx);
        self.open_workflow_here(id, cx);
    }

    /// The same beside the chat the person is in.
    pub(crate) fn open_workflow_here(&mut self, id: WorkflowId, cx: &mut Context<Self>) {
        // The person pressed its row, so the keyboard goes to the workflow.
        self.side.ask(SidePane::Workflow);
        if self.workflow_pane.read(cx).wanted() != Some(&id) {
            // What is kept about runs is about the workflow that was open.
            self.state.workflow_runs.close_run();
            self.state.workflow_runs.close_runs();
        }
        // The person opens it to work on it.
        self.not_about = None;
        self.went_back = None;
        // What the person opens takes the place of a build in the same chat.
        self.workflows.builds.put_away(&self.state.session_id);
        let sent = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::WorkflowDesk(DeskCommand::Open { id: id.clone() }))
            .is_ok();
        let zone = self.state.local_zone_or_utc();
        let desk = &self.state.workflow_desk;
        // The chat that is open now is the one the pane sits beside.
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
        if !self.workflow_pane.update(cx, WorkflowPane::may_leave) {
            return;
        }
        // Where it covers the chat they have to leave it to write, and what they write
        // there is still about it. Beside the chat they are done with it.
        let went_back = (!self.side.docked()).then(|| {
            let pane = self.workflow_pane.read(cx);
            super::WentBack {
                chat: pane.beside().to_owned(),
                workflow: pane.wanted().cloned(),
            }
        });
        let not_about = self.not_about.take().filter(|_| went_back.is_some());
        self.close_workflow(cx);
        self.not_about = not_about;
        self.went_back = went_back;
    }

    /// Puts the workflow away at once. Every change was saved when it was
    /// made. Text that was not is asked about before
    /// ([`Self::leave_workflow`]).
    pub(crate) fn close_workflow(&mut self, cx: &mut Context<Self>) {
        let beside = self.workflow_pane.read(cx).beside().to_owned();
        self.workflows.builds.put_away(&beside);
        self.not_about = None;
        self.went_back = None;
        self.state.workflow_desk.close();
        self.state.workflow_runs.close_run();
        self.state.workflow_runs.close_runs();
        self.side.close(SidePane::Workflow);
        self.workflow_pane.update(cx, WorkflowPane::clear);
        cx.notify();
    }

    /// The pane, when a workflow is open beside the chat on screen, or is being
    /// built for it. Another chat does not show it; it is there again when the
    /// person is back in the chat it was opened beside.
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
