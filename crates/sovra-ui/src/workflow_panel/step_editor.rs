//! The step editor: where a person fills in one step of a workflow, what
//! starts it, or its limits.
//!
//! It is given a workflow and shows one part of it. It keeps only what a
//! person is in the middle of: text typed and not yet saved, a list that is
//! open, the last reason a change was refused. It never changes a workflow.
//! What the person did is reported as a [`StepEditorEvent`] carrying checked
//! edits, and the page that owns the editor makes them and hands back the new
//! workflow, or the reason they were refused.
//!
//! One event is one deliberate change: leaving a field or pressing Enter in
//! it, pressing a choice, picking from a list. Typing alone reports nothing.
//! Text that is typed and not saved is kept for each field until the editor
//! is closed, so opening another step and coming back loses nothing. Only a
//! choice that takes a box away takes along what was typed in it ([`boxes`]).

mod boxes;
mod edits;
mod in_apps;
mod kinds;
mod moments;
mod parts;
mod start;

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, Role, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _,
    Window, div,
};
use sovra_core::mcp::McpCommand;
use sovra_core::workflow_desk::DeskRefusal;
use sovra_core::workflows::{
    Definition, Edit, EffectClass, Finding, FindingKind, Part, RefusalKind, Report, Shape, Slot,
    Step, StepId, TextRule, Value, apply_edits, connected_tool, sentences,
};
use sovra_core::{LocalZone, Timestamp};

use super::apps::WorkflowApps;
use super::fixes::{Clock, Fix, asks_the_app, the_question, with_a_question};
use super::parts::shown;
use super::step_words::{
    NewStep, SpanUnit, finding_look, kind_icon, kind_of, new_step, wrapping_button,
};
use super::words::{has_hidden, visible};
use crate::design::{self, Sight, SovraStyled as _, Surface, TextRole, WidthClass};
pub(super) use edits::typed_value;
use in_apps::InOther;
use parts::Owner;

/// What the person did in the editor. The editor has changed nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepEditorEvent {
    /// Make these edits, as one change.
    Edits(Vec<Edit>),
    /// The person is done here.
    Close,
    /// The person is done with the whole workflow, and nothing they typed is
    /// waiting any more ([`StepEditor::request_leave`]).
    Leave,
    /// It asks, over the fields, about text that would be lost. The person may
    /// have pressed at the end of a long step, so the question has to be
    /// brought into view.
    Asks,
    /// Let the person choose a folder for this input of this step, then call
    /// [`StepEditor::folder_picked`] with where it is, or
    /// [`StepEditor::folder_window_failed`] when no folder window can open.
    PickFolder { step: StepId, input: String },
    /// The person wants to choose a file, and with it the folder it is in.
    /// Open the computer's own file window, then call
    /// [`StepEditor::file_picked`] with both, or answer as for a folder.
    PickFile {
        step: StepId,
        /// The input for the folder.
        folder: String,
        /// The input for the file's name.
        file: String,
    },
    /// The person typed where a folder is, because the folder window could
    /// not open. Call [`StepEditor::folder_picked`] with the location, as for
    /// a folder that was chosen.
    FolderTyped {
        step: StepId,
        input: String,
        location: String,
    },
    /// Something said here is put right in another part: open that one.
    GoTo(EditorSubject),
    /// Ask this of a connected app, or connect one, as the Connections page does. What
    /// comes of it is told with [`StepEditor::set_apps`].
    AskApp(McpCommand),
    /// The person needs the page where apps are connected.
    OpenConnections,
}

/// What the editor shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorSubject {
    /// One step, to fill in.
    Step(StepId),
    /// What starts the workflow.
    When,
    /// What starts the workflow, with its limits opened.
    Limits,
    /// A step that is not there yet: the person chooses what it does, and it
    /// goes into this gap.
    NewStep(Slot),
}

/// One thing a person fills in or presses. A refusal and a note that text is
/// not saved yet are shown beside the one they are about.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum FieldId {
    /// What the step does.
    Action,
    ActionSearch,
    /// How one input of an action is given, and everything about it that is
    /// not typed: a switch, a folder, an earlier result.
    How(String),
    /// The typed value of an input.
    Typed(String),
    /// Where a folder is, typed because the folder window could not open.
    Folder(String),
    /// The question of an input left for later.
    Ask(String),
    /// One run of words in text that holds earlier results.
    Words(Owner, usize),
    /// The earlier results in such text.
    Pieces(Owner),
    SourceSearch,
    AnswerKind,
    Choice(usize),
    FormLabel(usize),
    Who,
    WhoName,
    Expires,
    Expiry,
    ElseName,
    ElseExpires,
    LookAt,
    Compare,
    CompareValue,
    OneOf(usize),
    WaitKind,
    WaitFor,
    WaitUntil,
    WaitLimit,
    /// The time of day of a date and a time, in a box of its own.
    AtTime,
    StartKind,
    Clock,
    Every,
    OnceAt,
    Limit(start::Limit),
    /// What happens when the workflow is due while it is still running.
    Overlap,
    Label,
    Note,
    Remove,
}

impl FieldId {
    /// The stable name of the control on screen.
    pub(super) fn dom(&self) -> String {
        match self {
            Self::Action => "workflow-step-action".to_owned(),
            Self::ActionSearch => "workflow-step-action-search".to_owned(),
            Self::How(input) => format!("workflow-step-how-{input}"),
            Self::Typed(input) => format!("workflow-step-input-{input}"),
            Self::Folder(input) => format!("workflow-step-folder-input-{input}"),
            Self::Ask(input) => format!("workflow-step-ask-{input}"),
            Self::Words(owner, at) => format!("workflow-step-{}-words-{at}", owner.dom()),
            Self::Pieces(owner) => format!("workflow-step-{}-pieces", owner.dom()),
            Self::SourceSearch => "workflow-step-source-search".to_owned(),
            Self::AnswerKind => "workflow-step-answer".to_owned(),
            Self::Choice(at) => format!("workflow-step-choice-{at}"),
            Self::FormLabel(at) => format!("workflow-step-detail-label-{at}"),
            Self::Who => "workflow-step-who".to_owned(),
            Self::WhoName => "workflow-step-who-name".to_owned(),
            Self::Expires => "workflow-step-expires".to_owned(),
            Self::Expiry => "workflow-step-expiry".to_owned(),
            Self::ElseName => "workflow-step-else-name".to_owned(),
            Self::ElseExpires => "workflow-step-else-expires".to_owned(),
            Self::LookAt => "workflow-step-look-at".to_owned(),
            Self::Compare => "workflow-step-compare".to_owned(),
            Self::CompareValue => "workflow-step-compare-value".to_owned(),
            Self::OneOf(at) => format!("workflow-step-one-of-{at}"),
            Self::WaitKind => "workflow-step-wait-kind".to_owned(),
            Self::WaitFor => "workflow-step-wait-for".to_owned(),
            Self::WaitUntil => "workflow-step-wait-until".to_owned(),
            Self::WaitLimit => "workflow-step-wait-limit".to_owned(),
            Self::AtTime => "workflow-step-at-time".to_owned(),
            Self::StartKind => "workflow-step-start".to_owned(),
            Self::Clock => "workflow-step-clock".to_owned(),
            Self::Every => "workflow-step-every".to_owned(),
            Self::OnceAt => "workflow-step-once-at".to_owned(),
            Self::Limit(limit) => format!("workflow-step-limit-{}", limit.key()),
            Self::Overlap => "workflow-step-overlap".to_owned(),
            Self::Label => "workflow-step-label".to_owned(),
            Self::Note => "workflow-step-note".to_owned(),
            Self::Remove => "workflow-step-remove".to_owned(),
        }
    }

    /// Whether the field is one of several that are numbered by where they
    /// stand, so that adding or removing one moves the others.
    const fn is_numbered(&self) -> bool {
        matches!(
            self,
            Self::Words(..) | Self::Choice(_) | Self::FormLabel(_) | Self::OneOf(_)
        )
    }
}

/// A list that is open for choosing from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Picker {
    /// An earlier result to give to this input whole.
    Fill(String),
    /// An earlier result to put into this text.
    Piece(Owner),
    /// An earlier result for an **If** to look at.
    LookAt,
}

/// How a person chose to give an input, before there is anything to save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum How {
    Type,
    Earlier,
    Text,
    Later,
}

/// How tall the editor is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorHeight {
    /// As tall as the room it is given: what does not fit scrolls inside it.
    Fills,
    /// As tall as what it shows: whatever holds it scrolls. For a place that
    /// already scrolls as one, so that nothing scrolls inside something that
    /// scrolls.
    Grows,
}

/// Where the editor is with a press of Close.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Closing {
    No,
    /// There is text that is not saved: the person is asked.
    Asking,
    /// A change is being saved: the editor closes once it is.
    Saving,
}

/// What a press of Close was for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Closes {
    /// This part of the workflow.
    Part,
    /// The whole workflow, and the editor with it.
    Workflow,
}

/// Whether the computer's own folder window is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderWindow {
    Open,
    Closed,
}

/// A box to type in: of one line, or of several for a list and for what is written in an
/// app's own form.
#[derive(Clone)]
pub(super) enum TextBox {
    Line(Entity<InputState>),
    Lines(Entity<TextareaState>),
}

impl TextBox {
    fn text(&self, cx: &App) -> String {
        match self {
            Self::Line(input) => input.read(cx).value().to_string(),
            Self::Lines(input) => input.read(cx).value().to_string(),
        }
    }

    fn set(&self, text: String, window: &mut Window, cx: &mut App) {
        match self {
            Self::Line(input) => input.update(cx, |input, cx| input.set_value(text, window, cx)),
            Self::Lines(input) => input.update(cx, |input, cx| input.set_value(text, window, cx)),
        }
    }

