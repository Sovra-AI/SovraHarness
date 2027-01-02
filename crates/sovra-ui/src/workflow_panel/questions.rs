//! The questions a workflow waits on, each as one card.
//!
//! There is one view. It is the last line of the chat the question stands in, and
//! in the Workflow pane where that covers the chat, so a question is never on
//! screen twice: the line that asks it in the chat waits until it is answered.
//! Everything on a card comes from the question's row
//! (`sovra_core::workflow_runs::QuestionRow`): nothing is looked up elsewhere,
//! and nothing is worded here that the row says itself.
//!
//! Two kinds of words are on a card and they are never mixed. What the
//! workflow asks is in the workflow's words, and can hold text from a file or
//! from a step before it. It stands in a block of its own with a line beside
//! it, on one line with every break marked. What a yes lets Sovra do is in
//! Sovra's words, with the real values.
//!
//! An answer names the exact question that was read (`QuestionRow::content`),
//! so an answer to a question that has changed or is over is refused, and the
//! card or a line in its place says so.
//!
//! An answer that lets the workflow go on waits until the question was read to
//! its end: until both ends of what it says have been on screen. An answer
//! that only stops the run never waits. A card is drawn at its full length and
//! what is around it scrolls, so where its ends are is told by what that area
//! leaves in sight each time the card is painted. What was read is kept here,
//! by the exact question, so it holds wherever the card is shown next.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::FontWeight;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, Selectable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, ElementId, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, ListState, ParentElement as _, Pixels,
    Render, Role, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, TestSupportExt as _, WeakEntity, Window, div,
};
use sovra_core::Command;
use sovra_core::group::ContentHash;
use sovra_core::shown_words::visible_lines;
use sovra_core::workflow_chat::{is_workflow_chat, workflow_chat_id};
use sovra_core::workflow_desk::PersonAt;
use sovra_core::workflow_runs::{
    Advice, CoveredRow, QuestionKind, QuestionRow, RunAsked, RunRow, RunsState, WorkflowCommand,
    WorkflowEvent,
};
use sovra_core::workflows::{
    Answer, Choice, FieldKind, FormField, NO, RunId, Value, Who, WorkflowId, YES,
};

use super::look;
use super::pane::WorkflowPane;
use super::parts::{self, Tone, shown};
use super::step_editor::typed_value;
use super::words::{moment_words, visible};
use crate::RuntimeClient;
use crate::design::{self, Sight, SovraStyled as _, TextRole};
use crate::shell::Shell;

const NOT_READY: &str = "Sovra is not ready yet. Try again shortly.";
const WRITE: &str = "Write your answer";

/// What a person has given for one field of a form.
enum Draft {
    /// What is typed. Enter in the only field of a form sends it.
    Typed {
        input: Entity<InputState>,
        _sends: Option<Subscription>,
    },
    Picked(Option<bool>),
}

/// Whose question it is, and where it is asked.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Of {
    workflow: WorkflowId,
    run: RunId,
    trial: bool,
    /// The chat that has it as a line, and its answer under it. A test run
    /// writes in none.
    chat: Option<String>,
}

impl Of {
    fn question(question: &QuestionRow) -> Self {
        Self {
            workflow: question.workflow.clone(),
            run: question.run.clone(),
            trial: question.trial,
            chat: question.chat.clone(),
        }
    }
}

/// Why an answer was not taken.
struct NotTaken {
    /// The question it was for ([`QuestionRow::key`]).
    question: String,
    of: Of,
    why: String,
}

/// Where the cards are on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place<'a> {
    /// The chat on screen, with the workflow it is about: the one open beside
    /// it, or the one whose own chat it is.
    Chat { about: Option<&'a WorkflowId> },
    /// The pane, with its workflow and the run that is looked at in it.
    Pane {
        workflow: &'a WorkflowId,
        run: Option<&'a RunId>,
    },
}

/// What the questions in a chat are drawn for: they are drawn again when it
/// changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AsksInChat {
    about: Option<WorkflowId>,
    run: Option<RunId>,
}

/// The last question that was answered here or went by itself. A line stands
/// where its card was and says what was answered and what happens now, unless
/// the workflow says it in the chat.
struct Settled {
    /// [`QuestionRow::key`].
    question: String,
    of: Of,
    how: How,
    /// The run that was on screen with it, when it was in the pane.
    beside: Option<RunId>,
    /// `false` while the answer is on its way.
    done: bool,
}

/// What the cards are read in, wherever they are now.
#[derive(Clone)]
enum Around {
    /// The pane, where the words of a card scroll over its answers. It is `tight` where there
    /// is room for little else.
    Pane { tight: bool },
    /// The chat, where they are its last line.
    Chat(ListState),
}

impl Around {
    /// Moves what is read by `down`: a positive one shows what is above. `words` scrolls
    /// those of a card in the pane.
    fn scroll_by(&self, words: &ScrollHandle, down: Pixels) {
        match self {
            Self::Pane { .. } => {
                design::scroll_by(words, down);
            }
            Self::Chat(list) => list.scroll_by(-down),
        }
    }

    /// The arrow keys and the page keys. Says whether `key` is one of them.
    fn scroll_by_key(&self, words: &ScrollHandle, key: &str, line: Pixels) -> bool {
        let list = match self {
            Self::Pane { .. } => return design::scroll_by_key(key, line, words),
            Self::Chat(list) => list,
        };
        let page = list.viewport_bounds().size.height - line;
        list.scroll_by(match key {
            "up" => -line,
            "down" => line,
            "pageup" => -page,
            "pagedown" => page,
            _ => return false,
        });
        true
    }
}

/// How a question was settled.
enum How {
    /// Answered in this window.
    Here {
        /// "You answered Yes to “…”."
        words: String,
        /// The answer did nothing but stop the run.
        stops: bool,
    },
    /// Answered elsewhere, out of time, or over with its run.
    Elsewhere,
}

/// What was answered, by whom and to which question, in one sentence.
fn answered_words(question: &QuestionRow, answer: &Answer, by: &PersonAt) -> String {
    let from = match by {
        PersonAt::ThisComputer => String::new(),
        PersonAt::Phone { device } => format!(" from {}", visible(device)),
    };
    let asked = visible(&question.words);
    let asked = sovra_core::connected_text::clip_text(&asked, 80);
    match answer {
        Answer::Yes => format!("You answered Yes to “{asked}”{from}."),
        Answer::No => format!("You answered No to “{asked}”{from}."),
        Answer::Choice { option } => {
            format!("You answered “{}” to “{asked}”{from}.", visible(option))
        }
        Answer::Form { .. } => format!("You filled in “{asked}”{from}."),
        // What went wrong is Sovra's own account, and a long one.
        Answer::Decision { choice } => {
            let label = match &question.kind {
                QuestionKind::Decision { choices } => choices
                    .iter()
                    .find(|one| one.choice == *choice)
                    .map(|one| visible(&one.label)),
                QuestionKind::YesOrNo | QuestionKind::Choice { .. } | QuestionKind::Form { .. } => {
                    None
                }
            };
            label.map_or_else(
                || format!("You answered{from}."),
                |label| format!("You chose “{label}”{from}."),
            )
        }
    }
}

/// How much of a question has been on screen. An end stays read: scrolling back
/// and a window of another size take nothing away.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Reading {
    start: bool,
    end: bool,
    /// It was ever drawn with a part of it out of sight, so the keyboard has a
    /// stop on it.
    long: bool,
}

impl Reading {
    fn and(self, sight: Sight) -> Self {
        let (start, end) = (sight.shows_start(), sight.shows_end());
        Self {
            start: self.start || start,
            end: self.end || end,
            long: self.long || !(start && end),
        }
    }

    /// What is still to do before an answer can let the workflow go on.
    fn left_to_do(self) -> Option<&'static str> {
        match (self.start, self.end) {
            (true, true) => None,
            (true | false, false) => Some("Read to the end first"),
            // It was come upon from below.
            (false, true) => Some("Read it from the start first"),
        }
    }
}

