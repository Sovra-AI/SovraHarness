//! Trying, running and stopping the workflow the pane shows.
//!
//! **Try it**, **Run** and **Turn on** stand beside the switch, and the one the
//! workflow needs next stands out ([`next`]). A press is named once, here, and
//! that name goes with it unchanged, so a press that is delivered twice is
//! still one run. While something of this workflow runs, and for as long as a
//! run is looked at, a bar stands over the pane and does not scroll away: it
//! says what is going on, and holds **Stop**.
//!
//! What a run does is read from `sovra_core::workflow_runs::RunsState`. The
//! pane keeps only which run the person is looking at, and the press that has
//! no answer yet.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _,
    button::{Button, ButtonVariants},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, div,
};
use sovra_core::Command;
use sovra_core::workflow_desk::{DeskCommand, NextStep, PersonAt, StaysOff, WorkflowView};
use sovra_core::workflow_runs::{
    EverythingStopped, RunAsked, RunRefusal, RunRow, RunWatch, RunsState, StopWhat, WhyNot,
    WorkflowCommand, WorkflowEvent,
};
use sovra_core::workflows::{DefinitionHash, RunCursor, RunId, StepState, When, WorkflowId};

use super::{FirstTry, Keyboard, NOT_READY, Reveal, Sheet, WorkflowPane};
use crate::RuntimeClient;
use crate::design::{self, SovraStyled as _, Surface, TextRole, WidthClass};
use crate::shell::Shell;
use crate::workflow_panel::apps::{what_a_try_does, what_a_try_is};
use crate::workflow_panel::parts::{self, Sign, Tone};
use crate::workflow_panel::questions::Place;
use crate::workflow_panel::{EditorSubject, StepEditor, words};

/// Said when something typed cannot be saved, so what is on screen is not yet
/// what would be tried.
const SAVE_FIRST: &str =
    "You have not saved what you typed. Save it or leave it, then press again.";
/// Why **Run** cannot be pressed while the working copy is not in use, with the
/// ways on that there are. Undo goes back no further than the last time a
/// version was brought back or Sovra was started.
fn why_run_waits(view: &WorkflowView) -> String {
    const FIRST: &str = "Run starts the version in use. Use your changes first";
    if view.can_undo {
        return format!("{FIRST}, or undo them.");
    }
    view.versions.iter().find(|row| row.in_use).map_or_else(
        || format!("{FIRST}."),
        |row| {
            format!(
                "{FIRST}, or restore {} under Versions.",
                words::version_title(row)
            )
        },
    )
}

/// Said once workflows were let run again from here.
pub(crate) const RESUMED: &str = "Workflows may run again. Runs that were stopped stay stopped.";

/// The button that stands out in the pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Next {
    /// The way to the first thing to fill in or fix.
    Finish,
    Try,
    /// The way to the change that waits for an answer: nothing else is left.
    Answer,
    TurnOn,
    /// The way to the changes that can be put into use.
    Use,
    Run,
    /// Nothing: it is on, and it runs by itself.
    Nothing,
}

/// Which button stands out for the workflow in `view`. What is left to do is
/// the desk's to say ([`NextStep`]), so that this pane, the list and a phone
/// never point at different things.
pub(super) fn next(view: &WorkflowView) -> Next {
    if view.on && !view.changes_not_in_use {
        return if by_hand(view) {
            Next::Run
        } else {
            Next::Nothing
        };
    }
    match view.next {
        Some(NextStep::Finish) => Next::Finish,
        Some(NextStep::Try) => Next::Try,
        Some(NextStep::TurnOn) if !view.on => Next::TurnOn,
        Some(NextStep::TurnOn) => Next::Use,
        // Nothing is left to do but to answer.
        None if suggestion_waits(view) => Next::Answer,
        None => Next::Nothing,
    }
}

/// The button of the header that stands out. While everything is stopped
/// neither a try nor a run can start, and the one that lets workflows run
/// again stands out in its place.
const fn stands_out(next: Next, all_stopped: bool) -> Next {
    match next {
        Next::Try | Next::Run if all_stopped => Next::Nothing,
        Next::Finish
        | Next::Try
        | Next::Answer
        | Next::TurnOn
        | Next::Use
        | Next::Run
        | Next::Nothing => next,
    }
}

/// Whether a change Sovra's helper suggests keeps this version out of use.
fn suggestion_waits(view: &WorkflowView) -> bool {
    view.turn_on_blockers
        .iter()
        .any(|reason| reason.kind == StaysOff::SuggestionWaiting)
}

const fn by_hand(view: &WorkflowView) -> bool {
    matches!(view.definition.when, When::ByHand)
}

/// The two ways a press here starts something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Start {
    Try,
    Run { scheduled_too: bool },
}

/// Which version of the workflow a press is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Version {
    /// The one on screen, with what was typed there: that is saved first.
    OnScreen(DefinitionHash),
    /// The one in use, pressed for where this pane is not looked at: by the
    /// workflow's name in chat, or on its card on Skills. What is being
    /// changed in the pane is neither run nor touched.
    InUse(DefinitionHash),
}

/// One press of **Try it** or **Run**, until it is answered.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Press {
    start: Start,
    /// Made up once, and sent unchanged.
    name: String,
    by: PersonAt,
    /// The version that was on screen. `None` when something the person typed
    /// or moved was still being saved: it counts for that version then.
    read: Option<DefinitionHash>,
    sent: bool,
}

/// Why the last press did nothing, and what to put right first.
#[derive(Debug, Clone, PartialEq, Eq)]
struct NotDone {
    /// What kind of reason it is, when the service gave one. The way to put
    /// it right is chosen by this, never by the words.
    kind: Option<WhyNot>,
    reason: String,
    to_fix: Vec<String>,
    /// The stop of everything that Sovra cannot read any more. It is lifted
    /// by a second press, once the reason was read.
    unreadable: Option<RunId>,
}

impl NotDone {
    fn because(reason: impl Into<String>) -> Self {
        Self {
            kind: None,
            reason: reason.into(),
            to_fix: Vec::new(),
            unreadable: None,
        }
    }
}

/// The run the person is looking at, in place of the workflow as it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Shown {
    pub(super) run: RunId,
    /// Known before the run itself arrives, so that a try is never without
    /// the word **Simulated**.
    pub(super) trial: bool,
}

