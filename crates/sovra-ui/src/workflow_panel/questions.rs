//! The questions a workflow waits on, each as one card.
//!
//! There is one view, shown in the Workflow pane while that is on screen and in
//! the workflow's own chat when it is not, so a question is never on screen
//! twice. Everything on a card comes from the question's row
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

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, ElementId, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render, Role,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    WeakEntity, Window, div,
};
use sovra_core::Command;
use sovra_core::group::ContentHash;
use sovra_core::shown_words::visible_lines;
use sovra_core::workflow_chat::{is_workflow_chat, workflow_chat_id};
use sovra_core::workflow_desk::PersonAt;
use sovra_core::workflow_runs::{
    Advice, CoveredRow, QuestionKind, QuestionRow, RunAsked, RunsState, WorkflowCommand,
    WorkflowEvent,
};
use sovra_core::workflows::{Answer, Choice, FieldKind, FormField, RunId, Value, Who, WorkflowId};

use super::pane::WorkflowPane;
use super::parts::{self, Tone, shown};
use super::step_editor::typed_value;
use super::words::{visible, when_words};
use crate::RuntimeClient;
use crate::design::{self, Sight, SovraStyled as _, Surface, TextRole};
use crate::shell::Shell;

const NOT_READY: &str = "Sovra is not ready yet. Try again shortly.";

/// What a person has given for one field of a form.
enum Draft {
    Typed(Entity<InputState>),
    Picked(Option<bool>),
}

/// Why an answer was not taken.
struct NotTaken {
    /// The question it was for ([`QuestionRow::key`]).
    question: String,
    workflow: WorkflowId,
    why: String,
}

/// Where the cards are on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place<'a> {
    /// The workflow's own chat.
    Chat,
    /// The pane, with the run that is looked at in it.
    Pane(Option<&'a RunId>),
}

/// The last question that was answered here or went by itself. A line stands
/// where its card was and says what was answered and what happens now.
struct Settled {
    /// [`QuestionRow::key`].
    question: String,
    workflow: WorkflowId,
    run: RunId,
    trial: bool,
    how: How,
    /// The run that was on screen with it, when it was in the pane.
    beside: Option<RunId>,
    /// `false` while the answer is on its way.
    done: bool,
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
    /// Its workflow and its run, and whether that is a try.
    of: (WorkflowId, RunId, bool),
    /// The question that was on screen. One that has changed is read again.
    content: ContentHash,
    /// `None` until it was drawn once.
    read: Option<Reading>,
    text: FocusHandle,
    /// The keyboard is on the text, to read on in it.
    reads_on: bool,
    answers: FocusHandle,
}

impl Kept {
    fn left_to_do(&self) -> Option<&'static str> {
        self.read.and_then(Reading::left_to_do)
    }

    fn is_read(&self) -> bool {
        self.read
            .is_some_and(|reading| reading.left_to_do().is_none())
    }
}

/// See the module documentation.
pub(crate) struct Questions {
    shell: WeakEntity<Shell>,
    /// What is typed and not sent, by question and field.
    drafts: HashMap<(String, String), Draft>,
    /// Why a field cannot be used, by question and field.
    wrong: HashMap<(String, String), String>,
    /// The answers that were sent and not taken yet, by question.
    sent: HashMap<String, (RunId, WorkflowId)>,
    not_taken: Option<NotTaken>,
    settled: Option<Settled>,
    /// The run that is on screen with the cards, when they are in the pane.
    beside: Option<RunId>,
    /// What was read of each question, and the keyboard's places on its card.
    kept: HashMap<String, Kept>,
    /// Scrolls the cards in the workflow's chat.
    chat_scroll: ScrollHandle,
    /// Scrolls the cards where they are now: the pane, or the chat.
    around: ScrollHandle,
    /// The end of a question to bring into view when it is next drawn.
    go_to: Option<(String, End)>,
    /// The question whose answers get the keyboard when it is next drawn.
    take_keyboard: Option<String>,
}

fn id_of(at: usize, part: &str) -> SharedString {
    SharedString::from(format!("workflow-question-{at}-{part}"))
}