/// Whether an answer does nothing but stop the run.
fn only_stops(answer: &Answer) -> bool {
    match answer {
        Answer::No
        | Answer::Decision {
            choice: Choice::LeaveIt,
        } => true,
        Answer::Yes
        | Answer::Choice { .. }
        | Answer::Form { .. }
        | Answer::Decision {
            choice: Choice::TryAgain | Choice::CarryOn,
        } => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    First,
    Last,
}

/// What is kept of a question for as long as it is open.
struct Kept {
    of: Of,
    /// The question that was on screen. One that has changed is read again.
    content: ContentHash,
    /// `None` until it was drawn once.
    read: Option<Reading>,
    /// It has not been on screen yet where it is now.
    is_new: bool,
    text: FocusHandle,
    /// The keyboard is on the text, to read on in it.
    reads_on: bool,
    answers: FocusHandle,
    /// Scrolls the words of its card, where that is in the pane.
    words: ScrollHandle,
    /// The same for the answers, when there are more than the pane has room for.
    choices: ScrollHandle,
}

impl Kept {
    fn left_to_do(&self) -> Option<&'static str> {
        self.read.and_then(Reading::left_to_do)
    }

    fn is_read(&self) -> bool {
        self.read
            .is_some_and(|reading| reading.left_to_do().is_none())
    }

    /// Where the words of its card have a low pane to themselves, back to their start:
    /// how the answer goes is said there.
    fn to_its_start(&self, around: &Around) {
        if matches!(around, Around::Pane { tight: true }) {
            design::scroll_by(&self.words, -self.words.offset().y);
        }
    }

    /// Whether some of it, further down, was never on screen.
    fn goes_on(&self) -> bool {
        self.read.is_some_and(|reading| !reading.end)
    }
}

/// See the module documentation.
pub(crate) struct Questions {
    shell: WeakEntity<Shell>,
    /// What is typed and not sent, by question and field.
    drafts: HashMap<(String, String), Draft>,
    /// Why a field cannot be used, by question and field.
    wrong: HashMap<(String, String), String>,
    /// The first of them, until it was brought into sight: **Send** is always there, and
    /// what it waits for may have scrolled away.
    to_wrong: Option<(String, String)>,
    /// The answers that were sent and not taken yet, by question.
    sent: HashMap<String, Of>,
    not_taken: Option<NotTaken>,
    settled: Option<Settled>,
    /// The run that is on screen with the cards, when they are in the pane.
    beside: Option<RunId>,
    /// The pane shows one card at a time. This is the question the person went on to.
    first: Option<String>,
    /// The next one was asked for.
    to_next: bool,
    /// What was read of each question, and the keyboard's places on its card.
    kept: HashMap<String, Kept>,
    /// The chat, which the cards are a line of.
    chat: ListState,
    /// Scrolls the cards where they are now: the pane, or the chat.
    around: Around,
    /// The end of a question to bring into view when it is next drawn.
    go_to: Option<(String, End)>,
    /// The question whose answers get the keyboard when it is next drawn.
    take_keyboard: Option<String>,
    /// "Tomorrow" becomes "today" while a question waits.
    _tick: Task<()>,
}

/// What is still to do before an answer that goes on can be given.
fn read_first(at: usize, first: &'static str, cx: &App) -> AnyElement {
    parts::words(
        id_of(at, "read-first"),
        first,
        Role::Note,
        TextRole::Body,
        Tone::Plain,
        cx,
    )
    .flex_shrink_0()
    .into_any_element()
}

fn id_of(at: usize, part: &str) -> SharedString {
    SharedString::from(format!("workflow-question-{at}-{part}"))
}

/// A button with an answer on it. Its words wrap.
fn answer_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    name: impl Into<SharedString>,
    cx: &App,
) -> Button {
    let t = design::tokens(cx);
    // The pill of every button in a conversation, on the plain button ground:
    // two answers that weigh the same look the same.
    parts::wrapping(id, label, name, cx)
        .ghost()
        .rounded(t.radius.button)
        .min_h(t.board.action)
        // So Yes and No are the same size.
        .min_w(t.board.answer_width)
        .px(t.space.large)
        .bg(cx.theme().button)
        .text_color(cx.theme().foreground)
        .sovra_text(TextRole::Detail, cx)
        .font_weight(FontWeight::MEDIUM)
}

const fn show_words(trial: bool) -> &'static str {
    if trial {
        "Show the test run"
    } else {
        "Show the run"
    }
}

/// What a card says besides its question.
struct AroundIt<'a> {
    /// The name the list has for its workflow.
    called: &'a str,
    zone: &'a sovra_core::LocalZone,
    run_is_shown: bool,
    /// How many more wait behind it.
    others: usize,
}

impl Questions {
    pub(crate) fn new(shell: WeakEntity<Shell>, chat: ListState, cx: &Context<Self>) -> Self {
        Self {
            shell,
            drafts: HashMap::new(),
            wrong: HashMap::new(),
            to_wrong: None,
            sent: HashMap::new(),
            not_taken: None,
            settled: None,
            beside: None,
            first: None,
            to_next: false,
            kept: HashMap::new(),
            around: Around::Chat(chat.clone()),
            chat,
            go_to: None,
            take_keyboard: None,
            _tick: cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_secs(60))
                        .await;
                    if this
                        .update(cx, |this, cx| {
                            if !this.kept.is_empty() {
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }),
        }
    }

    /// Lets go of everything typed. For when the person signs out.
    pub(crate) fn forget(&mut self) {
        self.drafts.clear();
        self.wrong.clear();
        self.sent.clear();
        self.not_taken = None;
        self.settled = None;
        self.kept.clear();
    }

    /// `workflow` was opened, and its pane shows how its runs stand.
    pub(crate) fn opened(&mut self, workflow: &WorkflowId) {
        self.settled
            .take_if(|settled| settled.of.workflow == *workflow);
    }

    /// Takes in one thing that happened about running workflows. `runs` is
    /// the state with that event already folded in.
    pub(crate) fn run_event(
        &mut self,
        event: &WorkflowEvent,
        runs: &RunsState,
        cx: &mut Context<Self>,
    ) {
        match event {
            WorkflowEvent::Questions { .. } => {
                let open: HashSet<String> = runs.questions.iter().map(QuestionRow::key).collect();
                self.drafts
                    .retain(|(question, _), _| open.contains(question));
                self.wrong
                    .retain(|(question, _), _| open.contains(question));
                self.sent.retain(|question, _| open.contains(question));
                let gone = self
                    .kept
                    .iter()
                    .find(|(question, _)| !open.contains(*question))
                    .map(|(question, kept)| (question.clone(), kept.of.clone()));
                if let Some((question, of)) = gone {
                    self.went(question, of);
                }
                self.kept.retain(|question, _| open.contains(question));
            }
            WorkflowEvent::Answered { run, wait } | WorkflowEvent::FinishedNow { run, wait } => {
                let question = format!("{run}:{}", wait.key());
                self.sent.remove(&question);
                self.not_taken = None;
                if let Some(settled) = &mut self.settled
                    && settled.question == question
                {
                    settled.done = true;
                }
            }
            // The line about the last answer says how that run stands.
            WorkflowEvent::Latest { .. } if self.settled.is_some() => {}
            WorkflowEvent::Refused(refusal)
                if matches!(refusal.asked, RunAsked::Answer | RunAsked::FinishWait) =>
            {
                let question = self
                    .sent
                    .iter()
                    .find(|(_, of)| Some(&of.run) == refusal.run.as_ref())
                    .map(|(question, _)| question.clone());
                self.did_not_work(question, &refusal.reason);
            }
            WorkflowEvent::Failed { message } => {
                let question = self.sent.keys().next().cloned();
                self.did_not_work(question, message);
            }
            WorkflowEvent::Refused(_)
            | WorkflowEvent::StartAnswered { .. }
            | WorkflowEvent::TryAnswered { .. }
            | WorkflowEvent::Run { .. }
            | WorkflowEvent::Latest { .. }
            | WorkflowEvent::SetTimes { .. }
            | WorkflowEvent::Runs { .. }
            | WorkflowEvent::MoreRuns { .. }
            | WorkflowEvent::Followed { .. }
            | WorkflowEvent::Standing(_)
            | WorkflowEvent::Stopped { .. }
            | WorkflowEvent::Resumed => return,
        }
        cx.notify();
    }

    /// A question that was on screen is not open any more.
    fn went(&mut self, question: String, of: Of) {
        match &mut self.settled {
            Some(settled) if settled.question == question => settled.done = true,
            Some(_) | None => {
                self.settled = Some(Settled {
                    question,
                    of,
                    how: How::Elsewhere,
                    beside: self.beside.clone(),
                    done: true,
                });
            }
        }
    }

    /// The answer to `question` was not taken. Its buttons work again.
    fn did_not_work(&mut self, question: Option<String>, why: &str) {
        let Some(question) = question else {
            return;
        };
        self.settled.take_if(|settled| settled.question == question);
        if let Some(of) = self.sent.remove(&question) {
            // In a low pane that is said over the question.
            if let Some(kept) = self.kept.get(&question) {
                kept.to_its_start(&self.around);
            }
            self.not_taken = Some(NotTaken {
                question,
                of,
                why: why.to_owned(),
            });
        }
    }

