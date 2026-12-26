//! A person's other door to running workflows: for whoever asks on their
//! behalf and has to give the answer back to the one who asked, such as a
//! paired phone.
//!
//! The window's door ([`super::WorkflowRuns::send`]) answers with an event
//! every screen hears. Here the answer goes to the caller. A command is
//! carried out exactly as one from the window, and the screens hear of it as
//! they always do. A read changes nothing a screen is watching or listing.
//!
//! Everything here is a person's. Sovra's helper asks through
//! [`DeskReader::ask`](crate::workflow_desk::DeskReader::ask), which has no
//! form for running, stopping or answering, and nothing of the helper's may
//! hold a [`RunsReader`].

use std::collections::BTreeMap;

use async_channel::Sender;
use sovra_core::workflow_runs::{
    LatestRun, MAX_RUNS_SHOWN, MadeFrom, NotRunRow, QuestionRow, RunRow, RunWatch, RunsStanding,
    STARTING_UP, WhyNot, WorkflowCommand, WorkflowEvent, WorkflowRuns as ListedRuns,
};
use sovra_core::workflows::{RunCursor, RunId, WorkflowId};
use tokio::sync::oneshot;

use super::SHUT_DOWN;
use super::set_times::{DueStart, DueWent};

/// What reaches the service.
pub(super) enum Message {
    Command {
        command: WorkflowCommand,
        /// Whoever is given the answer beside the screens.
        reply: Option<oneshot::Sender<WorkflowEvent>>,
    },
    Read(Read),
    /// The set time of a workflow has come. Only [`super::set_times`] sends
    /// this, and it is no person's.
    Due {
        due: DueStart,
        reply: oneshot::Sender<DueWent>,
    },
    /// Lines in chats are about these runs. Only the window says so.
    Follow {
        runs: Vec<RunId>,
    },
    /// A workflow did not start at its time, and that is written down.
    NotStarted {
        workflow: WorkflowId,
    },
}

pub(super) type Reply<T> = oneshot::Sender<Result<T, RunsNotRead>>;

pub(super) enum Read {
    Run {
        run: RunId,
        reply: Reply<OpenedRun>,
    },
    Runs {
        workflow: WorkflowId,
        after: Option<RunCursor>,
        limit: usize,
        reply: Reply<RunsPage>,
    },
    Questions {
        reply: Reply<OpenQuestions>,
    },
    Overview {
        reply: Reply<RunsOverview>,
    },
}

impl Read {
    /// Answers whichever read this is with `why`.
    pub(super) fn refuse(self, why: RunsNotRead) {
        match self {
            Self::Run { reply, .. } => drop(reply.send(Err(why))),
            Self::Runs { reply, .. } => drop(reply.send(Err(why))),
            Self::Questions { reply } => drop(reply.send(Err(why))),
            Self::Overview { reply } => drop(reply.send(Err(why))),
        }
    }
}

/// One run step by step, and the workflow it was made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenedRun {
    pub(crate) run: RunWatch,
    pub(crate) made_from: MadeFrom,
}

/// One page of a workflow's runs, the newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunsPage {
    pub(crate) workflow: WorkflowId,
    /// At most as many as were asked for, and never more than
    /// [`MAX_RUNS_SHOWN`].
    pub(crate) runs: Vec<RunRow>,
    /// Where the next page starts. `None` when nothing is older.
    pub(crate) next: Option<RunCursor>,
    /// How many runs come after this page.
    pub(crate) older: u64,
    /// Starts that did not happen, the newest first. Only on the first page.
    pub(crate) not_run: Vec<NotRunRow>,
}

/// Every open question, and how many more there are than a list holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenQuestions {
    pub(crate) questions: Vec<QuestionRow>,
    pub(crate) more: usize,
}

/// How things stand overall, and the latest run of every workflow that ever
/// ran, in the order of their names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunsOverview {
    pub(crate) standing: RunsStanding,
    pub(crate) latest: Vec<LatestRun>,
    /// When each workflow that is on and has a set time starts next.
    pub(crate) next_starts: BTreeMap<WorkflowId, String>,
}

/// Why nothing was read. Each has the sentence a person reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RunsNotRead {
    /// Sovra is still reading back what it was doing. It can be asked again
    /// in a moment.
    Starting,
    /// This Sovra cannot run workflows, and why.
    Unavailable(&'static str),
    /// What was asked for is not there, or not any more.
    Gone(String),
    /// It could not be read just now.
    Failed(String),
}

impl RunsNotRead {
    pub(crate) fn words(&self) -> &str {
        match self {
            Self::Starting => STARTING_UP,
            Self::Unavailable(why) => why,
            Self::Gone(why) | Self::Failed(why) => why,
        }
    }

    const fn kind(&self) -> WhyNot {
        match self {
            Self::Gone(_) => WhyNot::Gone,
            Self::Starting | Self::Unavailable(_) | Self::Failed(_) => WhyNot::NotNow,
        }
    }
}