/// A button with an answer on it. Every answer to a question has this one
/// look, so none of them is easier to press than another. Its words wrap.
fn answer_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    name: impl Into<SharedString>,
    cx: &App,
) -> Button {
    parts::wrapping(id, label, name, cx).outline()
}

impl Questions {
    pub(crate) fn new(shell: WeakEntity<Shell>) -> Self {
        Self {
            shell,
            drafts: HashMap::new(),
            wrong: HashMap::new(),
            sent: HashMap::new(),
            not_taken: None,
            settled: None,
            beside: None,
            kept: HashMap::new(),
            chat_scroll: ScrollHandle::new(),
            around: ScrollHandle::new(),
            go_to: None,
            take_keyboard: None,
        }
    }

    /// What the chat scrolls its cards with.
    pub(crate) fn chat_scroll(&self) -> &ScrollHandle {
        &self.chat_scroll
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
            .take_if(|settled| settled.workflow == *workflow);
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
                    .find(|(_, (run, _))| Some(run) == refusal.run.as_ref())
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
    fn went(&mut self, question: String, (workflow, run, trial): (WorkflowId, RunId, bool)) {
        match &mut self.settled {
            Some(settled) if settled.question == question => settled.done = true,
            Some(_) | None => {
                self.settled = Some(Settled {
                    question,
                    workflow,
                    run,
                    trial,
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
        if let Some((_, workflow)) = self.sent.remove(&question) {
            self.not_taken = Some(NotTaken {
                question,
                workflow,
                why: why.to_owned(),
            });
        }
    }

    /// Whether there is anything to show about `workflow` in `place`.
    pub(crate) fn has_any(
        &self,
        workflow: &WorkflowId,
        runs: &RunsState,
        place: Place<'_>,
    ) -> bool {
        runs.questions_of(workflow).next().is_some()
            || self.line_about(workflow, runs, place).is_some()
            || self
                .not_taken
                .as_ref()
                .is_some_and(|not_taken| not_taken.workflow == *workflow)
    }

    /// The last question that was settled, when a line stands for it in
    /// `place`.
    fn line_about(
        &self,
        workflow: &WorkflowId,
        runs: &RunsState,
        place: Place<'_>,
    ) -> Option<&Settled> {
        let settled = self.settled.as_ref()?;
        let here = match (place, &settled.how) {
            (Place::Chat, _) => true,
            // It stays with the run it was answered beside.
            (Place::Pane(run), How::Here { .. }) => run == settled.beside.as_ref(),
            // The pane says how the run stands, and in the list of runs too.
            (Place::Pane(_), How::Elsewhere) => false,
        };
        // When the run asks again, its next question says how it goes on.
        let asks_again = || runs.questions.iter().any(|one| one.run == settled.run);
        (here && settled.done && settled.workflow == *workflow && !asks_again()).then_some(settled)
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
            workflow: question.workflow.clone(),
            run: question.run.clone(),
            trial: question.trial,
            how: How::Here { words, stops },
            beside: self.beside.clone(),
            done: false,
        });
        self.sent.insert(
            key.clone(),
            (question.run.clone(), question.workflow.clone()),
        );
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
        for field in fields {
            let at = (key.clone(), field.name.clone());
            let given = match self.drafts.get(&at) {
                Some(Draft::Typed(input)) => {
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
    fn make_fields(&mut self, questions: &[Rc<QuestionRow>], window: &mut Window, cx: &mut App) {
        for question in questions {
            let QuestionKind::Form { fields } = &question.kind else {
                continue;
            };
            for field in fields {
                self.drafts
                    .entry((question.key(), field.name.clone()))
                    .or_insert_with(|| match field.kind {
                        FieldKind::Text | FieldKind::Number => {
                            Draft::Typed(cx.new(|cx| InputState::new(window, cx)))
                        }
                        FieldKind::YesNo => Draft::Picked(None),
                    });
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
                of: (
                    question.workflow.clone(),
                    question.run.clone(),
                    question.trial,
                ),
                content: question.content,
                read: None,
                text: cx.focus_handle().tab_stop(true),
                reads_on: false,
                answers: cx.focus_handle().tab_stop(false),
            });
            kept.reads_on = kept.text.is_focused(window);
            if kept.content != question.content {
                kept.content = question.content;
                kept.read = None;
            }
        }
    }

    /// Tells the view what of the text of a card is in sight, each time it is
    /// painted.
    fn probe(key: String, cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.weak_entity();
        design::sight_probe(move |sight, window, cx| {
            let again = view
                .update(cx, |view, cx| view.drawn(&key, sight, cx))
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
    fn drawn(&mut self, key: &str, sight: Sight, cx: &mut Context<Self>) -> bool {
        let Some(kept) = self.kept.get_mut(key) else {
            return false;
        };
        let reading = kept.read.unwrap_or_default().and(sight);
        let mut again = kept.read != Some(reading);
        kept.read = Some(reading);
        if let Some((_, end)) = self.go_to.take_if(|(at, _)| at == key) {
            let move_by = match end {
                End::First => sight.to_start(),
                End::Last => sight.to_end(),
            };
            if move_by != Pixels::ZERO {
                design::scroll_by(&self.around, move_by);
                again = true;
            }
        }
        if again {
            cx.notify();
        }
        again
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
                if !design::scroll_by_key(pressed, line, &self.around) {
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
        run_is_shown: bool,
        zone: &sovra_core::LocalZone,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let title = visible(&question.title);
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
        let key = question.key();
        let waiting = self.sent.contains_key(&key);
        let mine = question.who.contains(&Who::Me);
        let refused = self
            .not_taken
            .as_ref()
            .filter(|not_taken| not_taken.question == key);
        let card = v_flex()
            .id(("workflow-question", at))
            .test_support()
            .role(Role::Group)
            .aria_label(SharedString::from(heading.clone()))
            .w_full()
            .max_w(t.layout.reading_width)
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.small)
            .p(t.space.medium)
            .rounded(t.radius.card)
            .border_1()
            .border_color(cx.theme().warning)
            .sovra_surface(Surface::Matte, cx)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        Icon::new(IconName::Hand)
                            .size(t.layout.icon_small)
                            .flex_shrink_0()
                            .text_color(cx.theme().warning),
                    )
                    .children(
                        question
                            .trial
                            .then(|| parts::tag(id_of(at, "simulated"), "Simulated", true, cx)),
                    )
                    .child(parts::heading(id_of(at, "title"), heading, cx).flex_1()),
            );
        let mut lines = Vec::new();
        if question.trial {
            lines.push(
                parts::words(
                    id_of(at, "trial"),
                    "Your answer counts for this try only. Nothing is changed, whatever you say.",
                    Role::Note,
                    TextRole::Body,
                    Tone::Plain,
                    cx,
                )
                .into_any_element(),
            );
        }
        lines.extend(Self::asked(at, question, cx));
        lines.push(
            parts::words(
                id_of(at, "until"),
                until_words(question, zone),
                Role::Note,
                TextRole::Caption,
                Tone::Quiet,
                cx,
            )
            .into_any_element(),
        );
        let card = card.child(Self::to_read(&key, at, kept, lines, cx));
        let card = if mine {
            card.child(
                div()
                    .relative()
                    .w_full()
                    .min_w_0()
                    .id(id_of(at, "answers"))
                    .role(Role::Group)
                    .aria_label("Your answer")
                    .track_focus(&kept.answers)
                    .child(self.answers(at, question, waiting, kept.is_read(), cx)),
            )
            // Under the buttons, so that they stay where they are when it goes.
            .children(kept.left_to_do().map(|first| {
                parts::words(
                    id_of(at, "read-first"),
                    first,
                    Role::Note,
                    TextRole::Body,
                    Tone::Plain,
                    cx,
                )
            }))
        } else {
            card.child(parts::words(
                id_of(at, "who"),
                question.who_words(),
                Role::Note,
                TextRole::Body,
                Tone::Plain,
                cx,
            ))
        };
        let card = card
            .children(waiting.then(|| {
                parts::said(
                    id_of(at, "sending"),
                    "Sending your answer…",
                    Role::Status,
                    Tone::Quiet,
                    cx,
                )
            }))
            .children(refused.map(|refused| {
                parts::said(
                    id_of(at, "refused"),
                    refused.why.clone(),
                    Role::Alert,
                    Tone::Plain,
                    cx,
                )
            }))
            .children(self.beside_the_answers(at, question, waiting, run_is_shown, cx));
        // The next question comes to the place of the one that was answered. Its
        // buttons are others: the keyboard must not be on its Yes already, where a
        // second Enter would answer what nobody has read.
        div()
            .id(SharedString::from(format!("question {key}")))
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .child(card)
            .into_any_element()
    }

    /// What is asked, then what the answer is about.
    fn asked(at: usize, question: &QuestionRow, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut lines = Vec::new();
        let (own_words, about) = match &question.kind {
            QuestionKind::YesOrNo => (true, "If you say yes, Sovra does exactly this:"),
            QuestionKind::Choice { .. } | QuestionKind::Form { .. } => {
                (true, "After your answer, Sovra does this:")
            }
            QuestionKind::Decision { .. } => (false, "This is what the step does:"),
        };
        if own_words {
            lines.push(quoted(id_of(at, "words"), &question.words, cx));
        } else {
            // Sovra's own account of what went wrong.
            lines.push(
                parts::words(
                    id_of(at, "words"),
                    question.words.clone(),
                    Role::Note,
                    TextRole::Body,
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

    /// The answers. They are all the same size, and each is one press. What
    /// lets the workflow go on waits until the question was `read`.
    fn answers(
        &self,
        at: usize,
        question: &Rc<QuestionRow>,
        waiting: bool,
        read: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let button = |part: String, label: String, answer: Answer| {
            let question = question.clone();
            answer_button(id_of(at, &part), label.clone(), label, cx)
                .disabled(waiting || !(read || only_stops(&answer)))
                .on_click(cx.listener(move |view, event: &ClickEvent, _, cx| {
                    // The second press of a double click can land on the card
                    // that moved up. It answers nothing.
                    if event.click_count() == 1 {
                        view.answer(&question, answer.clone(), cx);
                    }
                }))
        };
        let stacked = || v_flex().w_full().min_w_0().gap(t.space.compact);
        match &question.kind {
            QuestionKind::YesOrNo => side_by_side(cx)
                .children([("yes", "Yes", Answer::Yes), ("no", "No", Answer::No)].map(
                    |(part, word, answer)| {
                        button(part.into(), word.into(), answer)
                            .flex_1()
                            .map(design::in_sight)
                    },
                ))
                .into_any_element(),
            QuestionKind::Choice { options } => stacked()
                .children(options.iter().enumerate().map(|(n, option)| {
                    button(
                        format!("choice-{n}"),
                        visible(option).into_owned(),
                        Answer::Choice {
                            option: option.clone(),
                        },
                    )
                    .w_full()
                    .map(design::in_sight)
                }))
                .child(
                    button("no".into(), "None of these: stop".into(), Answer::No)
                        .w_full()
                        .map(design::in_sight),
                )
                .into_any_element(),
            QuestionKind::Decision { choices } => stacked()
                .children(choices.iter().map(|one| {
                    let part = match one.choice {
                        Choice::TryAgain => "try-again",
                        Choice::CarryOn => "carry-on",
                        Choice::LeaveIt => "leave-it",
                    };
                    button(
                        part.into(),
                        one.label.clone(),
                        Answer::Decision { choice: one.choice },
                    )
                    .w_full()
                    .map(design::in_sight)
                }))
                .into_any_element(),
            QuestionKind::Form { fields } => {
                let (asked, asks) = (question.clone(), fields.clone());
                stacked()
                    .gap(t.space.small)
                    .children(
                        fields.iter().enumerate().map(|(n, field)| {
                            self.field(at, n, &question.key(), field, waiting, cx)
                        }),
                    )
                    // Apart from the fields: a Yes and a No of the form can
                    // stand right above these two.
                    .child(
                        side_by_side(cx)
                            .mt(t.space.medium)
                            .child(
                                answer_button(
                                    id_of(at, "send"),
                                    "Send this",
                                    "Send this as your answer",
                                    cx,
                                )
                                .flex_1()
                                .disabled(waiting || !read)
                                .on_click(cx.listener(move |view, event: &ClickEvent, _, cx| {
                                    if event.click_count() == 1 {
                                        view.answer_form(&asked, &asks, cx);
                                    }
                                }))
                                .map(design::in_sight),
                            )
                            .child(
                                button("no".into(), "Do not answer: stop".into(), Answer::No)
                                    .flex_1()
                                    .map(design::in_sight),
                            ),
                    )
                    .into_any_element()
            }
        }
    }

    fn field(
        &self,
        at: usize,
        n: usize,
        question: &str,
        field: &FormField,
        waiting: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let slot = (question.to_owned(), field.name.clone());
        let label = shown(field.label.clone());
        let control = match self.drafts.get(&slot) {
            Some(Draft::Typed(input)) => Some(
                Input::new(input)
                    .id(id_of(at, &format!("field-{n}")))
                    .aria_label(label)
                    .disabled(waiting)
                    .into_any_element(),
            ),
            Some(Draft::Picked(picked)) => Some(
                side_by_side(cx)
                    .id(id_of(at, &format!("field-{n}")))
                    .test_support()
                    .role(Role::RadioGroup)
                    .aria_label(label.clone())
                    .children([(true, "Yes", "yes"), (false, "No", "no")].map(
                        |(yes, word, part)| {
                            let slot = slot.clone();
                            let chosen = *picked == Some(yes);
                            answer_button(
                                id_of(at, &format!("field-{n}-{part}")),
                                word,
                                format!("{word}: {label}"),
                                cx,
                            )
                            .flex_1()
                            .disabled(waiting)
                            .when(chosen, |button| button.icon(IconName::Check))
                            .selected(chosen)
                            .toggled(chosen)
                            .on_click(
                                cx.listener(move |view, _, _, cx| view.pick(slot.clone(), yes, cx)),
                            )
                            .map(design::in_sight)
                        },
                    ))
                    .into_any_element(),
            ),
            None => None,
        };
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.hair)
            .child(quoted(
                id_of(at, &format!("field-{n}-label")),
                &field.label,
                cx,
            ))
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
            .into_any_element()
    }

    /// What is beside the answers and is not one: seeing the run, and for a
    /// try, going on as if nobody had answered.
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
                .gap(t.space.small)
                .children(skips.then(|| {
                    design::button(id_of(at, "skip"), "See what happens if nobody answers", cx)
                        .ghost()
                        .disabled(waiting)
                        .tooltip("The try goes on as if the time to answer had run out")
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
                    design::button(
                        id_of(at, "show"),
                        if question.trial {
                            "Show the try"
                        } else {
                            "Show the run"
                        },
                        cx,
                    )
                    .ghost()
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

    /// Where a card was: what was answered, and what happens now.
    fn line(
        &self,
        settled: &Settled,
        runs: &RunsState,
        place: Place<'_>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let on_screen = place == Place::Pane(Some(&settled.run));
        let mut words = match &settled.how {
            How::Here { words, .. } => words.clone(),
            How::Elsewhere => "This question no longer waits for an answer.".to_owned(),
        };
        // Under this line the pane says how the run on screen stands.
        if !on_screen && let Some(now) = settled.happens_now(runs) {
            words.push(' ');
            words.push_str(&now);
        }
        let shell = self.shell.clone();
        let (workflow, run, trial) = (settled.workflow.clone(), settled.run.clone(), settled.trial);
        h_flex()
            .id("workflow-answered")
            .test_support()
            .role(Role::Group)
            .aria_label("The last question")
            .w_full()
            .max_w(t.layout.reading_width)
            .min_w_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .p(t.space.small)
            .sovra_surface(Surface::Matte, cx)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex_basis(t.layout.card_min_width)
                    .child(parts::said(
                        "workflow-answered-words",
                        words,
                        Role::Status,
                        Tone::Plain,
                        cx,
                    )),
            )
            .children((!on_screen).then(|| {
                design::button(
                    "workflow-answered-show",
                    if trial {
                        "Show the try"
                    } else {
                        "Show the run"
                    },
                    cx,
                )
                .on_click(move |_, _, cx| {
                    let (workflow, run) = (workflow.clone(), run.clone());
                    shell
                        .update(cx, |shell, cx| shell.open_run(workflow, run, trial, cx))
                        .ok();
                })
                .map(design::in_sight)
            }))
            .children((place == Place::Chat).then(|| {
                design::button("workflow-answered-close", "Close", cx)
                    .ghost()
                    .accessibility_label("Close this line about the last question")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.settled = None;
                        cx.notify();
                    }))
                    .map(design::in_sight)
            }))
            .into_any_element()
    }
}

impl Settled {
    /// What happens now, as far as it is known here: how the run ended, or
    /// that it goes on.
    fn happens_now(&self, runs: &RunsState) -> Option<String> {
        let listed = runs.listed.iter().flat_map(|listed| &listed.runs);
        let row = runs
            .latest
            .get(&self.workflow)
            .map(|latest| &latest.last)
            .into_iter()
            .chain(listed)
            .find(|row| row.run == self.run)?;
        if !row.in_progress {
            return Some(row.status.clone());
        }
        match &self.how {
            // It is about to end, and then its own words say so.
            How::Here { stops: true, .. } => None,
            How::Here { stops: false, .. } | How::Elsewhere => Some(
                if self.trial {
                    "The try goes on."
                } else {
                    "The workflow goes on."
                }
                .to_owned(),
            ),
        }
    }
}

fn side_by_side(cx: &App) -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .items_stretch()
        .gap(design::tokens(cx).space.small)
}

/// Words that came with a workflow or out of a file: in a block of their own
/// with a line beside it, so that they are never taken for Sovra's.
fn quoted(id: SharedString, words: &str, cx: &App) -> AnyElement {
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
        .pl(t.space.small)
        .py(t.space.hair)
        .border_l_2()
        .border_color(cx.theme().border)
        .sovra_surface(Surface::Subtle, cx)
        .sovra_text(TextRole::Body, cx)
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
                    .text_color(cx.theme().warning),
            )
            .child(div().flex_1().min_w_0().whitespace_normal().child(words))
    };
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.hair)
        .child(parts::words(
            id_of(at, "about"),
            about,
            Role::Note,
            TextRole::Caption,
            Tone::Quiet,
            cx,
        ))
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

/// Until when it can be answered and what happens then, and who else can.
fn until_words(question: &QuestionRow, zone: &sovra_core::LocalZone) -> String {
    let mut said = match question.expires_at {
        Some(at) => format!("Answer by {}.", when_words(zone, at)),
        None => "It waits for you, however long that takes.".to_owned(),
    };
    if let Some(then) = question.if_nobody_words() {
        said.push(' ');
        said.push_str(&then);
    }
    // Nobody else can answer, and that is the usual case: it goes unsaid.
    if question.who.len() > 1 && question.who.contains(&Who::Me) {
        said.push(' ');
        said.push_str(&question.who_words());
    }
    said
}

impl Render for Questions {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = design::tokens(cx);
        let Some(shell) = self.shell.upgrade() else {
            return div().into_any_element();
        };
        let shell = shell.read(cx);
        let Some(workflow) = shell.workflow_on_screen(cx) else {
            return div().into_any_element();
        };
        let in_pane = shell.pane_that_asks(cx).is_some();
        let on_screen = shell.workflow_run_on_screen(cx);
        let around = shell
            .pane_that_asks(cx)
            .map_or_else(|| self.chat_scroll.clone(), |pane| pane.scroll().clone());
        let zone = shell.workspace().local_zone_or_utc();
        let mut questions: Vec<Rc<QuestionRow>> = shell
            .workspace()
            .workflow_runs
            .questions_of(&workflow)
            .cloned()
            .map(Rc::new)
            .collect();
        // The run on screen comes first.
        questions.sort_by_key(|question| Some(&question.run) != on_screen.as_ref());
        self.around = around;
        self.beside.clone_from(&on_screen);
        self.keep(&questions, window, cx);
        self.make_fields(&questions, window, cx);
        // An answer to a question that is not there any more has no card to
        // say so on.
        let late = self
            .not_taken
            .as_ref()
            .filter(|not_taken| {
                not_taken.workflow == workflow
                    && !questions
                        .iter()
                        .any(|question| question.key() == not_taken.question)
            })
            .map(|not_taken| not_taken.why.clone());
        if let Some(kept) = self
            .take_keyboard
            .take()
            .and_then(|question| self.kept.get(&question))
        {
            kept.answers.focus(window, cx);
        }
        let this = &*self;
        let cx = &*cx;
        let place = if in_pane {
            Place::Pane(on_screen.as_ref())
        } else {
            Place::Chat
        };
        let line = self.shell.upgrade().and_then(|shell| {
            let runs = &shell.read(cx).workspace().workflow_runs;
            let settled = this.line_about(&workflow, runs, place)?;
            Some(this.line(settled, runs, place, cx))
        });
        v_flex()
            .id("workflow-questions")
            .test_support()
            .role(Role::Group)
            .aria_label("Questions waiting for you")
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .children(late.map(|why| {
                parts::said("workflow-answer-refused", why, Role::Alert, Tone::Plain, cx)
            }))
            .children(line)
            .children(questions.iter().enumerate().filter_map(|(at, question)| {
                let shown = on_screen.as_ref() == Some(&question.run);
                let kept = this.kept.get(&question.key())?;
                Some(this.card(at, question, kept, shown, &zone, cx))
            }))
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

    /// The workflow whose questions belong on screen now: the one open in the
    /// pane, or the one whose own chat this is.
    pub(crate) fn workflow_on_screen(&self, cx: &App) -> Option<WorkflowId> {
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

    /// Opens the workflow a question belongs to on the run that asks it. From
    /// the card in a chat, and from the bell.
    pub(crate) fn open_question(&mut self, question: &QuestionRow, cx: &mut Context<Self>) {
        if self.workflow_pane.read(cx).wanted() != Some(&question.workflow)
            || self.workflow_on_screen(cx).as_ref() != Some(&question.workflow)
        {
            self.open_workflow(question.workflow.clone(), cx);
        }
        let (run, trial) = (question.run.clone(), question.trial);
        self.workflow_pane
            .update(cx, |pane, cx| pane.show_question(run, trial, cx));
        cx.notify();
    }

    /// Brings the question of `workflow` that stands in the chat into sight,
    /// with the keyboard on its answers.
    pub(crate) fn show_question_in_chat(&self, workflow: &WorkflowId, cx: &mut Context<Self>) {
        let first = self
            .state
            .workflow_runs
            .questions_of(workflow)
            .next()
            .map(QuestionRow::key);
        self.workflow_questions.update(cx, |questions, cx| {
            questions.take_keyboard = first;
            cx.notify();
        });
    }

    /// Opens a workflow on one of its runs.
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
            self.open_workflow(workflow, cx);
        }
        self.workflow_pane
            .update(cx, |pane, cx| pane.show_question(run, trial, cx));
        cx.notify();
    }

    /// The questions of the workflow that is on screen, over the message box,
    /// while no pane covers the chat.
    pub(crate) fn chat_questions(&self, cx: &App) -> Option<Entity<Questions>> {
        if self.pane_that_asks(cx).is_some() {
            return None;
        }
        let workflow = self.workflow_on_screen(cx)?;
        self.workflow_questions
            .read(cx)
            .has_any(&workflow, &self.state.workflow_runs, Place::Chat)
            .then(|| self.workflow_questions.clone())
    }
}
