//! Answers a paired phone about workflows: what it reads, and what it does.
//!
//! - **It works with Sovra's window closed.** Everything is asked of the desk,
//!   the runs and the plans, which do not need one. Approving a plan is the
//!   exception: the window holds the conversation the helper builds in.
//! - **One press is done once.** Each act has the name the phone gave the
//!   press. The first request with a name is carried out on a task that
//!   outlives the connection; any other with that name waits for the same
//!   answer, also after the phone has connected again.
//! - **It is recorded as done from that phone**, under the name in the list of
//!   paired phones. A request cannot say who it is from.
//! - **Two doors to the desk.** [`DeskReader`] reads without telling the
//!   screens. [`PersonDesk`] turns a workflow on and off, as the person at the
//!   computer would. The helper is never given the second.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::Value;
use sovra_core::group::DeviceId;
use sovra_core::remote_control::workflow_pages::{self as pages, RunsBeside, RunsNow, RunsShown};
use sovra_core::remote_control::workflows::Unfit;
use sovra_core::remote_control::{
    DataQuery, ErrorCode, ErrorDetail, Press, RemoteResponse, WINDOW_CLOSED_WORDS,
    WorkflowOperation,
};
use sovra_core::workflow_builder::{PlanId, PlanStanding};
use sovra_core::workflow_desk::{
    DeskCommand, DeskEvent, DeskFailure, HelperAnswer, PersonAt, TOO_LONG_FOR_A_PHONE, WorkflowView,
};
use sovra_core::workflow_runs::{QuestionRow, WhyNot, WorkflowCommand, WorkflowEvent};
use sovra_core::workflows::{DefinitionHash, RunId, Who, WorkflowId};
use sovra_core::{LocalZone, chat_history::ChatThread};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinSet;

use super::failure;
use crate::workflow_builder::ChatBuilders;
use crate::workflow_desk::{DeskReader, PersonDesk};
use crate::workflow_runs::{OpenQuestions, OpenedRun, RunsNotRead, RunsReader};

/// How many presses of one phone are remembered. The oldest is forgotten
/// first, long after the phone has had its answer or has asked again.
const PRESSES_KEPT: usize = 256;
/// How many runs one page holds when the phone names no number.
const RUNS_A_PAGE: usize = 20;
/// How long a phone waits for an act. The act itself goes on.
const ACT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long stopping waits for an act that is being carried out.
const STOP_WAIT: Duration = Duration::from_secs(5);

const RUN_GONE: &str = "Sovra does not have this run any more.";
const PLAN_GONE: &str = "This plan can no longer be answered. Read the chat again.";
const CHANGED: &str = "This changed since you last looked at it. Look at it again, then decide.";
const NOT_YOURS: &str = "Someone else has to answer this question.";
const PRESS_USED: &str = "Sovra has already used this press for something else. Press again.";
const NO_ANSWER: &str =
    "Sovra did not answer in time. It may have been done. Look before you press again.";
const NOT_THIS_KIND: &str = "That is not an answer to this question.";
const ONLY_A_TRY: &str = "This is a real run, and a real run gives every question its full time. \
                          Only a test run can be moved on.";

// ---------------------------------------------------------------------------
// Presses
// ---------------------------------------------------------------------------

/// One press, and what came of it once that is known.
struct Kept {
    press: Press,
    asked: WorkflowOperation,
    answer: watch::Receiver<Option<RemoteResponse>>,
}

/// What each phone has pressed since Sovra was opened.
#[derive(Default)]
struct Presses(BTreeMap<DeviceId, VecDeque<Kept>>);

/// What to do about a press.
enum Pressed {
    /// Nobody has asked for it yet: do it and say how it went here.
    New(watch::Sender<Option<RemoteResponse>>, Answer),
    /// It is being done, or was: the same answer is given again.
    Again(Answer),
    /// The name was used for something else.
    UsedForAnother,
}

type Answer = watch::Receiver<Option<RemoteResponse>>;