    /// Whether there is anything to show in `place`.
    fn has_any(&self, shell: &Shell, place: Place<'_>) -> bool {
        shell.questions_in(place).next().is_some()
            || self.line_about(shell, place).is_some()
            || self
                .not_taken
                .as_ref()
                .is_some_and(|not_taken| shell.stands_in(place, &not_taken.of))
    }

    /// The last question that was settled, when a line stands for it in
    /// `place`.
    fn line_about(&self, shell: &Shell, place: Place<'_>) -> Option<&Settled> {
        let runs = &shell.workspace().workflow_runs;
        let settled = self.settled.as_ref()?;
        let of = &settled.of;
        let here = match (place, &settled.how) {
            // The workflow's own line under the question says it there.
            (Place::Chat { .. }, _) => shell.chat_that_is_there(of.chat.as_deref()).is_none(),
            // It stays with the run it was answered beside, until that is over: the cards
            // have the answer then, and the line under the name says how it ended.
            (Place::Pane { run, .. }, How::Here { .. }) => {
                run == settled.beside.as_ref()
                    && settled.row(runs).is_none_or(|row| row.in_progress)
            }
            // The pane says how the run stands, and in the list of runs too.
            (Place::Pane { .. }, How::Elsewhere) => false,
        };
        // When the run asks again, its next question says how it goes on.
        let asks_again = || runs.questions.iter().any(|one| one.run == of.run);
        (here && settled.done && shell.stands_in(place, of) && !asks_again()).then_some(settled)
    }

    // -----------------------------------------------------------------------
    // What the person does
    // -----------------------------------------------------------------------