    fn draw(&self, id: SharedString, name: SharedString) -> AnyElement {
        match self {
            Self::Line(input) => Input::new(input).id(id).aria_label(name).into_any_element(),
            Self::Lines(input) => div()
                .id(id)
                .test_support()
                .w_full()
                .min_w_0()
                .child(Textarea::new(input).aria_label(name))
                .into_any_element(),
        }
    }
}

/// One text box and what the workflow holds for it.
struct Field {
    input: TextBox,
    /// What the workflow holds, as this box writes it.
    accepted: String,
    /// The whole of what the workflow holds, when the box cannot show all of
    /// it as it is.
    unseen: Option<String>,
    _events: Subscription,
}

/// Why the last change was not made, and where it was made from.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Refused {
    subject: String,
    field: Option<FieldId>,
    reason: SharedString,
    fix: Option<SharedString>,
    /// The same change with the question it needs before it, when that is all
    /// it takes.
    with_a_question: Option<Vec<Edit>>,
    /// It was drawn, and brought into view then.
    seen: bool,
}

type Key = (String, FieldId);

/// The inputs that have a field on screen, by the name they are saved under.
pub(super) type FieldNames = BTreeSet<String>;

/// The part a new step is chosen in, as a [`Key`] names it.
const NEW: &str = "new";

/// The key of the folder given to `input` of `step`.
fn folder_key(step: &StepId, input: &str) -> Key {
    (format!("step:{step}"), FieldId::How(input.to_owned()))
}

/// One change that was reported and is not answered yet.
struct Sent {
    /// The part of the workflow and the field it was made in.
    from: Key,
    /// What the text box held when it was sent, for a change that was typed.
    text: Option<String>,
    edits: Vec<Edit>,
}

/// Text that is typed and not saved.
struct Draft {
    text: String,
    /// What the workflow held for this box when the text was typed. `None`
    /// until the box is next drawn.
    over: Option<String>,
}

/// What a person typed about a workflow and did not save, kept while another
/// workflow is shown. See [`StepEditor::set_aside`].
pub struct Unfinished {
    subject: Option<EditorSubject>,
    drafts: HashMap<Key, Draft>,
    names: HashMap<Key, String>,
    typed_folders: HashSet<Key>,
}

/// What a person typed is theirs, so only how much there is is written out.
impl std::fmt::Debug for Unfinished {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Unfinished")
            .field("subject", &self.subject)
            .field("unsaved", &self.drafts.len())
            .finish_non_exhaustive()
    }
}

/// `text` with every line break, and the room around it, as one space.
fn on_one_line(text: &str) -> Cow<'_, str> {
    if !text.contains(['\n', '\r']) {
        return Cow::Borrowed(text);
    }
    let lines: Vec<&str> = text
        .split(['\n', '\r'])
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    Cow::Owned(lines.join(" "))
}

/// The start of `text`, for naming it inside a sentence.
fn shortened(text: &str) -> String {
    shortened_to(text, 60)
}

/// The first `most` letters of `text`, on one line.
fn shortened_to(text: &str, most: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= most {
        return line;
    }
    let start: String = line.chars().take(most).collect();
    format!("{}…", start.trim_end())
}

/// Where one folder input is with a folder that was chosen or typed.
enum Look {
    /// It is being looked for on the disk.
    Looking { typed: Option<String> },
    /// It cannot be used. The same typed location is not looked for again
    /// just because the person leaves its box.
    Refused { typed: Option<String> },
}

/// The editor of one step, of what starts a workflow, or of its limits. See
/// the module documentation.
pub struct StepEditor {
    definition: Rc<Definition>,
    report: Rc<Report>,
    /// Everything a step can use, Sovra's own and the connected apps'.
    apps: Rc<WorkflowApps>,
    zone: LocalZone,
    now: Timestamp,
    /// The sentence of each step and its number, and the **When** line.
    words: HashMap<StepId, (String, String)>,
    when_words: String,
    subject: Option<EditorSubject>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// What scrolls around the editor: the pane.
    around: ScrollHandle,
    /// The list of actions and the list of earlier results scroll inside it.
    actions_scroll: ScrollHandle,
    sources_scroll: ScrollHandle,
    width_class: WidthClass,
    /// The text boxes of what is shown now.
    fields: HashMap<FieldId, Field>,
    /// Text typed and not saved, for every part the editor has shown since it
    /// was opened.
    drafts: HashMap<Key, Draft>,
    /// Why a field's text could not be used, found before anything was sent.
    problems: HashMap<Key, SharedString>,
    /// The changes reported and not answered yet, oldest first. The desk
    /// answers them in the order they were sent.
    sent: VecDeque<Sent>,
    /// The workflow with every change in `sent` made to it. The next change
    /// is built on this, so it never takes back one that is still on its way.
    ahead: Rc<Definition>,
    /// The boxes to fill in again from the workflow when they are next drawn.
    resync: HashSet<Key>,
    refused: Option<Refused>,
    /// What the last change did besides what was asked: which inputs a new
    /// action kept.
    notice: Option<SharedString>,
    picker: Option<Picker>,
    choosing_action: bool,
    /// Where the person is among the things a step can do in another app.
    in_other: InOther,
    how: HashMap<Key, How>,
    /// The inputs the person chose to leave for later, in this workflow. Any
    /// other blank opens ready to be filled in.
    left: HashSet<Key>,
    units: HashMap<Key, SpanUnit>,
    more: bool,
    /// The step that is being removed, while the editor asks about the steps
    /// under it.
    removing: bool,
    /// The step a person just chose to add, until the workflow holds it.
    adding: Option<(Slot, StepId)>,
    /// What each gap a step can go into is called, as the picture names it.
    places: Vec<(Slot, String)>,
    /// What each text box is called, for saying which one is not saved.
    names: HashMap<Key, String>,
    /// The folders whose location is typed, because the folder window could
    /// not open for them.
    typed_folders: HashSet<Key>,
    /// Each folder input whose folder is being looked for, or could not be
    /// used. Several can be looked for at once, each for its own input.
    looks: HashMap<Key, Look>,
    /// There is one folder window at a time.
    folder_window: FolderWindow,
    closing: Closing,
    closes: Closes,
    height: EditorHeight,
    /// The calendar beside the box for a date.
    day_picker: Option<moments::DayPicker>,
}

impl std::fmt::Debug for StepEditor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StepEditor")
            .field("subject", &self.subject)
            .field("unsaved", &self.drafts.len())
            .field("refused", &self.refused)
            .finish_non_exhaustive()
    }
}

impl EventEmitter<StepEditorEvent> for StepEditor {}

impl Focusable for StepEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl StepEditor {
    /// An editor that shows nothing yet. `apps` is the actions this
    /// Sovra has, the same one the workflow is checked against.
    pub fn new(apps: Rc<WorkflowApps>, cx: &mut Context<Self>) -> Self {
        let nothing = Rc::new(Definition::draft(
            sovra_core::workflows::WorkflowId::from("none"),
            "",
        ));
        Self {
            definition: nothing.clone(),
            ahead: nothing,
            report: Rc::new(Report::default()),
            apps,
            zone: LocalZone::utc(),
            now: Timestamp(0),
            words: HashMap::new(),
            when_words: String::new(),
            subject: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            around: ScrollHandle::new(),
            actions_scroll: ScrollHandle::new(),
            sources_scroll: ScrollHandle::new(),
            width_class: WidthClass::Expanded,
            fields: HashMap::new(),
            drafts: HashMap::new(),
            problems: HashMap::new(),
            sent: VecDeque::new(),
            resync: HashSet::new(),
            refused: None,
            notice: None,
            picker: None,
            choosing_action: false,
            in_other: InOther::new(cx),
            how: HashMap::new(),
            left: HashSet::new(),
            units: HashMap::new(),
            more: false,
            removing: false,
            adding: None,
            places: Vec::new(),
            names: HashMap::new(),
            typed_folders: HashSet::new(),
            looks: HashMap::new(),
            folder_window: FolderWindow::Closed,
            closing: Closing::No,
            closes: Closes::Part,
            height: EditorHeight::Fills,
            day_picker: None,
        }
    }

    /// Tells the editor what a step can use, when an app was connected, changed or
    /// taken away.
    pub fn set_apps(&mut self, apps: Rc<WorkflowApps>, cx: &mut Context<Self>) {
        let other_actions = !self.apps.has_the_actions_of(&apps);
        self.apps = apps;
        if other_actions {
            self.read_words();
            self.look_ahead();
        }
        if self.subject.is_some() {
            cx.notify();
        }
    }

    /// Tells the editor what scrolls around it.
    pub(super) fn lies_in(&mut self, around: ScrollHandle) {
        self.around = around;
    }

    /// How tall the editor is: as tall as its room, scrolling inside it
    /// (which it is to begin with), or as tall as what it shows.
    pub fn set_height(&mut self, height: EditorHeight, cx: &mut Context<Self>) {
        if self.height != height {
            self.height = height;
            cx.notify();
        }
    }

    /// Shows the workflow as it is now: its working copy and what the checker
    /// says about it (`WorkflowView::definition` and `report`). For every
    /// change that is not the answer to one this editor reported; for those
    /// there is [`Self::change_made`]. Text that is typed and not saved stays
    /// as it is, and so does what was sent and is not answered yet.
    pub fn set_workflow(
        &mut self,
        definition: &Definition,
        report: &Report,
        cx: &mut Context<Self>,
    ) {
        self.keep_typed(cx);
        self.definition = Rc::new(definition.clone());
        self.report = Rc::new(report.clone());
        self.read_words();
        self.look_ahead();
        self.refused = None;
        if let Some((_, step)) = &self.adding
            && self.definition.find(step).is_some()
        {
            self.adding = None;
        }
        // Close was pressed while something was being saved.
        if self.closing == Closing::Saving {
            self.finish(cx);
        }
        cx.notify();
    }