impl Presses {
    fn take(&mut self, phone: DeviceId, press: &Press, asked: &WorkflowOperation) -> Pressed {
        let kept = self.0.entry(phone).or_default();
        if let Some(before) = kept.iter().find(|before| before.press == *press) {
            return if before.asked == *asked {
                Pressed::Again(before.answer.clone())
            } else {
                Pressed::UsedForAnother
            };
        }
        let (say, answer) = watch::channel(None);
        while kept.len() >= PRESSES_KEPT {
            kept.pop_front();
        }
        kept.push_back(Kept {
            press: press.clone(),
            asked: asked.clone(),
            answer: answer.clone(),
        });
        Pressed::New(say, answer)
    }

    /// Takes a press back that asked for something no request can ask, so its
    /// name can still be used.
    fn forget(&mut self, phone: DeviceId, press: &Press) {
        if let Some(kept) = self.0.get_mut(&phone) {
            kept.retain(|one| one.press != *press);
        }
    }
}

// ---------------------------------------------------------------------------
// What came of an act
// ---------------------------------------------------------------------------

/// How an act went, before it is written for the phone.
enum Went {
    Done {
        words: String,
        run: Option<RunId>,
        not_stopped: Vec<(RunId, String)>,
    },
    Refused {
        kind: WhyNot,
        reason: String,
        to_fix: Vec<String>,
    },
    /// The request itself is at fault: no person can put that right.
    Malformed(&'static str),
}

impl Went {
    fn done(words: impl Into<String>) -> Self {
        Self::Done {
            words: words.into(),
            run: None,
            not_stopped: Vec::new(),
        }
    }

    fn refused(kind: WhyNot, reason: impl Into<String>) -> Self {
        Self::Refused {
            kind,
            reason: reason.into(),
            to_fix: Vec::new(),
        }
    }

    fn write(self, press: &Press) -> RemoteResponse {
        let value = match self {
            Self::Done {
                words,
                run,
                not_stopped,
            } => pages::act_done(press.as_str(), &words, run.as_ref(), &not_stopped),
            Self::Refused {
                kind,
                reason,
                to_fix,
            } => pages::act_refused(press.as_str(), kind, &reason, &to_fix),
            Self::Malformed(why) => return failure(ErrorCode::InvalidRequest, why),
        };
        RemoteResponse::Result { value }
    }
}

/// The same answer, given to the same press once more.
fn once_more(mut response: RemoteResponse) -> RemoteResponse {
    if let RemoteResponse::Result { value } = &mut response {
        value["again"] = true.into();
    }
    response
}

// ---------------------------------------------------------------------------
// The service
// ---------------------------------------------------------------------------

struct Shared {
    desk: DeskReader,
    person: PersonDesk,
    runs: RunsReader,
    builders: ChatBuilders,
    /// Whether Sovra's window is open, as it last told the runtime.
    window: Arc<AtomicBool>,
    presses: Mutex<Presses>,
    /// Acts being carried out. They go on when the phone is gone.
    acts: Mutex<JoinSet<()>>,
    handle: Handle,
}

/// What a paired phone asks about workflows goes through this.
#[derive(Clone)]
pub(crate) struct PhoneWorkflows {
    shared: Arc<Shared>,
}

fn locked<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

fn zone() -> LocalZone {
    crate::local_zone().unwrap_or_else(LocalZone::utc)
}

impl PhoneWorkflows {
    pub(crate) fn new(
        desk: DeskReader,
        person: PersonDesk,
        runs: RunsReader,
        builders: ChatBuilders,
        window: Arc<AtomicBool>,
        handle: Handle,
    ) -> Self {
        Self {
            shared: Arc::new(Shared {
                desk,
                person,
                runs,
                builders,
                window,
                presses: Mutex::default(),
                acts: Mutex::new(JoinSet::new()),
                handle,
            }),
        }
    }