    fn send(
        &mut self,
        question: &QuestionRow,
        command: WorkflowCommand,
        words: String,
        stops: bool,
        cx: &mut Context<Self>,
    ) {
        let key = question.key();
        if self.sent.contains_key(&key) {
            return;
        }
        self.not_taken = None;
        self.settled = Some(Settled {
            question: key.clone(),
            of: Of::question(question),
            how: How::Here { words, stops },
            beside: self.beside.clone(),
            done: false,
        });
        self.sent.insert(key.clone(), Of::question(question));
        if let Some(kept) = self.kept.get(&key) {
            kept.to_its_start(&self.around);
        }
        let sent = cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Workflow(command))
            .is_ok();
        if !sent {
            self.did_not_work(Some(key), NOT_READY);
        }
        cx.notify();
    }

    /// Whether this exact question was read to its end.
    fn is_read(&self, question: &QuestionRow) -> bool {
        self.kept
            .get(&question.key())
            .is_some_and(|kept| kept.content == question.content && kept.is_read())
    }

    fn answer(&mut self, question: &QuestionRow, answer: Answer, cx: &mut Context<Self>) {
        if !only_stops(&answer) && !self.is_read(question) {
            return;
        }
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let by = super::person_at(shell.read(cx).workspace(), cx);
        let words = answered_words(question, &answer, &by);
        let stops = only_stops(&answer);
        self.send(
            question,
            WorkflowCommand::Answer {
                run: question.run.clone(),
                wait: question.wait.clone(),
                answer,
                content: question.content,
                by,
            },
            words,
            stops,
            cx,
        );
    }

    /// Sends a form once every field holds something that can be used, and
    /// says beside each field that does not.
    fn answer_form(
        &mut self,
        question: &QuestionRow,
        fields: &[FormField],
        cx: &mut Context<Self>,
    ) {
        let key = question.key();
        let mut values = BTreeMap::new();
        self.to_wrong = None;
        for field in fields {
            let at = (key.clone(), field.name.clone());
            let given = match self.drafts.get(&at) {
                Some(Draft::Typed { input, .. }) => {
                    let typed = input.read(cx).value().to_string();
                    if typed.trim().is_empty() {
                        Err("Fill this in first.".to_owned())
                    } else {
                        typed_value(&field.kind.shape(), &typed)
                    }
                }
                Some(Draft::Picked(Some(yes))) => Ok(Value::YesNo(*yes)),
                Some(Draft::Picked(None)) | None => Err("Choose yes or no first.".to_owned()),
            };
            match given {
                Ok(value) => {
                    self.wrong.remove(&at);
                    values.insert(field.name.clone(), value);
                }
                Err(why) => {
                    self.to_wrong.get_or_insert_with(|| at.clone());
                    self.wrong.insert(at, why);
                }
            }
        }
        if values.len() == fields.len() {
            self.answer(question, Answer::Form { values }, cx);
        }
        cx.notify();
    }

    fn pick(&mut self, at: (String, String), yes: bool, cx: &mut Context<Self>) {
        self.wrong.remove(&at);
        self.drafts.insert(at, Draft::Picked(Some(yes)));
        cx.notify();
    }

    /// Makes the box or the choice of every field of every form on screen.
    fn make_fields(
        &mut self,
        questions: &[Rc<QuestionRow>],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for question in questions {
            let QuestionKind::Form { fields } = &question.kind else {
                continue;
            };
            let own_words = in_own_words(fields);
            for field in fields {
                let at = (question.key(), field.name.clone());
                if self.drafts.contains_key(&at) {
                    continue;
                }
                let draft = match field.kind {
                    FieldKind::Text | FieldKind::Number => {
                        let input = cx.new(|cx| {
                            let input = InputState::new(window, cx);
                            if own_words {
                                input.placeholder(WRITE)
                            } else {
                                input
                            }
                        });
                        let sends = own_words.then(|| {
                            let (question, fields) = (question.clone(), fields.clone());
                            cx.subscribe(&input, move |view, _, event: &InputEvent, cx| {
                                if matches!(event, InputEvent::PressEnter { .. }) {
                                    view.answer_form(&question, &fields, cx);
                                }
                            })
                        });
                        Draft::Typed {
                            input,
                            _sends: sends,
                        }
                    }
                    FieldKind::YesNo => Draft::Picked(None),
                };
                self.drafts.insert(at, draft);
            }
        }
    }

    // -----------------------------------------------------------------------
    // Reading a question to its end
    // -----------------------------------------------------------------------

    /// Has something kept for every question on screen, and starts again with
    /// one that has changed.
    fn keep(&mut self, questions: &[Rc<QuestionRow>], window: &Window, cx: &mut Context<Self>) {
        for question in questions {
            let kept = self.kept.entry(question.key()).or_insert_with(|| Kept {
                of: Of::question(question),
                content: question.content,
                read: None,
                is_new: true,
                text: cx.focus_handle().tab_stop(true),
                reads_on: false,
                answers: cx.focus_handle().tab_stop(false),
                words: ScrollHandle::new(),
                choices: ScrollHandle::new(),
            });
            // It says which chat it stands in a moment after it is asked.
            kept.of.chat.clone_from(&question.chat);
            kept.reads_on = kept.text.is_focused(window);
            if kept.content != question.content {
                kept.content = question.content;
                kept.read = None;
                kept.is_new = true;
                design::scroll_by(&kept.words, -kept.words.offset().y);
            }
        }
    }

    /// Tells the view what of the text of a card is in sight, each time it is
    /// painted.
    fn probe(key: String, cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.weak_entity();
        design::sight_probe(move |sight, window, cx| {
            let again = view
                .update(cx, |view, cx| view.drawn(&key, sight, window, cx))
                .unwrap_or(false);
            if again {
                // A notify while drawing marks the view and asks for no frame.
                window.on_next_frame(move |_, cx| {
                    view.update(cx, |_, cx| cx.notify()).ok();
                });
            }
        })
    }

    /// Takes in where the text of a card was painted. Says whether it has to be
    /// drawn again.
    fn drawn(&mut self, key: &str, sight: Sight, window: &Window, cx: &mut Context<Self>) -> bool {
        let Some(kept) = self.kept.get_mut(key) else {
            return false;
        };
        // A chat that keeps to its end shows the end of what is new, and a long question
        // is read from its start. It is looked at here and not while the chat lays its
        // lines out, when nothing else can ask its list. Nobody has read what was there
        // for one frame.
        if kept.is_new && sight.anything_shows() {
            kept.is_new = false;
            if let Around::Chat(chat) = &self.around
                && chat.is_following_tail()
                && !sight.shows_start()
            {
                let over = design::tokens(cx).board.wire_height;
                self.around.scroll_by(
                    &kept.words,
                    sight.to_start() + over.to_pixels(window.rem_size()),
                );
                cx.notify();
                return true;
            }
        }
        let reading = kept.read.unwrap_or_default().and(sight);
        let mut again = kept.read != Some(reading);
        kept.read = Some(reading);
        if let Some((_, end)) = self.go_to.take_if(|(at, _)| at == key) {
            let move_by = match end {
                End::First => sight.to_start(),
                End::Last => sight.to_end(),
            };
            if move_by != Pixels::ZERO {
                // With the name of who asks over it.
                let over = match (&self.around, end) {
                    (Around::Chat(_), End::First) => design::tokens(cx).board.wire_height,
                    (Around::Chat(_), End::Last) | (Around::Pane { .. }, _) => gpui_kit::Rems::ZERO,
                };
                self.around
                    .scroll_by(&kept.words, move_by + over.to_pixels(window.rem_size()));
                again = true;
            }
        }
        if again {
            cx.notify();
        }
        again
    }

    /// Brings the first field with something to put right into sight: its end, where that is
    /// said, and its box over it.
    fn wrong_probe(slot: &(String, String), cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.weak_entity();
        let question = slot.0.clone();
        design::sight_probe(move |sight, window, cx| {
            view.update(cx, |view, cx| {
                view.to_wrong = None;
                if let Some(kept) = view.kept.get(&question)
                    && !(sight.shows_start() && sight.shows_end())
                {
                    view.around.scroll_by(&kept.words, sight.to_end());
                }
                cx.notify();
            })
            .ok();
            window.on_next_frame(move |_, cx| {
                view.update(cx, |_, cx| cx.notify()).ok();
            });
        })
    }

    /// Reads on without a mouse.
    fn read_on(
        &mut self,
        key: &str,
        event: &KeyDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        match event.keystroke.key.as_str() {
            "home" => self.go_to = Some((key.to_owned(), End::First)),
            "end" => self.go_to = Some((key.to_owned(), End::Last)),
            pressed => {
                let line = design::tokens(cx).space.medium.to_pixels(window.rem_size());
                let moves = self
                    .kept
                    .get(key)
                    .is_some_and(|kept| self.around.scroll_by_key(&kept.words, pressed, line));
                if !moves {
                    return;
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// What has to be read before an answer lets the workflow go on. When it
    /// does not fit, the keyboard stops on it and the arrow keys read on.
    fn to_read(
        key: &str,
        at: usize,
        kept: &Kept,
        lines: Vec<AnyElement>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let ring = cx.theme().ring;
        v_flex()
            .id(id_of(at, "read"))
            .test_support()
            .role(Role::Group)
            .aria_label("What you are asked")
            .relative()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .rounded(t.radius.button)
            .border_1()
            .border_color(cx.theme().transparent)
            .when(kept.read.is_some_and(|reading| reading.long), |text| {
                let key = key.to_owned();
                text.track_focus(&kept.text)
                    .focus(move |style| style.border_color(ring))
                    .on_key_down(cx.listener(move |view, event, window, cx| {
                        view.read_on(&key, event, window, cx);
                    }))
            })
            .children(lines)
            .child(Self::probe(key.to_owned(), cx))
            .child(design::mark_in_sight(
                id_of(at, "read-sight"),
                kept.reads_on.then_some(0),
                |text, _| Some(text),
            ))
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Drawing
    // -----------------------------------------------------------------------

    fn card(
        &self,
        at: usize,
        question: &Rc<QuestionRow>,
        kept: &Kept,
        around_it: &AroundIt<'_>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let AroundIt {
            called,
            zone,
            run_is_shown,
            others,
        } = *around_it;
        // Where there is room for little else, the header right above says the workflow's
        // name and until when the run that is on screen waits.
        let (in_pane, tight) = match self.around {
            Around::Pane { tight } => (true, tight),
            Around::Chat(_) => (false, false),
        };
        let title = visible(called);
        let heading = if question.trial {
            format!("Trying \u{201c}{title}\u{201d}")
        } else {
            match question.kind {
                QuestionKind::YesOrNo | QuestionKind::Choice { .. } | QuestionKind::Form { .. } => {
                    format!("\u{201c}{title}\u{201d} asks you")
                }
                QuestionKind::Decision { .. } => {
                    format!("\u{201c}{title}\u{201d} needs you")
                }
            }
        };
        // Like the name over any line in a chat. Who only hears it is told
        // that it asks, too.
        let name = SharedString::from(title.into_owned());
        let key = question.key();
        let waiting = self.sent.contains_key(&key);
        let mine = question.who.contains(&Who::Me);
        let refused = self
            .not_taken
            .as_ref()
            .filter(|not_taken| not_taken.question == key);
        // The caption of a reply (11.5, the workflow's name in semibold, then
        // what it wants), which wraps: a long name is never cut. Who only
        // hears it is told by the heading that it asks.
        let asks = match (question.trial, &question.kind) {
            (true, _) => "test run",
            (
                false,
                QuestionKind::YesOrNo | QuestionKind::Choice { .. } | QuestionKind::Form { .. },
            ) => "asks you",
            (false, QuestionKind::Decision { .. }) => "needs you",
        };
        let caption = |heading: String| {
            design::caption_line(cx)
                .w_full()
                .flex_shrink_0()
                .flex_wrap()
                .whitespace_normal()
                .child(
                    design::caption_lead(name.clone(), cx)
                        .flex_shrink(1.)
                        .min_w_0()
                        .id(id_of(at, "title"))
                        .test_support()
                        .role(Role::Heading)
                        .aria_label(heading),
                )
                .child(design::caption_rest(format!("· {asks}")))
                .children(
                    question
                        .trial
                        .then(|| parts::tag(id_of(at, "simulated"), "Test run", true, cx)),
                )
        };
        let card = v_flex()
            .id(("workflow-question", at))
            .test_support()
            .role(Role::Group)
            .aria_label(SharedString::from(heading.clone()))
            .w_full()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(if tight {
                t.space.compact
            } else {
                t.space.small
            })
            // In the pane the name stands in the card. In a chat it is the
            // caption over the words, as over any reply.
            .children((in_pane && !tight).then(|| caption(heading.clone()).into_any_element()));
        let mut lines = Vec::new();
        if question.trial {
            lines.push(
                parts::words(
                    id_of(at, "trial"),
                    "Your answer counts for this test run only. Nothing is changed, whatever you say.",
                    Role::Note,
                    TextRole::Body,
                    Tone::Plain,
                    cx,
                )
                .into_any_element(),
            );
        }
        lines.extend(Self::asked(at, question, tight, cx));
        if !(tight && run_is_shown) {
            lines.push(until(at, question, zone, cx));
        }
        lines.extend(goes_to(at, question, cx));
        let words = Self::to_read(&key, at, kept, lines, cx);
        let (fields, buttons) = if mine {
            self.answers(at, question, waiting, kept, cx)
        } else {
            let who = parts::words(
                id_of(at, "who"),
                question.who_words(),
                Role::Note,
                TextRole::Body,
                Tone::Plain,
                cx,
            );
            (None, who.into_any_element())
        };
        let beside = self.beside_the_answers(at, question, waiting, run_is_shown, cx);
        let next = (others > 0).then(|| Self::next_question(at, others, cx));
        let left_to_do = kept.left_to_do().filter(|_| mine);
        let how_it_goes = Self::how_it_goes(at, waiting, refused, cx);
        let card = if in_pane {
            // With room for little else the buttons are all that stands still.
            let (among, under) = if tight {
                ([beside, next], [None, None])
            } else {
                ([None, None], [beside, next])
            };
            let (over, said) = if tight {
                (how_it_goes, Vec::new())
            } else {
                (Vec::new(), how_it_goes)
            };
            let more = kept.goes_on().then(|| {
                let key = key.clone();
                parts::read_on(
                    id_of(at, "more"),
                    left_to_do.unwrap_or("Read on"),
                    cx.listener(move |view, _, window, cx| {
                        let line = design::tokens(cx).space.medium;
                        if let Some(kept) = view.kept.get(&key) {
                            let line = line.to_pixels(window.rem_size());
                            design::scroll_by_key("pagedown", line, &kept.words);
                        }
                        cx.notify();
                    }),
                    cx,
                )
            });
            let area = div()
                .id("workflow-question-words")
                .test_support()
                .role(Role::ScrollView)
                .aria_label("The question")
                .w_full()
                .min_w_0()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap(t.space.small)
                        // Beside the arrow, and nothing moves when that goes.
                        .when(kept.read.is_some_and(|reading| reading.long), |area| {
                            area.pr(t.board.read_on)
                        })
                        .children(over)
                        .child(words)
                        .children(fields)
                        .children(among.into_iter().flatten()),
                )
                .map(|area| design::follows_keyboard(&kept.words, area));
            card.child(parts::over_buttons(area, more, cx))
                .child(buttons)
                .children(
                    left_to_do
                        .filter(|_| !tight)
                        .map(|first| read_first(at, first, cx)),
                )
                .children(said)
                .children(under.into_iter().flatten())
        } else {
            card.child(words)
                .children(fields)
                .child(buttons)
                // Under the buttons, so that they stay where they are when it goes.
                .children(left_to_do.map(|first| read_first(at, first, cx)))
                .children(how_it_goes)
                .children(beside)
        };
        // The next question comes to the place of the one that was answered. Its
        // buttons are others: the keyboard must not be on its Yes already, where a
        // second Enter would answer what nobody has read.
        let row = h_flex()
            .id(SharedString::from(format!("question {key}")))
            .w_full()
            .min_w_0();
        if in_pane {
            // The pane scrolls the words inside the card, so the card is as
            // tall as the row: the shape of a reply with its own heights.
            row.min_h_0()
                .items_stretch()
                .gap(t.cockpit.inset)
                .children((!tight).then(|| look::speaker(cx)))
                .child(card)
                .into_any_element()
        } else {
            // In a chat it is a reply: the round mark, the caption, the words.
            // The transcript keeps the room between its rows.
            // Its lines are read, so they are no longer than a reply's.
            let card = card.max_w(design::chat_measures(cx).prose);
            row.flex_shrink_0()
                .child(design::reply_row(look::speaker(cx), caption(heading), card, cx).my_0())
                .into_any_element()
        }
    }

    /// Whether the answer is on its way, and why the last one was not taken.
    fn how_it_goes(
        at: usize,
        waiting: bool,
        refused: Option<&NotTaken>,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let sending = waiting.then(|| {
            parts::said(
                id_of(at, "sending"),
                "Sending your answer…",
                Role::Status,
                Tone::Quiet,
                cx,
            )
        });
        let refused = refused.map(|refused| {
            parts::said(
                id_of(at, "refused"),
                refused.why.clone(),
                Role::Alert,
                Tone::Plain,
                cx,
            )
        });
        [sending, refused]
            .into_iter()
            .flatten()
            .map(|said| said.flex_shrink_0().into_any_element())
            .collect()
    }

    /// The way to the other questions of the workflow, which the pane shows one at a time.
    fn next_question(at: usize, others: usize, cx: &Context<Self>) -> AnyElement {
        let many = others + 1;
        design::quiet_button(
            id_of(at, "next"),
            None,
            format!("{many} questions wait. Show the next"),
            None,
            cx,
        )
        .on_click(cx.listener(|view, _, _, cx| {
            view.to_next = true;
            cx.notify();
        }))
        .map(design::in_sight)
        .into_any_element()
    }

    /// What is asked, then what the answer is about.
    fn asked(
        at: usize,
        question: &QuestionRow,
        tight: bool,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let mut lines = Vec::new();
        let size = if tight {
            TextRole::Body
        } else {
            TextRole::Reply
        };
        let (own_words, about) = match &question.kind {
            QuestionKind::YesOrNo => (true, "If you say yes, Sovra does exactly this:"),
            QuestionKind::Choice { .. } | QuestionKind::Form { .. } => {
                (true, "After your answer, Sovra does this:")
            }
            QuestionKind::Decision { .. } => (false, "This is what the step does:"),
        };
        if own_words {
            lines.push(quoted(id_of(at, "words"), &question.words, size, cx));
        } else {
            // Sovra's own account of what went wrong.
            lines.push(
                parts::words(
                    id_of(at, "words"),
                    question.words.clone(),
                    Role::Note,
                    size,
                    Tone::Plain,
                    cx,
                )
                .into_any_element(),
            );
        }
        if let Some(covers) = &question.covers {
            lines.push(covered(at, about, covers, cx));
        }
        if let Some(advice) = question.advice() {
            let part = match advice {
                Advice::LookFirst { .. } => "look-first",
                Advice::SameAgain => "again",
            };
            lines.push(
                parts::words(
                    id_of(at, part),
                    advice.words(),
                    Role::Note,
                    TextRole::Body,
                    Tone::Plain,
                    cx,
                )
                .into_any_element(),
            );
        }
        lines
    }

    /// The answers, each one press, and over them the fields of a form that has more than one
    /// or something else than text. What lets the workflow go on waits until the question was
    /// read.
    ///
    /// Not to answer at all is what **Stop** at the top of the workflow is for.
    ///
    /// The two answers to a go-ahead look the same, so that neither is easier
    /// to press. A question the workflow only asks has a clear first answer.
    fn answers(
        &self,
        at: usize,
        question: &Rc<QuestionRow>,
        waiting: bool,
        kept: &Kept,
        cx: &Context<Self>,
    ) -> (Option<AnyElement>, AnyElement) {
        let t = design::tokens(cx);
        let read = kept.is_read();
        // They are one for the keyboard and a screen reader, wherever they stand.
        let group = |part: &str| {
            v_flex()
                .relative()
                .w_full()
                .min_w_0()
                .gap(t.space.small)
                .id(id_of(at, part))
                .role(Role::Group)
                .aria_label("Your answer")
        };
        let in_pane = matches!(self.around, Around::Pane { .. });
        let tight = matches!(self.around, Around::Pane { tight: true });
        let presses = |button: Button, answer: Answer| {
            let question = question.clone();
            let button = if tight {
                button.min_h(t.board.action_low)
            } else {
                button
            };
            design::resting(button, waiting || !(read || only_stops(&answer)), cx)
                .on_click(cx.listener(move |view, event: &ClickEvent, _, cx| {
                    // The second press of a double click can land on the card
                    // that moved up. It answers nothing.
                    if event.click_count() == 1 {
                        view.answer(&question, answer.clone(), cx);
                    }
                }))
                .map(design::in_sight)
        };
        let row = || {
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
        };
        let answers = group("answers").track_focus(&kept.answers);
        // There can be more of them than a low pane has room for.
        let many = |choices: AnyElement| {
            if in_pane {
                answers_that_scroll(at, choices, kept, cx)
            } else {
                choices
            }
        };
        match &question.kind {
            QuestionKind::YesOrNo => (
                None,
                answers
                    .flex_shrink_0()
                    .child(
                        row().children([("yes", YES, Answer::Yes), ("no", NO, Answer::No)].map(
                            |(part, word, answer)| {
                                presses(answer_button(id_of(at, part), word, word, cx), answer)
                            },
                        )),
                    )
                    .into_any_element(),
            ),
            QuestionKind::Choice { options } => {
                let yes_or_no = matches!(options.as_slice(), [yes, no] if yes == YES && no == NO);
                let choices = row().children(options.iter().enumerate().map(|(n, option)| {
                    let label = visible(option).into_owned();
                    let button =
                        answer_button(id_of(at, &format!("choice-{n}")), label.clone(), label, cx);
                    presses(
                        if yes_or_no && n == 0 && question.covers.is_none() {
                            button
                                .bg(t.board.action_fill)
                                .text_color(t.board.action_ink)
                        } else {
                            button
                        },
                        Answer::Choice {
                            option: option.clone(),
                        },
                    )
                }));
                let choices = answers.child(choices);
                (
                    None,
                    if yes_or_no {
                        choices.flex_shrink_0().into_any_element()
                    } else {
                        many(choices.into_any_element())
                    },
                )
            }
            QuestionKind::Decision { choices } => {
                let choices = answers.child(row().children(choices.iter().map(|one| {
                    let part = match one.choice {
                        Choice::TryAgain => "try-again",
                        Choice::CarryOn => "carry-on",
                        Choice::LeaveIt => "leave-it",
                    };
                    presses(
                        answer_button(id_of(at, part), one.label.clone(), one.label.clone(), cx),
                        Answer::Decision { choice: one.choice },
                    )
                })));
                (None, many(choices.into_any_element()))
            }
            QuestionKind::Form { fields } => {
                let (asked, asks) = (question.clone(), fields.clone());
                let sends = move |button: Button| {
                    design::resting(button, waiting || !read, cx)
                        .accessibility_label("Send this as your answer")
                        .on_click(cx.listener(move |view, event: &ClickEvent, _, cx| {
                            if event.click_count() == 1 {
                                view.answer_form(&asked, &asks, cx);
                            }
                        }))
                        .map(design::in_sight)
                };
                let key = question.key();
                if in_own_words(fields) {
                    // The round arrow of every message box: solid once there
                    // are words. A press without words says what is missing.
                    let written = fields.first().is_some_and(|field| {
                        match self.drafts.get(&(key.clone(), field.name.clone())) {
                            Some(Draft::Typed { input, .. }) => {
                                !input.read(cx).value().trim().is_empty()
                            }
                            Some(Draft::Picked(_)) | None => false,
                        }
                    });
                    let send = design::send_button_pressable(id_of(at, "send"), written, cx)
                        .tooltip("Send");
                    let line = fields.first().map(|field| {
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_start()
                            .gap(t.space.small)
                            .child(self.field((at, 0), &key, field, true, waiting, cx))
                            .child(sends(send))
                    });
                    return (
                        None,
                        answers.flex_shrink_0().children(line).into_any_element(),
                    );
                }
                let fields = group("fields").track_focus(&kept.answers).children(
                    fields
                        .iter()
                        .enumerate()
                        .map(|(n, field)| self.field((at, n), &key, field, false, waiting, cx)),
                );
                let send = sends(design::action_button(id_of(at, "send"), "Send", cx));
                (
                    Some(fields.into_any_element()),
                    // Apart from the fields: a Yes and a No of the form can stand right
                    // above it.
                    group("answers")
                        .flex_shrink_0()
                        .child(row().pt(t.space.small).child(send))
                        .into_any_element(),
                )
            }
        }
    }

    /// One field of a form. `alone` is the only one, under the question it
    /// answers: its label has nothing to add.
    fn field(
        &self,
        (at, n): (usize, usize),
        question: &str,
        field: &FormField,
        alone: bool,
        waiting: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let slot = (question.to_owned(), field.name.clone());
        let label = shown(field.label.clone());
        let control = match self.drafts.get(&slot) {
            Some(Draft::Typed { input, .. }) => Some(
                Input::new(input)
                    .id(id_of(at, &format!("field-{n}")))
                    .aria_label(label)
                    // A field on a card: the canvas ground inside its edge,
                    // never the glass of the page's one message box.
                    .min_h(t.layout.control_height)
                    .bg(t.board.canvas)
                    .rounded(t.cockpit.line_radius)
                    .disabled(waiting)
                    .into_any_element(),
            ),
            Some(Draft::Picked(picked)) => Some(
                h_flex()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .id(id_of(at, &format!("field-{n}")))
                    .test_support()
                    .role(Role::RadioGroup)
                    .aria_label(label.clone())
                    .children(
                        [(true, YES, "yes"), (false, NO, "no")].map(|(yes, word, part)| {
                            let slot = slot.clone();
                            let chosen = *picked == Some(yes);
                            answer_button(
                                id_of(at, &format!("field-{n}-{part}")),
                                word,
                                format!("{word}: {label}"),
                                cx,
                            )
                            .map(|button| design::resting(button, waiting, cx))
                            .when(chosen, |button| button.icon(IconName::Check))
                            .selected(chosen)
                            .toggled(chosen)
                            .on_click(
                                cx.listener(move |view, _, _, cx| view.pick(slot.clone(), yes, cx)),
                            )
                            .map(design::in_sight)
                        }),
                    )
                    .into_any_element(),
            ),
            None => None,
        };
        v_flex()
            .relative()
            .flex_1()
            .min_w_0()
            .gap(t.space.compact)
            .children((!alone).then(|| {
                quoted(
                    id_of(at, &format!("field-{n}-label")),
                    &field.label,
                    TextRole::Detail,
                    cx,
                )
            }))
            .children(control)
            .child(design::label_in_sight())
            .children(self.wrong.get(&slot).map(|why| {
                parts::said(
                    id_of(at, &format!("field-{n}-problem")),
                    why.clone(),
                    Role::Alert,
                    Tone::Plain,
                    cx,
                )
            }))
            .children((self.to_wrong.as_ref() == Some(&slot)).then(|| Self::wrong_probe(&slot, cx)))
            .into_any_element()
    }

    /// What is beside the answers and is not one: seeing the run, and for a
    /// test run, going on as if nobody had answered.
    fn beside_the_answers(
        &self,
        at: usize,
        question: &Rc<QuestionRow>,
        waiting: bool,
        run_is_shown: bool,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let skips = question.trial && question.expires_at.is_some();
        if run_is_shown && !skips {
            return None;
        }
        let (skipped, opened) = (question.clone(), question.clone());
        let shell = self.shell.clone();
        Some(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.medium)
                .children(skips.then(|| {
                    design::quiet_button(
                        id_of(at, "skip"),
                        None,
                        "See what happens if nobody answers",
                        None,
                        cx,
                    )
                    .map(|button| design::resting(button, waiting, cx))
                    .tooltip("The test run goes on as if the time to answer had run out")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let command = WorkflowCommand::FinishWaitNow {
                            run: skipped.run.clone(),
                            wait: skipped.wait.clone(),
                        };
                        let words = "You let the time to answer run out.".to_owned();
                        view.send(&skipped, command, words, false, cx);
                    }))
                    .map(design::in_sight)
                }))
                .children((!run_is_shown).then(|| {
                    design::quiet_button(
                        id_of(at, "show"),
                        Some(IconName::Workflow),
                        show_words(question.trial),
                        None,
                        cx,
                    )
                    .on_click(move |_, _, cx| {
                        let question = opened.clone();
                        // The pane may be what this is drawn in.
                        shell
                            .update(cx, |shell, cx| shell.open_question(&question, cx))
                            .ok();
                    })
                    .map(design::in_sight)
                }))
                .into_any_element(),
        )
    }

    /// Where a card was: what was answered, and what happens now. `None` when
    /// the board beside it says all there is to say.
    fn line(
        &self,
        settled: &Settled,
        runs: &RunsState,
        (in_pane, run_on_screen): (bool, Option<&RunId>),
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let t = design::tokens(cx);
        let on_screen = run_on_screen == Some(&settled.of.run);
        let mut words = match &settled.how {
            How::Here { words, .. } => words.clone(),
            How::Elsewhere if on_screen => return None,
            How::Elsewhere => "This question no longer waits for an answer.".to_owned(),
        };
        // The board says how the run that is on it stands.
        if !on_screen && let Some(now) = settled.happens_now(runs) {
            words.push(' ');
            words.push_str(&now);
        }
        let shell = self.shell.clone();
        let Of {
            workflow,
            run,
            trial,
            ..
        } = settled.of.clone();
        // Something that happened, in the one quiet line of an event. The tick
        // is for an answer that was given; a question that merely went away
        // has the plain dot.
        let mark = match &settled.how {
            How::Here { .. } => design::RoundMark::Done,
            How::Elsewhere => design::RoundMark::Quiet,
        };
        let said = v_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .child(
                parts::said(
                    "workflow-answered-words",
                    words,
                    Role::Status,
                    Tone::Quiet,
                    cx,
                )
                .sovra_text(TextRole::Small, cx),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .children((!on_screen).then(|| {
                        design::quiet_button(
                            "workflow-answered-show",
                            Some(IconName::Workflow),
                            show_words(trial),
                            None,
                            cx,
                        )
                        .on_click(move |_, _, cx| {
                            let (workflow, run) = (workflow.clone(), run.clone());
                            shell
                                .update(cx, |shell, cx| {
                                    shell.open_run(workflow, run, trial, cx);
                                })
                                .ok();
                        })
                        .map(design::in_sight)
                    }))
                    .children((!in_pane).then(|| {
                        design::quiet_button("workflow-answered-close", None, "Close", None, cx)
                            .accessibility_label("Close this line about the last question")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.settled = None;
                                cx.notify();
                            }))
                            .map(design::in_sight)
                    })),
            );
        Some(
            design::event_row("workflow-answered", mark, said, cx)
                .role(Role::Group)
                .aria_label("The last question")
                .flex_shrink_0()
                .items_start()
                // Over the board there is no column of marks to stand clear of.
                .when(in_pane, |line| line.pl_0().pr_0())
                .into_any_element(),
        )
    }
}