    /// The oldest change this editor reported and had no answer to was made,
    /// and this is the workflow with it. What was typed for that change counts
    /// as saved.
    pub fn change_made(
        &mut self,
        definition: &Definition,
        report: &Report,
        cx: &mut Context<Self>,
    ) {
        self.keep_typed(cx);
        let part = self.sent.pop_front().map(|sent| {
            let part = sent.from.0.clone();
            self.answered(sent.from, sent.text.as_deref());
            part
        });
        self.set_workflow(definition, report, cx);
        if let Some(part) = part {
            self.let_go_with_boxes(&part);
        }
    }

    /// The change made in `from` has its answer, so its box shows what the
    /// workflow holds, as the workflow writes it. Text the person has typed
    /// there since is newer than the answer, and is kept.
    fn answered(&mut self, from: Key, text: Option<&str>) {
        self.how.remove(&from);
        match self.drafts.get_mut(&from) {
            Some(draft) if text.is_some_and(|sent| sent != draft.text) => draft.over = None,
            Some(_) | None => {
                self.drafts.remove(&from);
                self.resync.insert(from);
            }
        }
    }

    /// Works out the workflow with everything that is sent and not answered
    /// made to it. A change that does not fit is left out: the desk will
    /// refuse it.
    fn look_ahead(&mut self) {
        self.ahead = self.definition.clone();
        for sent in &self.sent {
            if let Ok(applied) = apply_edits(&self.ahead, &sent.edits, self.apps.actions()) {
                self.ahead = Rc::new(applied.definition);
            }
        }
    }

    /// Notes what every box on screen holds now. A box is also read when it
    /// is drawn; this is for what happens between two frames.
    fn keep_typed(&mut self, cx: &App) {
        let subject = self.subject_key();
        for (field, known) in &self.fields {
            if matches!(field, FieldId::ActionSearch | FieldId::SourceSearch) {
                continue;
            }
            let key = (subject.clone(), field.clone());
            if self.resync.contains(&key) {
                continue;
            }
            let text = known.input.text(cx);
            if text == known.accepted {
                self.drafts.remove(&key);
            } else {
                let over = known.accepted.clone();
                self.drafts
                    .entry(key)
                    .and_modify(|draft| draft.text.clone_from(&text))
                    .or_insert(Draft {
                        text,
                        over: Some(over),
                    });
            }
        }
    }

    /// What each gap a step can go into is called, as the picture names it
    /// (`FlowScene::drop_targets`), so a new step says where it will go.
    pub fn set_places(&mut self, places: Vec<(Slot, String)>, cx: &mut Context<Self>) {
        if self.places != places {
            self.places = places;
            cx.notify();
        }
    }

    /// The person's time zone and the time now (`WorkspaceState::local_zone`
    /// and `now()`), for reading out when a workflow would next start and for
    /// a date and time a person types.
    pub fn set_clock(&mut self, zone: LocalZone, now: Timestamp, cx: &mut Context<Self>) {
        self.zone = zone;
        self.now = now;
        self.read_words();
        cx.notify();
    }

    fn read_words(&mut self) {
        self.words.clear();
        self.when_words.clear();
        for sentence in sentences(&self.definition, self.apps.actions(), &self.zone) {
            match (sentence.step, sentence.number) {
                (Some(step), Some(number)) => {
                    self.words.entry(step).or_insert((number, sentence.text));
                }
                (None, None) if self.when_words.is_empty() => self.when_words = sentence.text,
                (Some(_) | None, Some(_) | None) => {}
            }
        }
    }

    /// Shows another part of the workflow. Text typed in the part shown
    /// before is kept, and is there again when that part is shown again.
    pub fn edit(&mut self, subject: EditorSubject, cx: &mut Context<Self>) {
        if self.subject.as_ref() == Some(&subject) {
            return;
        }
        self.show_part(Some(subject), cx);
    }

    /// The part on screen is no longer in the workflow, so the editor stops
    /// showing it. What was typed in other parts is kept, and Close still
    /// asks about it.
    pub fn part_gone(&mut self, cx: &mut Context<Self>) {
        self.show_part(None, cx);
    }

    fn show_part(&mut self, subject: Option<EditorSubject>, cx: &mut Context<Self>) {
        // The boxes go with what was shown. What was typed in them stays in
        // `drafts`, and nothing is sent for a box that is taken away.
        self.keep_typed(cx);
        self.fields.clear();
        self.more = subject == Some(EditorSubject::Limits);
        self.subject = subject;
        self.picker = None;
        self.close_the_list();
        self.in_other.more_inputs = false;
        self.removing = false;
        self.notice = None;
        self.stay();
        self.scroll.set_offset(gpui_kit::Point::default());
        cx.notify();
    }

    /// Puts the list of what a step can do away, with whatever was open in it.
    fn close_the_list(&mut self) {
        self.choosing_action = false;
        self.in_other.close();
    }

    /// The editor is not closing, or no longer is.
    const fn stay(&mut self) {
        self.closing = Closing::No;
        self.closes = Closes::Part;
    }

    /// What the editor shows. `None` before [`Self::edit`] and after the
    /// person closes it.
    #[must_use]
    pub fn subject(&self) -> Option<&EditorSubject> {
        self.subject.as_ref()
    }

    /// Whether any text is typed and not saved, in any part of the workflow
    /// the editor has shown since it was opened.
    #[must_use]
    pub fn has_unsaved_text(&self) -> bool {
        !self.unsaved().is_empty()
    }

    /// The oldest change this editor reported and had no answer to was
    /// refused: shows why beside the field it was made in, and puts that
    /// field back to what the workflow holds. When the person has moved on to
    /// another part, the reason is shown over that part, saying what it is
    /// about, and is beside its field when they go back.
    pub fn show_refusal(&mut self, refusal: &DeskRefusal, cx: &mut Context<Self>) {
        // The person has to see why: a Close that was waiting no longer is.
        self.stay();
        self.keep_typed(cx);
        let refused = self.sent.pop_front();
        self.look_ahead();
        let with_a_question = refused.as_ref().and_then(|sent| {
            let step = refusal.steps.first()?;
            (refusal.kind == Some(RefusalKind::NeedsAskFirst))
                .then(|| with_a_question(&self.ahead, &self.apps, step, &sent.edits))?
        });
        let (subject, field) = match refused {
            Some(sent) => {
                // A new step that was refused is not coming: ask again what
                // it should do.
                let was_new = self.adding.as_ref().is_some_and(|(_, id)| {
                    sent.edits
                        .iter()
                        .any(|edit| matches!(edit, Edit::AddStep { step, .. } if step.id() == id))
                });
                if was_new {
                    self.choose_again();
                }
                self.answered(sent.from.clone(), sent.text.as_deref());
                (sent.from.0, Some(sent.from.1))
            }
            None => (self.subject_key(), None),
        };
        if subject != self.subject_key() {
            self.scroll.set_offset(gpui_kit::Point::default());
        }
        self.refused = Some(Refused {
            subject,
            field,
            reason: SharedString::from(refusal.reasons.join(" ")),
            fix: refusal.fix.clone().map(SharedString::from),
            with_a_question,
            seen: false,
        });
        self.notice = None;
        cx.notify();
    }

    /// Takes in where the reason of a refusal was drawn. It stands under the
    /// field that was changed, which can be far down in a long step, so what
    /// scrolls is moved by as little as shows it. Says whether it was.
    fn refusal_drawn(&mut self, sight: Sight) -> bool {
        let Some(refused) = self.refused.as_mut().filter(|refused| !refused.seen) else {
            return false;
        };
        refused.seen = true;
        let far = sight.into_view();
        let inside = match self.height {
            EditorHeight::Fills => design::scroll_by(&self.scroll, far),
            EditorHeight::Grows => Pixels::ZERO,
        };
        let outside = design::scroll_by(&self.around, far - inside);
        inside != Pixels::ZERO || outside != Pixels::ZERO
    }

    /// Makes the change that was refused, with the question it needs before it.
    fn add_the_question(&mut self, cx: &mut Context<Self>) {
        let Some(refused) = self.refused.take() else {
            return;
        };
        let Some(edits) = refused.with_a_question else {
            return;
        };
        let from = refused.field.unwrap_or(FieldId::Action);
        let says = Self::question_added(&edits);
        self.send_from((refused.subject, from), None, edits, cx);
        self.notice = says;
    }

    /// What is said when `edits` put a question before a step.
    fn question_added(edits: &[Edit]) -> Option<SharedString> {
        let asks = edits.iter().find_map(|edit| {
            if let Edit::AddStep {
                step: Step::AskMeFirst(asked),
                ..
            } = edit
                && let [Part::Text(asks)] = asked.question.0.as_slice()
            {
                Some(asks)
            } else {
                None
            }
        })?;
        Some(SharedString::from(format!(
            "An Ask me first was added before this step. It asks \u{201c}{asks}\u{201d} Open it \
             to write your own words."
        )))
    }

    /// Puts the question `step` needs directly before it, or opens the place it goes when
    /// Sovra cannot.
    fn ask_before(&mut self, step: &StepId, cx: &mut Context<Self>) {
        match the_question(&self.ahead, &self.apps, step) {
            Ok(edits) => {
                let says = Self::question_added(&edits);
                self.send(&FieldId::Action, edits, cx);
                self.notice = says;
            }
            Err(Some(place)) => cx.emit(StepEditorEvent::GoTo(place)),
            Err(None) => {}
        }
    }

    /// `edits` with the question in front that `step` needs once they are made, when it
    /// is one that changes something in a connected app. The list said that Sovra asks
    /// every time, so the question comes along and is not refused first.
    fn with_its_question(&self, step: &StepId, edits: Vec<Edit>) -> Vec<Edit> {
        let changes = edits.iter().any(|edit| {
            if let Edit::AddStep {
                step: Step::Do(new),
                ..
            }
            | Edit::ReplaceStep {
                with: Step::Do(new),
                ..
            } = edit
            {
                let facts = self.apps.actions().facts(&new.action);
                new.id == *step
                    && connected_tool(&new.action).is_some()
                    && facts.strictest_class(&new.inputs) == EffectClass::Final
            } else {
                false
            }
        });
        if !changes || apply_edits(&self.ahead, &edits, self.apps.actions()).is_ok() {
            return edits;
        }
        with_a_question(&self.ahead, &self.apps, step, &edits).unwrap_or(edits)
    }

