//! The real runtime and the real loopback port, in temporary folders.

use super::control::quitting_words;
use super::*;
use sovra_core::AgentConfig;
use sovra_core::residency::Residency;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

const WAIT: Duration = Duration::from_secs(30);

struct Copy {
    _root: tempfile::TempDir,
    directory: PathBuf,
    ownership: Ownership,
    client: crate::Client,
}

impl Copy {
    fn start() -> Self {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("running");
        let ownership = Ownership::take(&directory).unwrap();
        let client = runtime(ownership.config("1.2.3", None));
        Self {
            _root: root,
            directory,
            ownership,
            client,
        }
    }

    /// Answers the next request to show the window the way the window does.
    async fn answer_show(&self, shown: bool) {
        let events = self.client.events();
        loop {
            if let Event::Presence(PresenceEvent::Show { request_id }) =
                tokio::time::timeout(WAIT, events.recv())
                    .await
                    .unwrap()
                    .unwrap()
            {
                let command = PresenceCommand::Shown { request_id, shown };
                self.client.send(Command::Presence(command)).unwrap();
                return;
            }
        }
    }

    fn window(&self, window: WindowState) {
        self.client
            .send(Command::Presence(PresenceCommand::Window(window)))
            .unwrap();
    }

    async fn until_listening(&self) -> local_endpoint::Descriptor {
        tokio::time::timeout(WAIT, async {
            loop {
                if let Ok(bytes) = read_private(&self.directory, "endpoint.json").await {
                    return serde_json::from_slice(&bytes).unwrap();
                }
                tokio::time::sleep(LOOK_AGAIN).await;
            }
        })
        .await
        .unwrap()
    }
}

fn runtime(presence: PresenceConfig) -> crate::Client {
    crate::start_with_services(
        "1.2.3",
        AgentConfig::default(),
        crate::RuntimeServices {
            presence: Some(presence),
            ..crate::RuntimeServices::default()
        },
    )
    .unwrap()
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(work).await.unwrap()
}

/// What one raw connection gets back.
async fn raw(port: u16, payload: &[u8]) -> Vec<u8> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    stream.write_all(payload).await.unwrap();
    let mut reply = Vec::new();
    let _ = tokio::time::timeout(WAIT, stream.read_to_end(&mut reply))
        .await
        .unwrap();
    reply
}

fn port(descriptor: &local_endpoint::Descriptor) -> u16 {
    let value = serde_json::to_value(descriptor).unwrap();
    u16::try_from(value["port"].as_u64().unwrap()).unwrap()
}

#[tokio::test]
async fn a_second_copy_shows_the_first_and_starts_nothing() {
    let first = Copy::start();
    first.window(WindowState::Closed);
    let directory = first.directory.clone();
    let (claim, ()) = tokio::join!(blocking(move || claim(&directory)), first.answer_show(true));
    let Claim::Shown(copy) = claim.unwrap() else {
        panic!("the running copy was shown")
    };
    assert_eq!(copy.version, "1.2.3");
    assert_eq!(copy.running, Residency::default());
    assert!(matches!(
        Ownership::take(&first.directory),
        Err(OpenError::Held)
    ));
    drop(first.client);
}

#[tokio::test]
async fn a_window_that_cannot_open_is_not_called_shown() {
    let first = Copy::start();
    first.window(WindowState::Closed);
    let directory = first.directory.clone();
    let (claim, ()) = tokio::join!(
        blocking(move || claim(&directory)),
        first.answer_show(false)
    );
    assert!(matches!(claim.unwrap(), Claim::NotAnswering));

    // A window that says nothing at all is stuck, and the runtime can still say so.
    let directory = first.directory.clone();
    let started = Instant::now();
    let shown = blocking(move || show(&directory)).await.unwrap();
    assert_eq!(shown, Running::Silent);
    assert!(started.elapsed() < REQUEST_TIMEOUT + Duration::from_secs(1));
}