/// A person's door to running workflows, for whoever asks on their behalf:
/// see the module's own words. Cheap to clone.
#[derive(Clone)]
pub(crate) struct RunsReader {
    messages: Sender<Message>,
}

impl RunsReader {
    pub(super) const fn new(messages: Sender<Message>) -> Self {
        Self { messages }
    }

    /// Carries out one command and gives back how it went. The screens are
    /// told the same, as they are of a command from the window.
    ///
    /// The commands that only ask for something to be shown are answered here
    /// and shown to nobody: what the window watches stays as it is.
    pub(crate) async fn carry_out(&self, command: WorkflowCommand) -> WorkflowEvent {
        let not_read =
            |why: &RunsNotRead| WorkflowEvent::Refused(command.refused(why.kind(), why.words()));
        match &command {
            WorkflowCommand::OpenRun { run } => match self.run(run).await {
                Ok(OpenedRun { run, made_from }) => WorkflowEvent::Run {
                    run: Box::new(run),
                    made_from: Some(made_from),
                },
                Err(why) => not_read(&why),
            },
            WorkflowCommand::ListRuns { workflow } => {
                match self.runs(workflow, None, MAX_RUNS_SHOWN).await {
                    Ok(page) => WorkflowEvent::Runs {
                        runs: Box::new(ListedRuns {
                            workflow: page.workflow,
                            runs: page.runs,
                            older: page.older,
                            not_run: page.not_run,
                        }),
                    },
                    Err(why) => not_read(&why),
                }
            }
            WorkflowCommand::MoreRuns { workflow, after } => {
                match self
                    .runs(workflow, Some(after.clone()), MAX_RUNS_SHOWN)
                    .await
                {
                    Ok(page) => WorkflowEvent::MoreRuns {
                        workflow: page.workflow,
                        after: after.clone(),
                        runs: page.runs,
                        last: page.next.is_none(),
                    },
                    Err(why) => not_read(&why),
                }
            }
            WorkflowCommand::ListQuestions => match self.questions().await {
                Ok(OpenQuestions { questions, more }) => {
                    WorkflowEvent::Questions { questions, more }
                }
                Err(why) => not_read(&why),
            },
            WorkflowCommand::RunNow { .. }
            | WorkflowCommand::TryNow { .. }
            | WorkflowCommand::StopRun { .. }
            | WorkflowCommand::StopWorkflow { .. }
            | WorkflowCommand::StopEverything { .. }
            | WorkflowCommand::ResumeEverything { .. }
            | WorkflowCommand::Answer { .. }
            | WorkflowCommand::FinishWaitNow { .. } => {
                let shut_down = command.refused(WhyNot::NotNow, SHUT_DOWN);
                let (reply, answer) = oneshot::channel();
                let sent = self
                    .messages
                    .send(Message::Command {
                        command,
                        reply: Some(reply),
                    })
                    .await;
                match sent {
                    Ok(()) => answer.await.ok(),
                    Err(_) => None,
                }
                .unwrap_or(WorkflowEvent::Refused(shut_down))
            }
        }
    }

    /// One run as it stands, step by step.
    pub(crate) async fn run(&self, run: &RunId) -> Result<OpenedRun, RunsNotRead> {
        self.read(|reply| Read::Run {
            run: run.clone(),
            reply,
        })
        .await
    }

    /// A page of a workflow's runs, tries included: the newest, or those that
    /// come after `after`. At most `limit`, which is held between 1 and
    /// [`MAX_RUNS_SHOWN`].
    pub(crate) async fn runs(
        &self,
        workflow: &WorkflowId,
        after: Option<RunCursor>,
        limit: usize,
    ) -> Result<RunsPage, RunsNotRead> {
        self.read(|reply| Read::Runs {
            workflow: workflow.clone(),
            after,
            limit: limit.clamp(1, MAX_RUNS_SHOWN),
            reply,
        })
        .await
    }

    /// Every open question.
    pub(crate) async fn questions(&self) -> Result<OpenQuestions, RunsNotRead> {
        self.read(|reply| Read::Questions { reply }).await
    }

    /// How things stand overall, and the latest run of every workflow.
    pub(crate) async fn overview(&self) -> Result<RunsOverview, RunsNotRead> {
        self.read(|reply| Read::Overview { reply }).await
    }

    async fn read<T>(&self, read: impl FnOnce(Reply<T>) -> Read) -> Result<T, RunsNotRead> {
        let shut_down = || RunsNotRead::Unavailable(SHUT_DOWN);
        let (reply, answer) = oneshot::channel();
        self.messages
            .send(Message::Read(read(reply)))
            .await
            .map_err(|_| shut_down())?;
        answer.await.map_err(|_| shut_down())?
    }
}

#[cfg(test)]
mod tests;