    /// A step that was being added is not coming. The editor asks again what
    /// it should do, unless the person has gone on to another part.
    fn choose_again(&mut self) {
        if let Some((slot, step)) = self.adding.take()
            && self.step_id() == Some(&step)
        {
            self.subject = Some(EditorSubject::NewStep(slot));
            self.fields.clear();
        }
    }

    /// The folder a person chose after [`StepEditorEvent::PickFolder`], by its
    /// full location on this computer. A location the action cannot take is
    /// not sent on, and the reason is shown beside the input.
    pub fn folder_picked(
        &mut self,
        step: &StepId,
        input: &str,
        location: &str,
        cx: &mut Context<Self>,
    ) {
        self.picked(step, (input, location), None, cx);
    }

    /// The file a person chose after [`StepEditorEvent::PickFile`]: its name
    /// for the input `file.0`, and the folder it is in for `folder.0`. Both
    /// are given in one change, so Undo takes both back.
    pub fn file_picked(
        &mut self,
        step: &StepId,
        folder: (&str, &str),
        file: (&str, &str),
        cx: &mut Context<Self>,
    ) {
        self.picked(step, folder, Some(file), cx);
    }

    fn picked(
        &mut self,
        step: &StepId,
        (input, location): (&str, &str),
        file: Option<(&str, &str)>,
        cx: &mut Context<Self>,
    ) {
        let key = folder_key(step, input);
        let typed = match self.looks.remove(&key) {
            Some(Look::Looking { typed } | Look::Refused { typed }) => typed,
            None => None,
        };
        let built = edits::folder(&self.ahead, self.apps.actions(), step, input, location)
            .and_then(|mut edits| {
                if let Some((input, name)) = file {
                    edits.extend(edits::file(
                        &self.ahead,
                        self.apps.actions(),
                        step,
                        input,
                        name,
                    )?);
                }
                Ok(edits)
            });
        match built {
            Ok(edits) => {
                if let Some((input, _)) = file {
                    // The name that was chosen takes the place of one that was
                    // typed, or of another way to give it.
                    let how = FieldId::How(input.to_owned());
                    self.let_go(&key.0, &FieldId::Typed(input.to_owned()));
                    self.let_go(&key.0, &how);
                    self.how.remove(&(key.0.clone(), how.clone()));
                    self.left.remove(&(key.0.clone(), how));
                }
                // A box the location was typed in shows what the workflow
                // holds from here on, which may be written another way. One
                // that holds something else by now is left as it is.
                let typed_in = (key.0.clone(), FieldId::Folder(input.to_owned()));
                self.keep_typed(cx);
                self.answered(typed_in, typed.as_deref());
                self.send_from(key, None, edits, cx);
            }
            Err(why) => self.folder_unusable(key, typed, why, cx),
        }
    }

    /// The folder for `key` cannot be used, and `why` says so beside the
    /// input. The person has to see it, so a Close that was waiting no longer
    /// is. A step that is gone has no input to say anything beside.
    fn folder_unusable(
        &mut self,
        key: Key,
        typed: Option<String>,
        why: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        if self.is_there(&key.0) {
            self.stay();
            self.looks.insert(key.clone(), Look::Refused { typed });
            self.problems.insert(key, why.into());
        } else {
            self.looks.remove(&key);
            if self.closing == Closing::Saving {
                self.finish(cx);
            }
        }
        cx.notify();
    }

    /// What was typed for the folder `key` is about, when it was typed.
    fn typed_for(&self, key: &Key) -> Option<String> {
        match self.looks.get(key) {
            Some(Look::Looking { typed } | Look::Refused { typed }) => typed.clone(),
            None => None,
        }
    }

    /// Whether the folder at `location` is one this input can take at all,
    /// before anyone looks for it on the disk. When it is not, the reason is
    /// shown beside the input, as [`Self::folder_picked`] shows it.
    pub fn folder_fits(
        &mut self,
        step: &StepId,
        input: &str,
        location: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = folder_key(step, input);
        match edits::folder(&self.ahead, self.apps.actions(), step, input, location) {
            Ok(_) => true,
            Err(why) => {
                let typed = self.typed_for(&key);
                self.folder_unusable(key, typed, why, cx);
                false
            }
        }
    }

    /// No folder window can open for this input, and `why` says so in plain
    /// words: the reason is shown beside the input, with a box to type where
    /// the folder is instead.
    pub fn folder_window_failed(
        &mut self,
        step: &StepId,
        input: &str,
        why: &str,
        cx: &mut Context<Self>,
    ) {
        let key = folder_key(step, input);
        self.typed_folders
            .insert((key.0.clone(), FieldId::Folder(input.to_owned())));
        self.folder_unusable(key, None, why.to_owned(), cx);
    }

    /// The folder for this input is being looked at, to find where it really
    /// is. It ends with [`Self::folder_picked`] or [`Self::folder_refused`].
    /// Folders for other inputs can be looked at meanwhile.
    pub fn folder_looking(&mut self, step: &StepId, input: &str, cx: &mut Context<Self>) {
        let key = folder_key(step, input);
        let typed = match self.looks.get(&key) {
            Some(Look::Looking { typed }) => typed.clone(),
            Some(Look::Refused { .. }) | None => None,
        };
        self.problems.remove(&key);
        self.looks.insert(key, Look::Looking { typed });
        cx.notify();
    }

    /// Whether the folder for this input is still wanted. It is not once the
    /// person has given the input something else, changed what the step does,
    /// or left the step without it.
    #[must_use]
    pub fn awaits_folder(&self, step: &StepId, input: &str) -> bool {
        matches!(
            self.looks.get(&folder_key(step, input)),
            Some(Look::Looking { .. })
        )
    }

    /// Whether the computer's folder window is open. There is one at a time,
    /// so while it is, every folder input says where to choose.
    pub fn set_folder_window(&mut self, window: FolderWindow, cx: &mut Context<Self>) {
        if self.folder_window != window {
            self.folder_window = window;
            cx.notify();
        }
    }

    /// The folder a person chose cannot be used, and `why` says so in plain
    /// words. Nothing is changed.
    pub fn folder_refused(
        &mut self,
        step: &StepId,
        input: &str,
        why: &str,
        cx: &mut Context<Self>,
    ) {
        let key = folder_key(step, input);
        let typed = self.typed_for(&key);
        self.folder_unusable(key, typed, why.to_owned(), cx);
    }

    /// Whether the location of this folder is typed, because the folder
    /// window could not open for it.
    pub(super) fn types_folder(&self, input: &str) -> bool {
        self.typed_folders
            .contains(&self.key(&FieldId::Folder(input.to_owned())))
    }

    /// Whether this folder is being looked at.
    pub(super) fn looks_at_folder(&self, input: &str) -> bool {
        self.step_id()
            .is_some_and(|step| self.awaits_folder(step, input))
    }

    pub(super) fn folder_window_open(&self) -> bool {
        self.folder_window == FolderWindow::Open
    }

    /// The change this editor last reported could not be sent at all. What
    /// was typed for it stays as typed, and a step that was being added is
    /// chosen again. Changes before it are still answered.
    pub fn not_sent(&mut self, cx: &mut Context<Self>) {
        if let Some(sent) = self.sent.pop_back()
            && sent.from.0 == NEW
        {
            self.choose_again();
        }
        self.stay();
        self.look_ahead();
        cx.notify();
    }

    /// Nothing this editor reported will be answered: it could not be saved.
    /// What was typed stays as typed, for another try.
    pub fn unanswered(&mut self, cx: &mut Context<Self>) {
        self.sent.clear();
        self.choose_again();
        self.stay();
        self.look_ahead();
        cx.notify();
    }

    /// Whether a change this editor reported has not been answered yet.
    #[must_use]
    pub fn awaits_answer(&self) -> bool {
        !self.sent.is_empty()
    }

    // -----------------------------------------------------------------------
    // What is shown
    // -----------------------------------------------------------------------

    pub(super) fn subject_key(&self) -> String {
        match &self.subject {
            Some(EditorSubject::Step(step)) => format!("step:{step}"),
            Some(EditorSubject::When | EditorSubject::Limits) => "when".to_owned(),
            Some(EditorSubject::NewStep(_)) => NEW.to_owned(),
            None => String::new(),
        }
    }

    /// Whether the part `subject` names is in the workflow.
    fn is_there(&self, subject: &str) -> bool {
        subject
            .strip_prefix("step:")
            .is_none_or(|step| self.definition.find(&StepId::from(step)).is_some())
    }

    pub(super) fn key(&self, field: &FieldId) -> Key {
        (self.subject_key(), field.clone())
    }

    /// The step being edited, when the editor shows one that is there.
    pub(super) fn step_id(&self) -> Option<&StepId> {
        match self.subject.as_ref()? {
            EditorSubject::Step(step) => Some(step),
            EditorSubject::When | EditorSubject::Limits | EditorSubject::NewStep(_) => None,
        }
    }

    // -----------------------------------------------------------------------
    // Text boxes
    // -----------------------------------------------------------------------