#[tokio::test]
async fn status_and_stop_end_in_order_and_free_the_folder() {
    let first = Copy::start();
    first.window(WindowState::Open);
    first.until_listening().await;
    // The endpoint can listen before the window command reaches the service.
    let copy = tokio::time::timeout(WAIT, async {
        loop {
            let directory = first.directory.clone();
            let Running::Yes(copy) = blocking(move || status(&directory)).await.unwrap() else {
                panic!("it answers")
            };
            if copy.window != WindowState::Starting {
                break copy;
            }
            tokio::time::sleep(LOOK_AGAIN).await;
        }
    })
    .await
    .expect("the window reports its state");
    assert_eq!(copy.window, WindowState::Open);
    assert_eq!(copy.line(), "Sovra is open. Nothing is running.");

    let events = first.client.events();
    let Copy {
        _root,
        directory,
        ownership,
        client,
    } = first;
    let stopping = {
        let directory = directory.clone();
        blocking(move || stop(&directory))
    };
    // As in `main`: the folder is let go only once the runtime has finished.
    let process = blocking(move || {
        let finished = client.shutdown_blocking();
        drop(ownership);
        finished
    });
    let (stopped, finished) = tokio::join!(stopping, async {
        let mut seen = Vec::new();
        while let Ok(event) = events.recv().await {
            let last = event == Event::Stopped;
            seen.push(event);
            if last {
                break;
            }
        }
        (seen, process.await)
    });
    assert!(stopped.unwrap());
    finished.1.unwrap();
    assert!(!directory.join("endpoint.json").exists());
    assert_eq!(
        blocking(move || status(&directory)).await.unwrap(),
        Running::No
    );
}

/// The copy that is asked to stop answers before it goes, however quickly it ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_stop_request_is_answered() {
    for _ in 0..60 {
        let copy = Copy::start();
        copy.until_listening().await;
        ask(&copy.directory, Word::Stop).await.unwrap();
    }
}

