//! Scheduled research and the Web search switch, through the real worker with a
//! search that counts who asks.

use std::sync::atomic::{AtomicUsize, Ordering};

use sovra_core::connections::ChannelKind;
use sovra_core::{RunOutcome, ScheduleItem, ScheduleRun};

use super::*;

const GROUP: &str = "120363419000000001@g.us";
const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

/// A book with one hourly look-up task for `recipient`, due at `due`.
fn research_book(recipient: &str, due: Timestamp) -> ScheduleBook {
    let mut book = ScheduleBook::default();
    create_in_book(
        &mut book,
        "News",
        "every hour",
        "Look up the news and send it",
        None,
        Timestamp(due.0 - HOUR),
        &LocalZone::utc(),
    )
    .expect("create");
    book.schedules[0].research = Some(sovra_core::ResearchSend {
        channel: ChannelKind::WhatsApp,
        recipient: recipient.to_owned(),
        query: "bridge".into(),
        sent: Vec::new(),
    });
    assert_eq!(book.schedules[0].next_run_at, due);
    book
}

struct Bench {
    runtime: SchedulesRuntime,
    switch: watch::Sender<WebLookups>,
    searches: Arc<AtomicUsize>,
    commands: Receiver<Command>,
    _events: Receiver<Event>,
    _tapped: Sender<Event>,
}

const ANSWER: &str = r#"{"results":[{"title":"The bridge","url":"https://example.com/bridge","content":"The bridge is open again."}]}"#;

impl Bench {
    fn start(book: &ScheduleBook, web: WebLookups) -> Self {
        Self::with_gate(book, web, None)
    }

    /// With a gate, every search waits until it is given a permit.
    fn with_gate(
        book: &ScheduleBook,
        web: WebLookups,
        gate: Option<Arc<tokio::sync::Semaphore>>,
    ) -> Self {
        let store = Arc::new(MemoryScheduleStore::default());
        store.save(book).expect("seed");
        let searches = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&searches);
        let search = SearchClient::from_fn(move |_query| {
            counted.fetch_add(1, Ordering::SeqCst);
            let gate = gate.clone();
            async move {
                if let Some(gate) = gate {
                    gate.acquire().await.expect("gate").forget();
                }
                Ok(ANSWER.to_owned())
            }
        });
        let (switch, seen) = watch::channel(web);
        let (events_tx, events) = async_channel::unbounded();
        let (commands_tx, commands) = async_channel::unbounded();
        let (runtime, tapped) = SchedulesRuntime::start(
            Some(store),
            events_tx,
            commands_tx,
            &tokio::runtime::Handle::current(),
            Surroundings {
                web: seen,
                ..tests::surroundings(Arc::new(|| Some(LocalZone::utc())), search)
            },
        );
        Self {
            runtime,
            switch,
            searches,
            commands,
            _events: events,
            _tapped: tapped,
        }
    }

    async fn reading(&self) -> ScheduleReading {
        self.runtime.reader()().await.expect("the worker answers")
    }

    /// The one task and its runs, after the worker has had time to act.
    async fn settled(&self) -> (ScheduleItem, Vec<ScheduleRun>) {
        tokio::time::sleep(Duration::from_millis(400)).await;
        let read = self.reading().await;
        (read.book.schedules[0].clone(), read.book.runs)
    }

    fn searched(&self) -> usize {
        self.searches.load(Ordering::SeqCst)
    }

    async fn sent(&self) -> (String, String) {
        let command = tokio::time::timeout(Duration::from_secs(5), self.commands.recv())
            .await
            .expect("something is sent")
            .expect("command");
        let Command::Connections(ConnectionCommand::SendScheduled {
            session_id, text, ..
        }) = command
        else {
            panic!("{command:?}");
        };
        (session_id, text)
    }
}