    /// Lets the acts that were begun finish. The desk and the runs must still
    /// be running.
    pub(crate) async fn stop(&self) {
        let mut acts = std::mem::take(&mut *locked(&self.shared.acts));
        let finished = tokio::time::timeout(STOP_WAIT, async {
            while acts.join_next().await.is_some() {}
        });
        if finished.await.is_err() {
            tracing::warn!("what a phone asked of workflows was still being done as Sovra stopped");
        }
    }

    /// Adds what is known now of the plans in a chat to a page of it.
    pub(super) fn add_plans(&self, page: &mut Value, thread: &ChatThread) {
        pages::add_plans(page, thread, |plan: &PlanId| -> Option<PlanStanding> {
            self.shared.builders.known(&thread.id, plan)
        });
    }

    // -----------------------------------------------------------------------
    // Acts
    // -----------------------------------------------------------------------

    /// Does what a phone asks, once for each press, and answers.
    pub(super) async fn act(
        &self,
        phone: DeviceId,
        phone_name: String,
        press: Press,
        asked: WorkflowOperation,
    ) -> RemoteResponse {
        // Nothing is noted of a press that could not be tried at all, so the
        // same one counts once the window is open.
        if asked.needs_the_window() && !self.shared.window.load(Ordering::SeqCst) {
            return RemoteResponse::Error {
                code: ErrorCode::Disabled,
                message: WINDOW_CLOSED_WORDS.to_owned(),
                detail: Some(ErrorDetail::WINDOW_CLOSED),
            };
        }
        let pressed = locked(&self.shared.presses).take(phone, &press, &asked);
        let (answer, again) = match pressed {
            Pressed::New(say, answer) => {
                let shared = Arc::clone(&self.shared);
                let mut acts = locked(&self.shared.acts);
                while acts.try_join_next().is_some() {}
                acts.spawn_on(
                    async move {
                        let by = PersonAt::Phone { device: phone_name };
                        let went = shared.carry_out(&press, asked, by).await;
                        if let Went::Malformed(_) = &went {
                            locked(&shared.presses).forget(phone, &press);
                        }
                        let _ = say.send(Some(went.write(&press)));
                    },
                    &self.shared.handle,
                );
                (answer, false)
            }
            Pressed::Again(answer) => (answer, true),
            Pressed::UsedForAnother => {
                return Went::refused(WhyNot::PressUsed, PRESS_USED).write(&press);
            }
        };
        let answered = heard(answer).await;
        if again { once_more(answered) } else { answered }
    }

    // -----------------------------------------------------------------------
    // Reads
    // -----------------------------------------------------------------------