impl Settled {
    /// How the run it was asked in stands, as far as it is known here.
    fn row<'a>(&self, runs: &'a RunsState) -> Option<&'a RunRow> {
        let listed = runs.listed.iter().flat_map(|listed| &listed.runs);
        runs.latest
            .get(&self.of.workflow)
            .map(|latest| &latest.last)
            .into_iter()
            .chain(listed)
            .find(|row| row.run == self.of.run)
    }

    /// What happens now, as far as it is known here: how the run ended, or
    /// that it goes on.
    fn happens_now(&self, runs: &RunsState) -> Option<String> {
        let row = self.row(runs)?;
        if !row.in_progress {
            return Some(row.status.clone());
        }
        match &self.how {
            // It is about to end, and then its own words say so.
            How::Here { stops: true, .. } => None,
            How::Here { stops: false, .. } | How::Elsewhere => Some(
                if self.of.trial {
                    "The test run goes on."
                } else {
                    "The workflow goes on."
                }
                .to_owned(),
            ),
        }
    }
}

/// Whether a form asks for nothing but the person's own words. It is one
/// field to write in, whatever its label says.
fn in_own_words(fields: &[FormField]) -> bool {
    matches!(fields, [one] if one.kind == FieldKind::Text)
}

/// Words that came with a workflow or out of a file, as the workflow's own:
/// under its name, as large as what is said in the chat. What Sovra says
/// about them is in a box ([`covered`]) or quieter. Where they have more than
/// one line, a line beside them says how far they go.
fn quoted(id: SharedString, words: &str, size: TextRole, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    let lines = visible_lines(words);
    // Who only hears it is told how far it goes: the line beside it says so
    // to everybody else.
    let read_out = match lines.len() {
        1 => format!("In the workflow's words: {}", lines[0]),
        many => format!(
            "In the workflow's words, {many} lines: {}",
            lines.join("\n")
        ),
    };
    v_flex()
        .id(id)
        .test_support()
        .role(Role::Blockquote)
        .aria_label(read_out)
        .w_full()
        .min_w_0()
        .when(lines.len() > 1, |block| {
            block
                .pl(t.space.small)
                .border_l_2()
                .border_color(t.board.line)
        })
        .sovra_text(size, cx)
        .whitespace_normal()
        .children(lines.into_iter().enumerate().map(|(n, line)| {
            if line.is_empty() {
                div().h(t.space.small).into_any_element()
            } else {
                design::paragraph(line).id(("line", n)).into_any_element()
            }
        }))
        .into_any_element()
}