#[tokio::test]
async fn nothing_is_looked_up_or_sent_while_web_search_is_off_and_once_when_it_is_on() {
    for recipient in [GROUP, "person:person-1"] {
        let due = Timestamp(now().0 - 30 * MINUTE);
        // The settings are read a moment after the scheduler has started.
        let bench = Bench::start(&research_book(recipient, due), WebLookups::NotKnownYet);
        let (item, runs) = bench.settled().await;
        assert_eq!((item.next_run_at, runs.len()), (due, 0), "{recipient}");

        bench.switch.send_replace(WebLookups::Off);
        bench.runtime.send(ScheduleCommand::Tick { now: now() });
        bench.runtime.send(ScheduleCommand::RunNow {
            id: item.id.clone(),
            session_id: None,
        });
        let (item, runs) = bench.settled().await;
        assert_eq!(bench.searched(), 0, "{recipient}");
        assert!(bench.commands.try_recv().is_err(), "{recipient}");
        assert!(runs.is_empty(), "waiting is not a failed run: {runs:?}");
        let read = bench.reading().await;
        assert_eq!(
            item.waiting_label(read.web),
            Some("Waiting: web search is off")
        );

        bench.switch.send_replace(WebLookups::On);
        let (session_id, text) = bench.sent().await;
        assert!(text.contains("The bridge is open again."), "{text}");
        bench.runtime.send(ScheduleCommand::FinishRun {
            session_id,
            outcome: AttemptOutcome::Sent,
        });
        bench.runtime.send(ScheduleCommand::Tick { now: now() });
        let (item, runs) = bench.settled().await;
        assert_eq!(bench.searched(), 1, "one look-up, not one per missed time");
        assert!(bench.commands.try_recv().is_err(), "{recipient}");
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].outcome, Some(RunOutcome::Succeeded));
        assert!(item.next_run_at.0 > now().0);
    }
}

#[tokio::test]
async fn a_time_long_gone_when_the_switch_comes_back_is_not_sent_late_nor_failed() {
    let due = Timestamp(now().0 - 5 * HOUR);
    let bench = Bench::start(&research_book(GROUP, due), WebLookups::NotKnownYet);
    bench.switch.send_replace(WebLookups::Off);
    bench.settled().await;
    bench.switch.send_replace(WebLookups::On);
    let (item, runs) = bench.settled().await;
    assert_eq!(bench.searched(), 0);
    assert!(bench.commands.try_recv().is_err());
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].outcome, Some(RunOutcome::Skipped));
    assert!(
        item.next_run_at.0 > now().0,
        "it goes on with its next time"
    );
}

/// The switch can change twice between two looks of the scheduler. What was
/// missed under "off" is still not counted as missed with Sovra closed.
#[tokio::test]
async fn a_time_missed_just_before_the_switch_changes_is_settled_as_switched_off() {
    let due = Timestamp(now().0 - 5 * HOUR);
    let bench = Bench::start(&research_book(GROUP, due), WebLookups::Off);
    bench.switch.send_replace(WebLookups::On);
    let (_, runs) = bench.settled().await;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].outcome, Some(RunOutcome::Skipped), "{runs:?}");
}

#[tokio::test]
async fn switching_off_during_a_look_up_sends_nothing_and_it_goes_on_later() {
    for recipient in [GROUP, "person:person-1"] {
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let due = Timestamp(now().0 - MINUTE);
        let bench = Bench::with_gate(
            &research_book(recipient, due),
            WebLookups::On,
            Some(Arc::clone(&gate)),
        );
        tokio::time::timeout(Duration::from_secs(5), async {
            while bench.searched() == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the look-up begins");
        bench.switch.send_replace(WebLookups::Off);
        // The answer arrives all the same.
        gate.add_permits(1);
        let (item, runs) = bench.settled().await;
        assert!(bench.commands.try_recv().is_err(), "{recipient}");
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].outcome, None, "the run waits: {runs:?}");
        assert!(
            item.research.as_ref().is_some_and(|r| r.sent.is_empty()),
            "a finding that was not sent is not marked as sent"
        );

        gate.add_permits(10);
        bench.switch.send_replace(WebLookups::On);
        let (_, text) = bench.sent().await;
        assert!(text.contains("The bridge is open again."), "{text}");
        bench.settled().await;
        assert!(bench.commands.try_recv().is_err(), "sent once");
        assert_eq!(bench.searched(), 2);
    }
}

#[tokio::test]
async fn making_a_look_up_task_while_the_switch_is_off_says_that_it_waits() {
    for (web, told) in [(WebLookups::Off, true), (WebLookups::On, false)] {
        let bench = Bench::start(&ScheduleBook::default(), web);
        let answer = bench
            .runtime
            .tools_for("a-chat", &["Look it up each morning".into()], None)
            .call(ScheduleCommand::CreateResearch {
                name: "News".into(),
                cadence: "every day at 9".into(),
                prompt: "Look up the news and send it".into(),
                request: sovra_core::ResearchRequest {
                    channel: ChannelKind::WhatsApp,
                    recipient: GROUP.into(),
                    query: "bridge".into(),
                },
            })
            .await
            .expect("saved all the same");
        assert_eq!(answer["schedules"].as_array().map(Vec::len), Some(1));
        let note = answer["tell_the_person"].as_str().unwrap_or_default();
        assert_eq!(note.contains("web search is off"), told, "{answer}");
        assert_eq!(answer["schedules"][0]["waiting"].is_string(), told);
    }
}