/// Where the pane goes without another press. Only the last thing the person
/// did decides that, and whatever they open next takes it back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Goes {
    Nowhere,
    /// The workflow was just opened: to a run of it that is going, as soon as
    /// the list of runs says there is one.
    ToWhatIsGoing,
    /// **Try it** or **Run** was pressed: to what that starts.
    ToWhatStarts,
    /// What was started is on screen: to the first question it asks.
    ToItsQuestion,
}

/// What the line under the workflow's state says about a run, so that it can
/// go once it is no longer so.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Said {
    words: String,
    /// The run that started. `None` for a stop.
    started: Option<RunId>,
}

/// What the pane keeps about running its workflow.
pub(super) struct Running {
    /// Names every press together with `presses`: no two launches of Sovra
    /// have the same one.
    launch: u128,
    presses: u64,
    press: Option<Press>,
    /// What else was asked for here and is not answered yet.
    waits: Waits,
    /// The stop of everything that was to be lifted by the last press.
    lifting: Option<RunId>,
    refused: Option<NotDone>,
    pub(super) shown: Option<Shown>,
    goes: Goes,
    said: Option<Said>,
    /// Workflows were let run again here, and nothing was done since.
    resumed: bool,
    /// The list of runs was refused, because Sovra was starting up. It is
    /// asked for again once runs are heard of.
    unlisted: bool,
    /// The older runs that were asked for last: those after this one.
    older: Option<RunCursor>,
    /// Why they could not be read.
    older_problem: Option<String>,
}

impl Running {
    pub(super) const fn new(launch: u128) -> Self {
        Self {
            launch,
            presses: 0,
            press: None,
            waits: Waits::Nothing,
            lifting: None,
            refused: None,
            shown: None,
            goes: Goes::Nowhere,
            said: None,
            resumed: false,
            unlisted: false,
            older: None,
            older_problem: None,
        }
    }

    /// Lets go of everything about one workflow. The count of presses goes on.
    pub(super) fn start_over(&mut self) {
        *self = Self {
            presses: self.presses,
            ..Self::new(self.launch)
        };
    }

    fn name_a_press(&mut self, start: Start) -> String {
        self.presses += 1;
        let what = match start {
            Start::Try => "try",
            Start::Run { .. } => "run",
        };
        format!("{what}-{:032x}-{}", self.launch, self.presses)
    }

    fn is_press(&self, name: &str) -> bool {
        self.press.as_ref().is_some_and(|press| press.name == name)
    }

    /// **Try it** or **Run** was pressed and has no answer yet.
    pub(super) const fn is_pressed(&self) -> bool {
        self.press.is_some()
    }

    pub(super) const fn is_unlisted(&self) -> bool {
        self.unlisted
    }

    pub(super) fn ask_for_older(&mut self, after: RunCursor) {
        self.older = Some(after);
        self.older_problem = None;
    }

    /// Whether the runs after `cursor` were asked for and are not here yet.
    pub(super) fn older_asked(&self, cursor: Option<&RunCursor>) -> bool {
        self.older.is_some() && self.older.as_ref() == cursor
    }

    pub(super) fn older_problem(&self) -> Option<&str> {
        self.older_problem.as_deref()
    }

    pub(super) fn older_not_read(&mut self, why: impl Into<String>) {
        self.older = None;
        self.older_problem = Some(why.into());
    }

    /// The person opened something here, so the pane stays with that.
    pub(super) fn stay(&mut self) {
        self.goes = Goes::Nowhere;
    }

    /// The person reads on: a question that is asked later does not take them
    /// away from where they are. What they started is still shown.
    pub(super) fn read_on(&mut self) {
        if self.goes == Goes::ToItsQuestion {
            self.stay();
        }
    }

    /// What was refused is over: something about the workflow changed.
    pub(super) fn forget_refusal(&mut self) {
        self.refused = None;
    }

    /// A change that had to be saved first was not made, so the press it was
    /// for is let go. Why is said where the change was made.
    pub(super) fn not_saved(&mut self) {
        if self.press.as_ref().is_some_and(|press| !press.sent) {
            self.press = None;
        }
    }
}

/// What a person asked for besides a run or a try, until it is answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waits {
    Nothing,
    Stop,
    /// Let workflows run again.
    Resume,
}

/// What **Stop** in the bar stops.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stops {
    One(RunId),
    All(WorkflowId),
}

impl WorkflowPane {
    // -----------------------------------------------------------------------
    // Reading the runs
    // -----------------------------------------------------------------------