/// Answers in the pane when there are more of them than it has room for: they scroll by
/// themselves once the question over them has given way.
fn answers_that_scroll(at: usize, choices: AnyElement, kept: &Kept, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    div()
        .id(id_of(at, "choices"))
        .test_support()
        .role(Role::ScrollView)
        .aria_label("Your answer")
        .min_w_0()
        .min_h(t.board.action)
        .overflow_y_scroll()
        // Room for the ring round the one that has the keyboard, which leaves them in line
        // with the words.
        .p(t.space.hair)
        .mx(-t.space.hair)
        .child(choices)
        .map(|area| design::follows_keyboard(&kept.choices, area))
        .into_any_element()
}

/// Which app is handed the answer, right above where it is given.
fn goes_to(at: usize, question: &QuestionRow, cx: &App) -> Option<AnyElement> {
    let t = design::tokens(cx);
    let words = shown(question.answer_goes_to.clone()?);
    Some(
        h_flex()
            .id(id_of(at, "goes-to"))
            .test_support()
            .role(Role::Note)
            .aria_label(words.clone())
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.compact)
            .sovra_text(TextRole::Note, cx)
            .text_color(t.text_secondary)
            .child(
                Icon::new(IconName::Send)
                    .size(t.board.icon_small)
                    .mt(t.space.hair)
                    .flex_shrink_0(),
            )
            .child(div().flex_1().min_w_0().whitespace_normal().child(words))
            .into_any_element(),
    )
}