    /// The answer to a workflow read, or `None` for a read of something else.
    pub(super) async fn read(&self, query: &DataQuery) -> Option<RemoteResponse> {
        let shared = &self.shared;
        let (page, held) = match query {
            DataQuery::Workflows { view } => (shared.list().await, view),
            DataQuery::Workflow { id, view } => (shared.workflow(id).await, view),
            DataQuery::WorkflowRuns {
                id,
                after,
                limit,
                view,
            } => (
                shared
                    .runs_of(id, after.as_deref(), limit.unwrap_or(RUNS_A_PAGE))
                    .await,
                view,
            ),
            DataQuery::WorkflowRun { run, view } => (shared.run(run).await, view),
            DataQuery::WorkflowQuestions { view } => (shared.questions_page().await, view),
            DataQuery::WorkflowQuestion { question, view } => {
                (shared.question_page(question).await, view)
            }
            DataQuery::Chats { .. }
            | DataQuery::ProjectChats { .. }
            | DataQuery::Library { .. }
            | DataQuery::LibraryItem { .. }
            | DataQuery::LibraryLink { .. }
            | DataQuery::Messages { .. }
            | DataQuery::Approval { .. }
            | DataQuery::Outputs { .. }
            | DataQuery::Output { .. }
            | DataQuery::Attachment { .. }
            | DataQuery::MeetingProjects {}
            | DataQuery::Meetings { .. }
            | DataQuery::Meeting { .. }
            | DataQuery::SaveMeeting { .. }
            | DataQuery::ProjectBoards { .. }
            | DataQuery::ProjectBoardMutate { .. }
            | DataQuery::Schedules {}
            | DataQuery::Skills {}
            | DataQuery::Groups {}
            | DataQuery::ConnectorStatus { .. }
            | DataQuery::InstallConnector { .. }
            | DataQuery::Agents { .. }
            | DataQuery::Folders { .. }
            | DataQuery::GroupsOverview {}
            | DataQuery::GroupDetail { .. }
            | DataQuery::GroupMutate { .. }
            | DataQuery::GroupFileChunk { .. }
            | DataQuery::Media { .. }
            | DataQuery::Notifications { .. }
            | DataQuery::Knowledge {}
            | DataQuery::KnowledgeList { .. }
            | DataQuery::KnowledgeItem { .. }
            | DataQuery::KnowledgeSearch { .. }
            | DataQuery::KnowledgeChange { .. }
            | DataQuery::Connections {}
            | DataQuery::ConnectionsSearch { .. }
            | DataQuery::ConnectionDetail { .. }
            | DataQuery::ConnectionChange { .. } => return None,
        };
        Some(match page {
            Ok(page) => RemoteResponse::Result {
                value: pages::with_view(page, held.as_deref()),
            },
            Err(response) => *response,
        })
    }
}

/// Waits for what came of a press.
async fn heard(mut answer: Answer) -> RemoteResponse {
    let said = tokio::time::timeout(ACT_TIMEOUT, answer.wait_for(Option::is_some)).await;
    match said {
        Ok(Ok(said)) => said
            .clone()
            .unwrap_or_else(|| failure(ErrorCode::OutcomeUnknown, NO_ANSWER)),
        Ok(Err(_)) | Err(_) => failure(ErrorCode::OutcomeUnknown, NO_ANSWER),
    }
}

/// A page, or the error that answers in its place.
type Page = Result<Value, Box<RemoteResponse>>;

fn not_now(message: &str) -> Box<RemoteResponse> {
    Box::new(failure(ErrorCode::Busy, message))
}

fn not_read(message: &str) -> Box<RemoteResponse> {
    Box::new(failure(ErrorCode::StorageUnavailable, message))
}

/// Why there is no workflow to show, in the desk's words.
enum NoView {
    Gone(String),
    /// It is there, and could not be read.
    Failed(String),
}

/// Everything about runs a page is written beside, owned.
enum Runs {
    Ready(RunsBeside),
    Starting,
    Unavailable(&'static str),
}

impl Runs {
    fn now(&self) -> RunsNow<'_> {
        match self {
            Self::Ready(overview) => RunsNow::Ready(overview),
            Self::Starting => RunsNow::Starting,
            Self::Unavailable(why) => RunsNow::Unavailable(why),
        }
    }
}

impl Shared {
    async fn runs_now(&self) -> Result<Runs, Box<RemoteResponse>> {
        let read = match self.runs.overview().await {
            Ok(overview) => self
                .runs
                .questions()
                .await
                .map(|open| (overview, open.questions)),
            Err(why) => Err(why),
        };
        match read {
            Ok((overview, questions)) => Ok(Runs::Ready(RunsBeside {
                latest: overview
                    .latest
                    .into_iter()
                    .map(|latest| (latest.workflow.clone(), latest))
                    .collect(),
                questions,
                standing: overview.standing,
                next_starts: overview.next_starts,
            })),
            Err(RunsNotRead::Starting) => Ok(Runs::Starting),
            Err(RunsNotRead::Unavailable(why)) => Ok(Runs::Unavailable(why)),
            Err(why @ (RunsNotRead::Gone(_) | RunsNotRead::Failed(_))) => {
                Err(not_read(why.words()))
            }
        }
    }

    async fn questions(&self) -> Result<OpenQuestions, RunsNotRead> {
        self.runs.questions().await
    }