    pub(super) fn runs<'a>(&self, cx: &'a App) -> Option<&'a RunsState> {
        let shell = self.shell.upgrade()?;
        Some(&shell.read(cx).workspace().workflow_runs)
    }

    /// The run the person is looking at, once it is here.
    pub(super) fn shown_in<'a>(&self, runs: &'a RunsState) -> Option<&'a RunWatch> {
        let shown = self.running.shown.as_ref()?;
        runs.watched
            .as_deref()
            .filter(|watched| watched.run == shown.run)
    }

    /// Whether the run on screen is still going.
    pub(super) fn watching_one_go(&self, cx: &App) -> bool {
        self.runs(cx)
            .and_then(|runs| self.shown_in(runs))
            .is_some_and(|run| run.in_progress)
    }

    /// The runs of this workflow that are going and are not the one shown,
    /// newest first.
    fn others_going<'a>(&self, runs: &'a RunsState) -> Vec<&'a RunRow> {
        let shown = self.running.shown.as_ref().map(|shown| &shown.run);
        runs.listed
            .as_deref()
            .filter(|listed| Some(&listed.workflow) == self.wanted.as_ref())
            .map(|listed| {
                listed
                    .runs
                    .iter()
                    .filter(|row| row.in_progress && Some(&row.run) != shown)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether a try of this workflow is being started or is going, on
    /// screen or not.
    pub(super) fn is_being_tried(&self, cx: &App) -> bool {
        let starting = self
            .running
            .press
            .as_ref()
            .is_some_and(|press| press.start == Start::Try);
        starting
            || self.runs(cx).is_some_and(|runs| {
                self.shown_in(runs)
                    .is_some_and(|run| run.trial && run.in_progress)
                    || self.others_going(runs).iter().any(|run| run.trial)
            })
    }

    fn all_stopped<'a>(&self, cx: &'a App) -> Option<&'a EverythingStopped> {
        self.runs(cx)?.standing.everything_stopped.as_ref()
    }

    /// The run that is looked at.
    pub(crate) fn run_on_screen(&self) -> Option<RunId> {
        self.running.shown.as_ref().map(|shown| shown.run.clone())
    }

    /// The questions this workflow waits on, as their cards.
    pub(super) fn questions(&self, cx: &App) -> Option<AnyElement> {
        let shell = self.shell.upgrade()?;
        let shell = shell.read(cx);
        let questions = &shell.workflow_questions;
        questions
            .read(cx)
            .has_any(
                self.wanted.as_ref()?,
                &shell.workspace().workflow_runs,
                Place::Pane(self.running.shown.as_ref().map(|shown| &shown.run)),
            )
            .then(|| {
                div()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .child(questions.clone())
                    .into_any_element()
            })
    }

    // -----------------------------------------------------------------------
    // What the person does
    // -----------------------------------------------------------------------

    pub(super) fn send_run(command: WorkflowCommand, cx: &mut Context<Self>) -> bool {
        let sent = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Workflow(command))
            .is_ok();
        cx.notify();
        sent
    }

    /// Asks for the runs of the workflow that was just opened, and to be told
    /// when they change.
    pub(super) fn list_runs(&mut self, catch_up: bool, cx: &mut Context<Self>) {
        let Some(workflow) = self.wanted.clone() else {
            return;
        };
        if catch_up {
            self.running.goes = Goes::ToWhatIsGoing;
        }
        self.running.unlisted = !Self::send_run(WorkflowCommand::ListRuns { workflow }, cx);
    }

    /// **Run**, wherever it is pressed: the button here, the workflow's card
    /// on Skills, and its name sent in chat. `scheduled_too` is set where the
    /// button says **Run now**.
    ///
    /// Gives back the name of the press, which its answer has too. `None` when
    /// a press before it is not answered yet, or when this one could not be
    /// sent, and that is said here.
    pub(crate) fn run(
        &mut self,
        version: Version,
        scheduled_too: bool,
        by: PersonAt,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if self.running.press.is_some() {
            return None;
        }
        self.press(Start::Run { scheduled_too }, version, by, cx);
        self.running.press.as_ref().map(|press| press.name.clone())
    }

    /// **Try it** or **Run** was pressed. What was typed and not saved is
    /// saved first, so that what is tried is what the person sees.
    fn press(&mut self, start: Start, version: Version, by: PersonAt, cx: &mut Context<Self>) {
        if self.running.press.is_some() {
            return;
        }
        let (read, on_screen) = match version {
            Version::OnScreen(read) => (read, true),
            Version::InUse(read) => (read, false),
        };
        let editing = on_screen && self.editor.read(cx).subject().is_some();
        let saving = editing || (on_screen && !self.in_flight.is_empty());
        let name = self.running.name_a_press(start);
        self.running.refused = None;
        self.running.resumed = false;
        self.problem = None;
        self.more_open = false;
        self.sheet = Sheet::None;
        self.running.goes = Goes::ToWhatStarts;
        self.running.press = Some(Press {
            start,
            name,
            by,
            read: (!saving).then_some(read),
            sent: false,
        });
        if editing {
            // It closes once everything typed is saved, and says so.
            self.editor.update(cx, StepEditor::request_close);
            if self.editor.read(cx).is_asking() {
                self.running.press = None;
                self.running.refused = Some(NotDone::because(SAVE_FIRST));
                self.keyboard = Some(Keyboard::Editor);
                self.reveal.set(Some(Reveal::Editor));
            }
        }
        if !saving {
            self.send_press_for(read, cx);
        }
        cx.notify();
    }

    /// Sends the press that waits, when nothing is being saved any more.
    /// `now` is the workflow as it is.
    pub(super) fn send_press(&mut self, now: DefinitionHash, cx: &mut Context<Self>) {
        if !self.in_flight.is_empty() || self.editor.read(cx).subject().is_some() {
            return;
        }
        let Some(press) = self.running.press.as_ref().filter(|press| !press.sent) else {
            return;
        };
        // Someone else changed it between the frame and the press.
        if press.read.is_some_and(|read| read != now) {
            self.running.press = None;
            self.look_again(cx);
            return;
        }
        self.send_press_for(now, cx);
    }

    /// The person says yes to the folders **Try it** named, in the workflow
    /// they read them in. The try goes once the desk has written the yes down.
    pub(super) fn let_try_read(&mut self, read: DefinitionHash, cx: &mut Context<Self>) {
        let Some(view) = self.open_view(cx) else {
            return;
        };
        if view.hash != read {
            self.look_again(cx);
            return;
        }
        let id = view.id.clone();
        self.problem = None;
        self.close_sheet(cx);
        if self.send(DeskCommand::LetTryRead { id, seen: read }, cx) {
            let name = self.running.name_a_press(Start::Try);
            let by = self.person_at(cx);
            self.running.refused = None;
            self.running.goes = Goes::ToWhatStarts;
            self.running.press = Some(Press {
                start: Start::Try,
                name,
                by,
                read: Some(read),
                sent: false,
            });
        }
    }

    /// Sends the press that stands here, for the version `now`.
    fn send_press_for(&mut self, now: DefinitionHash, cx: &mut Context<Self>) {
        // A try would read what the helper chose: the person is asked first.
        if self.first_try == FirstTry::AsksFirst
            && self
                .running
                .press
                .as_ref()
                .is_some_and(|press| press.start == Start::Try)
        {
            self.running.press = None;
            self.open_sheet(Sheet::TryReads { read: now }, cx);
            return;
        }
        let (Some(workflow), Some(press)) = (self.wanted.clone(), &mut self.running.press) else {
            return;
        };
        press.sent = true;
        let Press {
            start, name, by, ..
        } = press.clone();
        let command = match start {
            Start::Try => WorkflowCommand::TryNow {
                workflow,
                seen: now,
                press: name,
                by,
            },
            Start::Run { scheduled_too } => WorkflowCommand::RunNow {
                workflow,
                seen: now,
                press: name,
                by,
                scheduled_too,
                agreed: false,
                chat: None,
            },
        };
        if !Self::send_run(command, cx) {
            self.running.press = None;
            self.running.refused = Some(NotDone::because(NOT_READY));
        }
    }

    fn stop(&mut self, what: Stops, cx: &mut Context<Self>) {
        let by = self.person_at(cx);
        self.running.refused = None;
        let sent = Self::send_run(
            match what {
                Stops::One(run) => WorkflowCommand::StopRun { run, by },
                Stops::All(workflow) => WorkflowCommand::StopWorkflow { workflow, by },
            },
            cx,
        );
        self.asked_for(Waits::Stop, sent);
    }

    fn asked_for(&mut self, what: Waits, sent: bool) {
        if sent {
            self.running.waits = what;
        } else {
            self.running.refused = Some(NotDone::because(NOT_READY));
        }
    }

    /// **Let workflows run again**: lifts the stop that was on screen, and no
    /// newer one. `unreadable_too` is the press after Sovra said that it
    /// cannot read that stop any more.
    fn resume(&mut self, stop: RunId, unreadable_too: bool, cx: &mut Context<Self>) {
        let by = self.person_at(cx);
        self.running.refused = None;
        self.running.lifting = Some(stop.clone());
        let sent = Self::send_run(
            WorkflowCommand::ResumeEverything {
                stop,
                by,
                unreadable_too,
            },
            cx,
        );
        self.asked_for(Waits::Resume, sent);
    }

    /// Shows the run that asks a question, with the question in sight.
    pub(crate) fn show_question(&mut self, run: RunId, trial: bool, cx: &mut Context<Self>) {
        if self.run_on_screen().as_ref() != Some(&run) {
            self.show_run(Shown { run, trial }, cx);
        }
        self.running.stay();
        self.sheet = Sheet::None;
        self.reveal.set(Some(Reveal::Questions));
        cx.notify();
    }

    /// Shows a run in place of the workflow, and asks to be told about it.
    /// There is no other way to a run: one that was not asked for would stand
    /// still on screen.
    pub(super) fn show_run(&mut self, shown: Shown, cx: &mut Context<Self>) {
        let run = shown.run.clone();
        self.leave_runs_tab();
        self.running.stay();
        self.unsay();
        self.running.resumed = false;
        self.running.shown = Some(shown);
        self.sheet = Sheet::None;
        self.more_open = false;
        self.renaming = false;
        Self::send_run(WorkflowCommand::OpenRun { run }, cx);
    }

    /// A press here started `run`. It is shown when the person opened nothing
    /// else since. Otherwise it is in the list of runs, and what they look at
    /// stays.
    fn started(&mut self, run: Shown, words: String, cx: &mut Context<Self>) {
        let started = Some(run.run.clone());
        if self.running.goes == Goes::ToWhatStarts {
            self.reveal.set(Some(Reveal::Run));
            self.show_run(run, cx);
            self.running.goes = Goes::ToItsQuestion;
        }
        self.say(words, started);
    }

    /// Says something about a run under the workflow's state.
    fn say(&mut self, words: String, started: Option<RunId>) {
        self.happened = Some(words.clone());
        self.running.said = Some(Said { words, started });
    }

    /// Takes back what was said about a run, unless something else was said
    /// since.
    fn unsay(&mut self) {
        if let Some(said) = self.running.said.take()
            && self.happened.as_ref() == Some(&said.words)
        {
            self.happened = None;
        }
    }

    /// "It has started" goes once that run has ended: how it ended is said on
    /// its card and in the list.
    fn unsay_what_ended(&mut self, runs: &RunsState) {
        let Some(run) = self
            .running
            .said
            .as_ref()
            .and_then(|said| said.started.as_ref())
        else {
            return;
        };
        let watched = runs
            .watched
            .as_deref()
            .is_some_and(|watched| watched.run == *run && !watched.in_progress);
        let listed = runs.listed.as_deref().is_some_and(|listed| {
            listed
                .runs
                .iter()
                .any(|row| row.run == *run && !row.in_progress)
        });
        if watched || listed {
            self.unsay();
        }
    }

    /// What the person started asks its first question: it is brought into
    /// view, when they did nothing else since.
    fn go_to_its_question(&mut self, runs: &RunsState) {
        if self.running.goes != Goes::ToItsQuestion {
            return;
        }
        let Some(run) = self.run_on_screen() else {
            return;
        };
        if runs.questions.iter().any(|question| question.run == run) {
            self.running.stay();
            self.reveal.set(Some(Reveal::Questions));
        }
    }

    /// Puts the run on screen away. A run that is going goes on.
    pub(super) fn leave_run(&mut self, cx: &mut Context<Self>) {
        if self.running.shown.take().is_none() {
            return;
        }
        self.running.stay();
        self.unsay();
        self.keyboard = Some(Keyboard::Pane);
        // Nothing holds the shell here: this is always a press in the pane.
        self.shell
            .update(cx, |shell, _| shell.close_watched_run())
            .ok();
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // What the service says
    // -----------------------------------------------------------------------

    /// Takes in one thing that happened about running workflows. `runs` is
    /// the state with that event already folded in.
    pub(crate) fn run_event(
        &mut self,
        event: &WorkflowEvent,
        runs: &RunsState,
        cx: &mut Context<Self>,
    ) {
        let Some(wanted) = self.wanted.clone() else {
            return;
        };
        match event {
            WorkflowEvent::TryAnswered { press, answer, .. } if self.running.is_press(press) => {
                self.running.press = None;
                let run = Shown {
                    run: answer.run().clone(),
                    trial: true,
                };
                self.started(run, answer.words(), cx);
            }
            WorkflowEvent::StartAnswered { press, answer, .. } if self.running.is_press(press) => {
                self.running.press = None;
                match answer.run() {
                    Some(run) => {
                        let run = Shown {
                            run: run.clone(),
                            trial: false,
                        };
                        self.started(run, answer.words(), cx);
                    }
                    None => {
                        self.running.refused = Some(NotDone {
                            kind: answer.why_not(),
                            ..NotDone::because(answer.words())
                        });
                    }
                }
            }
            WorkflowEvent::Runs { runs: page } if page.workflow == wanted => {
                self.running.unlisted = false;
                if self.running.goes == Goes::ToWhatIsGoing {
                    self.running.stay();
                    // One that waits for the person comes before a newer one
                    // that does not.
                    let going = || page.runs.iter().filter(|row| row.in_progress);
                    if let Some(row) = going().find(|row| row.needs_you).or_else(|| going().next())
                    {
                        self.show_run(
                            Shown {
                                run: row.run.clone(),
                                trial: row.trial,
                            },
                            cx,
                        );
                    }
                }
            }
            WorkflowEvent::Standing(_) if self.running.unlisted => self.list_runs(false, cx),
            WorkflowEvent::Stopped {
                what,
                stopped,
                not_stopped,
                ..
            } if self.is_about(what, stopped, runs) => {
                self.running.waits = Waits::Nothing;
                self.running.refused = None;
                if !stopped.is_empty() && !matches!(what, StopWhat::TurnedOff(_)) {
                    self.say("Stopped.".to_owned(), None);
                }
                if let Some((_, why)) = not_stopped.first() {
                    self.running.refused = Some(NotDone::because(why.clone()));
                }
            }
            WorkflowEvent::Refused(refusal) => self.run_refused(refusal, &wanted, runs),
            WorkflowEvent::Failed { message } if self.waits() => {
                self.running.press = None;
                self.running.waits = Waits::Nothing;
                self.running.refused = Some(NotDone::because(message.clone()));
            }
            WorkflowEvent::Failed { message } if self.running.older.is_some() => {
                self.running.older_not_read(message.clone());
            }
            WorkflowEvent::Resumed => {
                self.running.resumed = self.running.waits == Waits::Resume;
                self.running.waits = Waits::Nothing;
                self.running.refused = None;
            }
            WorkflowEvent::TryAnswered { .. }
            | WorkflowEvent::StartAnswered { .. }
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
            | WorkflowEvent::Failed { .. } => {}
        }
        self.unsay_what_ended(runs);
        self.go_to_its_question(runs);
        self.draw_run(runs, cx);
        cx.notify();
    }

    /// Whether something the person pressed here has no answer yet.
    fn waits(&self) -> bool {
        self.running.press.is_some() || self.running.waits != Waits::Nothing
    }

    /// Whether `run` is one of this workflow's, as far as the pane knows.
    fn is_ours(&self, run: &RunId, runs: &RunsState) -> bool {
        self.running
            .shown
            .as_ref()
            .is_some_and(|shown| shown.run == *run)
            || runs
                .listed
                .as_deref()
                .filter(|listed| Some(&listed.workflow) == self.wanted.as_ref())
                .is_some_and(|listed| listed.runs.iter().any(|row| row.run == *run))
    }

    fn is_about(&self, what: &StopWhat, stopped: &[RunId], runs: &RunsState) -> bool {
        match what {
            StopWhat::Run(run) => self.is_ours(run, runs),
            StopWhat::Workflow(workflow) | StopWhat::TurnedOff(workflow) => {
                Some(workflow) == self.wanted.as_ref()
            }
            StopWhat::Everything => stopped.iter().any(|run| self.is_ours(run, runs)),
        }
    }

    fn run_refused(&mut self, refusal: &RunRefusal, wanted: &WorkflowId, runs: &RunsState) {
        let ours = match (&refusal.press, &refusal.workflow, &refusal.run) {
            (Some(press), _, _) => self.running.is_press(press),
            (None, Some(workflow), _) => workflow == wanted,
            (None, None, Some(run)) => self.is_ours(run, runs),
            // Everything, which is this workflow too when it was asked here.
            (None, None, None) => {
                refusal.asked == RunAsked::ResumeEverything && self.running.waits == Waits::Resume
            }
        };
        if !ours {
            return;
        }
        match refusal.asked {
            RunAsked::Run | RunAsked::Try => self.running.press = None,
            RunAsked::StopRun | RunAsked::StopWorkflow | RunAsked::ResumeEverything => {
                self.running.waits = Waits::Nothing;
            }
            // Sovra is still starting up. Nobody pressed for the list.
            RunAsked::ListRuns => {
                self.running.unlisted = true;
                return;
            }
            RunAsked::OpenRun => {
                // Another run was opened since, and that one stays.
                if self.run_on_screen() != refusal.run {
                    return;
                }
                self.running.shown = None;
            }
            RunAsked::MoreRuns => {
                self.running.older_not_read(refusal.reason.clone());
                return;
            }
            RunAsked::Answer
            | RunAsked::FinishWait
            | RunAsked::StopEverything
            | RunAsked::ListQuestions => return,
        }
        let unreadable = self
            .running
            .lifting
            .take()
            .filter(|_| parts::cannot_read_the_stop(refusal));
        self.running.refused = Some(NotDone {
            kind: Some(refusal.kind),
            reason: refusal.reason.clone(),
            to_fix: refusal.to_fix.clone(),
            unreadable,
        });
    }

    // -----------------------------------------------------------------------
    // Drawing
    // -----------------------------------------------------------------------

    /// **Try it**, **Turn on** and **Run**, for the row that holds the switch.
    /// `may_stand_out` is false beside another button that is the marked one.
    pub(super) fn run_buttons(
        &self,
        view: &WorkflowView,
        may_stand_out: bool,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let next = stands_out(next(view), self.all_stopped(cx).is_some());
        // Where the chat under the pane waits for an answer, the way back there
        // is what stands out.
        let marked = may_stand_out && !self.is_asked_in_chat(cx);
        let read = view.hash;
        let pressed = self.running.press.as_ref().map(|press| press.start);
        // While a run is looked at that is still going, the bar over the pane
        // is where it is stopped or left.
        let busy = pressed.is_some() || self.watching_one_go(cx);
        let a_try = what_a_try_does(&self.apps.a_try_looks_in(&view.definition));
        let mut row = vec![
            design::button(
                "workflow-try",
                if pressed == Some(Start::Try) {
                    "Starting…"
                } else {
                    "Try it"
                },
                cx,
            )
            .icon(IconName::Eye)
            .when(next == Next::Try && marked, ButtonVariants::primary)
            .disabled(busy)
            .accessibility_label(SharedString::from(format!(
                "Try it. {}",
                a_try.trim_end_matches('.')
            )))
            .tooltip(SharedString::from(format!(
                "Shows what each step would do. {a_try}"
            )))
            .on_click(cx.listener(move |pane, event: &ClickEvent, _, cx| {
                // A double click is one press, however soon the first is over.
                if event.click_count() == 1 {
                    let by = pane.person_at(cx);
                    pane.press(Start::Try, Version::OnScreen(read), by, cx);
                }
            }))
            .map(design::in_sight)
            .into_any_element(),
        ];
        if next == Next::TurnOn {
            row.push(
                design::button("workflow-turn-on", "Turn on", cx)
                    .when(marked, ButtonVariants::primary)
                    .disabled(busy)
                    .accessibility_label("Turn on this workflow")
                    .on_click(cx.listener(move |pane, _, _, cx| pane.turn_on(read, false, cx)))
                    .map(design::in_sight)
                    .into_any_element(),
            );
        }
        if next == Next::Answer {
            row.push(
                Self::see_the_change(cx)
                    .primary()
                    .disabled(busy)
                    .map(design::in_sight)
                    .into_any_element(),
            );
        }
        // The changes stand right under this row, with their own button. A run
        // on screen comes between.
        if next == Next::Use && self.looking_at_a_run() {
            row.push(
                design::button("workflow-see-changes", "See your changes", cx)
                    .primary()
                    .disabled(busy)
                    .accessibility_label("See your changes, and use them")
                    .on_click(cx.listener(|pane, _, _, cx| {
                        pane.leave_run(cx);
                        pane.reveal.set(Some(Reveal::Changes));
                    }))
                    .map(design::in_sight)
                    .into_any_element(),
            );
        }
        if view.on {
            let scheduled_too = !by_hand(view);
            let start = Start::Run { scheduled_too };
            row.push(
                design::button(
                    "workflow-run",
                    if pressed == Some(start) {
                        "Starting…"
                    } else if scheduled_too {
                        "Run now"
                    } else {
                        "Run"
                    },
                    cx,
                )
                .icon(IconName::Play)
                .when(next == Next::Run, ButtonVariants::primary)
                .disabled(busy || view.changes_not_in_use)
                .accessibility_label(if scheduled_too {
                    "Run this workflow now"
                } else {
                    "Run this workflow"
                })
                .on_click(cx.listener(move |pane, event: &ClickEvent, _, cx| {
                    if event.click_count() == 1 {
                        let by = pane.person_at(cx);
                        pane.run(Version::OnScreen(read), scheduled_too, by, cx);
                    }
                }))
                .map(design::in_sight)
                .into_any_element(),
            );
        }
        row
    }

    /// What stands under the buttons: why the last press did nothing, with
    /// what to put right, and why **Run** cannot be pressed.
    pub(super) fn run_lines(&self, view: &WorkflowView, cx: &Context<Self>) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let refused = self.running.refused.as_ref();
        let run_waits = view.on && view.changes_not_in_use;
        // While only a stop is in the way, lifting it is what comes next.
        let stopped = self.everything_stopped(matches!(next(view), Next::Try | Next::Run), cx);
        if refused.is_none() && !run_waits && stopped.is_none() {
            return None;
        }
        // Each reason the switch cannot be pressed is listed under it already.
        let listed = if view.on {
            Vec::new()
        } else {
            view.turn_on_words()
        };
        Some(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.hair)
                .children(stopped)
                .children(refused.map(|refused| {
                    parts::said(
                        "workflow-run-refused",
                        refused.reason.clone(),
                        Role::Alert,
                        Tone::Plain,
                        cx,
                    )
                }))
                .children(refused.into_iter().flat_map(|refused| {
                    refused
                        .to_fix
                        .iter()
                        .filter(|fix| !listed.contains(&fix.as_str()))
                        .enumerate()
                        .map(|(at, fix)| {
                            parts::signed(("workflow-run-fix", at), Sign::ToFix, fix.clone(), cx)
                        })
                }))
                .children(
                    refused
                        .and_then(|refused| refused.kind)
                        .and_then(|kind| Self::way_past(kind, cx)),
                )
                .children(
                    refused
                        .and_then(|refused| refused.unreadable.clone())
                        // Everything was stopped again since: that is another
                        // stop, and it has not been refused.
                        .filter(|stop| {
                            self.all_stopped(cx)
                                .is_some_and(|stopped| stopped.stop == *stop)
                        })
                        .map(|stop| {
                            h_flex().w_full().min_w_0().child(
                                parts::run_without_the_stop("workflow-run-again-anyway", cx)
                                    .on_click(cx.listener(move |pane, _, _, cx| {
                                        pane.resume(stop.clone(), true, cx);
                                    }))
                                    .map(design::in_sight),
                            )
                        }),
                )
                .children(run_waits.then(|| {
                    parts::words(
                        "workflow-run-why",
                        why_run_waits(view),
                        Role::Note,
                        TextRole::Caption,
                        Tone::Quiet,
                        cx,
                    )
                }))
                .into_any_element(),
        )
    }

    /// The button under a refusal that opens what decides it, when it is
    /// something in this pane that is not listed there already.
    fn way_past(kind: WhyNot, cx: &Context<Self>) -> Option<AnyElement> {
        let button = match kind {
            // How many runs there may be at once and in a day is up to the
            // person.
            WhyNot::Limit => design::button("workflow-run-limits", "Open its limits", cx)
                .on_click(cx.listener(|pane, _, _, cx| pane.go_to(EditorSubject::Limits, cx)))
                .map(design::in_sight),
            WhyNot::Changed
            | WhyNot::NotReady
            | WhyNot::NotTried
            | WhyNot::SuggestionWaiting
            | WhyNot::Off
            | WhyNot::AlreadyOn
            | WhyNot::Confirm
            | WhyNot::Stopped
            | WhyNot::Gone
            | WhyNot::NotYours
            | WhyNot::NotFitting
            | WhyNot::PressUsed
            | WhyNot::NotNow => return None,
        };
        // In a row, or it would be as wide as the pane.
        Some(h_flex().w_full().min_w_0().child(button).into_any_element())
    }

    /// The way to the change Sovra's helper suggests, which is shown with its
    /// two answers further down the pane.
    pub(super) fn see_the_change(cx: &Context<Self>) -> Button {
        design::button("workflow-see-change", "See the change", cx)
            .accessibility_label("See the change Sovra's helper suggests")
            .on_click(cx.listener(|pane, _, _, cx| {
                pane.leave_run(cx);
                pane.sheet = Sheet::None;
                pane.keyboard = Some(Keyboard::Pane);
                pane.reveal.set(Some(Reveal::Suggestion));
                cx.notify();
            }))
    }

    fn stop_button(
        &self,
        id: &'static str,
        what: Stops,
        label: String,
        name: String,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let label = if self.running.waits == Waits::Stop {
            "Stopping…".to_owned()
        } else {
            label
        };
        design::button(id, label, cx)
            .icon(IconName::Square)
            .accessibility_label(name)
            .on_click(cx.listener(move |pane, _, _, cx| pane.stop(what.clone(), cx)))
            .map(design::in_sight)
    }

    /// For the card of the run on screen while it is going: how many others
    /// are, and the way to stop all of them with it.
    pub(super) fn others_line(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let runs = self.runs(cx)?;
        let others = self.others_going(runs).len();
        if others == 0 || !self.watching_one_go(cx) {
            return None;
        }
        let t = design::tokens(cx);
        let all = format!("Stop all {} runs", others + 1);
        let words = if others == 1 {
            "1 other run of this workflow is going.".to_owned()
        } else {
            format!("{others} other runs of this workflow are going.")
        };
        Some(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .child(
                    parts::words(
                        "workflow-run-others",
                        words,
                        Role::Note,
                        TextRole::Body,
                        Tone::Plain,
                        cx,
                    )
                    .w_auto(),
                )
                .child(self.stop_button(
                    "workflow-stop-all",
                    Stops::All(self.wanted.clone()?),
                    all.clone(),
                    all,
                    cx,
                ))
                .into_any_element(),
        )
    }

    /// That nothing runs until the person says so and who stopped it all, with
    /// the way to start again. The button comes first and stays where it is
    /// once it was pressed, so nothing takes its place under the pointer.
    fn everything_stopped(&self, first: bool, cx: &Context<Self>) -> Option<AnyElement> {
        let stopped = self.all_stopped(cx);
        if stopped.is_none() && !self.running.resumed {
            return None;
        }
        let t = design::tokens(cx);
        let stop = stopped.map(|stopped| stopped.stop.clone());
        let resuming = self.running.waits == Waits::Resume;
        let words = match stopped {
            Some(stopped) => parts::signed(
                "workflow-everything-stopped",
                Sign::WorthKnowing,
                stopped.words(),
                cx,
            )
            .into_any_element(),
            None => parts::said("workflow-resumed", RESUMED, Role::Status, Tone::Plain, cx)
                .into_any_element(),
        };
        Some(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_start()
                .gap(t.space.small)
                .child(
                    parts::run_again("workflow-run-again", resuming, cx)
                        .when(first && stop.is_some(), ButtonVariants::primary)
                        .disabled(resuming || stop.is_none())
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            if let Some(stop) = stop.clone() {
                                pane.resume(stop, false, cx);
                            }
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
                .into_any_element(),
        )
    }

    /// The bar over the pane, while something of this workflow is going and
    /// while a run is looked at. It is outside what scrolls, so **Stop** and
    /// the word **Simulated** are always in sight.
    pub(super) fn run_bar(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let runs = self.runs(cx)?;
        let workflow = self.wanted.as_ref()?;
        let shown = self.shown_in(runs);
        let others = self.others_going(runs);
        let looked_at = self.running.shown.as_ref();
        if looked_at.is_none() && others.is_empty() {
            return None;
        }
        let needs_you = |run: &RunId| runs.questions.iter().any(|one| one.run == *run);
        let (icon, words) = match (looked_at, shown, others.as_slice()) {
            (Some(looked_at), _, _) if looked_at.trial => {
                let looks_in = self.run_looks_in(runs);
                (IconName::Eye, what_a_try_is(&looks_in).to_owned())
            }
            (Some(looked_at), Some(run), _) if run.in_progress => {
                match going_words(run.waiting_its_turn, needs_you(&looked_at.run)) {
                    Some(said) => said,
                    None if only_waits(run) => (IconName::Clock, "Waiting".to_owned()),
                    None => (IconName::LoaderCircle, RUNNING.to_owned()),
                }
            }
            (Some(_), Some(_), _) => (IconName::Flag, "A run that has ended".to_owned()),
            (Some(_), None, _) => (IconName::LoaderCircle, "Opening this run…".to_owned()),
            (None, _, [one]) if one.trial => (IconName::Eye, "A try is going".to_owned()),
            // Whether it does a step or waits for a time is not known here, so
            // its sign is neither.
            (None, _, [one]) => going_words(one.waiting_its_turn, one.needs_you)
                .unwrap_or_else(|| (IconName::Play, RUNNING.to_owned())),
            (None, _, many) => (IconName::Play, format!("{} runs are going", many.len())),
        };
        let going = shown.filter(|run| run.in_progress);
        let all = others.len() + usize::from(going.is_some());
        let every = |label: String| (Stops::All(workflow.clone()), label.clone(), label);
        // The one that is looked at has a Stop of its own.
        let stop = match (going, others.as_slice()) {
            (Some(run), _) => Some((
                Stops::One(run.run.clone()),
                "Stop".to_owned(),
                if run.trial {
                    "Stop this try".to_owned()
                } else {
                    "Stop this run".to_owned()
                },
            )),
            (None, [one]) => Some((
                Stops::One(one.run.clone()),
                "Stop".to_owned(),
                "Stop the run that is going".to_owned(),
            )),
            (None, [_, _, ..]) => Some(every(format!("Stop all {all} runs"))),
            (None, []) => None,
        };
        // Another run that is going is a press away, unless one is looked at
        // that is still going itself.
        let to_show = others.first().filter(|_| going.is_none()).map(|row| Shown {
            run: row.run.clone(),
            trial: row.trial,
        });
        let words = SharedString::from(words);
        Some(
            h_flex()
                .id("workflow-run-bar")
                .test_support()
                .role(Role::Group)
                .aria_label("What is running")
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .px(t.space.small)
                .py(t.space.compact)
                .border_b_1()
                .border_color(cx.theme().border)
                .sovra_surface(Surface::Matte, cx)
                .child(
                    design::announced(
                        h_flex()
                            .id("workflow-run-bar-words")
                            .test_support()
                            .role(Role::Status)
                            .aria_label(words.clone()),
                    )
                    // It keeps its width, and the buttons go under it where one
                    // line has no room for all of them.
                    .flex_grow_1()
                    .flex_shrink_0()
                    .max_w_full()
                    .items_center()
                    .gap(t.space.compact)
                    .child(design::status_icon(icon, |icon| {
                        icon.size(t.layout.icon_small)
                            .flex_shrink_0()
                            .text_color(cx.theme().primary)
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .whitespace_normal()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(words),
                    ),
                )
                .children(stop.map(|(what, label, name)| {
                    self.stop_button("workflow-stop", what, label, name, cx)
                }))
                .children(to_show.map(|shown| {
                    design::button("workflow-run-show", "Show it", cx)
                        .accessibility_label("Show it: the run that is going")
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            pane.show_run(shown.clone(), cx);
                        }))
                        .map(design::in_sight)
                }))
                .children(looked_at.is_some().then(|| {
                    design::button(
                        "workflow-run-close",
                        // A narrow pane keeps the bar to one line.
                        if self.width_class == WidthClass::Compact {
                            "Back"
                        } else {
                            "Back to editing"
                        },
                        cx,
                    )
                    .accessibility_label("Back to editing")
                    .tooltip("A run that is going goes on")
                    .on_click(cx.listener(|pane, _, _, cx| pane.leave_run(cx)))
                    .map(design::in_sight)
                }))
                .into_any_element(),
        )
    }
}