/// The action an answer is about, with the real values in it, every place it
/// reaches in full, and what cannot be taken back.
fn covered(at: usize, about: &'static str, covers: &CoveredRow, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    let marked = |part: &str, icon: IconName, words: &'static str| {
        h_flex()
            .id(id_of(at, part))
            .test_support()
            .role(Role::Note)
            .aria_label(words)
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.compact)
            .sovra_text(TextRole::Body, cx)
            .child(
                Icon::new(icon)
                    .size(t.layout.icon_small)
                    .flex_shrink_0()
                    .text_color(t.board.you),
            )
            .child(div().flex_1().min_w_0().whitespace_normal().child(words))
    };
    // The card that asks: what a yes sets going, with the edge of something
    // that waits for the person. Every value wraps in full.
    let needs = design::Standing::Needs;
    design::ask_card(id_of(at, "covered"), needs, cx)
        .child(
            parts::words(
                id_of(at, "about"),
                about,
                Role::Note,
                TextRole::Small,
                Tone::Quiet,
                cx,
            )
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(needs.tone(cx).ink),
        )
        .child(parts::words(
            id_of(at, "covers"),
            covers.words.clone(),
            Role::Note,
            TextRole::Body,
            Tone::Plain,
            cx,
        ))
        .children(covers.places.iter().enumerate().map(|(n, place)| {
            parts::words(
                id_of(at, &format!("place-{n}")),
                place.clone(),
                Role::ListItem,
                TextRole::Body,
                Tone::Plain,
                cx,
            )
        }))
        .children(
            covers
                .cannot_be_undone
                .then(|| marked("final", IconName::TriangleAlert, "This cannot be undone.")),
        )
        .children(
            covers
                .leaves_computer
                .then(|| marked("leaves", IconName::Send, "This leaves this computer.")),
        )
        .into_any_element()
}

/// Until when it can be answered, in one phrase, and what happens then for who
/// wants to know. Who else can answer is said as well when anybody can.
fn until(at: usize, question: &QuestionRow, zone: &sovra_core::LocalZone, cx: &App) -> AnyElement {
    let t = design::tokens(cx);
    let now = crate::shell::wall_time();
    let mut words = match question.expires_at {
        Some(at) => format!("Waits until {}", moment_words(zone, at, now)),
        None => "Waits until you answer".to_owned(),
    };
    // Nobody else can answer, and that is the usual case: it goes unsaid.
    if question.who.len() > 1 && question.who.contains(&Who::Me) {
        words.push_str(". ");
        words.push_str(&question.who_words());
    }
    let then = question.if_nobody_words();
    let read_out = match &then {
        Some(then) => format!("{}. {then}", words.trim_end_matches('.')),
        None => words.clone(),
    };
    div()
        .id(id_of(at, "until"))
        .test_support()
        .role(Role::Note)
        .aria_label(read_out)
        .max_w_full()
        .min_w_0()
        .whitespace_normal()
        .sovra_text(TextRole::Detail, cx)
        .text_color(t.text_secondary)
        .child(words)
        .when_some(then, |line, then| line.tooltip(design::says(then)))
        .into_any_element()
}

impl Render for Questions {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = design::tokens(cx);
        let Some(shell) = self.shell.upgrade() else {
            return div().into_any_element();
        };
        let shell = shell.read(cx);
        let pane = shell.pane_that_asks(cx);
        let on_screen = shell.workflow_run_on_screen(cx);
        let about = shell.workflow_on_screen(cx);
        let place = match (pane, about.as_ref()) {
            (Some(_), Some(workflow)) => Place::Pane {
                workflow,
                run: on_screen.as_ref(),
            },
            (Some(_), None) | (None, _) => Place::Chat {
                about: about.as_ref(),
            },
        };
        let in_pane = pane.is_some();
        let tight = pane.is_some_and(WorkflowPane::is_tight);
        let around = pane.map_or_else(
            || Around::Chat(self.chat.clone()),
            |_| Around::Pane { tight },
        );
        let zone = shell.workspace().local_zone_or_utc();
        let mut questions: Vec<Rc<QuestionRow>> =
            shell.questions_in(place).cloned().map(Rc::new).collect();
        // An answer to a question that is not there any more has no card to
        // say so on.
        let late = self
            .not_taken
            .as_ref()
            .filter(|not_taken| {
                shell.stands_in(place, &not_taken.of)
                    && !questions
                        .iter()
                        .any(|question| question.key() == not_taken.question)
            })
            .map(|not_taken| not_taken.why.clone());
        // The run on screen comes first.
        questions.sort_by_key(|question| Some(&question.run) != on_screen.as_ref());
        // The pane shows one at a time, so that its answers are always in sight.
        let mut others = 0;
        if in_pane {
            if self.beside != on_screen {
                self.first = None;
            }
            let chosen = self.first.as_ref();
            let at = questions
                .iter()
                .position(|question| Some(&question.key()) == chosen)
                .unwrap_or(0);
            let next = usize::from(std::mem::take(&mut self.to_next));
            if !questions.is_empty() {
                others = questions.len() - 1;
                questions.rotate_left((at + next) % (others + 1));
                if at + next > 0 {
                    self.first = questions.first().map(|question| question.key());
                }
            }
        }
        // Two workflows can have one name. The list tells them apart, and so does this.
        let names: Vec<String> = questions
            .iter()
            .map(|question| {
                let listed = shell.workspace().workflow_desk.row(&question.workflow);
                listed.map_or_else(|| question.title.clone(), |row| row.shown_as.clone())
            })
            .collect();
        if matches!(
            (&self.around, &around),
            (Around::Pane { .. }, Around::Chat(_))
        ) {
            for kept in self.kept.values_mut() {
                kept.is_new = !kept.is_read();
            }
        }
        self.around = around;
        self.beside.clone_from(&on_screen);
        self.keep(&questions, window, cx);
        self.make_fields(&questions, window, cx);
        if let Some(kept) = self
            .take_keyboard
            .take()
            .and_then(|question| self.kept.get(&question))
        {
            kept.answers.focus(window, cx);
        }
        // What was typed for those behind it, and how far they were read, is kept.
        questions.truncate(questions.len() - others);
        let this = &*self;
        let cx = &*cx;
        let line = self.shell.upgrade().and_then(|shell| {
            let shell = shell.read(cx);
            let settled = this.line_about(shell, place)?;
            let runs = &shell.workspace().workflow_runs;
            this.line(settled, runs, (in_pane, on_screen.as_ref()), cx)
        });
        v_flex()
            .id("workflow-questions")
            .test_support()
            .role(Role::Group)
            .aria_label("Questions waiting for you")
            .w_full()
            .min_w_0()
            .gap(t.space.medium)
            .when(in_pane, |questions| {
                // Over the board, where nothing else is said.
                questions
                    .min_h_0()
                    .p(if tight {
                        t.space.small
                    } else {
                        t.board.card_padding
                    })
                    .rounded(t.board.card_radius)
                    .bg(t.board.surface)
                    .border_1()
                    .border_color(t.board.line)
            })
            .children(late.map(|why| {
                parts::said("workflow-answer-refused", why, Role::Alert, Tone::Plain, cx)
            }))
            .children(line)
            .children(questions.iter().zip(&names).enumerate().filter_map(
                |(at, (question, called))| {
                    let around_it = AroundIt {
                        called,
                        zone: &zone,
                        run_is_shown: on_screen.as_ref() == Some(&question.run),
                        others,
                    };
                    let kept = this.kept.get(&question.key())?;
                    Some(this.card(at, question, kept, &around_it, cx))
                },
            ))
            .into_any_element()
    }
}