    /// One workflow as it is now.
    async fn view(&self, id: &WorkflowId) -> Result<Box<WorkflowView>, NoView> {
        match self.desk.read(id).await {
            HelperAnswer::Opened { view } => Ok(view),
            HelperAnswer::Refused(refusal) => Err(NoView::Gone(refusal.words())),
            HelperAnswer::Failed { kind, message } => Err(match kind {
                DeskFailure::Gone => NoView::Gone(message),
                DeskFailure::NotDone => NoView::Failed(message),
            }),
            HelperAnswer::Listed { .. }
            | HelperAnswer::Created { .. }
            | HelperAnswer::Changed { .. }
            | HelperAnswer::WaitingForPerson { .. } => Err(NoView::Failed(
                "Sovra could not read this workflow just now. Try again.".to_owned(),
            )),
        }
    }

    async fn list(&self) -> Page {
        let rows = match self.desk.list().await {
            HelperAnswer::Listed { workflows } => workflows,
            HelperAnswer::Failed { message, .. } => return Err(not_read(&message)),
            HelperAnswer::Opened { .. }
            | HelperAnswer::Created { .. }
            | HelperAnswer::Changed { .. }
            | HelperAnswer::WaitingForPerson { .. }
            | HelperAnswer::Refused(_) => {
                return Err(not_read(
                    "Sovra could not read your workflows just now. Try again.",
                ));
            }
        };
        let runs = self.runs_now().await?;
        Ok(pages::workflows(&rows, runs.now()))
    }

    async fn workflow(&self, id: &str) -> Page {
        let id = WorkflowId::from(id);
        let view = match self.view(&id).await {
            Ok(view) => view,
            Err(NoView::Gone(why)) => return Ok(pages::gone("workflow", &why)),
            Err(NoView::Failed(why)) => return Err(not_read(&why)),
        };
        let runs = self.runs_now().await?;
        Ok(pages::workflow(
            &view,
            &self.desk.called(&id, &view.definition.title),
            runs.now(),
            &self.desk.catalogue(),
            &zone(),
        ))
    }

    async fn runs_of(&self, id: &str, after: Option<&str>, limit: usize) -> Page {
        let id = WorkflowId::from(id);
        let after = match after.map(pages::cursor_named) {
            None => None,
            Some(Some(cursor)) => Some(cursor),
            Some(None) => {
                return Err(Box::new(failure(
                    ErrorCode::InvalidRequest,
                    "Ask for the first page of runs again.",
                )));
            }
        };
        let view = match self.view(&id).await {
            Ok(view) => view,
            Err(NoView::Gone(why)) => return Ok(pages::gone("runs", &why)),
            Err(NoView::Failed(why)) => return Err(not_read(&why)),
        };
        let page = match self.runs.runs(&id, after, limit).await {
            Ok(page) => page,
            Err(RunsNotRead::Gone(why)) => return Ok(pages::gone("runs", &why)),
            Err(other) => return Err(runs_error(&other)),
        };
        let open = self.questions().await.map_err(|why| runs_error(&why))?;
        Ok(pages::workflow_runs(
            &RunsShown {
                workflow: &page.workflow,
                title: &self.desk.called(&id, &view.definition.title),
                runs: &page.runs,
                next: page.next.as_ref(),
                older: page.older,
                not_run: &page.not_run,
            },
            &open.questions,
            &zone(),
        ))
    }

    async fn run(&self, run: &str) -> Page {
        let OpenedRun {
            run: watch,
            made_from,
        } = match self.runs.run(&RunId::from(run)).await {
            Ok(read) => read,
            Err(RunsNotRead::Gone(_)) => return Ok(pages::gone("run", RUN_GONE)),
            Err(other) => return Err(runs_error(&other)),
        };
        // A workflow that is gone or cannot be read is not the same as the
        // one the run was made from. The run is shown all the same.
        let now: Option<DefinitionHash> = match &watch.workflow {
            Some(workflow) => self.view(workflow).await.ok().map(|view| view.hash),
            None => None,
        };
        let open = self.questions().await.map_err(|why| runs_error(&why))?;
        Ok(pages::workflow_run(
            &watch,
            &made_from,
            now,
            &open.questions,
            &self.desk.catalogue(),
            &zone(),
        ))
    }