const RUNNING: &str = "Running";

/// What a run that is going waits for, in a word or two, with its icon.
/// `None` when it is neither a person nor its turn.
fn going_words(waits_its_turn: bool, needs_you: bool) -> Option<(IconName, String)> {
    if needs_you {
        Some((IconName::Hand, "Needs you".to_owned()))
    } else if waits_its_turn {
        Some((IconName::Clock, "Waiting its turn".to_owned()))
    } else {
        None
    }
}

/// Whether a run only waits for a time to come, and does no step meanwhile.
/// That can be for days, so nothing on the screen moves for it.
fn only_waits(run: &RunWatch) -> bool {
    let any = |state: StepState| run.steps.iter().any(|step| step.state == state);
    any(StepState::Waiting) && !any(StepState::Running)
}

impl Shell {
    /// Takes in one thing that happened about running workflows, after the
    /// state has folded it.
    pub(crate) fn workflow_run_event(&mut self, event: &WorkflowEvent, cx: &mut Context<Self>) {
        let runs = &self.state.workflow_runs;
        self.workflow_pane
            .update(cx, |pane, cx| pane.run_event(event, runs, cx));
        self.workflow_questions
            .update(cx, |questions, cx| questions.run_event(event, runs, cx));
        self.workflows.run_event(event);
        cx.notify();
    }

