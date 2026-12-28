//! Running and stopping the workflow the pane shows.
//!
//! There is one button. **Run** is the person's yes to the workflow as it is on
//! the board: what is typed on an open card is saved first, and when it would
//! do something outside Sovra that they have not agreed to, it asks once, under
//! the button ([`Asking`]). A press is named once, here, and that name goes
//! with it unchanged, so a press that is delivered twice is still one run. A
//! yes is another press, with a name of its own.
//!
//! What a run does is read from `sovra_core::workflow_runs::RunsState`. The
//! pane keeps only which run the person is looking at, and the press that has
//! no answer yet.

use gpui_kit::component::{Disableable as _, button::ButtonVariants, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, IntoElement as _, ParentElement as _, Role, Styled as _, div,
};
use sovra_core::Command;
use sovra_core::workflow_desk::{DeskCommand, PersonAt};
use sovra_core::workflow_runs::{
    EverythingStopped, RunAsked, RunRefusal, RunRow, RunWatch, RunsState, StopWhat, WhyNot,
    WorkflowCommand, WorkflowEvent,
};
use sovra_core::workflows::{DefinitionHash, RunCursor, RunId, StepState, WorkflowId};

use super::{Asking, BeforeRun, FirstTry, Keyboard, NOT_READY, Reveal, Sheet, WorkflowPane};
use crate::RuntimeClient;
use crate::design::{self, TextRole};
use crate::shell::Shell;
use crate::workflow_panel::parts::{self, Sign, Tone};
use crate::workflow_panel::questions::Place;
use crate::workflow_panel::{EditorSubject, StepEditor};

/// Said when something typed cannot be saved, so what is on screen is not yet
/// what would be tried.
const SAVE_FIRST: &str =
    "You have not saved what you typed. Save it or leave it, then press again.";
/// Said once workflows were let run again from here.
pub(crate) const RESUMED: &str = "Workflows may run again. Runs that were stopped stay stopped.";

/// The two ways a press here starts something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Start {
    Try,
    Run(Yes),
}

/// What the person was asked before a run and said yes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Yes {
    /// Nothing was asked yet.
    NotAsked,
    /// It starts by itself too, and is run now as well.
    ToRunNow,
    /// What it will do that is new to them.
    ToWhatIsNew,
}

/// Which version of the workflow a press is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Version {
    /// The one on screen, with what was typed there: that is saved first.
    OnScreen(DefinitionHash),
    /// The one the desk has, pressed for where this pane is not looked at: by
    /// the workflow's name in chat, or on its card or row. What is being typed
    /// in the pane is neither run nor touched.
    AsSaved(DefinitionHash),
}

/// One press of **Try it** or **Run**, until it is answered.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Press {
    start: Start,
    /// Made up once, and sent unchanged.
    name: String,
    by: PersonAt,
    /// The chat the person is in, where a run talks.
    chat: Option<String>,
    /// What the workflow was called when its name was sent in that chat, which
    /// then has a line about what comes of it.
    named: Option<String>,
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
    /// Known before the run itself arrives.
    pub(super) trial: bool,
    pub(super) when: When,
}

/// Which workflow a run is shown on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum When {
    /// It goes, or was started here: the workflow as it is now.
    Now,
    /// It was over when it was opened: the workflow as it was then.
    Before,
    /// It was asked for by name, and is one or the other once it is here.
    ToBeSeen,
}

/// Where the pane goes without another press. Only the last thing the person
/// did decides that, and whatever they open next takes it back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Goes {
    Nowhere,
    /// **Run** or **Test run** was pressed: to what that starts.
    ToWhatStarts,
    /// What was started is on screen: to the first question it asks.
    ToItsQuestion,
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
            Start::Run(_) => "run",
        };
        format!("{what}-{:032x}-{}", self.launch, self.presses)
    }

    fn is_press(&self, name: &str) -> bool {
        self.press.as_ref().is_some_and(|press| press.name == name)
    }

    pub(super) fn is_stopping(&self) -> bool {
        self.waits == Waits::Stop
    }

    /// **Run** or **Test run** was pressed and has no answer yet.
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