    async fn questions_page(&self) -> Page {
        let open = self.questions().await.map_err(|why| runs_error(&why))?;
        Ok(pages::workflow_questions(&open.questions, open.more))
    }

    async fn question_page(&self, question: &str) -> Page {
        let open = self.questions().await.map_err(|why| runs_error(&why))?;
        Ok(pages::workflow_question(&open.questions, question))
    }

    // -----------------------------------------------------------------------
    // Carrying an act out
    // -----------------------------------------------------------------------

    async fn carry_out(&self, press: &Press, asked: WorkflowOperation, by: PersonAt) -> Went {
        // A press of Run or Try it is written into its run, so its name has to
        // be told from a press at the computer.
        let written = format!("phone:{}", press.as_str());
        match asked {
            WorkflowOperation::Try { id, seen } => {
                self.ask_runs(WorkflowCommand::TryNow {
                    workflow: id,
                    seen,
                    press: written,
                    by,
                })
                .await
            }
            WorkflowOperation::Run {
                id,
                seen,
                confirmed,
            } => {
                // Whatever the phone says yes to, it was not shown all of this.
                // Where that cannot be looked up, the yes is not taken either.
                match self.view(&id).await {
                    // A yes is only ever to what the phone was shown.
                    Ok(view) if view.hash != seen => {
                        return Went::refused(WhyNot::Changed, CHANGED);
                    }
                    Ok(view) => {
                        if let Some(refused) = pages::too_long_for_a_phone(&view) {
                            return Went::refused(refused.kind, refused.reason);
                        }
                    }
                    Err(NoView::Gone(why)) => return Went::refused(WhyNot::Gone, why),
                    Err(NoView::Failed(why)) => return Went::refused(WhyNot::NotNow, why),
                }
                self.ask_runs(WorkflowCommand::RunNow {
                    workflow: id,
                    seen,
                    press: written,
                    by,
                    // One question holds both, so one yes answers both.
                    scheduled_too: confirmed,
                    agreed: confirmed,
                    chat: None,
                })
                .await
            }
            WorkflowOperation::StopRun { run } => {
                self.ask_runs(WorkflowCommand::StopRun { run, by }).await
            }
            WorkflowOperation::StopEverything {} => {
                self.ask_runs(WorkflowCommand::StopEverything { by }).await
            }
            WorkflowOperation::LetRunAgain { stop } => {
                // A phone never goes on without the record of a stop: that is
                // for the person at the computer, and the driver says so.
                self.ask_runs(WorkflowCommand::ResumeEverything {
                    stop: RunId::from(stop.as_str()),
                    by,
                    unreadable_too: false,
                })
                .await
            }
            WorkflowOperation::TurnOn {
                id,
                seen,
                confirmed,
            } => self.turn_on(id, seen, confirmed, by).await,
            WorkflowOperation::TurnOff { id } => self.turn_off(id, by).await,
            WorkflowOperation::Answer {
                question,
                content,
                answer,
            } => {
                let row = match self.open_question(&question, content).await {
                    Ok(row) => row,
                    Err(refused) => return refused,
                };
                if !row.who.contains(&Who::Me) {
                    return Went::refused(WhyNot::NotYours, NOT_YOURS);
                }
                let answer = match answer.given_to(&row) {
                    Ok(answer) => answer,
                    Err(Unfit::NotThisKind) => return Went::Malformed(NOT_THIS_KIND),
                    Err(Unfit::Typed(reason)) => {
                        return Went::refused(WhyNot::NotFitting, reason);
                    }
                };
                self.ask_runs(WorkflowCommand::Answer {
                    run: row.run,
                    wait: row.wait,
                    answer,
                    content,
                    by,
                })
                .await
            }
            WorkflowOperation::MoveOn { question, content } => {
                let row = match self.open_question(&question, content).await {
                    Ok(row) => row,
                    Err(refused) => return refused,
                };
                if !row.trial {
                    return Went::refused(WhyNot::Changed, ONLY_A_TRY);
                }
                self.ask_runs(WorkflowCommand::FinishWaitNow {
                    run: row.run,
                    wait: row.wait,
                })
                .await
            }
            WorkflowOperation::ApprovePlan { .. } | WorkflowOperation::DeclinePlan { .. } => {
                self.answer_plan(&asked).await
            }
        }
    }

