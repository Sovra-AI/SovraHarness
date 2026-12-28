//! What the window watches: the run its person opened or started last, and
//! nothing that was done anywhere else. Whatever it watches, it is told how
//! that ends. The orders are forced: what comes late here comes late every
//! time, and not only on a busy computer.

use super::*;

/// A Sovra with two workflows that are on, and a window.
pub(super) struct Window {
    pub(super) sovra: Sovra,
    pub(super) store: Arc<InMemory>,
    pub(super) first: Box<WorkflowView>,
    second: Box<WorkflowView>,
}

impl Window {
    pub(super) async fn open() -> Self {
        let store = Arc::<InMemory>::default();
        let sovra = Sovra::ready_with(Arc::clone(&store)).await;
        let first = sovra.asking().await;
        let second = sovra.asking().await;
        Self {
            sovra,
            store,
            first,
            second,
        }
    }

    pub(super) fn sends(&self, command: WorkflowCommand) {
        self.sovra.runs.send(command);
    }

    pub(super) fn presses_run(&self, view: &WorkflowView, press: &str) {
        self.sends(run_now(view, press, PersonAt::ThisComputer));
    }

    /// Does `act` while the desk answers nobody, so that no start is answered
    /// before the service has taken up all of it.
    async fn while_the_desk_is_late(&self, act: impl FnOnce()) {
        // What is still to be told is told first: the service then waits for
        // nothing but commands.
        tokio::time::sleep(GATHER * 2).await;
        self.sovra.desk_is_late();
        act();
        self.takes_everything_up().await;
        self.sovra.desk_answers();
    }

    /// Returns once the service has taken up every command sent to it.
    pub(super) async fn takes_everything_up(&self) {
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

    pub(super) async fn starts(&self, press: &str) -> RunId {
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

pub(super) fn run_now(view: &WorkflowView, press: &str, by: PersonAt) -> WorkflowCommand {
    WorkflowCommand::RunNow {
        workflow: view.id.clone(),
        seen: view.hash,
        press: press.to_owned(),
        by,
        scheduled_too: false,
        agreed: false,
        chat: None,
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
        .while_the_desk_is_late(|| {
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
        .while_the_desk_is_late(|| {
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

#[tokio::test]
async fn a_run_opened_while_the_store_is_busy_is_shown_as_soon_as_it_can_be_read() {
    for busy in [Down::Runs, Down::Questions] {
        let window = Window::open().await;
        window.presses_run(&window.first, "press-1");
        let first = window.starts("press-1").await;
        window.presses_run(&window.second, "press-2");
        let second = window.starts("press-2").await;
        while window.shown().await.0 != second {}
        // Both wait for an answer, so neither has any news of its own.
        tokio::time::sleep(GATHER * 2).await;

        window.store.goes_down(busy);
        window.sends(open(&first));
        let not_read = window
            .sovra
            .told(|event| match event {
                Event::Workflow(WorkflowEvent::Failed { message }) => Some(message.clone()),
                _ => None,
            })
            .await;
        assert!(not_read.contains("just now"), "{busy:?}: {not_read}");

        // It is asked for again and again, and not more often than a store
        // that is busy is ever asked. The person has been told once.
        let before = window.store.rows().asked_in_vain;
        let since = tokio::time::Instant::now();
        tokio::time::sleep(Duration::from_millis(200)).await;
        let asked = window.store.rows().asked_in_vain - before;
        let most = since.elapsed().as_millis() / 20 + 1;
        assert!(asked > 0, "{busy:?}: it is given up on");
        assert!(asked as u128 <= most, "{busy:?}: asked {asked} times");
        assert_eq!(window.sovra.told_so_far(), [], "{busy:?}");

        window.store.works_again();
        // With the workflow it was made from, as whenever a run is opened.
        let shown = window
            .sovra
            .told(|event| match event {
                Event::Workflow(WorkflowEvent::Run { run, made_from }) => {
                    Some((run.run.clone(), made_from.is_some()))
                }
                _ => None,
            })
            .await;
        assert_eq!(shown, (first.clone(), true), "{busy:?}");
        window.hears_the_end_of(&first).await;
    }
}

#[tokio::test]
async fn a_run_that_is_not_there_is_said_to_be_gone_and_is_not_asked_for_again() {
    let window = Window::open().await;
    window.sends(open(&RunId::from("run-nobody-made")));
    let refusal = window
        .sovra
        .told(|event| match event {
            Event::Workflow(WorkflowEvent::Refused(refusal)) => Some(refusal.clone()),
            _ => None,
        })
        .await;
    assert_eq!(refusal.kind, WhyNot::Gone);
    tokio::time::sleep(GATHER * 2).await;
    assert_eq!(window.sovra.told_so_far(), []);
}

#[tokio::test]
async fn the_end_of_the_watched_run_is_told_when_the_store_called_it_a_fault() {
    let window = Window::open().await;
    window.presses_run(&window.first, "press-1");
    let run = window.starts("press-1").await;
    window.store.ends.shut();
    window.sends(WorkflowCommand::StopRun {
        run: run.clone(),
        by: PersonAt::ThisComputer,
    });
    window.store.ends.holds_somebody().await;
    // The window has been told all there is to tell so far: the run stops,
    // and has not ended.
    tokio::time::sleep(GATHER * 3).await;
    let told = window.sovra.told_so_far();
    let over =
        |event: &WorkflowEvent| matches!(event, WorkflowEvent::Run { run, .. } if !run.in_progress);
    assert!(!told.iter().any(over));

    // Its end is written, and the driver is told that it is not. The run is
    // over from now on, and nothing else happens to it.
    window.store.ends.open();
    tokio::time::sleep(GATHER).await;
    window.store.works_again();
    assert_eq!(window.shown().await, (run, false));
}

#[tokio::test]
async fn how_many_runs_are_going_is_told_as_soon_as_it_can_be_read() {
    let window = Window::open().await;
    let going = |event: &Event| match event {
        Event::Workflow(WorkflowEvent::Standing(standing)) => Some(standing.in_progress),
        _ => None,
    };
    window.presses_run(&window.first, "press-1");
    let run = window.starts("press-1").await;
    while window.sovra.told(going).await != 1 {}

    window.store.goes_down(Down::Overall);
    window.hears_the_end_of(&run).await;
    // Everything there is to tell has been told but this one thing, which is
    // asked for again and again, and no more often than that.
    tokio::time::sleep(GATHER * 3).await;
    let before = window.store.rows().asked_in_vain;
    let since = tokio::time::Instant::now();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let asked = window.store.rows().asked_in_vain - before;
    let most = since.elapsed().as_millis() / 20 + 1;
    assert!(asked > 0, "it is given up on");
    assert!(asked as u128 <= most, "asked {asked} times");
    let told = window.sovra.told_so_far();
    assert!(
        !told
            .iter()
            .any(|event| matches!(event, WorkflowEvent::Standing(_)))
    );

    window.store.works_again();
    assert_eq!(window.sovra.told(going).await, 0);
}