    /// The text box for `field`, holding what was typed and not saved, or
    /// else `accepted`: what the workflow holds, as this box writes it.
    pub(super) fn field(
        &mut self,
        field: &FieldId,
        accepted: &str,
        placeholder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TextBox {
        let key = self.key(field);
        let several = self.takes_lines(field);
        let again = self.resync.remove(&key);
        let searching = matches!(field, FieldId::ActionSearch | FieldId::SourceSearch);
        // A box is one line, and takes the line breaks out of what it is
        // given. What it is compared with is written the same way, or a step
        // that was only looked at would seem to have been changed.
        let unseen = if several {
            accepted.lines().any(has_hidden)
        } else {
            has_hidden(accepted)
        }
        .then(|| accepted.to_owned());
        let one_line = if several {
            Cow::Borrowed(accepted)
        } else {
            on_one_line(accepted)
        };
        let accepted: &str = &one_line;
        if let Some(known) = self.fields.get_mut(field) {
            known.unseen.clone_from(&unseen);
            let was = std::mem::replace(&mut known.accepted, accepted.to_owned());
            let input = known.input.clone();
            if searching {
                return input;
            }
            // What is typed and not saved is read from the box itself on
            // every draw, so it never depends on when the box's own events
            // arrive. The box follows the workflow when what it held was
            // sent or refused, and when the workflow changed under a box
            // nobody had typed in.
            let shown = input.text(cx);
            let untouched = shown == was && !self.drafts.contains_key(&key);
            if again || untouched {
                self.drafts.remove(&key);
                if shown != accepted {
                    input.set(accepted.to_owned(), window, cx);
                }
            } else if shown == accepted {
                self.drafts.remove(&key);
            } else {
                // What the workflow held when it was typed is kept, so that
                // a change made under it meanwhile can be told.
                let draft = self.drafts.entry(key).or_insert(Draft {
                    text: String::new(),
                    over: Some(was),
                });
                draft.text = shown;
                draft.over.get_or_insert_with(|| accepted.to_owned());
            }
            return input;
        }
        if again
            || self
                .drafts
                .get(&key)
                .is_some_and(|draft| draft.text == accepted)
        {
            self.drafts.remove(&key);
        }
        let draft = if searching {
            None
        } else {
            self.drafts.get_mut(&key).map(|draft| {
                draft.over.get_or_insert_with(|| accepted.to_owned());
                draft.text.clone()
            })
        };
        let start = draft.unwrap_or_else(|| accepted.to_owned());
        let placeholder = placeholder.to_owned();
        let (input, events) = if several {
            let input = cx.new(|cx| {
                let mut state = TextareaState::new(window, cx)
                    .placeholder(placeholder)
                    .auto_grow(2, 8);
                state.set_value(start, window, cx);
                state
            });
            let events = cx.subscribe_in(&input, window, {
                let field = field.clone();
                move |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => this.typed(&field, cx),
                    // Enter begins the next line here.
                    InputEvent::PressEnter {
                        secondary: true, ..
                    }
                    | InputEvent::Blur => {
                        this.commit(&field, cx);
                    }
                    InputEvent::PressEnter { .. } | InputEvent::Focus => {}
                }
            });
            (TextBox::Lines(input), events)
        } else {
            let input = cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder(placeholder);
                state.set_value(start, window, cx);
                state
            });
            let events = cx.subscribe_in(&input, window, {
                let field = field.clone();
                move |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => this.typed(&field, cx),
                    InputEvent::PressEnter { .. } => {
                        // A folder that could not be used is looked for again:
                        // the disk may be there now.
                        if let FieldId::Folder(input) = &field {
                            let of = this.key(&FieldId::How(input.clone()));
                            if matches!(this.looks.get(&of), Some(Look::Refused { .. })) {
                                this.looks.remove(&of);
                            }
                        }
                        this.commit(&field, cx);
                    }
                    InputEvent::Blur => {
                        this.commit(&field, cx);
                    }
                    InputEvent::Focus => {}
                }
            });
            (TextBox::Line(input), events)
        };
        self.fields.insert(
            field.clone(),
            Field {
                input: input.clone(),
                accepted: accepted.to_owned(),
                unseen,
                _events: events,
            },
        );
        input
    }

    /// What a text box holds now: `None` when it is not on screen.
    pub(super) fn text_of(&self, field: &FieldId, cx: &App) -> Option<String> {
        self.fields.get(field).map(|field| field.input.text(cx))
    }

    /// What the step shown takes for the input a box is typed for.
    fn typed_for_input(&self, field: &FieldId) -> Option<&sovra_core::workflows::InputSpec> {
        let FieldId::Typed(name) = field else {
            return None;
        };
        let Step::Do(step) = self.definition.find(self.step_id()?)? else {
            return None;
        };
        self.apps.actions().get(&step.action)?.inputs.get(name)
    }

    /// Whether a box holds several lines: a list has one thing on each, and an app's own
    /// form is written with line breaks.
    fn takes_lines(&self, field: &FieldId) -> bool {
        self.typed_for_input(field).is_some_and(|wanted| {
            matches!(wanted.shape, Shape::List(_)) || wanted.rule == Some(TextRule::OwnForm)
        })
    }

    fn typed(&mut self, field: &FieldId, cx: &mut Context<Self>) {
        if !self.fields.contains_key(field) {
            return;
        }
        // Whether the text is saved is read from the box when it is drawn.
        // What was said about the old text no longer holds.
        self.problems.remove(&self.key(field));
        // Nobody writes an app's own form by heart, so it is looked at with every letter.
        let own_form = self
            .typed_for_input(field)
            .filter(|wanted| wanted.rule == Some(TextRule::OwnForm));
        if let Some(wanted) = own_form
            && let Some(text) = self
                .text_of(field, cx)
                .filter(|text| !text.trim().is_empty())
            && let Some(why) = wanted.refuses(&Value::text(text))
        {
            self.problems.insert(
                self.key(field),
                SharedString::from(format!("This cannot be used yet, because {why}.")),
            );
        }
        cx.notify();
    }

    /// The person left a text box or pressed Enter in it: what it holds is
    /// turned into edits and reported, or the reason it cannot be used is
    /// shown beside it. Returns whether what it holds is saved or on its way.
    fn commit(&mut self, field: &FieldId, cx: &mut Context<Self>) -> bool {
        let Some(known) = self.fields.get(field) else {
            return true;
        };
        let text = known.input.text(cx);
        let key = self.key(field);
        if text == known.accepted || self.is_on_its_way(&key, &text) {
            return true;
        }
        // A choice that is on its way has no such box any more: what is in it
        // is not wanted, and saving it could take the choice back.
        if !self.has_box(&self.ahead, &key) {
            return true;
        }
        if let FieldId::Folder(input) = field {
            let of = self.key(&FieldId::How(input.clone()));
            let refused = matches!(
                self.looks.get(&of),
                Some(Look::Refused { typed: Some(typed) }) if *typed == text
            );
            // Where a folder is goes the way a chosen folder goes: the page
            // that owns the editor is told, and answers with the location.
            if let (Some(step), false, false) =
                (self.step_id().cloned(), text.trim().is_empty(), refused)
            {
                let location = text.trim().to_owned();
                self.looks.insert(of, Look::Looking { typed: Some(text) });
                cx.emit(StepEditorEvent::FolderTyped {
                    step,
                    input: input.clone(),
                    location,
                });
                return true;
            }
            return false;
        }
        match self.edits_for(field, &text) {
            Ok(edits) if edits.is_empty() => {
                // Written another way, it is what the workflow holds already.
                self.drafts.remove(&key);
                self.resync.insert(key);
                cx.notify();
                true
            }
            Ok(edits) => {
                self.send_from(key, Some(text), edits, cx);
                true
            }
            Err(why) => {
                self.problems.insert(key, SharedString::from(why));
                cx.notify();
                false
            }
        }
    }

    /// Whether `text`, typed in `key`, was sent and is not answered yet.
    fn is_on_its_way(&self, key: &Key, text: &str) -> bool {
        if let FieldId::Folder(input) = &key.1 {
            return matches!(
                self.looks.get(&(key.0.clone(), FieldId::How(input.clone()))),
                Some(Look::Looking { typed: Some(typed) }) if typed == text
            );
        }
        self.sent
            .iter()
            .rfind(|sent| sent.from == *key)
            .is_some_and(|sent| sent.text.as_deref() == Some(text))
    }

    /// Saves the boxes that are numbered by where they stand, as leaving them
    /// would. For just before a change that adds, moves or takes away one of
    /// them: afterwards each stands for something else. `except` is the one
    /// that is being taken away. Returns whether all of them could be saved.
    pub(super) fn save_rows(&mut self, except: Option<&FieldId>, cx: &mut Context<Self>) -> bool {
        let mut rows: Vec<FieldId> = self
            .fields
            .keys()
            .filter(|field| field.is_numbered() && Some(*field) != except)
            .cloned()
            .collect();
        rows.sort_by_key(FieldId::dom);
        let mut saved = true;
        for row in rows {
            saved &= self.commit(&row, cx);
        }
        saved
    }

    /// Reports a change after which the numbered boxes stand for other things:
    /// one is moved or taken away, or they all are. What is typed in them is
    /// saved first, except in the one being taken away, and they are then
    /// filled in again from the workflow. `build` is run after that saving.
    pub(super) fn send_reshaping(
        &mut self,
        field: &FieldId,
        except: Option<&FieldId>,
        build: impl FnOnce(&Self) -> Result<Vec<Edit>, String>,
        cx: &mut Context<Self>,
    ) {
        self.save_rows(except, cx);
        let built = build(self);
        if built.as_ref().is_ok_and(|edits| !edits.is_empty()) {
            let subject = self.subject_key();
            self.fields.retain(|field, _| !field.is_numbered());
            self.drafts
                .retain(|(of, field), _| *of != subject || !field.is_numbered());
            self.problems
                .retain(|(of, field), _| *of != subject || !field.is_numbered());
        }
        self.send_or_say(field, built, cx);
    }

    /// Reports one deliberate change, and remembers which field it came from
    /// so that a refusal can be shown there.
    pub(super) fn send(&mut self, field: &FieldId, edits: Vec<Edit>, cx: &mut Context<Self>) {
        let key = self.key(field);
        self.send_from(key, None, edits, cx);
    }

    /// `text` is what the box held, for a change that was typed.
    fn send_from(
        &mut self,
        key: Key,
        text: Option<String>,
        edits: Vec<Edit>,
        cx: &mut Context<Self>,
    ) {
        if edits.is_empty() {
            return;
        }
        self.problems.remove(&key);
        self.refused = None;
        self.notice = None;
        // A folder that is still being looked for is not wanted any more once
        // its input is given something else, or the step does something else.
        if key.1 == FieldId::Action {
            self.looks.retain(|(of, _), _| *of != key.0);
        } else {
            self.looks.remove(&key);
        }
        if let Ok(applied) = apply_edits(&self.ahead, &edits, self.apps.actions()) {
            self.ahead = Rc::new(applied.definition);
        }
        self.sent.push_back(Sent {
            from: key,
            text,
            edits: edits.clone(),
        });
        cx.emit(StepEditorEvent::Edits(edits));
        cx.notify();
    }

    /// Reports the result of building edits from something that is not typed,
    /// or shows why it could not be built.
    pub(super) fn send_or_say(
        &mut self,
        field: &FieldId,
        built: Result<Vec<Edit>, String>,
        cx: &mut Context<Self>,
    ) {
        match built {
            Ok(edits) => self.send(field, edits, cx),
            Err(why) => {
                self.problems
                    .insert(self.key(field), SharedString::from(why));
                cx.notify();
            }
        }
    }

    /// The unit a length of time is typed in: the one the person chose, or
    /// the largest that holds it as a whole number.
    pub(super) fn unit(&self, field: &FieldId, ms: u64) -> SpanUnit {
        self.units
            .get(&self.key(field))
            .copied()
            .unwrap_or_else(|| super::step_words::split_span(ms).1)
    }

    // -----------------------------------------------------------------------
    // Adding and closing
    // -----------------------------------------------------------------------

    /// The person chose what a new step does: reports the edit that adds it,
    /// and shows it as soon as the workflow holds it.
    pub(super) fn add(&mut self, picked: &NewStep, cx: &mut Context<Self>) {
        let Some(EditorSubject::NewStep(slot)) = self.subject.clone() else {
            return;
        };
        let step = match new_step(&self.ahead, &self.apps, &slot, picked) {
            Ok(step) => step,
            Err(why) => {
                self.problems
                    .insert(self.key(&FieldId::Action), SharedString::from(why));
                cx.notify();
                return;
            }
        };
        let id = step.id().clone();
        let alone = vec![Edit::AddStep {
            at: slot.clone(),
            step,
        }];
        let edits = self.with_its_question(&id, alone);
        let says = Self::question_added(&edits).filter(|_| edits.len() > 1);
        self.send(&FieldId::Action, edits, cx);
        self.notice = says;
        self.adding = Some((slot, id.clone()));
        self.subject = Some(EditorSubject::Step(id));
        self.fields.clear();
        self.close_the_list();
        cx.notify();
    }

    /// Puts the editor away without a word: it shows nothing, and what was
    /// typed and not saved is let go. For the page that owns it, when the
    /// workflow itself is put away.
    pub fn shut(&mut self, cx: &mut Context<Self>) {
        self.subject = None;
        self.fields.clear();
        self.drafts.clear();
        self.problems.clear();
        self.how.clear();
        self.left.clear();
        self.units.clear();
        self.names.clear();
        self.typed_folders.clear();
        self.sent.clear();
        self.ahead = self.definition.clone();
        self.looks.clear();
        self.resync.clear();
        self.refused = None;
        self.notice = None;
        self.picker = None;
        self.adding = None;
        self.removing = false;
        self.close_the_list();
        self.in_other.more_inputs = false;
        self.stay();
        cx.notify();
    }

    /// Puts the editor away as [`Self::shut`] does, and hands back what the
    /// person typed and did not save, to give to [`Self::take_up`] when the
    /// same workflow is shown again. `None` when there is nothing of the kind.
    pub fn set_aside(&mut self, cx: &mut Context<Self>) -> Option<Unfinished> {
        self.keep_typed(cx);
        let keys: Vec<Key> = self.unsaved().into_iter().cloned().collect();
        let drafts: HashMap<Key, Draft> = keys
            .into_iter()
            .filter_map(|key| self.drafts.remove_entry(&key))
            .collect();
        let unfinished = (!drafts.is_empty()).then(|| Unfinished {
            subject: self.subject.clone(),
            drafts,
            names: std::mem::take(&mut self.names),
            typed_folders: std::mem::take(&mut self.typed_folders),
        });
        self.shut(cx);
        unfinished
    }

    /// Shows again what [`Self::set_aside`] put away: the same part, with what
    /// was typed in it and in the others. Call it once the editor has the
    /// workflow it belongs to.
    pub fn take_up(&mut self, unfinished: Unfinished, cx: &mut Context<Self>) {
        self.shut(cx);
        let Unfinished {
            subject,
            drafts,
            names,
            typed_folders,
        } = unfinished;
        self.show_part(subject, cx);
        self.drafts = drafts;
        self.names = names;
        self.typed_folders = typed_folders;
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        let closes = self.closes;
        self.shut(cx);
        cx.emit(match closes {
            Closes::Part => StepEditorEvent::Close,
            Closes::Workflow => StepEditorEvent::Leave,
        });
    }

    /// Every box with text that is typed and not saved, and not on its way
    /// to being saved, in a steady order. A step that is no longer there has
    /// nowhere to save it to, so it is not asked about; what was typed in it
    /// is there again if Undo brings the step back. The same goes for a box
    /// that somebody else's change took away.
    fn unsaved(&self) -> Vec<&Key> {
        let mut keys: Vec<&Key> = self
            .drafts
            .iter()
            .filter(|(key, draft)| {
                self.is_there(&key.0)
                    && self.has_box(&self.ahead, key)
                    && !self.is_on_its_way(key, &draft.text)
            })
            .map(|(key, _)| key)
            .collect();
        keys.sort_by_key(|(subject, field)| (subject.clone(), field.dom()));
        keys
    }

    /// The person asked to close the editor. Leaving a box saves it, so the
    /// boxes on screen are saved first. Text that cannot be saved is asked
    /// about once; nothing typed is dropped without the person saying so.
    pub fn request_close(&mut self, cx: &mut Context<Self>) {
        if self.subject.is_none() {
            return;
        }
        self.closes = Closes::Part;
        self.finish(cx);
    }

    /// The person asked to close the whole workflow. Returns whether it can
    /// close now. When it cannot, the editor does as for
    /// [`Self::request_close`] and says when it can with
    /// [`StepEditorEvent::Leave`]. Text left unsaved in a part that is not on
    /// screen is shown first, so that the question about it has a place.
    pub fn request_leave(&mut self, cx: &mut Context<Self>) -> bool {
        let unsaved = self.unsaved().first().map(|key| key.0.clone());
        if self.subject.is_none()
            && let Some(part) = unsaved
        {
            let part = part
                .strip_prefix("step:")
                .map_or(EditorSubject::When, |step| {
                    EditorSubject::Step(StepId::from(step))
                });
            self.show_part(Some(part), cx);
        }
        self.closes = Closes::Workflow;
        let free = self.nothing_waits(cx);
        if free {
            self.shut(cx);
        }
        free
    }

    /// Whether the person is being asked about text that is not saved.
    #[must_use]
    pub fn is_asking(&self) -> bool {
        self.closing == Closing::Asking
    }

    /// Closes the editor as soon as nothing is lost by it.
    fn finish(&mut self, cx: &mut Context<Self>) {
        if self.nothing_waits(cx) {
            self.close(cx);
        }
    }

    /// Saves the boxes on screen, as leaving them would, and returns whether
    /// that leaves nothing to ask about and nothing to wait for. When it
    /// does not, the editor asks, or waits and then closes by itself.
    fn nothing_waits(&mut self, cx: &mut Context<Self>) -> bool {
        self.keep_typed(cx);
        let mut shown: Vec<FieldId> = self.fields.keys().cloned().collect();
        shown.sort_by_key(FieldId::dom);
        for field in shown {
            if !matches!(field, FieldId::ActionSearch | FieldId::SourceSearch) {
                self.commit(&field, cx);
            }
        }
        let looking = self
            .looks
            .values()
            .any(|look| matches!(look, Look::Looking { .. }));
        if !self.unsaved().is_empty() {
            self.closing = Closing::Asking;
            self.scroll.set_offset(gpui_kit::Point::default());
            cx.emit(StepEditorEvent::Asks);
            cx.notify();
            false
        } else if self.sent.is_empty() && !looking {
            true
        } else {
            // What was just sent, and a folder being looked for, are
            // answered first: a refusal has to be seen.
            self.closing = Closing::Saving;
            cx.notify();
            false
        }
    }

    /// Escape: closes the innermost thing that is open, and the editor itself
    /// when nothing inside it is.
    pub fn back_out(&mut self, cx: &mut Context<Self>) {
        if self.closing == Closing::Asking {
            self.stay();
        } else if self.picker.take().is_some() {
        } else if self.choosing_action {
            self.choosing_action = false;
        } else if self.removing {
            self.removing = false;
        } else {
            self.request_close(cx);
            return;
        }
        cx.notify();
    }

    /// The question asked once when Close would drop text that is not saved.
    fn leaving_question(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let unsaved = self.unsaved();
        let first = unsaved
            .first()
            .filter(|_| self.closing == Closing::Asking)?;
        let named = self.names.get(*first).map_or_else(
            || "a box".to_owned(),
            |name| format!("\u{201c}{name}\u{201d}"),
        );
        let of = match first.0.strip_prefix("step:") {
            Some(step) => self
                .words
                .get(&StepId::from(step))
                .map(|(number, _)| format!(" (step {number})")),
            None if first.0 == "when" => Some(" (what starts this workflow)".to_owned()),
            None => None,
        }
        .unwrap_or_default();
        let others = match unsaved.len() - 1 {
            0 => String::new(),
            1 => " and 1 other box".to_owned(),
            more => format!(" and {more} other boxes"),
        };
        let asked = SharedString::from(format!(
            "You have not saved what you typed in {named}{of}{others}."
        ));
        let t = design::tokens(cx);
        Some(
            design::announced(
                v_flex()
                    .id("workflow-step-leave")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(asked.clone()),
            )
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .p(t.space.small)
            .rounded(t.radius.small)
            .sovra_surface(Surface::Subtle, cx)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Body, cx)
                    .child(asked),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.compact)
                    .child(
                        design::primary_button("workflow-step-leave-no", "Keep editing", cx)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.stay();
                                cx.notify();
                            }))
                            .map(design::in_sight),
                    )
                    .child(
                        design::button("workflow-step-leave-yes", "Leave it", cx)
                            .accessibility_label("Leave it. What you typed is not saved")
                            .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                            .map(design::in_sight),
                    ),
            )
            .into_any_element(),
        )
    }

    // -----------------------------------------------------------------------
    // Drawing what every part shares
    // -----------------------------------------------------------------------

    /// What the checker found about the step shown, without the blanks: a
    /// blank is said by the field that is blank.
    fn findings(&self) -> Vec<&Finding> {
        let step = self.step_id();
        self.report
            .findings
            .iter()
            .filter(|finding| match (&self.subject, step) {
                (Some(EditorSubject::Step(_)), Some(step)) => {
                    finding.step.as_ref() == Some(step) && finding.kind != FindingKind::Blank
                }
                (Some(EditorSubject::When | EditorSubject::Limits), _) => {
                    finding.step.is_none()
                        && matches!(
                            finding.kind,
                            FindingKind::StartTime | FindingKind::Limits | FindingKind::Waiting
                        )
                }
                (Some(EditorSubject::Step(_) | EditorSubject::NewStep(_)) | None, _) => false,
            })
            .collect()
    }

    /// The input of a **Do** step a finding is about, when it has a field. The
    /// finding names it; its words may quote a file or a step that is called
    /// like another field.
    fn input_named<'a>(finding: &'a Finding, inputs: &FieldNames) -> Option<&'a str> {
        finding
            .input
            .as_deref()
            .filter(|name| inputs.contains(*name))
    }

    /// The findings to show beside the input called `input`.
    pub(super) fn findings_beside(&self, input: &str, all: &FieldNames) -> Vec<&Finding> {
        self.findings()
            .into_iter()
            .filter(|finding| Self::input_named(finding, all) == Some(input))
            .collect()
    }

    /// Gives a run the time to reach the date `step` waits for.
    fn give_time(&mut self, step: &StepId, cx: &mut Context<Self>) {
        let edits = self.ahead.give_time_to_reach(step, self.now, &self.zone);
        if let Some(edits) = edits {
            self.send(&FieldId::WaitKind, edits, cx);
        }
    }

    /// A finding as a line, with a button to each part it can be put right
    /// in that is not the one on screen.
    pub(super) fn finding_line(
        &self,
        id: &str,
        finding: &Finding,
        cx: &Context<Self>,
    ) -> AnyElement {
        let (icon, word) = finding_look(finding.severity);
        let ink = match finding.severity {
            sovra_core::workflows::Severity::Error => cx.theme().danger,
            sovra_core::workflows::Severity::Warning => cx.theme().warning,
        };
        let line = Self::line(
            id.to_owned(),
            icon,
            Some(ink),
            format!("{word}: {}", finding.message),
            Role::Note,
            cx,
        );
        let clock = Clock {
            now: self.now,
            zone: &self.zone,
        };
        let ways = Fix::all(finding, &self.definition, &self.apps, clock)
            .into_iter()
            .filter(|fix| match fix {
                Fix::Open(subject) => self.subject.as_ref() != Some(subject),
                // The step shown has what its app changed further down.
                Fix::LookAgain { step, .. } => self.step_id() != Some(step),
                Fix::MoreTime { .. }
                | Fix::AddQuestion { .. }
                | Fix::Allow { .. }
                | Fix::UseAgain { .. }
                | Fix::Connect { .. } => true,
                Fix::Rename => false,
            })
            .map(|fix| {
                let words = fix.words(&self.definition);
                (fix, words)
            });
        v_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .child(line)
            .children(ways.enumerate().map(|(at, (fix, words))| {
                wrapping_button(
                    SharedString::from(format!("{id}-go-{at}")),
                    IconName::ArrowRight,
                    words,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| match &fix {
                    Fix::Open(subject) => cx.emit(StepEditorEvent::GoTo(subject.clone())),
                    Fix::LookAgain { step, .. } => {
                        cx.emit(StepEditorEvent::GoTo(EditorSubject::Step(step.clone())));
                    }
                    Fix::MoreTime { step, .. } => this.give_time(step, cx),
                    Fix::AddQuestion { step } => this.ask_before(step, cx),
                    Fix::Allow { .. } | Fix::UseAgain { .. } => {
                        if let Some(command) = asks_the_app(&fix, &this.apps) {
                            this.ask_app(command, cx);
                        }
                    }
                    Fix::Connect { app, .. } => this.connect(app, cx),
                    Fix::Rename => {}
                }))
                .map(design::in_sight)
            }))
            .into_any_element()
    }

    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let (icon, over, sentence) = match &self.subject {
            Some(EditorSubject::Step(step)) => match self.definition.find(step) {
                Some(found) => {
                    let (number, text) = self.words.get(step).cloned().unwrap_or_default();
                    (kind_icon(kind_of(found)), format!("Step {number}"), text)
                }
                None => (
                    IconName::CircleDashed,
                    "Step".to_owned(),
                    if self.adding.is_some() {
                        "Adding the step…".to_owned()
                    } else {
                        "This step is no longer in the workflow.".to_owned()
                    },
                ),
            },
            Some(EditorSubject::When | EditorSubject::Limits) => (
                kind_icon(sovra_core::workflows::BoxKind::When),
                "What starts this workflow".to_owned(),
                self.when_words.clone(),
            ),
            Some(EditorSubject::NewStep(slot)) => (
                IconName::Plus,
                match self.places.iter().find(|(gap, _)| gap == slot) {
                    Some((_, place)) if !place.is_empty() => format!("New step. {place}"),
                    Some(_) | None => "New step".to_owned(),
                },
                "What should this step do?".to_owned(),
            ),
            None => (IconName::CircleDashed, String::new(), String::new()),
        };
        let sentence = shown(sentence);
        h_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.small)
            .child(
                Icon::new(icon)
                    .size(t.layout.icon_medium)
                    .flex_shrink_0()
                    .text_color(t.text_secondary),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(t.space.hair)
                    .child(
                        div()
                            .id("workflow-step-title")
                            .test_support()
                            .role(Role::Label)
                            .aria_label(SharedString::from(over.clone()))
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(over),
                    )
                    .child(
                        div()
                            .id("workflow-step-sentence")
                            .test_support()
                            .role(Role::Heading)
                            .aria_label(sentence.clone())
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child(sentence),
                    ),
            )
            .child(
                design::button("workflow-step-close", "Close", cx)
                    .ghost()
                    .flex_shrink_0()
                    .accessibility_label("Close this step")
                    .on_click(cx.listener(|this, _, _, cx| this.request_close(cx)))
                    .map(design::in_sight),
            )
            .into_any_element()
    }

    /// What stands over the fields: a refusal that belongs to no field, what
    /// the last change did, and what the checker found that belongs to no
    /// field.
    fn top_notes(&self, beside_fields: &FieldNames, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut notes = Vec::new();
        if let Some(refused) = &self.refused
            && refused.subject == self.subject_key()
            && refused.field.is_none()
        {
            notes.push(Self::refusal_card(
                "workflow-step-refused".to_owned(),
                "Not changed.",
                refused,
                cx,
            ));
        }
        if let Some(notice) = &self.notice {
            notes.push(Self::line(
                "workflow-step-notice".to_owned(),
                IconName::Info,
                None,
                notice.to_string(),
                Role::Status,
                cx,
            ));
        }
        let mut shown = 0;
        for finding in self.findings() {
            if Self::input_named(finding, beside_fields).is_some() {
                continue;
            }
            notes.push(self.finding_line(&format!("workflow-step-finding-{shown}"), finding, cx));
            shown += 1;
        }
        notes
    }

    /// Why a change made in another part was refused, said over the part the
    /// person has gone on to, with what it is about.
    fn refused_elsewhere(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let refused = self
            .refused
            .as_ref()
            .filter(|refused| refused.subject != self.subject_key())?;
        let step = refused.subject.strip_prefix("step:").map(StepId::from);
        let lead = match step.and_then(|step| self.words.get(&step)) {
            Some((number, _)) => format!("Your change to step {number} was not made."),
            None if refused.subject == "when" => {
                "Your change to what starts this workflow was not made.".to_owned()
            }
            None if refused.subject == NEW => "The new step was not added.".to_owned(),
            None => "Your last change was not made.".to_owned(),
        };
        Some(Self::refusal_card(
            "workflow-step-refused-elsewhere".to_owned(),
            &lead,
            refused,
            cx,
        ))
    }

    /// `lead` says what was not done, before the reason.
    fn refusal_card(id: String, lead: &str, refused: &Refused, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let editor = cx.weak_entity();
        // A reason can repeat the words that were refused.
        let said = shown(match &refused.fix {
            Some(fix) => format!("{lead} {} {fix}", refused.reason),
            None => format!("{lead} {}", refused.reason),
        });
        let card = design::announced(
            h_flex()
                .id(SharedString::from(id))
                .test_support()
                .role(Role::Alert)
                .aria_label(said.clone()),
        )
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.compact)
        .p(t.space.small)
        .rounded(t.radius.small)
        .sovra_surface(Surface::Subtle, cx)
        .sovra_text(TextRole::Caption, cx)
        .child(
            Icon::new(IconName::Ban)
                .size(t.layout.icon_small)
                .flex_shrink_0()
                .text_color(cx.theme().danger),
        )
        .child(div().flex_1().min_w_0().whitespace_normal().child(said));
        v_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.compact)
            .relative()
            .child(design::sight_probe(move |sight, window, cx| {
                let moved = editor
                    .update(cx, |editor, _| editor.refusal_drawn(sight))
                    .unwrap_or(false);
                if moved {
                    // What scrolls was placed already, so it moves in the next frame.
                    window.on_next_frame(|window, _| window.refresh());
                }
            }))
            .child(card)
            .children(refused.with_a_question.is_some().then(|| {
                design::button("workflow-step-add-question", "Add the question", cx)
                    .outline()
                    .accessibility_label("Add the question before this step, and make the change")
                    .on_click(cx.listener(|this, _, _, cx| this.add_the_question(cx)))
                    .map(design::in_sight)
            }))
            .into_any_element()
    }

    /// What is said under one field: why its text cannot be used, that it is
    /// not saved yet, and why the last change made from it was refused.
    pub(super) fn field_notes(&self, field: &FieldId, cx: &Context<Self>) -> Vec<AnyElement> {
        let key = self.key(field);
        let dom = field.dom();
        let mut notes = Vec::new();
        if let Some(refused) = &self.refused
            && refused.subject == key.0
            && refused.field.as_ref() == Some(field)
        {
            notes.push(Self::refusal_card(
                format!("{dom}-refused"),
                "Not changed.",
                refused,
                cx,
            ));
        }
        if let Some(why) = self.problems.get(&key) {
            notes.push(Self::line(
                format!("{dom}-problem"),
                IconName::CircleX,
                Some(cx.theme().danger),
                why.to_string(),
                Role::Alert,
                cx,
            ));
        }
        if let Some(draft) = self.drafts.get(&key) {
            // Sovra's helper, or Undo, may change the workflow under a box a
            // person is typing in. Their words stay, and are said to replace
            // what is there now.
            let known = self.fields.get(field);
            let now = known.map(|known| known.accepted.as_str());
            // Enter begins a new line in a box of several.
            let several = known.is_some_and(|known| matches!(known.input, TextBox::Lines(_)));
            let (saves, begins) = if several {
                ("leave this box", "Leave this box")
            } else {
                (
                    "press Enter or leave this box",
                    "Press Enter or leave this box",
                )
            };
            let words = match (draft.over.as_deref(), now) {
                // What cannot be used is not saved by pressing Enter again.
                (Some(_) | None, Some(_) | None) if self.problems.contains_key(&key) => {
                    format!("Not saved. Change it, then {saves} to save it.")
                }
                (Some(over), Some("")) if !over.is_empty() => format!(
                    "Not saved yet. This was emptied while you were typing. {begins} to save \
                     what you typed."
                ),
                (Some(over), Some(now)) if over != now => format!(
                    "Not saved yet. This was changed to \u{201c}{}\u{201d} while you were \
                     typing. What you typed replaces that when you {saves}.",
                    shortened(now)
                ),
                (Some(_) | None, Some(_) | None) => {
                    format!("Not saved yet. {begins} to save it.")
                }
            };
            notes.push(Self::line(
                format!("{dom}-unsaved"),
                IconName::PenLine,
                None,
                words,
                Role::Note,
                cx,
            ));
        }
        if let Some(unseen) = self
            .fields
            .get(field)
            .and_then(|known| known.unseen.as_deref())
        {
            let one_line = matches!(
                self.fields.get(field).map(|known| &known.input),
                Some(TextBox::Line(_))
            );
            let words = if one_line && unseen.contains(['\n', '\r']) {
                format!(
                    "This box cannot show the line breaks in \u{201c}{}\u{201d}. If you change \
                     it here, they become spaces.",
                    visible(unseen)
                )
            } else {
                format!(
                    "This holds something that does not show in the box: \u{201c}{}\u{201d}.",
                    visible(unseen)
                )
            };
            notes.push(Self::line(
                format!("{dom}-unseen"),
                IconName::Info,
                None,
                words,
                Role::Note,
                cx,
            ));
        }
        notes
    }

    /// A step's own name and note, and the way to remove it.
    fn name_and_note(
        &mut self,
        step: &Step,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let id = step.id().clone();
        let label = self
            .definition
            .editor
            .labels
            .get(&id)
            .cloned()
            .unwrap_or_default();
        let note = self
            .definition
            .editor
            .notes
            .get(&id)
            .cloned()
            .unwrap_or_default();
        let inside = super::step_words::steps_inside(step);
        let asked = match inside {
            0 => String::new(),
            1 => "Remove this step and the 1 step inside it?".to_owned(),
            count => format!("Remove this step and the {count} steps inside it?"),
        };
        let name = self.text_field(
            &FieldId::Label,
            "Your name for this step",
            "A few words of your own, shown under the step in Steps. Leave it empty to have none.",
            &label,
            "",
            window,
            cx,
        );
        let note = self.text_field(
            &FieldId::Note,
            "Your note",
            "Anything you want to remember about this step. It changes nothing the step does.",
            &note,
            "",
            window,
            cx,
        );
        let remove_id = id.clone();
        Self::section("workflow-step-about", "Name and note", cx)
            .child(name)
            .child(note)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.compact)
                    // Close is at the top, which a long step has scrolled away.
                    .child(
                        design::button("workflow-step-done", "Done", cx)
                            .accessibility_label("Done with this step")
                            .on_click(cx.listener(|this, _, _, cx| this.request_close(cx)))
                            .map(design::in_sight),
                    )
                    .child(
                        design::button("workflow-step-remove", "Remove this step", cx)
                            .ghost()
                            .icon(IconName::Trash)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if inside > 0 && !this.removing {
                                    this.removing = true;
                                    cx.notify();
                                    return;
                                }
                                let step = remove_id.clone();
                                this.send(&FieldId::Remove, vec![Edit::RemoveStep { step }], cx);
                            }))
                            .map(design::in_sight),
                    ),
            )
            .when(self.removing && inside > 0, |section| {
                let confirm = id.clone();
                section.child(
                    v_flex()
                        .id("workflow-step-remove-question")
                        .test_support()
                        .role(Role::Alert)
                        .aria_label(SharedString::from(asked.clone()))
                        .w_full()
                        .min_w_0()
                        .gap(t.space.compact)
                        .p(t.space.small)
                        .rounded(t.radius.small)
                        .sovra_surface(Surface::Subtle, cx)
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .sovra_text(TextRole::Body, cx)
                                .child(asked.clone()),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .flex_wrap()
                                .gap(t.space.compact)
                                .child(
                                    design::button(
                                        "workflow-step-remove-yes",
                                        if inside == 1 {
                                            "Remove both"
                                        } else {
                                            "Remove them all"
                                        },
                                        cx,
                                    )
                                    .danger()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let step = confirm.clone();
                                        this.removing = false;
                                        this.send(
                                            &FieldId::Remove,
                                            vec![Edit::RemoveStep { step }],
                                            cx,
                                        );
                                    }))
                                    .map(design::in_sight),
                                )
                                .child(
                                    design::button("workflow-step-remove-no", "Keep them", cx)
                                        .ghost()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.removing = false;
                                            cx.notify();
                                        }))
                                        .map(design::in_sight),
                                ),
                        ),
                )
            })
            .children(self.field_notes(&FieldId::Remove, cx))
            .into_any_element()
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let definition = self.definition.clone();
        match self.subject.clone() {
            Some(EditorSubject::Step(id)) => match definition.find(&id) {
                Some(step) => {
                    let mut parts = self.step_parts(step, window, cx);
                    parts.push(self.name_and_note(step, window, cx));
                    parts
                }
                None => Vec::new(),
            },
            Some(EditorSubject::When | EditorSubject::Limits) => self.start_parts(window, cx),
            Some(EditorSubject::NewStep(_)) => vec![self.new_step_chooser(window, cx)],
            None => Vec::new(),
        }
    }
}