    /// The question a phone names, when it is open and still exactly what the
    /// person was shown.
    async fn open_question(
        &self,
        question: &str,
        content: sovra_core::group::ContentHash,
    ) -> Result<QuestionRow, Went> {
        let open = self
            .questions()
            .await
            .map_err(|why| Went::refused(WhyNot::NotNow, why.words()))?;
        let row = open
            .questions
            .into_iter()
            .find(|row| row.key() == question)
            .ok_or_else(|| Went::refused(WhyNot::Gone, pages::QUESTION_GONE))?;
        if row.content == content {
            Ok(row)
        } else {
            Err(Went::refused(WhyNot::Changed, CHANGED))
        }
    }

    async fn ask_runs(&self, command: WorkflowCommand) -> Went {
        match self.runs.carry_out(command).await {
            WorkflowEvent::StartAnswered { answer, .. } => match answer.run() {
                Some(run) => Went::Done {
                    words: answer.words(),
                    run: Some(run.clone()),
                    not_stopped: Vec::new(),
                },
                None => Went::refused(answer.why_not().unwrap_or(WhyNot::Limit), answer.words()),
            },
            WorkflowEvent::TryAnswered { answer, .. } => Went::Done {
                words: answer.words(),
                run: Some(answer.run().clone()),
                not_stopped: Vec::new(),
            },
            WorkflowEvent::Stopped {
                what,
                not_stopped,
                not_remembered,
                ..
            } => Went::Done {
                words: not_remembered.unwrap_or_else(|| pages::stopped_words(&what).to_owned()),
                run: None,
                not_stopped,
            },
            WorkflowEvent::Resumed => Went::done("Workflows can run again."),
            WorkflowEvent::Answered { .. } => Went::done("Sovra has your answer."),
            WorkflowEvent::FinishedNow { .. } => {
                Went::done("The test run went on as if nobody had answered.")
            }
            WorkflowEvent::Refused(refusal) => match refusal.new_to_agree {
                None => Went::Refused {
                    kind: refusal.kind,
                    reason: refusal.reason,
                    to_fix: refusal.to_fix,
                },
                Some(new) => match new.words_on_a_phone(false) {
                    Some(ask) => Went::refused(refusal.kind, ask),
                    None => Went::refused(WhyNot::NotReady, TOO_LONG_FOR_A_PHONE),
                },
            },
            WorkflowEvent::Failed { message } => Went::refused(WhyNot::NotNow, message),
            WorkflowEvent::Run { .. }
            | WorkflowEvent::Runs { .. }
            | WorkflowEvent::MoreRuns { .. }
            | WorkflowEvent::Followed { .. }
            | WorkflowEvent::Latest { .. }
            | WorkflowEvent::SetTimes { .. }
            | WorkflowEvent::Questions { .. }
            | WorkflowEvent::Standing(_) => Went::refused(
                WhyNot::NotNow,
                "Sovra could not do this just now. Try again.",
            ),
        }
    }