    fn close_watched_run(&mut self) {
        self.state.workflow_runs.close_run();
    }
}

#[cfg(test)]
mod tests {
    use sovra_core::workflow_desk::{DeskRecord, Tried, ViewParts, view};
    use sovra_core::workflows::{
        Definition, StartTime, Step, StepId, WaitFor, WaitStep, builtin_actions,
    };
    use sovra_core::{LocalZone, Timestamp};

    use super::*;

    fn waits(minutes: u64, when: When) -> Definition {
        let mut definition = Definition::draft(WorkflowId::from("w"), "Mine");
        definition.when = when;
        definition.steps = vec![Step::Wait(WaitStep {
            id: StepId::from("pause"),
            wait: WaitFor::Duration {
                ms: minutes * 60_000,
            },
        })];
        definition
    }

    fn seen(definition: &Definition, record: &DeskRecord) -> WorkflowView {
        view(
            &ViewParts {
                definition,
                record,
                versions: &[],
                proposals: &[],
                can_undo: false,
                can_redo: false,
                created_at: Timestamp(0),
                updated_at: Timestamp(0),
                now: Timestamp(0),
            },
            &builtin_actions(),
            &LocalZone::utc(),
        )
    }

    #[test]
    fn a_try_comes_first_then_turning_on_then_running() {
        let made = waits(1, When::ByHand);
        let mut record = DeskRecord::default();
        let tried = |record: &mut DeskRecord, of: &Definition, worked: bool| {
            record.note_try(Tried::new(of.hash(), Timestamp(1), worked, Some("No")));
        };
        // Nothing in it: the way to its first step, not a try that is refused.
        let empty = Definition::draft(WorkflowId::from("w"), "Mine");
        assert_eq!(next(&seen(&empty, &record)), Next::Finish);
        // Finished and never tried, or tried in vain.
        assert_eq!(next(&seen(&made, &record)), Next::Try);
        tried(&mut record, &made, false);
        assert_eq!(next(&seen(&made, &record)), Next::Try);
        tried(&mut record, &made, true);
        assert_eq!(next(&seen(&made, &record)), Next::TurnOn);
        record.turn_on(made.hash(), 0, PersonAt::ThisComputer, Timestamp(2));
        assert_eq!(next(&seen(&made, &record)), Next::Run);

        // Changed while it is on: the changes are tried, then used.
        let changed = waits(2, When::ByHand);
        assert_eq!(next(&seen(&changed, &record)), Next::Try);
        tried(&mut record, &changed, true);
        assert_eq!(next(&seen(&changed, &record)), Next::Use);

        // One that starts by itself needs nothing once it is on.
        let nine = When::AtATime {
            cadence: StartTime::Weekdays { hour: 9, minute: 0 },
        };
        let by_itself = waits(1, nine);
        record.turn_on(by_itself.hash(), 1, PersonAt::ThisComputer, Timestamp(3));
        assert_eq!(next(&seen(&by_itself, &record)), Next::Nothing);
    }

    #[test]
    fn nothing_that_would_be_refused_stands_out_while_everything_is_stopped() {
        for next in [Next::Try, Next::Run] {
            assert_eq!(stands_out(next, true), Next::Nothing);
            assert_eq!(stands_out(next, false), next);
        }
        // What a stop has nothing to do with is still what comes next.
        for next in [Next::Finish, Next::Answer, Next::TurnOn, Next::Use] {
            assert_eq!(stands_out(next, true), next);
        }
    }

    #[test]
    fn no_two_presses_have_one_name() {
        let mut running = Running::new(7);
        let first = running.name_a_press(Start::Try);
        // Another workflow is opened: the count goes on.
        running.start_over();
        let second = running.name_a_press(Start::Try);
        let run = running.name_a_press(Start::Run {
            scheduled_too: false,
        });
        assert!(first != second && second != run);
        // Nor do two launches of Sovra give the same one.
        assert_ne!(first, Running::new(8).name_a_press(Start::Try));
        for name in [first, second, run] {
            assert!(sovra_core::workflow_runs::press_is_sound(&name));
        }
    }
}