#[tokio::test]
async fn a_stop_tells_the_window_before_everything_ends() {
    let first = Copy::start();
    let events = first.client.events();
    first.until_listening().await;
    ask(&first.directory, Word::Stop).await.unwrap();
    let mut seen = Vec::new();
    tokio::time::timeout(WAIT, async {
        while let Ok(event) = events.recv().await {
            if event == Event::Stopped {
                return;
            }
            if let Event::Presence(event) = event {
                seen.push(event);
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(seen, [PresenceEvent::Stopping(StopReason::Asked)]);
    assert!(
        first.client.stop_time_left() < STOP_LIMIT,
        "the window counts down from the same moment"
    );
}

#[tokio::test]
async fn only_the_right_secret_and_the_three_words_are_heard() {
    let first = Copy::start();
    let descriptor = first.until_listening().await;
    let port = port(&descriptor);
    let token = &descriptor.token;
    for refused in [
        "{\"token\":\"wrong\",\"request\":\"stop\"}\n".to_owned(),
        format!(
            "{{\"token\":\"{}\",\"request\":\"stop\"}}\n",
            "0".repeat(64)
        ),
        format!("{{\"token\":\"{token}\",\"request\":\"approve\"}}\n"),
        format!("{{\"token\":\"{token}\",\"request\":{{\"action\":\"inspect\"}}}}\n"),
        format!("{{\"token\":\"{token}\",\"request\":\"stop\",\"also\":1}}\n"),
        "x".repeat(MAX_REQUEST + 2),
    ] {
        assert_eq!(raw(port, refused.as_bytes()).await, b"", "{refused}");
    }
    // A connection that says nothing gives up its place.
    let started = Instant::now();
    assert_eq!(raw(port, b"").await, b"");
    assert!(started.elapsed() < REQUEST_TIMEOUT);
    let answer = ask(&first.directory, Word::Status).await.unwrap();
    assert!(!answer.copy.stopping, "nothing above stopped it");
}

#[tokio::test]
async fn a_crashed_copys_port_is_forgotten_and_its_folder_taken() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("running");
    // It ended without closing: the lock is gone, the files stay.
    drop(Active::open(&directory).await.unwrap());
    assert!(directory.join("endpoint.json").exists());
    let claimed = {
        let directory = directory.clone();
        blocking(move || claim(&directory)).await.unwrap()
    };
    assert!(matches!(claimed, Claim::Owner(_)));
    assert!(!directory.join("endpoint.json").exists());
}

#[tokio::test]
async fn a_silent_owner_is_reported_within_seconds_and_never_doubled() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("running");
    // Holds the folder and its port, and never answers: a stopped process.
    let _stuck = Active::open(&directory).await.unwrap();
    let started = Instant::now();
    let claimed = {
        let directory = directory.clone();
        blocking(move || claim(&directory)).await.unwrap()
    };
    assert!(matches!(claimed, Claim::NotAnswering));
    let took = started.elapsed();
    assert!(
        took >= REQUEST_TIMEOUT && took < REQUEST_TIMEOUT * 2,
        "{took:?}"
    );
    let looked = {
        let directory = directory.clone();
        blocking(move || status(&directory)).await.unwrap()
    };
    assert_eq!(looked, Running::Silent);
}

/// A copy that saves for a while closes its port a moment before its process ends. The
/// next launch must wait through that moment too, not call it stuck.
#[tokio::test]
async fn a_copy_that_takes_its_time_to_stop_is_waited_for_to_the_very_end() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("running");
    let lock = Arc::new(owner_lock(&directory).unwrap());
    let endpoint = Active::listen(&directory, Arc::clone(&lock)).await.unwrap();
    let limits = Patience {
        starting: Duration::from_millis(300),
        stopping: WAIT,
    };
    let asking = {
        let directory = directory.clone();
        blocking(move || claim_within(&directory, limits))
    };
    let stopping = async {
        let saving = Instant::now();
        while saving.elapsed() < limits.starting * 2 {
            let (stream, _) = endpoint.listener.accept().await.unwrap();
            let (incoming, asked) = async_channel::bounded::<Incoming>(1);
            let answer = async {
                let copy = RunningCopy {
                    stopping: true,
                    ..RunningCopy::default()
                };
                let request = asked.recv().await.unwrap();
                let _ = request.reply.send(Answer { copy, shown: false });
            };
            let token = endpoint.descriptor.token.clone();
            let (served, ()) = tokio::join!(serve_connection(stream, &token, incoming), answer);
            served.unwrap();
        }
        endpoint.close().await;
        // Its last step out, with the folder still taken.
        tokio::time::sleep(limits.starting).await;
        drop(lock);
    };
    let (claimed, ()) = tokio::join!(asking, stopping);
    assert!(matches!(claimed.unwrap(), Claim::Owner(_)));
}

#[tokio::test]
async fn asking_about_a_folder_nobody_used_makes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("running");
    let asked = directory.clone();
    blocking(move || {
        assert_eq!(status(&asked).unwrap(), Running::No);
        assert_eq!(show(&asked).unwrap(), Running::No);
        assert!(!stop(&asked).unwrap());
    })
    .await;
    assert!(!directory.exists());
}

#[tokio::test]
async fn counts_follow_what_they_count_and_a_reply_counts_until_its_task_ends() {
    use sovra_core::training::{TrainingEvent, TrainingPhase, TrainingState};
    let (downstream, window) = async_channel::unbounded();
    let (tap, tapped) = async_channel::unbounded();
    let (replies, started) = async_channel::unbounded();
    let (counts, shared) = watch::channel(Residency::default());
    let counting =
        tokio::runtime::Handle::current().spawn(count(tapped, downstream, started, counts));
    let training = Event::Training(TrainingEvent::new(TrainingState {
        phase: TrainingPhase::Running,
        ..TrainingState::default()
    }));
    tap.send(training.clone()).await.unwrap();
    assert_eq!(window.recv().await.unwrap(), training);
    let expected = Residency {
        training: true,
        ..Residency::default()
    };
    let told = |residency| Event::Presence(PresenceEvent::Residency(residency));
    assert_eq!(window.recv().await.unwrap(), told(expected));
    assert_eq!(*shared.borrow(), expected);

    // Stopped half way, so it never says that it ended.
    let reply = tokio::runtime::Handle::current().spawn(std::future::pending::<()>());
    replies.send(reply.abort_handle()).await.unwrap();
    let writing = Residency {
        replies: 1,
        ..expected
    };
    assert_eq!(window.recv().await.unwrap(), told(writing));
    reply.abort();
    let ended = tokio::time::timeout(WAIT, window.recv()).await.unwrap();
    assert_eq!(ended.unwrap(), told(expected));
    drop(tap);
    counting.await.unwrap();
    assert!(window.recv().await.is_err(), "nothing is held back");
}

