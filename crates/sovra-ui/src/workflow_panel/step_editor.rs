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
//! is closed, so opening another step and coming back loses nothing.

mod edits;
mod kinds;
mod parts;
mod start;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon,
    button::ButtonVariants as _,
    h_flex,
    input::{InputEvent, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _,
    Window, div,
};
use sovra_core::workflow_desk::DeskRefusal;
use sovra_core::workflows::{
    ActionCatalogue, Definition, Edit, Finding, FindingKind, Report, Slot, Step, StepId, sentences,
};
use sovra_core::{LocalZone, Timestamp};

use super::step_words::{NewStep, SpanUnit, finding_look, kind_icon, kind_of, new_step};
use crate::design::{self, SovraStyled as _, Surface, TextRole, WidthClass};
use parts::Owner;

/// What the person did in the editor. The editor has changed nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepEditorEvent {
    /// Make these edits, as one change.
    Edits(Vec<Edit>),
    /// The person is done here.
    Close,
    /// Let the person choose a folder for this input of this step, then call
    /// [`StepEditor::folder_picked`] with where it is, or
    /// [`StepEditor::folder_window_failed`] when no folder window can open.
    PickFolder { step: StepId, input: String },
    /// The person typed where a folder is, because the folder window could
    /// not open. Call [`StepEditor::folder_picked`] with the location, as for
    /// a folder that was chosen.
    FolderTyped {
        step: StepId,
        input: String,
        location: String,
    },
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
    FormName(usize),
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
    StartKind,
    Clock,
    Every,
    OnceAt,
    Limit(start::Limit),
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
            Self::FormName(at) => format!("workflow-step-detail-name-{at}"),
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
            Self::StartKind => "workflow-step-start".to_owned(),
            Self::Clock => "workflow-step-clock".to_owned(),
            Self::Every => "workflow-step-every".to_owned(),
            Self::OnceAt => "workflow-step-once-at".to_owned(),
            Self::Limit(limit) => format!("workflow-step-limit-{}", limit.key()),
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
            Self::Words(..)
                | Self::Choice(_)
                | Self::FormName(_)
                | Self::FormLabel(_)
                | Self::OneOf(_)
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

/// One text box and what the workflow holds for it.
struct Field {
    input: Entity<InputState>,
    /// What the workflow holds, as this box writes it.
    accepted: String,
    _events: Subscription,
}

/// Why the last change was not made, and where it was made from.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Refused {
    subject: String,
    field: Option<FieldId>,
    reason: SharedString,
    fix: Option<SharedString>,
}

type Key = (String, FieldId);

