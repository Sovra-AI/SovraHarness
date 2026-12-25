//! What the window watches: the run its person opened or started last, and
//! nothing that was done anywhere else. The orders are forced: what comes
//! late here comes late every time, and not only on a busy computer.

use super::*;

/// A Sovra with two workflows that are on, and a window.
struct Window {
    sovra: Sovra,
    first: Box<WorkflowView>,
    second: Box<WorkflowView>,
}

impl Window {
    async fn open() -> Self {
        let sovra = Sovra::ready().await;
        let first = sovra.asking().await;
        let second = sovra.asking().await;
        Self {
            sovra,
            first,
            second,
        }
    }

    fn sends(&self, command: WorkflowCommand) {
        self.sovra.runs.send(command);
    }

    fn presses_run(&self, view: &WorkflowView, press: &str) {
        self.sends(run_now(view, press, PersonAt::ThisComputer));
    }

    /// Leaves the window so far behind that nothing more can be told to it,
    /// and does `act`. When this returns, the service has taken up every
    /// command of it, and no answer to any has gone out: a task that has one
    /// to give has not ended yet.
    async fn while_it_is_behind(&self, act: impl FnOnce()) {
        while self
            .sovra
            .sender
            .try_send(Event::Workflow(WorkflowEvent::Resumed))
            .is_ok()
        {}
        act();
        while !self.sovra.runs.messages.is_empty() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    /// The answer to the press called `press`.
    async fn answered(&self, press: &str) -> StartAnswer {
        self.sovra
            .told(|event| match event {
                Event::Workflow(WorkflowEvent::StartAnswered {
                    press: of, answer, ..
                }) if of == press => Some(answer.clone()),
                _ => None,
            })
            .await
    }

    async fn starts(&self, press: &str) -> RunId {
        match self.answered(press).await {
            StartAnswer::Started { run } => run,
            other => panic!("the run starts: {other:?}"),
        }
    }

    /// Presses **Run** at `by` until a run starts: while the run before it is
    /// on its way out, a press is skipped, and it is made again under a name
    /// of its own.
    async fn runs(&self, view: &WorkflowView, by: PersonAt) -> RunId {
        for again in 0..1_000 {
            let press = format!("again-{}-{again}", view.id);
            self.sends(run_now(view, &press, by.clone()));
            match self.answered(&press).await {
                StartAnswer::Started { run } => return run,
                StartAnswer::Skipped => tokio::time::sleep(Duration::from_millis(5)).await,
                other => panic!("the run starts: {other:?}"),
            }
        }
        panic!("the run before it never ends");
    }

    /// The next news of a watched run: which one, and whether it goes on.
    async fn shown(&self) -> (RunId, bool) {
        self.sovra
            .told(|event| match event {
                Event::Workflow(WorkflowEvent::Run { run, .. }) => {
                    Some((run.run.clone(), run.in_progress))
                }
                _ => None,
            })
            .await
    }

    /// Stops `run`, and reads until the window is told that it has ended. Any
    /// other run it is told of on the way is one that it was not to watch.
    async fn hears_the_end_of(&self, run: &RunId) {
        self.sends(WorkflowCommand::StopRun {
            run: run.clone(),
            by: PersonAt::ThisComputer,
        });
        loop {
            let (shown, goes_on) = self.shown().await;
            assert_eq!(shown, *run, "the window watches another run");
            if !goes_on {
                return;
            }
        }
    }
}

fn run_now(view: &WorkflowView, press: &str, by: PersonAt) -> WorkflowCommand {
    WorkflowCommand::RunNow {
        workflow: view.id.clone(),
        seen: view.hash,
        press: press.to_owned(),
        by,
        scheduled_too: false,
    }
}

fn open(run: &RunId) -> WorkflowCommand {
    WorkflowCommand::OpenRun { run: run.clone() }
}

#[tokio::test]
async fn a_run_opened_while_another_was_starting_stays_the_one_that_is_watched() {
    let window = Window::open().await;
    window.presses_run(&window.first, "press-1");
    let opened = window.starts("press-1").await;

    // The person presses Run, and opens the other run before they have heard
    // that it started.
    window
        .while_it_is_behind(|| {
            window.presses_run(&window.second, "press-2");
            window.sends(open(&opened));
        })
        .await;
    let started = window.starts("press-2").await;
    assert_ne!(started, opened);
    window.hears_the_end_of(&opened).await;
}

#[tokio::test]
async fn a_run_that_was_started_last_is_watched_when_nothing_else_was_opened() {
    let window = Window::open().await;
    window
        .while_it_is_behind(|| {
            window.presses_run(&window.first, "press-1");
            window.presses_run(&window.second, "press-2");
        })
        .await;
    let started = window.starts("press-2").await;
    loop {
        // News of the first may have been on its way.
        if window.shown().await.0 == started {
            break;
        }
    }
    window.hears_the_end_of(&started).await;
}

#[tokio::test]
async fn a_start_on_a_phone_never_changes_what_the_window_watches() {
    let window = Window::open().await;
    window.presses_run(&window.first, "press-1");
    let watched = window.starts("press-1").await;
    // It comes in the way the window's own presses do.
    window.sends(run_now(&window.second, "press-2", on_the_phone()));
    let on_the_phones = window.starts("press-2").await;
    window.hears_the_end_of(&watched).await;

    // And with the phone waiting for the answer.
    let watched = window.runs(&window.first, PersonAt::ThisComputer).await;
    let reader = window.sovra.runs.reader();
    let stopped = reader
        .carry_out(WorkflowCommand::StopRun {
            run: on_the_phones,
            by: on_the_phone(),
        })
        .await;
    assert!(matches!(stopped, WorkflowEvent::Stopped { .. }));
    for again in 0..1_000 {
        let press = format!("phone-{again}");
        let answered = reader
            .carry_out(run_now(&window.second, &press, on_the_phone()))
            .await;
        let WorkflowEvent::StartAnswered { answer, .. } = answered else {
            panic!("the press is answered: {answered:?}");
        };
        if answer.run().is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    window.hears_the_end_of(&watched).await;
}