/// What **Stop** stops.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Stops {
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
    pub(super) fn others_going<'a>(&self, runs: &'a RunsState) -> Vec<&'a RunRow> {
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

    pub(super) fn all_stopped<'a>(&self, cx: &'a App) -> Option<&'a EverythingStopped> {
        self.runs(cx)?.standing.everything_stopped.as_ref()
    }

    /// What **Stop** would stop now, and how many runs that is. `None` when
    /// nothing of this workflow goes.
    pub(super) fn to_stop(&self, runs: &RunsState) -> Option<(Stops, usize)> {
        if let Some(run) = self.shown_in(runs).filter(|run| run.in_progress) {
            return Some((Stops::One(run.run.clone()), 1));
        }
        match self.others_going(runs).as_slice() {
            [] => None,
            [one] => Some((Stops::One(one.run.clone()), 1)),
            many => Some((Stops::All(self.wanted.clone()?), many.len())),
        }
    }

    /// The run that is looked at.
    pub(crate) fn run_on_screen(&self) -> Option<RunId> {
        self.running.shown.as_ref().map(|shown| shown.run.clone())
    }

    /// Whether a question is answered in the pane. It is where the pane covers
    /// the chat that has it.
    pub(super) fn asks_in_the_pane(&self, cx: &App) -> bool {
        self.shell
            .upgrade()
            .is_none_or(|shell| shell.read(cx).side.covers_chat())
    }

    /// The questions this workflow waits on, as their cards, where the pane is
    /// the place to answer them.
    pub(super) fn questions(&self, cx: &App) -> Option<AnyElement> {
        if !self.asks_in_the_pane(cx) {
            return None;
        }
        let place = Place::Pane {
            workflow: self.wanted.as_ref()?,
            run: self.running.shown.as_ref().map(|shown| &shown.run),
        };
        let questions = self.shell.upgrade()?.read(cx).questions_for(place, cx)?;
        Some(
            div()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .child(questions)
                .into_any_element(),
        )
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
    pub(super) fn list_runs(&mut self, cx: &mut Context<Self>) {
        let Some(workflow) = self.wanted.clone() else {
            return;
        };
        self.running.unlisted = !Self::send_run(WorkflowCommand::ListRuns { workflow }, cx);
    }

    /// The chat the person is in, saved so that a run can talk there. A chat
    /// that was never saved is taken for one that was deleted.
    fn chat_to_run_from(&self, cx: &mut Context<Self>) -> Option<String> {
        self.shell
            .update(cx, |shell, cx| shell.saved_chat_on_screen(cx))
            .ok()
            .flatten()
    }

    /// **Run** in the header, for the version `read`.
    pub(super) fn press_run(&mut self, read: DefinitionHash, cx: &mut Context<Self>) {
        self.fresh.clear();
        let Some(view) = self.open_view(cx) else {
            return;
        };
        // What is left to fill in is where a run would stop, so that comes
        // first: the card it is on opens.
        if view.hash == read && view.report.errors().next().is_some() {
            self.go_to_what_is_left(cx);
            return;
        }
        let new = view.new_to_agree.clone().filter(|_| view.hash == read);
        if let Some(new) = new.filter(|_| self.nothing_unsaved(cx)) {
            self.running.refused = None;
            let before = BeforeRun::New(new);
            self.ask_first(
                Asking::Run {
                    read,
                    before,
                    named: None,
                },
                cx,
            );
            return;
        }
        self.press_run_on_screen(read, Yes::NotAsked, None, cx);
    }

    /// Whether the workflow the desk has is all there is: nothing is typed or
    /// on its way.
    fn nothing_unsaved(&self, cx: &App) -> bool {
        self.editor.read(cx).subject().is_none() && self.in_flight.is_empty()
    }

    fn press_run_on_screen(
        &mut self,
        read: DefinitionHash,
        yes: Yes,
        named: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let by = self.person_at(cx);
        let chat = self.chat_to_run_from(cx);
        self.press(
            Start::Run(yes),
            Version::OnScreen(read),
            (by, chat),
            named,
            cx,
        );
    }

    /// **Run it**, under what was asked `before`: the same with the person's
    /// yes, as another press. `named` is the workflow's name when it was sent
    /// in a chat: what comes of this press is said there too.
    pub(super) fn agree_and_run(
        &mut self,
        read: DefinitionHash,
        before: &BeforeRun,
        named: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let now = self.open_view(cx).map(|view| view.hash);
        if now != Some(read) {
            self.look_again(cx);
            return;
        }
        // The yes is for what was read. What was typed since is saved first
        // and may do more, so it is asked about by itself.
        let yes = match before {
            _ if !self.nothing_unsaved(cx) => Yes::NotAsked,
            BeforeRun::New(_) => Yes::ToWhatIsNew,
            BeforeRun::NowToo(_) => Yes::ToRunNow,
        };
        self.press_run_on_screen(read, yes, named.clone(), cx);
        let press = self.running.press.as_ref();
        if let (Some(title), Some(press), Some(workflow)) = (named, press, self.wanted.clone())
            && let Some(chat) = press.chat.clone()
        {
            let press = press.name.clone();
            self.shell
                .update(cx, |shell, _| {
                    shell.state.workflow_named_in(&chat, press, workflow, title);
                })
                .ok();
        }
    }

    /// **Test run**: shows what each step would do. Folders that Sovra's helper
    /// chose are asked about first.
    pub(super) fn press_test(&mut self, cx: &mut Context<Self>) {
        let Some(read) = self.open_view(cx).map(|view| view.hash) else {
            return;
        };
        let by = self.person_at(cx);
        self.press(Start::Try, Version::OnScreen(read), (by, None), None, cx);
    }

    /// **Run** where this pane is not looked at: on the workflow's card on
    /// Skills, on its row on Workflows, and by its name sent in chat. `named` is
    /// what it is called there, when it was its name.
    ///
    /// Gives back the name of the press, which its answer has too. `None` when
    /// a press before it is not answered yet, or when this one could not be
    /// sent, and that is said here.
    pub(crate) fn run(
        &mut self,
        version: DefinitionHash,
        (by, chat): (PersonAt, Option<String>),
        named: Option<String>,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if self.running.press.is_some() {
            return None;
        }
        self.press(
            Start::Run(Yes::NotAsked),
            Version::AsSaved(version),
            (by, chat),
            named,
            cx,
        );
        self.running.press.as_ref().map(|press| press.name.clone())
    }

    /// Something was pressed that starts a run. What was typed and not saved is
    /// saved first, so that what runs is what the person sees.
    fn press(
        &mut self,
        start: Start,
        version: Version,
        (by, chat): (PersonAt, Option<String>),
        named: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.running.press.is_some() {
            return;
        }
        let (read, on_screen) = match version {
            Version::OnScreen(read) => (read, true),
            Version::AsSaved(read) => (read, false),
        };
        if on_screen {
            // What the run says and asks comes at the end of the chat beside it.
            self.shell
                .update(cx, |shell, _| shell.chat.follow_latest())
                .ok();
        }
        let editing = on_screen && self.editor.read(cx).subject().is_some();
        let saving = editing || (on_screen && !self.in_flight.is_empty());
        let name = self.running.name_a_press(start);
        self.running.refused = None;
        self.running.resumed = false;
        self.problem = None;
        self.menu_open = false;
        self.asking = None;
        self.sheet = Sheet::None;
        self.running.goes = Goes::ToWhatStarts;
        self.running.press = Some(Press {
            start,
            name,
            by,
            chat,
            named,
            read: (!saving).then_some(read),
            sent: false,
        });
        if editing {
            // It closes once everything typed is saved, and says so.
            self.editor.update(cx, StepEditor::request_close);
            if self.editor.read(cx).is_asking() {
                self.running.press = None;
                self.running.refused = Some(NotDone::because(SAVE_FIRST));
                self.keyboard = Some(Keyboard::Board);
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

    /// The person says yes to what the test run would really do, in the workflow
    /// they read it in. The try goes once the desk has written the yes down.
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
        self.asking = None;
        self.keyboard = Some(Keyboard::Pane);
        if self.send(DeskCommand::LetTryRead { id, seen: read }, cx) {
            let name = self.running.name_a_press(Start::Try);
            let by = self.person_at(cx);
            self.running.refused = None;
            self.running.goes = Goes::ToWhatStarts;
            self.running.press = Some(Press {
                start: Start::Try,
                name,
                by,
                chat: None,
                named: None,
                read: Some(read),
                sent: false,
            });
        }
    }

    /// Sends the press that stands here, for the version `now`.
    fn send_press_for(&mut self, now: DefinitionHash, cx: &mut Context<Self>) {
        // A try would do something they have not agreed to: they are asked first.
        if self.first_try == FirstTry::AsksFirst
            && self
                .running
                .press
                .as_ref()
                .is_some_and(|press| press.start == Start::Try)
        {
            self.running.press = None;
            self.ask_first(Asking::TryReads { read: now }, cx);
            return;
        }
        let (Some(workflow), Some(press)) = (self.wanted.clone(), &mut self.running.press) else {
            return;
        };
        press.sent = true;
        press.read = Some(now);
        let Press {
            start,
            name,
            by,
            chat,
            ..
        } = press.clone();
        let command = match start {
            Start::Try => WorkflowCommand::TryNow {
                workflow,
                seen: now,
                press: name,
                by,
            },
            Start::Run(yes) => WorkflowCommand::RunNow {
                workflow,
                seen: now,
                press: name,
                by,
                scheduled_too: yes != Yes::NotAsked,
                agreed: yes == Yes::ToWhatIsNew,
                chat,
            },
        };
        if !Self::send_run(command, cx) {
            self.running.press = None;
            self.running.refused = Some(NotDone::because(NOT_READY));
        }
    }

    pub(super) fn stop(&mut self, what: Stops, cx: &mut Context<Self>) {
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
            self.show_run(
                Shown {
                    run,
                    trial,
                    when: When::ToBeSeen,
                },
                cx,
            );
        }
        self.running.stay();
        self.sheet = Sheet::None;
        self.reveal.set(Some(Reveal::Questions));
        cx.notify();
    }

    /// Shows a run on the board, and asks to be told about it. There is no
    /// other way to a run: one that was not asked for would stand still on
    /// screen.
    pub(super) fn show_run(&mut self, shown: Shown, cx: &mut Context<Self>) {
        let run = shown.run.clone();
        self.running.stay();
        self.running.resumed = false;
        self.running.shown = Some(shown);
        self.sheet = Sheet::None;
        self.menu_open = false;
        self.renaming = false;
        Self::send_run(WorkflowCommand::OpenRun { run }, cx);
    }

    /// A press here started `run`. It is shown when the person opened nothing
    /// else since. Otherwise it is in the list of runs, and what they look at
    /// stays.
    fn started(&mut self, run: RunId, trial: bool, cx: &mut Context<Self>) {
        if self.running.goes == Goes::ToWhatStarts {
            let shown = Shown {
                run,
                trial,
                when: When::Now,
            };
            self.show_run(shown, cx);
            self.running.goes = Goes::ToItsQuestion;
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
        if self.running.shown.is_none() {
            return;
        }
        self.running.stay();
        self.keyboard = Some(Keyboard::Board);
        self.let_go_of_the_run(cx);
    }

    /// The same, for something the person did that is not about the run.
    pub(super) fn let_go_of_the_run(&mut self, cx: &mut Context<Self>) {
        self.running.shown = None;
        // Nothing holds the shell here: this is always a press in the pane.
        self.shell
            .update(cx, |shell, _| shell.close_watched_run())
            .ok();
        cx.notify();
    }

    /// A question the run waits with was asked for: it is brought into sight,
    /// in the pane or in the chat beside it.
    pub(super) fn go_to_the_question(&mut self, cx: &mut Context<Self>) {
        self.running.stay();
        self.sheet = Sheet::None;
        if self.asks_in_the_pane(cx) {
            self.reveal.set(Some(Reveal::Questions));
        } else {
            let shell = self.shell.clone();
            let workflow = self.wanted.clone();
            // The chat is the shell's, and it may change this pane in turn.
            cx.defer(move |cx| {
                shell
                    .update(cx, |shell, cx| {
                        if let Some(workflow) = workflow {
                            shell.show_question_in_chat(&workflow, cx);
                        }
                    })
                    .ok();
            });
        }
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
                self.started(answer.run().clone(), true, cx);
            }
            WorkflowEvent::StartAnswered { press, answer, .. } if self.running.is_press(press) => {
                self.running.press = None;
                match answer.run() {
                    Some(run) => self.started(run.clone(), false, cx),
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
                // One that goes is on the board, whoever started it, in the
                // place of one that is over. One that waits for the person
                // comes before a newer one that does not.
                let over = |shown: &Shown| {
                    shown.when == When::Now
                        && page
                            .runs
                            .iter()
                            .any(|row| row.run == shown.run && !row.in_progress)
                };
                if self.running.shown.as_ref().is_none_or(over) && !self.running.is_pressed() {
                    let going = || page.runs.iter().filter(|row| row.in_progress);
                    if let Some(row) = going().find(|row| row.needs_you).or_else(|| going().next())
                    {
                        let (sheet, renaming, menu) =
                            (self.sheet.clone(), self.renaming, self.menu_open);
                        self.show_run(
                            Shown {
                                run: row.run.clone(),
                                trial: row.trial,
                                when: When::Now,
                            },
                            cx,
                        );
                        // Nobody pressed for it, so nothing that is open closes.
                        (self.sheet, self.renaming, self.menu_open) = (sheet, renaming, menu);
                    }
                }
            }
            WorkflowEvent::Standing(_) if self.running.unlisted => self.list_runs(cx),
            WorkflowEvent::Stopped {
                what,
                stopped,
                not_stopped,
                ..
            } if self.is_about(what, stopped, runs) => {
                self.running.waits = Waits::Nothing;
                self.running.refused = None;
                if let Some((_, why)) = not_stopped.first() {
                    self.running.refused = Some(NotDone::because(why.clone()));
                }
            }
            WorkflowEvent::Refused(refusal) => self.run_refused(refusal, &wanted, runs, cx),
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

    fn run_refused(
        &mut self,
        refusal: &RunRefusal,
        wanted: &WorkflowId,
        runs: &RunsState,
        cx: &mut Context<Self>,
    ) {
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
            RunAsked::Run | RunAsked::Try => {
                let press = self.running.press.take();
                // All that is missing is the person's yes.
                let before = match (&refusal.new_to_agree, refusal.kind) {
                    (Some(new), _) => Some(BeforeRun::New(new.clone())),
                    (None, WhyNot::Confirm) => Some(BeforeRun::NowToo(refusal.reason.clone())),
                    (None, _) => None,
                };
                if let (Some(before), Some(press)) = (before, press)
                    && let (Start::Run(_), Some(read)) = (press.start, press.read)
                {
                    let named = press.named;
                    self.ask_first(
                        Asking::Run {
                            read,
                            before,
                            named,
                        },
                        cx,
                    );
                    return;
                }
            }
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

    /// Why the last press did nothing, with what to put right and the way past
    /// it, and that everything is stopped. `None` when there is nothing to say.
    pub(super) fn run_lines(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let refused = self.running.refused.as_ref();
        let stopped = self.everything_stopped(cx);
        if refused.is_none() && stopped.is_none() {
            return None;
        }
        Some(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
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
                    refused.to_fix.iter().enumerate().map(|(at, fix)| {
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
                .into_any_element(),
        )
    }

    /// The button under a refusal that opens what decides it, when it is
    /// something in this pane that is not listed there already.
    fn way_past(kind: WhyNot, cx: &Context<Self>) -> Option<AnyElement> {
        if kind != WhyNot::Limit {
            return None;
        }
        // How many runs there may be at once and in a day is up to the person.
        let button = design::calm_button("workflow-run-limits", "Open its limits", cx)
            .on_click(cx.listener(|pane, _, _, cx| pane.go_to(EditorSubject::Limits, cx)))
            .map(design::in_sight);
        // In a row, or it would be as wide as the pane.
        Some(h_flex().w_full().min_w_0().child(button).into_any_element())
    }

    /// How many other runs of it are going beside the one on the board, with the
    /// way to see one and to stop all of them.
    pub(super) fn others_line(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let runs = self.runs(cx)?;
        let others = self.others_going(runs);
        let first = others.first()?;
        // Alone, it is the one **Stop** is about, and it is on the board soon.
        self.shown_in(runs)?;
        let t = design::tokens(cx);
        let going = usize::from(self.watching_one_go(cx)) + others.len();
        let shown = Shown {
            run: first.run.clone(),
            trial: first.trial,
            when: When::Now,
        };
        let words = if others.len() == 1 {
            "1 other run of this workflow is going.".to_owned()
        } else {
            format!("{} other runs of this workflow are going.", others.len())
        };
        let all = Stops::All(self.wanted.clone()?);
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
                        TextRole::Detail,
                        Tone::Quiet,
                        cx,
                    )
                    .w_auto(),
                )
                .child(
                    design::text_button("workflow-run-show", "Show it", cx)
                        .accessibility_label("Show it: the other run that is going")
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            pane.show_run(shown.clone(), cx);
                        }))
                        .map(design::in_sight),
                )
                .children((going > 1).then(|| {
                    design::text_button("workflow-stop-all", format!("Stop all {going}"), cx)
                        .accessibility_label(format!("Stop all {going} runs"))
                        .on_click(cx.listener(move |pane, _, _, cx| pane.stop(all.clone(), cx)))
                        .map(design::in_sight)
                }))
                .into_any_element(),
        )
    }

    /// That nothing runs until the person says so and who stopped it all, with
    /// the way to start again. The button comes first and stays where it is
    /// once it was pressed, so nothing takes its place under the pointer.
    fn everything_stopped(&self, cx: &Context<Self>) -> Option<AnyElement> {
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
                        .when(stop.is_some(), ButtonVariants::primary)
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
}

/// Whether a run only waits for a time to come, and does no step meanwhile.
/// That can be for days, so nothing on the screen moves for it.
pub(super) fn only_waits(run: &RunWatch) -> bool {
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
        // The questions are a line of the chat.
        self.refresh_transcript(cx);
        cx.notify();
    }

    fn close_watched_run(&mut self) {
        self.state.workflow_runs.close_run();
    }

    /// The chat on screen, saved so that a workflow may write in it. One that
    /// was never saved is taken for one that was deleted.
    pub(crate) fn saved_chat_on_screen(&self, cx: &mut Context<Self>) -> Option<String> {
        let chat = &self.state.session_id;
        let thread = self
            .state
            .threads
            .iter()
            .find(|thread| thread.id == *chat && thread.is_active())?;
        cx.global::<RuntimeClient>()
            .0
            .send(Command::SaveChatThread {
                thread: Box::new(thread.clone()),
            })
            .ok()?;
        Some(chat.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_two_presses_have_one_name() {
        let mut running = Running::new(7);
        let first = running.name_a_press(Start::Try);
        // Another workflow is opened: the count goes on.
        running.start_over();
        let second = running.name_a_press(Start::Try);
        // A yes is another press than the one that asked for it.
        let run = running.name_a_press(Start::Run(Yes::NotAsked));
        let yes = running.name_a_press(Start::Run(Yes::ToWhatIsNew));
        assert!(first != second && second != run && run != yes);
        // Nor do two launches of Sovra give the same one.
        assert_ne!(first, Running::new(8).name_a_press(Start::Try));
        for name in [first, second, run, yes] {
            assert!(sovra_core::workflow_runs::press_is_sound(&name));
        }
    }
}