#[test]
fn the_stop_limit_is_shared_by_everyone_who_waits() {
    let clock = StopClock::default();
    assert_eq!(clock.left(), STOP_LIMIT);
    clock.begin();
    let first = clock.left();
    assert!(first < STOP_LIMIT);
    clock.begin();
    assert!(clock.left() <= first, "asking again does not start over");
}

#[test]
fn a_different_build_is_named_and_the_same_one_is_not() {
    let copy = RunningCopy {
        version: "1.0.0".into(),
        executable: "/opt/sovra".into(),
        ..RunningCopy::default()
    };
    assert_eq!(
        copy.shown_instead_of("1.0.0", Path::new("/opt/sovra")),
        "Sovra is already running, so its window was opened."
    );
    let other = copy.shown_instead_of("1.1.0", Path::new("/opt/sovra"));
    assert!(other.contains("Sovra 1.0.0 from /opt/sovra") && other.contains("not running"));
    let moved = copy.shown_instead_of("1.0.0", Path::new("/home/me/sovra"));
    assert!(moved.contains("quit the other one first"));
}

#[test]
fn control_words_are_read_and_mistakes_start_nothing() {
    let parse = |args: &[&str]| ControlRequest::parse(args.iter().copied());
    assert_eq!(parse(&[]), None);
    assert_eq!(parse(&["--code-headless"]), None);
    assert_eq!(
        parse(&["--status"]),
        Some(Ok(ControlRequest::Status { json: false }))
    );
    assert_eq!(
        parse(&["--status", "--json"]),
        Some(Ok(ControlRequest::Status { json: true }))
    );
    assert_eq!(parse(&["--show"]), Some(Ok(ControlRequest::Show)));
    assert_eq!(
        parse(&["--stop-agents", "--yes"]),
        Some(Ok(ControlRequest::StopAgents { yes: true }))
    );
    for mistake in [
        &["--stop-agents", "--force"][..],
        &["--stop-agents", "--yes", "now"],
        &["--show", "x"],
    ] {
        assert_eq!(parse(mistake), Some(Err(CONTROL_USAGE)));
    }
}

#[test]
fn quitting_from_a_terminal_says_what_stops_and_what_goes_on_later() {
    let mut running = Residency {
        workflow_questions: 1,
        ..Residency::default()
    };
    let words = quitting_words(&running);
    assert!(!words.contains("will stop"), "{words}");
    assert!(
        words.contains("opened again:\n  - 1 workflow that needs you\n"),
        "{words}"
    );
    running.terminals = 1;
    let words = quitting_words(&running);
    assert!(
        words.contains("This will stop:\n  - 1 open terminal\nThis goes on"),
        "{words}"
    );
}

#[tokio::test]
async fn stopping_asks_first_and_no_means_no() {
    let first = Copy::start();
    first.until_listening().await;
    let directory = first.directory.clone();
    blocking(move || {
        let ask = |answer: Option<&str>| {
            let mut out = Vec::new();
            let mut typed = answer.map(|answer| std::io::Cursor::new(answer.to_owned()));
            let code = run_control(
                ControlRequest::StopAgents { yes: false },
                &directory,
                typed
                    .as_mut()
                    .map(|typed| typed as &mut dyn std::io::BufRead),
                &mut out,
            )
            .unwrap();
            (code, String::from_utf8(out).unwrap())
        };
        let (code, said) = ask(Some("n\n"));
        assert_eq!(code, 4);
        assert!(said.contains("Nothing is running. Sovra itself will quit."));
        assert_eq!(ask(Some("")).0, 4, "no answer is a no");
        let (code, said) = ask(None);
        assert_eq!(code, 2);
        assert!(said.contains("--yes"));
        assert!(matches!(status(&directory).unwrap(), Running::Yes(copy) if !copy.stopping));
    })
    .await;
}