    async fn turn_on(
        &self,
        id: WorkflowId,
        seen: DefinitionHash,
        confirmed: bool,
        by: PersonAt,
    ) -> Went {
        let view = match self.view(&id).await {
            Ok(view) => view,
            Err(NoView::Gone(why)) => return Went::refused(WhyNot::Gone, why),
            Err(NoView::Failed(why)) => return Went::refused(WhyNot::NotNow, why),
        };
        if view.hash != seen {
            return Went::refused(WhyNot::Changed, CHANGED);
        }
        let reasons = pages::reasons_it_stays_off(&view);
        if let Some(first) = reasons.first() {
            if first.kind == WhyNot::AlreadyOn {
                return Went::refused(first.kind, first.reason.as_str());
            }
            return Went::Refused {
                kind: first.kind,
                reason: pages::CANNOT_TURN_ON.to_owned(),
                to_fix: reasons.iter().map(|one| one.reason.clone()).collect(),
            };
        }
        // Asked only of a workflow that could be turned on from here, so a person is
        // never asked to agree to what is then refused.
        if !confirmed && let Some(ask) = pages::ask_before_turning_on(&view) {
            return Went::refused(WhyNot::Confirm, ask);
        }
        match self
            .person
            .carry_out(DeskCommand::TurnOn {
                id,
                seen,
                agreed: confirmed,
                by,
            })
            .await
        {
            DeskEvent::TurnedOn { .. } => Went::done("It is on."),
            // It was judged a moment ago, so what stops it is new.
            DeskEvent::Refused { refusal, .. } => Went::refused(WhyNot::Changed, refusal.words()),
            other => desk_failed(other),
        }
    }

    async fn turn_off(&self, id: WorkflowId, by: PersonAt) -> Went {
        went_off(self.person.carry_out(DeskCommand::TurnOff { id, by }).await)
    }

    async fn answer_plan(&self, asked: &WorkflowOperation) -> Went {
        let Some(command) = asked.plan_command() else {
            return Went::Malformed(NOT_THIS_KIND);
        };
        let approves = asked.needs_the_window();
        // Apps are connected on the computer, where the browser signs in to them.
        if let Some(why) = self.builders.why_it_waits(&command) {
            return Went::refused(
                WhyNot::NotNow,
                format!("{why} You can do that on the plan's card in Sovra on your computer."),
            );
        }
        match self.builders.answer(command).await {
            Ok(PlanStanding::Approved) if approves => Went::done("Sovra's helper is building it."),
            // It was put aside, or had been already.
            Ok(PlanStanding::Declined) | Err(PlanStanding::Declined) if !approves => {
                Went::done("The plan is put aside.")
            }
            // It still waits: the phone did not answer each assumption.
            Err(PlanStanding::Waiting) => {
                Went::Malformed("Answer each of the plan's assumptions, in their order.")
            }
            Ok(standing) | Err(standing) => Went::refused(
                match standing {
                    PlanStanding::Replaced => WhyNot::Changed,
                    PlanStanding::Waiting
                    | PlanStanding::Approved
                    | PlanStanding::Built { .. }
                    | PlanStanding::Declined
                    | PlanStanding::Forgotten => WhyNot::Gone,
                },
                PLAN_GONE,
            ),
        }
    }
}

fn runs_error(error: &RunsNotRead) -> Box<RemoteResponse> {
    match error {
        RunsNotRead::Starting => not_now(error.words()),
        RunsNotRead::Unavailable(_) | RunsNotRead::Gone(_) | RunsNotRead::Failed(_) => {
            not_read(error.words())
        }
    }
}

/// How turning a workflow off went.
fn went_off(event: DeskEvent) -> Went {
    match event {
        // The desk has nothing to show of one whose file cannot be read, and
        // answers with the list. It is off all the same.
        DeskEvent::TurnedOff { .. } | DeskEvent::Listed { .. } => Went::done("It is off."),
        DeskEvent::Refused { refusal, .. } => Went::refused(WhyNot::Gone, refusal.words()),
        other => desk_failed(other),
    }
}

/// The desk does not have it or could not save, or answered something else
/// than was asked.
fn desk_failed(event: DeskEvent) -> Went {
    match event {
        DeskEvent::Failed { kind, message, .. } => Went::refused(kind.into(), message),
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
        | DeskEvent::FolderResolved { .. } => Went::refused(
            WhyNot::NotNow,
            "Sovra could not do this just now. Try again.",
        ),
    }
}

#[cfg(test)]
#[path = "workflows_tests.rs"]
mod tests;