/// The editor of one step, of what starts a workflow, or of its limits. See
/// the module documentation.
pub struct StepEditor {
    definition: Rc<Definition>,
    report: Rc<Report>,
    catalogue: Rc<ActionCatalogue>,
    zone: LocalZone,
    now: Timestamp,
    /// The sentence of each step and its number, and the **When** line.
    words: HashMap<StepId, (String, String)>,
    when_words: String,
    subject: Option<EditorSubject>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    width_class: WidthClass,
    /// The text boxes of what is shown now.
    fields: HashMap<FieldId, Field>,
    /// Text typed and not saved, for every part the editor has shown since it
    /// was opened.
    drafts: HashMap<Key, String>,
    /// Why a field's text could not be used, found before anything was sent.
    problems: HashMap<Key, SharedString>,
    /// The fields whose change has been sent and not yet answered.
    sent: Vec<Key>,
    /// The boxes to fill in again from the workflow when they are next drawn.
    resync: HashSet<Key>,
    refused: Option<Refused>,
    /// What the last change did besides what was asked: which inputs a new
    /// action kept.
    notice: Option<SharedString>,
    picker: Option<Picker>,
    choosing_action: bool,
    how: HashMap<Key, How>,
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
    /// The folder being looked at, between choosing it and knowing where it
    /// really is.
    looking: Option<Key>,
    closing: Closing,
    height: EditorHeight,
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
    /// An editor that shows nothing yet. `catalogue` is the actions this
    /// Sovra has, the same one the workflow is checked against.
    pub fn new(catalogue: ActionCatalogue, cx: &mut Context<Self>) -> Self {
        Self {
            definition: Rc::new(Definition::draft(
                sovra_core::workflows::WorkflowId::from("none"),
                "",
            )),
            report: Rc::new(Report::default()),
            catalogue: Rc::new(catalogue),
            zone: LocalZone::utc(),
            now: Timestamp(0),
            words: HashMap::new(),
            when_words: String::new(),
            subject: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            width_class: WidthClass::Expanded,
            fields: HashMap::new(),
            drafts: HashMap::new(),
            problems: HashMap::new(),
            sent: Vec::new(),
            resync: HashSet::new(),
            refused: None,
            notice: None,
            picker: None,
            choosing_action: false,
            how: HashMap::new(),
            units: HashMap::new(),
            more: false,
            removing: false,
            adding: None,
            places: Vec::new(),
            names: HashMap::new(),
            typed_folders: HashSet::new(),
            looking: None,
            closing: Closing::No,
            height: EditorHeight::Fills,
        }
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
    /// says about it (`WorkflowView::definition` and `report`). Call this
    /// after every accepted change. Text that was sent with that change counts
    /// as saved; text typed in other fields stays as it is.
    pub fn set_workflow(
        &mut self,
        definition: &Definition,
        report: &Report,
        cx: &mut Context<Self>,
    ) {
        self.definition = Rc::new(definition.clone());
        self.report = Rc::new(report.clone());
        self.read_words();
        for key in std::mem::take(&mut self.sent) {
            self.drafts.remove(&key);
            self.how.remove(&key);
            // Its box shows what the workflow holds now, as the workflow
            // writes it.
            self.resync.insert(key);
        }
        self.refused = None;
        if let Some((_, step)) = &self.adding
            && self.definition.find(step).is_some()
        {
            self.adding = None;
        }
        // Close was pressed while this change was being saved.
        if std::mem::replace(&mut self.closing, Closing::No) == Closing::Saving {
            self.request_close(cx);
        }
        cx.notify();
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
        for sentence in sentences(&self.definition, &self.catalogue, &self.zone) {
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
        self.more = subject == EditorSubject::Limits;
        self.subject = Some(subject);
        // The boxes go with what was shown. What was typed in them stays in
        // `drafts`, and nothing is sent for a box that is taken away.
        self.fields.clear();
        self.picker = None;
        self.choosing_action = false;
        self.removing = false;
        self.notice = None;
        self.closing = Closing::No;
        self.scroll.set_offset(gpui_kit::Point::default());
        cx.notify();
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
        !self.drafts.is_empty()
    }

    /// The last change this editor reported was refused: shows why beside the
    /// field it was made in, and puts that field back to what the workflow
    /// holds.
    pub fn show_refusal(&mut self, refusal: &DeskRefusal, cx: &mut Context<Self>) {
        // The person has to see why: a Close that was waiting no longer is.
        self.closing = Closing::No;
        self.looking = None;
        let from = std::mem::take(&mut self.sent);
        for key in &from {
            self.drafts.remove(key);
            self.how.remove(key);
            // The box is filled in again from the workflow on the next frame.
            self.resync.insert(key.clone());
        }
        let here = self.subject_key();
        let field = from
            .into_iter()
            .find(|(subject, _)| *subject == here)
            .map(|(_, field)| field);
        self.refused = Some(Refused {
            subject: here,
            field,
            reason: SharedString::from(refusal.reasons.join(" ")),
            fix: refusal.fix.clone().map(SharedString::from),
        });
        // A new step that was refused is not coming: ask again what it does.
        if let Some((slot, _)) = self.adding.take() {
            self.subject = Some(EditorSubject::NewStep(slot));
            self.fields.clear();
            let subject = self.subject_key();
            if let Some(refused) = &mut self.refused {
                refused.subject = subject;
                refused.field = Some(FieldId::Action);
            }
        }
        self.notice = None;
        cx.notify();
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
        let field = FieldId::How(input.to_owned());
        let key = (format!("step:{step}"), field);
        self.looking = None;
        match edits::folder(&self.definition, &self.catalogue, step, input, location) {
            Ok(edits) => {
                self.problems.remove(&key);
                // A box the location was typed in shows what the workflow
                // holds from here on, which may be written another way.
                let typed = (key.0.clone(), FieldId::Folder(input.to_owned()));
                self.drafts.remove(&typed);
                self.resync.insert(typed);
                self.send_from(key, edits, cx);
            }
            Err(why) => {
                self.problems.insert(key, SharedString::from(why));
                cx.notify();
            }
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
        let key = (format!("step:{step}"), FieldId::How(input.to_owned()));
        match edits::folder(&self.definition, &self.catalogue, step, input, location) {
            Ok(_) => true,
            Err(why) => {
                self.looking = None;
                self.problems.insert(key, SharedString::from(why));
                cx.notify();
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
        let subject = format!("step:{step}");
        self.looking = None;
        self.typed_folders
            .insert((subject.clone(), FieldId::Folder(input.to_owned())));
        self.problems.insert(
            (subject, FieldId::How(input.to_owned())),
            SharedString::from(why.to_owned()),
        );
        cx.notify();
    }

    /// The folder for this input is being looked at, to find where it really
    /// is. It ends with [`Self::folder_picked`] or [`Self::folder_refused`].
    pub fn folder_looking(&mut self, step: &StepId, input: &str, cx: &mut Context<Self>) {
        let key = (format!("step:{step}"), FieldId::How(input.to_owned()));
        self.problems.remove(&key);
        self.looking = Some(key);
        cx.notify();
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
        self.looking = None;
        self.problems.insert(
            (format!("step:{step}"), FieldId::How(input.to_owned())),
            SharedString::from(why.to_owned()),
        );
        cx.notify();
    }

    /// Whether the location of this folder is typed, because the folder
    /// window could not open for it.
    pub(super) fn types_folder(&self, input: &str) -> bool {
        self.typed_folders
            .contains(&self.key(&FieldId::Folder(input.to_owned())))
    }

    /// Whether this folder is being looked at.
    pub(super) fn looks_at_folder(&self, input: &str) -> bool {
        self.looking.as_ref() == Some(&self.key(&FieldId::How(input.to_owned())))
    }

    /// The change this editor last reported could not be sent at all. Nothing
    /// is waiting for an answer, what was typed stays as typed, and a step
    /// that was being added is chosen again.
    pub fn not_sent(&mut self, cx: &mut Context<Self>) {
        self.sent.clear();
        self.closing = Closing::No;
        self.looking = None;
        if let Some((slot, _)) = self.adding.take() {
            self.subject = Some(EditorSubject::NewStep(slot));
            self.fields.clear();
        }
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
            Some(EditorSubject::NewStep(_)) => "new".to_owned(),
            None => String::new(),
        }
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
    ) -> Entity<InputState> {
        let key = self.key(field);
        let again = self.resync.remove(&key);
        let searching = matches!(field, FieldId::ActionSearch | FieldId::SourceSearch);
        if let Some(known) = self.fields.get_mut(field) {
            let changed = known.accepted != accepted;
            accepted.clone_into(&mut known.accepted);
            let input = known.input.clone();
            if searching {
                return input;
            }
            // What is typed and not saved is read from the box itself on
            // every draw, so it never depends on when the box's own events
            // arrive. The box follows the workflow when what it held was
            // sent or refused, and when the workflow changed under a box
            // nobody had typed in.
            let shown = input.read(cx).value().to_string();
            let untouched = !self.drafts.contains_key(&key);
            if again || (changed && untouched) {
                self.drafts.remove(&key);
                if shown != accepted {
                    let accepted = accepted.to_owned();
                    input.update(cx, |input, cx| input.set_value(accepted, window, cx));
                }
            } else if shown == accepted {
                self.drafts.remove(&key);
            } else {
                self.drafts.insert(key, shown);
            }
            return input;
        }
        if again || self.drafts.get(&key).is_some_and(|draft| draft == accepted) {
            self.drafts.remove(&key);
        }
        let draft = if searching {
            None
        } else {
            self.drafts.get(&key).cloned()
        };
        let start = draft.unwrap_or_else(|| accepted.to_owned());
        let placeholder = placeholder.to_owned();
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder(placeholder);
            state.set_value(start, window, cx);
            state
        });
        let events = cx.subscribe_in(&input, window, {
            let field = field.clone();
            move |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => this.typed(&field, cx),
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.commit(&field, cx),
                InputEvent::Focus => {}
            }
        });
        self.fields.insert(
            field.clone(),
            Field {
                input: input.clone(),
                accepted: accepted.to_owned(),
                _events: events,
            },
        );
        input
    }

    /// What a text box holds now: `None` when it is not on screen.
    pub(super) fn text_of(&self, field: &FieldId, cx: &App) -> Option<String> {
        self.fields
            .get(field)
            .map(|field| field.input.read(cx).value().to_string())
    }

    fn typed(&mut self, field: &FieldId, cx: &mut Context<Self>) {
        if !self.fields.contains_key(field) {
            return;
        }
        // Whether the text is saved is read from the box when it is drawn.
        // What was said about the old text no longer holds.
        self.problems.remove(&self.key(field));
        cx.notify();
    }

    /// The person left a text box or pressed Enter in it: what it holds is
    /// turned into edits and reported, or the reason it cannot be used is
    /// shown beside it.
    fn commit(&mut self, field: &FieldId, cx: &mut Context<Self>) {
        let Some(known) = self.fields.get(field) else {
            return;
        };
        let text = known.input.read(cx).value().to_string();
        let key = self.key(field);
        if text == known.accepted || self.sent.contains(&key) {
            return;
        }
        if let FieldId::Folder(input) = field {
            // Where a folder is goes the way a chosen folder goes: the page
            // that owns the editor is told, and answers with the location.
            if let (Some(step), false) = (self.step_id().cloned(), text.trim().is_empty()) {
                cx.emit(StepEditorEvent::FolderTyped {
                    step,
                    input: input.clone(),
                    location: text.trim().to_owned(),
                });
            }
            return;
        }
        match self.edits_for(field, &text) {
            Ok(edits) if edits.is_empty() => {
                // Written another way, it is what the workflow holds already.
                self.drafts.remove(&key);
                self.resync.insert(key);
                cx.notify();
            }
            Ok(edits) => self.send_from(key, edits, cx),
            Err(why) => {
                self.problems.insert(key, SharedString::from(why));
                cx.notify();
            }
        }
    }

    /// Reports one deliberate change, and remembers which field it came from
    /// so that a refusal can be shown there.
    pub(super) fn send(&mut self, field: &FieldId, edits: Vec<Edit>, cx: &mut Context<Self>) {
        let key = self.key(field);
        self.send_from(key, edits, cx);
    }

    fn send_from(&mut self, key: Key, edits: Vec<Edit>, cx: &mut Context<Self>) {
        if edits.is_empty() {
            return;
        }
        self.problems.remove(&key);
        self.refused = None;
        self.notice = None;
        // Boxes that are numbered by where they stand hold other text once
        // one is added or taken away, so what was typed in them is let go.
        if !key.1.is_numbered() {
            let subject = key.0.clone();
            self.drafts
                .retain(|(of, field), _| *of != subject || !field.is_numbered());
        }
        if !self.sent.contains(&key) {
            self.sent.push(key);
        }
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
        let step = match new_step(&self.definition, &self.catalogue, &slot, picked) {
            Ok(step) => step,
            Err(why) => {
                self.problems
                    .insert(self.key(&FieldId::Action), SharedString::from(why));
                cx.notify();
                return;
            }
        };
        let id = step.id().clone();
        self.send(
            &FieldId::Action,
            vec![Edit::AddStep {
                at: slot.clone(),
                step,
            }],
            cx,
        );
        self.adding = Some((slot, id.clone()));
        self.subject = Some(EditorSubject::Step(id));
        self.fields.clear();
        self.choosing_action = false;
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
        self.units.clear();
        self.names.clear();
        self.typed_folders.clear();
        self.sent.clear();
        self.looking = None;
        self.refused = None;
        self.notice = None;
        self.picker = None;
        self.adding = None;
        self.removing = false;
        self.choosing_action = false;
        self.closing = Closing::No;
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.shut(cx);
        cx.emit(StepEditorEvent::Close);
    }

    /// Every box with text that is typed and not saved, and not on its way
    /// to being saved, in a steady order.
    fn unsaved(&self) -> Vec<&Key> {
        let mut keys: Vec<&Key> = self
            .drafts
            .keys()
            .filter(|key| !self.sent.contains(key))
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
        let shown: Vec<FieldId> = self.fields.keys().cloned().collect();
        for field in shown {
            if !matches!(field, FieldId::ActionSearch | FieldId::SourceSearch) {
                self.commit(&field, cx);
            }
        }
        if !self.unsaved().is_empty() {
            self.closing = Closing::Asking;
            self.scroll.set_offset(gpui_kit::Point::default());
            cx.notify();
        } else if self.sent.is_empty() {
            self.close(cx);
        } else {
            // What was just sent is answered first: a refusal has to be seen.
            self.closing = Closing::Saving;
            cx.notify();
        }
    }

    /// Escape: closes the innermost thing that is open, and the editor itself
    /// when nothing inside it is.
    pub fn back_out(&mut self, cx: &mut Context<Self>) {
        if self.closing == Closing::Asking {
            self.closing = Closing::No;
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
                                this.closing = Closing::No;
                                cx.notify();
                            })),
                    )
                    .child(
                        design::button("workflow-step-leave-yes", "Leave it", cx)
                            .accessibility_label("Leave it. What you typed is not saved")
                            .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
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

    /// The input of a **Do** step a finding is about, when its words name one.
    fn input_named(finding: &Finding, inputs: &BTreeSet<String>) -> Option<String> {
        inputs
            .iter()
            .find(|name| finding.message.contains(&format!("\"{name}\"")))
            .cloned()
    }

    /// The findings to show beside the input called `input`.
    pub(super) fn findings_beside(&self, input: &str, all: &BTreeSet<String>) -> Vec<&Finding> {
        self.findings()
            .into_iter()
            .filter(|finding| Self::input_named(finding, all).as_deref() == Some(input))
            .collect()
    }

    pub(super) fn finding_line(id: String, finding: &Finding, cx: &App) -> AnyElement {
        let (icon, word) = finding_look(finding.severity);
        let ink = match finding.severity {
            sovra_core::workflows::Severity::Error => cx.theme().danger,
            sovra_core::workflows::Severity::Warning => cx.theme().warning,
        };
        Self::line(
            id,
            icon,
            Some(ink),
            format!("{word}: {}", finding.message),
            Role::Note,
            cx,
        )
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
        let sentence = SharedString::from(sentence);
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
                    .on_click(cx.listener(|this, _, _, cx| this.request_close(cx))),
            )
            .into_any_element()
    }

    /// What stands over the fields: a refusal that belongs to no field, what
    /// the last change did, and what the checker found that belongs to no
    /// field.
    fn top_notes(&self, beside_fields: &BTreeSet<String>, cx: &App) -> Vec<AnyElement> {
        let mut notes = Vec::new();
        if let Some(refused) = &self.refused
            && refused.subject == self.subject_key()
            && refused.field.is_none()
        {
            notes.push(Self::refusal_card(
                "workflow-step-refused".to_owned(),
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
            notes.push(Self::finding_line(
                format!("workflow-step-finding-{shown}"),
                finding,
                cx,
            ));
            shown += 1;
        }
        notes
    }

    fn refusal_card(id: String, refused: &Refused, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        let said = match &refused.fix {
            Some(fix) => format!("Not changed. {} {fix}", refused.reason),
            None => format!("Not changed. {}", refused.reason),
        };
        design::announced(
            h_flex()
                .id(SharedString::from(id))
                .test_support()
                .role(Role::Alert)
                .aria_label(SharedString::from(said.clone())),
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
        .child(div().flex_1().min_w_0().whitespace_normal().child(said))
        .into_any_element()
    }

    /// What is said under one field: why its text cannot be used, that it is
    /// not saved yet, and why the last change made from it was refused.
    pub(super) fn field_notes(&self, field: &FieldId, cx: &App) -> Vec<AnyElement> {
        let key = self.key(field);
        let dom = field.dom();
        let mut notes = Vec::new();
        if let Some(refused) = &self.refused
            && refused.subject == key.0
            && refused.field.as_ref() == Some(field)
        {
            notes.push(Self::refusal_card(format!("{dom}-refused"), refused, cx));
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
        if self.drafts.contains_key(&key) {
            notes.push(Self::line(
                format!("{dom}-unsaved"),
                IconName::PenLine,
                None,
                "Not saved yet. Press Enter or leave this box to save it.".to_owned(),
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
            "A few words of your own, shown on the step. Leave it empty to have none.",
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
                            })),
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
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            let step = confirm.clone();
                                            this.removing = false;
                                            this.send(
                                                &FieldId::Remove,
                                                vec![Edit::RemoveStep { step }],
                                                cx,
                                            );
                                        },
                                    )),
                                )
                                .child(
                                    design::button("workflow-step-remove-no", "Keep them", cx)
                                        .ghost()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.removing = false;
                                            cx.notify();
                                        })),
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
            self.closing = Closing::No;
        }
        let closing = (self.closing == Closing::Saving).then(|| {
            Self::line(
                "workflow-step-closing".to_owned(),
                IconName::LoaderCircle,
                None,
                "Saving what you typed, then closing…".to_owned(),
                Role::Status,
                cx,
            )
        });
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
                    .track_scroll(&self.scroll)
                    .child(form),
            ),
        }
    }
}