impl Shell {
    /// The Workflow pane, while it shows a workflow beside this chat.
    fn workflow_pane_on_screen<'a>(&self, cx: &'a App) -> Option<&'a WorkflowPane> {
        let pane = self.workflow_pane.read(cx);
        (pane.shows() && pane.beside() == self.state.session_id).then_some(pane)
    }

    /// The pane, where it covers the chat: a question is then answered in it.
    /// Beside a chat that is in sight, the chat is where Sovra asks.
    fn pane_that_asks<'a>(&self, cx: &'a App) -> Option<&'a WorkflowPane> {
        self.workflow_pane_on_screen(cx)
            .filter(|_| self.side.covers_chat())
    }

    /// The chat a question stands in, when that chat is there. A test run
    /// writes in none, and one that was deleted since shows nothing.
    fn chat_that_is_there<'a>(&self, chat: Option<&'a str>) -> Option<&'a str> {
        chat.filter(|chat| {
            let threads = &self.state.threads;
            threads
                .iter()
                .any(|thread| thread.id == *chat && thread.is_active())
        })
    }

    /// Whether what `of` names belongs in `place`. The pane has what is asked by
    /// its workflow. A chat has what stands in it, and what stands in none of
    /// the workflow it is about.
    fn stands_in(&self, place: Place<'_>, of: &Of) -> bool {
        match place {
            Place::Pane { workflow, .. } => of.workflow == *workflow,
            Place::Chat { about } => self.chat_that_is_there(of.chat.as_deref()).map_or_else(
                || about == Some(&of.workflow),
                |chat| chat == self.state.session_id,
            ),
        }
    }

    /// The questions that belong in `place`.
    fn questions_in<'a>(&'a self, place: Place<'a>) -> impl Iterator<Item = &'a QuestionRow> {
        self.state
            .workflow_runs
            .questions
            .iter()
            .filter(move |question| self.stands_in(place, &Of::question(question)))
    }

    /// Whether `question` waits in another chat than the one on screen.
    pub(crate) fn asks_in_another_chat(&self, question: &QuestionRow) -> bool {
        self.chat_that_is_there(question.chat.as_deref())
            .is_some_and(|chat| chat != self.state.session_id)
    }

    /// The workflow this screen is about: the one open in the pane, or the one
    /// whose own chat this is.
    fn workflow_on_screen(&self, cx: &App) -> Option<WorkflowId> {
        if let Some(pane) = self.workflow_pane_on_screen(cx) {
            return pane.wanted().cloned();
        }
        let chat = &self.state.session_id;
        if !is_workflow_chat(chat) {
            return None;
        }
        // Every workflow that ever ran, which is every one that could ask. An
        // answer that came too late is said after its question has gone.
        let runs = &self.state.workflow_runs;
        runs.questions
            .iter()
            .map(|question| &question.workflow)
            .chain(runs.latest.keys())
            .find(|workflow| workflow_chat_id(workflow) == *chat)
            .cloned()
    }

    /// The run the pane shows, while the pane is on screen.
    fn workflow_run_on_screen(&self, cx: &App) -> Option<RunId> {
        self.workflow_pane_on_screen(cx)?.run_on_screen()
    }

    /// Opens the workflow a question belongs to on the run that asks it, beside
    /// the chat the question stands in. From the card in a chat, and from the
    /// bell.
    pub(crate) fn open_question(&mut self, question: &QuestionRow, cx: &mut Context<Self>) {
        let workflow = &question.workflow;
        let chat = self
            .chat_that_is_there(question.chat.as_deref())
            .map(str::to_owned);
        if let Some(chat) = &chat
            && !(self.state.showing_chat() && *chat == self.state.session_id)
        {
            self.select_tab(sovra_core::NavTab::Chat, cx);
            self.select_thread(chat, cx);
        }
        let beside = self
            .workflow_pane_on_screen(cx)
            .and_then(WorkflowPane::wanted);
        if beside != Some(workflow) || !self.state.showing_chat() {
            if chat.is_some() {
                self.open_workflow_here(workflow.clone(), cx);
            } else {
                self.open_workflow(workflow.clone(), cx);
            }
        }
        let (run, trial) = (question.run.clone(), question.trial);
        self.workflow_pane
            .update(cx, |pane, cx| pane.show_question(run, trial, cx));
        cx.notify();
    }

    /// Brings the question of `workflow` into sight in the chat it stands in,
    /// with the keyboard on its answers. The workflow goes there too. The run
    /// on the board comes before others.
    pub(crate) fn show_question_in_chat(&mut self, workflow: &WorkflowId, cx: &mut Context<Self>) {
        let on_board = self.workflow_run_on_screen(cx);
        let questions = || self.state.workflow_runs.questions_of(workflow);
        let Some(question) = questions()
            .find(|question| Some(&question.run) == on_board.as_ref())
            .or_else(|| questions().next())
            .cloned()
        else {
            return;
        };
        if self.asks_in_another_chat(&question) {
            self.open_question(&question, cx);
        }
        // The questions are the chat's last line, whatever part of it is read.
        self.chat.follow_latest();
        self.refresh_transcript(cx);
        self.workflow_questions.update(cx, |questions, cx| {
            questions.take_keyboard = Some(question.key());
            questions.go_to = Some((question.key(), End::First));
            cx.notify();
        });
    }

    /// Opens a workflow on one of its runs, beside the chat on screen.
    pub(crate) fn open_run(
        &mut self,
        workflow: WorkflowId,
        run: RunId,
        trial: bool,
        cx: &mut Context<Self>,
    ) {
        let on_screen = self
            .workflow_pane_on_screen(cx)
            .and_then(WorkflowPane::wanted);
        if on_screen != Some(&workflow) {
            self.open_workflow_here(workflow, cx);
        }
        self.workflow_pane
            .update(cx, |pane, cx| pane.show_question(run, trial, cx));
        cx.notify();
    }

    /// Whose questions stand in the chat on screen, as its last line, while no
    /// pane covers it. `None` when there are none.
    pub(crate) fn asks_in_chat(&self, cx: &App) -> Option<AsksInChat> {
        if self.pane_that_asks(cx).is_some() {
            return None;
        }
        let about = self.workflow_on_screen(cx);
        let place = Place::Chat {
            about: about.as_ref(),
        };
        self.questions_for(place, cx)?;
        Some(AsksInChat {
            about,
            run: self.workflow_run_on_screen(cx),
        })
    }

    /// The cards of the questions in `place`, when there is anything to show.
    pub(crate) fn questions_for(&self, place: Place<'_>, cx: &App) -> Option<Entity<Questions>> {
        self.workflow_questions
            .read(cx)
            .has_any(self, place)
            .then(|| self.workflow_questions.clone())
    }
}