impl Render for StepEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = design::tokens(cx);
        let header = self.header(cx);
        let body = self.body(window, cx);
        // After the body, which is where each box says what it holds.
        let leaving = self.leaving_question(cx);
        if leaving.is_none() && self.closing == Closing::Asking {
            // What was asked about has been saved, or typed back.
            self.stay();
        }
        let closing = (self.closing == Closing::Saving).then(|| {
            Self::line(
                "workflow-step-closing".to_owned(),
                IconName::LoaderCircle,
                None,
                if self.sent.is_empty() {
                    "Looking at the folder you chose, then closing…".to_owned()
                } else {
                    "Saving what you typed, then closing…".to_owned()
                },
                Role::Status,
                cx,
            )
        });
        let elsewhere = self.refused_elsewhere(cx);
        let form = v_flex()
            .w_full()
            .min_w_0()
            .max_w(t.layout.reading_width)
            .mx_auto()
            .p(t.space.small)
            .gap(t.space.medium)
            .child(header)
            .children(leaving)
            .children(closing)
            .children(elsewhere)
            .children(body);
        let editor = v_flex()
            .id("workflow-step-editor")
            .test_support()
            .role(Role::Group)
            .aria_label("Step editor")
            .track_focus(&self.focus)
            .relative()
            .w_full()
            .min_w_0()
            .child(design::width_probe(cx, |view: &mut Self| {
                &mut view.width_class
            }));
        match self.height {
            EditorHeight::Grows => editor.child(form),
            EditorHeight::Fills => editor.h_full().min_h_0().child(
                div()
                    .id("workflow-step-scroll")
                    .test_support()
                    // A phone reaches the fields below the edge by scrolling this.
                    .role(Role::ScrollView)
                    .aria_label("This step, top to bottom")
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(form)
                    .map(|area| design::follows_keyboard(&self.scroll, area)),
            ),
        }
    }
}
