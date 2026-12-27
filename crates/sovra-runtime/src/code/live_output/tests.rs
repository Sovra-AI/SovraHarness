//! The life of a running project: real processes in real terminals, answered by small
//! servers on this computer. Nothing is downloaded and no package manager is needed: a
//! script called `npm`, first on the `PATH` a login shell reports, stands in for it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sovra_core::code::live_output::{LiveCommand, ScriptPlan};
use sovra_core::code::{CallState, CodeCall, CodeCommand, CodeSessionSummary};
use sovra_core::{AgentConfig, Command};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use super::*;
use crate::code::CodeConfig;
use crate::code::turn::tests::Memory;

const DEADLINE: Duration = Duration::from_secs(20);

/// The kind of a server that takes every request and hangs up.
const SAYS_NOTHING: &str = "";

/// A small server that answers everything with `kind` until it is dropped.
struct Server {
    port: u16,
    /// The first line of every request, such as `GET / HTTP/1.1`.
    asked: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Server {
    async fn answering(kind: &'static str) -> Self {
        Self::at(0, kind).await
    }

    async fn at(port: u16, kind: &'static str) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let asked = Arc::<Mutex<Vec<String>>>::default();
        let heard = Arc::clone(&asked);
        let task = tokio::runtime::Handle::current().spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut request = [0u8; 2048];
                let read = stream.read(&mut request).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..read]);
                // A bare connection is only a look whether something listens.
                if let Some(line) = request.lines().next() {
                    heard.lock().unwrap().push(line.to_owned());
                }
                if kind == SAYS_NOTHING {
                    continue;
                }
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
                );
                let _ = stream.write_all(answer.as_bytes()).await;
            }
        });
        Self { port, asked, task }
    }

    fn url(&self) -> String {
        format!("http://localhost:{}/", self.port)
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

/// Pages with their keeper, and what it tells.
struct Told {
    keeper: Keeper,
    events: Events,
    heard: async_channel::Receiver<Event>,
}

impl Told {
    fn new() -> Self {
        let (sender, heard) = async_channel::unbounded();
        let events = Events::from(sender);
        let keeper = Keeper::start(
            events.pages.clone(),
            events.clone(),
            &tokio::runtime::Handle::current(),
        );
        Self {
            keeper,
            events,
            heard,
        }
    }

    fn pages(&self) -> &Pages {
        self.keeper.pages()
    }

    fn event(&self, event: CodeEvent) {
        self.events.try_send(Event::Code(event)).unwrap();
    }

    /// A command a helper ran, with what it printed so far.
    fn printed(&self, session: &str, kind: CallKind, output: &str) {
        self.event(CodeEvent::Call {
            session_id: session.into(),
            call: CodeCall {
                call_id: "1".into(),
                kind,
                summary: "Start the website".into(),
                state: CallState::Background,
                note: None,
                output: output.into(),
                change: None,
                more_changes: Vec::new(),
                request: None,
            },
        });
    }

    /// A helper's whole answer to one request.
    fn answered(&self, session: &str, text: &str) {
        let session_id = || session.to_owned();
        self.event(CodeEvent::TurnStarted {
            session_id: session_id(),
            prompt: "Start it, as on http://localhost:1/".into(),
        });
        self.event(CodeEvent::Delta {
            session_id: session_id(),
            thinking: false,
            text: text.into(),
        });
        self.event(CodeEvent::TurnEnded {
            session_id: session_id(),
            error: None,
            undoable: false,
        });
    }

    async fn until(&self, session: &str, want: impl Fn(&LiveOutput) -> bool) -> LiveOutput {
        until(&self.heard, session, want).await
    }

    /// Nothing more is told for a moment.
    async fn quiet(&self, session: &str) {
        let more = tokio::time::timeout(
            Duration::from_secs(3),
            until(&self.heard, session, |live| live.run.is_some()),
        )
        .await;
        assert!(more.is_err(), "nothing was expected: {more:?}");
    }
}

async fn until(
    heard: &async_channel::Receiver<Event>,
    session: &str,
    want: impl Fn(&LiveOutput) -> bool,
) -> LiveOutput {
    let last = Mutex::new(None);
    tokio::time::timeout(DEADLINE, async {
        loop {
            match heard.recv().await.expect("Code is still there") {
                Event::Code(CodeEvent::LiveOutput { session_id, live })
                    if session_id == session =>
                {
                    if want(&live) {
                        return live;
                    }
                    *last.lock().unwrap() = Some(live);
                }
                Event::Code(CodeEvent::Error(message)) => panic!("{message}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("nothing came; last was {:?}", last.lock().unwrap()))
}

fn phase(live: &LiveOutput) -> Option<&LivePhase> {
    live.run.as_ref().map(|run| &run.phase)
}

fn running(live: &LiveOutput) -> bool {
    live.page().is_some()
}

fn stopped(live: &LiveOutput) -> Option<Stopped> {
    match phase(live) {
        Some(LivePhase::Stopped { why }) => Some(*why),
        _ => None,
    }
}

// --- What helpers and terminals name ----------------------------------------

#[tokio::test]
async fn a_page_a_helper_started_is_found_and_missed_when_it_goes() {
    let told = Told::new();
    let server = Server::answering("text/html").await;
    let port = server.port;
    told.printed(
        "a",
        CallKind::Command,
        &format!("  Local:   \u{1b}[36mhttp://localhost:\u{1b}[1m{port}\u{1b}[22m/\n"),
    );
    let live = told.until("a", running).await;
    let run = live.run.unwrap();
    assert_eq!(run.started_by, StartedBy::Someone);
    assert!(!run.can_stop(), "Sovra did not start it");
    assert_eq!(run.address().unwrap().url(), server.url());

    drop(server);
    let live = told.until("a", |live| !running(live)).await;
    assert_eq!(stopped(&live), Some(Stopped::NoAnswer));
    // It is the same page when it comes back, not a new one.
    let _server = Server::at(port, "text/html").await;
    let live = told.until("a", running).await;
    assert_eq!(live.run.unwrap().number, run.number);
}

#[tokio::test]
async fn a_helpers_answer_is_enough_and_the_question_is_not() {
    let told = Told::new();
    let server = Server::answering("text/html; charset=utf-8").await;
    told.answered("a", &format!("It runs at **{}**.", server.url()));
    let live = told.until("a", running).await;
    assert_eq!(live.page().unwrap().port(), server.port);
}

#[tokio::test]
async fn what_a_helper_only_reads_or_what_nobody_answers_is_no_page() {
    let told = Told::new();
    let server = Server::answering("text/html").await;
    // A file that was read, not something that was started.
    told.printed("a", CallKind::Look, &format!("Open {}", server.url()));
    // Nobody listens there.
    let gone = Server::answering("text/html").await.url();
    told.printed("a", CallKind::Command, &format!("Local: {gone}\n"));
    told.quiet("a").await;
}

#[tokio::test]
async fn a_page_is_shown_before_the_service_behind_it() {
    let told = Told::new();
    let service = Server::answering("application/json").await;
    let page = Server::answering("text/html").await;
    told.printed(
        "a",
        CallKind::Command,
        &format!("API on {}\nLocal: {}\n", service.url(), page.url()),
    );
    let live = told.until("a", running).await;
    assert_eq!(live.page().unwrap().port(), page.port);

    // By itself the service is shown, after a page had its chance.
    told.printed(
        "b",
        CallKind::Command,
        &format!("API on {}\n", service.url()),
    );
    let live = told.until("b", running).await;
    assert_eq!(live.page().unwrap().port(), service.port);
    // Named by the helper, a page takes its place.
    told.answered("b", &format!("Open {}", page.url()));
    let live = told
        .until("b", |live| {
            live.page()
                .is_some_and(|address| address.port() == page.port)
        })
        .await;
    assert!(running(&live));
}

#[tokio::test]
async fn each_session_has_its_own_page() {
    let told = Told::new();
    let first = Server::answering("text/html").await;
    let second = Server::answering("text/html").await;
    told.printed("a", CallKind::Command, &format!("Local: {}\n", first.url()));
    told.printed(
        "b",
        CallKind::Command,
        &format!("Local: {}\n", second.url()),
    );
    let a = told.until("a", running).await;
    assert_eq!(a.page().unwrap().port(), first.port);
    told.pages().forget("a");
    drop(first);
    // The other one goes on, and hears of its own end only.
    drop(second);
    let b = told.until("b", |live| stopped(live).is_some()).await;
    assert_eq!(stopped(&b), Some(Stopped::NoAnswer));
}

#[tokio::test]
async fn a_server_started_in_the_persons_own_terminal_is_found() {
    let told = Told::new();
    let server = Server::answering("text/html").await;
    let listener = told.pages().overhear("a");
    // In pieces, as a terminal gives them.
    for piece in format!("Serving on http://0.0.0.0:{}/ ...\r\n", server.port)
        .as_bytes()
        .chunks(7)
    {
        listener.hear(piece);
    }
    let live = told.until("a", running).await;
    assert_eq!(live.run.unwrap().started_by, StartedBy::Someone);
}

/// Words alone must not send a request of their choosing: a helper that may run nothing
/// could name an address whose path does something.
#[tokio::test]
async fn a_named_address_is_only_ever_asked_for_its_first_page() {
    type Names = fn(&Told, &str);
    // A helper's answer, one of its steps, and a terminal of the person's own.
    let ways: [(&str, &str, Names); 3] = [
        ("answer", "text/html", |told, address| {
            told.answered("a", &format!("It runs at {address}"));
        }),
        ("step", "application/json", |told, address| {
            told.printed("a", CallKind::Command, &format!("Local: {address}\n"));
        }),
        ("terminal", "text/html", |told, address| {
            let own = told.pages().overhear("a");
            own.hear(format!("see {address}\r\n").as_bytes());
        }),
    ];
    for (way, kind, names) in ways {
        let told = Told::new();
        let server = Server::answering(kind).await;
        let deletes = format!("{}admin/delete?all=1", server.url());
        names(&told, &deletes);
        let live = told.until("a", running).await;
        // The whole address is kept for the person's own press.
        assert_eq!(live.page().unwrap().url(), deletes, "{way}");
        assert!(!live.run.unwrap().opens_by_itself(), "{way}");
        tokio::time::sleep(CHECK * 4).await;
        let asked = server.asked();
        assert!(!asked.is_empty(), "{way}");
        assert!(
            asked.iter().all(|line| line == "GET / HTTP/1.1"),
            "{way}: {asked:?}"
        );
    }
}

/// A step that fetched one file of the project names it before the helper says where
/// the project is.
#[tokio::test]
async fn a_servers_first_page_takes_over_from_a_path_of_it() {
    let told = Told::new();
    let server = Server::answering("text/html").await;
    told.printed(
        "a",
        CallKind::Command,
        &format!("GET {}src/main.js 200\n", server.url()),
    );
    let live = told.until("a", running).await;
    let run = live.run.unwrap();
    assert!(!run.opens_by_itself());
    told.answered("a", &format!("It runs at {}", server.url()));
    let live = told
        .until("a", |live| {
            live.run.as_ref().is_some_and(LiveRun::opens_by_itself)
        })
        .await;
    assert_eq!(live.run.unwrap().number, run.number, "it is the same page");
    // And back again it does not go: the first page is the one to show.
    told.answered("a", &format!("See {}src/main.js", server.url()));
    told.quiet("a").await;
    assert!(server.asked().iter().all(|line| line == "GET / HTTP/1.1"));
}

/// Started again, a server often takes the next port while the old one still counts.
#[tokio::test]
async fn a_page_beside_it_takes_the_place_of_one_that_went_away() {
    let told = Told::new();
    let old = Server::answering("text/html").await;
    let new = Server::answering("text/html").await;
    told.printed("a", CallKind::Command, &format!("Local: {}\n", old.url()));
    told.until("a", running).await;
    told.printed("a", CallKind::Command, &format!("Local: {}\n", new.url()));
    drop(old);
    let live = told
        .until("a", |live| {
            live.page()
                .is_some_and(|address| address.port() == new.port)
        })
        .await;
    assert!(running(&live));
}

/// A long list printed over and over is not asked over and over.
#[test]
fn a_full_list_takes_only_what_a_helper_says() {
    let at = |port: usize| PageAddress::parse(&format!("http://localhost:{port}/")).unwrap();
    let now = Instant::now();
    let mut list = Vec::new();
    for _ in 0..3 {
        for port in 0..MAX_ADDRESSES + 10 {
            name(&mut list, at(4000 + port), By::Output, now);
        }
        assert_eq!(list.len(), MAX_ADDRESSES);
        assert!(list.iter().all(|named| named.address.port() >= 4000));
        for named in &mut list {
            if named.asks(now) {
                named.answered(Answer::Nothing, now);
            }
        }
    }
    assert!(list.iter().all(|named| named.tries == 1));
    name(&mut list, at(5173), By::Helper, now);
    assert_eq!(list.len(), MAX_ADDRESSES);
    assert!(list.iter().any(|named| named.address.port() == 5173));
}

/// What the person pressed Run for is asked as it was printed.
#[tokio::test]
async fn an_address_of_the_persons_own_start_is_asked_whole() {
    let told = Told::new();
    let server = Server::answering("text/html").await;
    let number = told.pages().begin("a", Some("npm run dev"));
    let listener = told.pages().listen("a", number);
    listener.hear(format!("Local: {}garden/?key=1\r\n", server.url()).as_bytes());
    let live = told.until("a", running).await;
    assert!(live.run.unwrap().opens_by_itself());
    assert_eq!(server.asked(), ["GET /garden/?key=1 HTTP/1.1"]);
}

#[tokio::test]
async fn an_address_that_never_answers_is_asked_less_and_less() {
    let told = Told::new();
    let server = Server::answering(SAYS_NOTHING).await;
    let own = told.pages().overhear("a");
    for _ in 0..8 {
        // Said again and again, as by a log.
        own.hear(format!("see {}\r\n", server.url()).as_bytes());
        tokio::time::sleep(TICK).await;
    }
    let asked = server.asked().len();
    assert!(
        (2..=4).contains(&asked),
        "{asked} requests in {:?}",
        TICK * 8
    );
}

/// A log that names a server beside the page that is shown does not ask it each time.
#[tokio::test]
async fn a_page_that_is_not_wanted_is_not_asked_again() {
    let told = Told::new();
    let shown = Server::answering("text/html").await;
    let beside = Server::answering("text/html").await;
    told.answered("a", &format!("It runs at {}", shown.url()));
    told.until("a", running).await;
    let first = shown.asked().len();
    let own = told.pages().overhear("a");
    for _ in 0..6 {
        own.hear(format!("{} {}\r\n", shown.url(), beside.url()).as_bytes());
        tokio::time::sleep(TICK).await;
    }
    assert_eq!(shown.asked().len(), first, "it is on the page already");
    assert_eq!(beside.asked().len(), 1);
}

// --- What a start goes through ------------------------------------------------

#[tokio::test]
async fn a_start_moves_from_its_last_line_to_its_page_and_back() {
    let told = Told::new();
    let number = told.pages().begin("a", Some("npm run dev"));
    let listener = told.pages().listen("a", number);
    listener.hear(b"\x1b[32mbuilding the garden\x1b[39m\r\n");
    told.until("a", |live| {
        matches!(phase(live), Some(LivePhase::Starting { last_line, .. })
            if last_line == "building the garden")
    })
    .await;

    let server = Server::answering("text/html").await;
    listener.hear(format!("Local: {}\r\n", server.url()).as_bytes());
    let live = told.until("a", running).await;
    assert!(live.busy());
    // A helper that names another page does not take the place of this one.
    let other = Server::answering("text/html").await;
    told.answered("a", &format!("Also see {}", other.url()));

    // The tool starts its server again at another address.
    let next = Server::answering("text/html").await;
    drop(server);
    told.until("a", |live| {
        matches!(phase(live), Some(LivePhase::Starting { .. }))
    })
    .await;
    listener.hear(format!("Local: {}\r\n", next.url()).as_bytes());
    let live = told.until("a", running).await;
    assert_eq!(live.page().unwrap().port(), next.port);
    assert_eq!(live.run.unwrap().number, number);
}

/// After the first start the button names what the next one runs.
#[tokio::test]
async fn once_its_page_answers_the_parts_are_there() {
    let told = Told::new();
    let first = RunPlan::Script(ScriptPlan {
        command: "npm install && npm run dev".into(),
        script: "vite".into(),
        installs: true,
    });
    told.pages().plan("a", Some(first.clone()));
    let number = told.pages().begin("a", first.command());
    let live = told.until("a", LiveOutput::busy).await;
    assert_eq!(live.plan.as_ref(), Some(&first), "it is still getting them");
    let server = Server::answering("text/html").await;
    let listener = told.pages().listen("a", number);
    listener.hear(format!("Local: {}\r\n", server.url()).as_bytes());
    let live = told.until("a", running).await;
    assert_eq!(
        live.plan
            .and_then(|plan| plan.command().map(str::to_owned))
            .as_deref(),
        Some("npm run dev")
    );
    told.pages().stop("a");
    let live = told.until("a", |live| !live.busy()).await;
    assert_eq!(live.plan, first.installed());
}

#[tokio::test]
async fn how_a_start_ends_is_told_apart() {
    let told = Told::new();
    let ends = async |typed: Option<&str>, worked: bool| {
        let number = told.pages().begin("a", Some("npm run dev"));
        told.pages().in_console("a", number, 2);
        let listener = told.pages().listen("a", number);
        listener.hear(b"sh: 1: vite: not found\r\n");
        if let Some(typed) = typed {
            // Another terminal of the session is another matter.
            told.pages().typed("a", 1, "\u{3}");
            told.pages().typed("a", 2, typed);
        }
        listener.ended(worked);
        told.until("a", |live| {
            live.run.as_ref().is_some_and(|run| run.number == number) && !live.busy()
        })
        .await
    };
    let failed = ends(Some("x"), false).await;
    let Some(LivePhase::Failed(failure)) = phase(&failed) else {
        panic!("{failed:?}");
    };
    assert!(failure.reason.contains("vite"), "{}", failure.reason);
    assert_eq!(failure.lines, ["sh: 1: vite: not found"]);
    assert_eq!(told.pages().ended_console("a"), Some(2));
    assert_eq!(stopped(&ends(None, true).await), Some(Stopped::Finished));
    // Ctrl+C is the person's own way to stop it.
    assert_eq!(
        stopped(&ends(Some("\u{3}"), false).await),
        Some(Stopped::ByPerson)
    );
    // Closing its terminal afterwards leaves nothing to point at.
    told.pages().closed("a", 2);
    assert_eq!(told.pages().ended_console("a"), None);
}

#[tokio::test]
async fn late_news_of_an_earlier_start_changes_nothing() {
    let told = Told::new();
    let first = told.pages().begin("a", Some("npm run dev"));
    let old = told.pages().listen("a", first);
    let second = told.pages().begin("a", Some("npm run dev"));
    old.hear(b"from before\r\n");
    old.ended(false);
    told.pages().called_off("a", first);
    let live = told.until("a", |live| live.run.is_some()).await;
    assert_eq!(live.run.as_ref().unwrap().number, second);
    assert!(live.busy());
    assert!(told.pages().wanted("a", second) && !told.pages().wanted("a", first));
    assert_eq!(told.pages().stop("a"), None, "it had no terminal yet");
    assert!(!told.pages().wanted("a", second));
}

#[tokio::test]
async fn only_this_computer_is_asked() {
    let server = Server::answering("text/html").await;
    let client = client().unwrap();
    let at = |host: &str| PageAddress::parse(&format!("http://{host}:{}/", server.port)).unwrap();
    assert_eq!(answer(&client, &at("localhost")).await, Answer::Page);
    assert_eq!(answer(&client, &at("127.0.0.1")).await, Answer::Page);
    // The server listens on the older kind of address only.
    assert_eq!(answer(&client, &at("[::1]")).await, Answer::Nothing);
    assert!(listens(&at("localhost")).await && !listens(&at("[::1]")).await);
    // A redirect elsewhere is not followed: it is an answer, and the pane decides.
    assert!(!format!("{client:?}").contains("Proxy("));
}

// --- Run, from the button to the last process ---------------------------------

/// Code with one project, whose `npm` is a script of the test.
#[cfg(unix)]
struct Stage {
    temp: tempfile::TempDir,
    memory: Arc<Memory>,
    client: crate::Client,
    session: CodeSessionSummary,
}

#[cfg(unix)]
impl Stage {
    async fn new(npm: &str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let bin = temp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let project = temp.path().join("garden");
        std::fs::create_dir_all(&project).unwrap();
        script(&bin.join("npm"), npm);
        // Reports the variables a login shell would, with the stand-in in front. Called
        // `bash`, the name Sovra looks for, so nobody's own profile is read.
        let shell = temp.path().join("bash");
        script(
            &shell,
            &format!(
                "PATH='{}':$PATH; export PATH; for last; do :; done; exec /bin/sh -c \"$last\"",
                bin.display()
            ),
        );
        let memory = Arc::new(Memory::default());
        memory.seed("package.json", r#"{"scripts":{"dev":"serve the garden"}}"#);
        memory.seed("node_modules", "");
        let client = crate::start_with_services(
            "test",
            AgentConfig::default(),
            crate::RuntimeServices {
                code: Some(CodeConfig {
                    directory: temp.path().join("code"),
                    files: Some(memory.clone()),
                    global_instructions: Vec::new(),
                    global_commands: None,
                    global_config: None,
                    variables: Arc::default(),
                    projects: None,
                    skill_files: None,
                    home: None,
                    skill_library: None,
                    agent_files: None,
                }),
                terminal: Some(crate::terminal::TerminalConfig {
                    settings_path: temp.path().join("terminal.json"),
                    working_dir: temp.path().to_owned(),
                    login_shell: Some(shell.to_str().unwrap().into()),
                    search_path: None,
                    use_login_env: true,
                }),
                ..crate::RuntimeServices::default()
            },
        )
        .unwrap();
        let session = super::super::tests::open(&client, &project).await;
        Self {
            temp,
            memory,
            client,
            session,
        }
    }

    fn send(&self, command: CodeCommand) {
        self.client.send(Command::Code(command)).unwrap();
    }

    fn live(&self, command: impl FnOnce(String) -> LiveCommand) {
        self.send(CodeCommand::Live(command(self.session.id.clone())));
    }

    /// Lists the project, as the page does, and presses Run on what that offers.
    async fn run(&self) -> RunPlan {
        self.send(CodeCommand::ListFolder {
            session_id: self.session.id.clone(),
            path: String::new(),
        });
        let plan = self.until(|live| live.plan.is_some()).await.plan.unwrap();
        self.press(plan.clone());
        plan
    }

    fn press(&self, plan: RunPlan) {
        self.live(|session_id| LiveCommand::Start {
            session_id,
            plan,
            cols: 80,
            rows: 20,
        });
    }

    async fn until(&self, want: impl Fn(&LiveOutput) -> bool) -> LiveOutput {
        until(&self.client.events(), &self.session.id, want).await
    }

    /// The process ids the stand-in wrote down, once there are `count`.
    async fn pids(&self, count: usize) -> Vec<i32> {
        let file = self.project().join("pids");
        tokio::time::timeout(DEADLINE, async {
            loop {
                let pids: Vec<i32> = std::fs::read_to_string(&file)
                    .unwrap_or_default()
                    .lines()
                    .filter_map(|line| line.parse().ok())
                    .collect();
                if pids.len() >= count {
                    return pids;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the stand-in started")
    }

    fn project(&self) -> PathBuf {
        self.temp.path().join("garden")
    }

    async fn close(self) -> tempfile::TempDir {
        let Self { temp, client, .. } = self;
        tokio::task::spawn_blocking(move || client.shutdown_blocking().unwrap())
            .await
            .unwrap();
        temp
    }
}

#[cfg(unix)]
fn script(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::write(path, format!("#!/bin/sh\n{text}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// None of `pids` runs any more. One that has ended but is not collected yet counts as
/// gone.
#[cfg(unix)]
async fn all_gone(pids: &[i32]) {
    let runs = |pid: i32| {
        let state = std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .unwrap();
        let state = String::from_utf8_lossy(&state.stdout).trim().to_owned();
        !state.is_empty() && !state.starts_with('Z')
    };
    let gone = tokio::time::timeout(Duration::from_secs(5), async {
        while pids.iter().any(|pid| runs(*pid)) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(gone.is_ok(), "still running: {pids:?}");
}

/// Two processes that write themselves down; the inner one takes no notice of a hangup,
/// as a stubborn server would.
#[cfg(unix)]
const STUBBORN: &str = "echo $$ >> pids
sh -c 'trap \"\" HUP TERM INT; echo $$ >> pids; while :; do sleep 0.2; done' &
echo starting; wait";

/// The standard server of Python, on a port the system picks.
#[cfg(unix)]
const PYTHON: &str = "echo \"$1 $2 in $BROWSER\" > pressed
python3 -u -m http.server 0 & echo $! >> pids
echo $$ >> pids; wait";

#[cfg(unix)]
#[tokio::test]
async fn run_opens_the_page_and_stop_ends_every_process() {
    let stage = Stage::new(PYTHON).await;
    std::fs::write(stage.project().join("index.html"), "<h1>Garden</h1>").unwrap();
    let plan = stage.run().await;
    assert_eq!(
        plan,
        RunPlan::Script(ScriptPlan {
            command: "npm run dev".into(),
            script: "serve the garden".into(),
            installs: false,
        })
    );
    let live = stage.until(running).await;
    let run = live.run.unwrap();
    assert_eq!(run.command.as_deref(), Some("npm run dev"));
    assert_eq!((run.console, run.can_stop()), (Some(1), true));
    let address = run.address().unwrap().clone();
    assert_eq!(address.host(), "localhost");
    assert_eq!(
        std::fs::read_to_string(stage.project().join("pressed")).unwrap(),
        "run dev in none\n",
        "the script runs in the project folder and opens no browser of its own"
    );
    let pids = stage.pids(2).await;

    // Pressing Run again while it runs starts nothing.
    stage.press(plan);
    stage.live(|session_id| LiveCommand::Stop { session_id });
    let live = stage.until(|live| !live.busy()).await;
    assert_eq!(stopped(&live), Some(Stopped::ByPerson));
    assert_eq!(live.run.unwrap().number, run.number);
    all_gone(&pids).await;
    assert!(!listens(&address).await);
    assert_eq!(stage.pids(2).await, pids);
    stage.close().await;
}

#[cfg(unix)]
#[tokio::test]
async fn the_terminal_shows_the_command_above_what_it_prints() {
    let stage = Stage::new("echo planting; sleep 30").await;
    stage.run().await;
    let screen = tokio::time::timeout(DEADLINE, async {
        loop {
            if let Event::Code(CodeEvent::Console {
                screen: Some(screen),
                ..
            }) = stage.client.events().recv().await.unwrap()
                && screen.rows.iter().any(|row| row == "planting")
            {
                return screen;
            }
        }
    })
    .await
    .expect("the terminal shows its output");
    assert_eq!(screen.rows[0], "$ npm run dev");
    assert_eq!(screen.rows[1], "planting");
    stage.close().await;
}

/// The parts are there already, perhaps from a helper: less than what was read runs.
#[cfg(unix)]
#[tokio::test]
async fn a_start_that_was_to_install_runs_without_when_that_is_done() {
    let stage = Stage::new(PYTHON).await;
    std::fs::write(stage.project().join("index.html"), "<h1>Garden</h1>").unwrap();
    stage.press(RunPlan::Script(ScriptPlan {
        command: "npm install && npm run dev".into(),
        script: "serve the garden".into(),
        installs: true,
    }));
    let live = stage.until(running).await;
    assert_eq!(live.run.unwrap().command.as_deref(), Some("npm run dev"));
    assert_eq!(
        std::fs::read_to_string(stage.project().join("pressed")).unwrap(),
        "run dev in none\n",
        "nothing is installed again"
    );
    stage.close().await;
}

#[cfg(unix)]
#[tokio::test]
async fn nothing_starts_when_the_project_is_not_what_was_read() {
    let stage = Stage::new(STUBBORN).await;
    let shown = RunPlan::Script(ScriptPlan {
        command: "npm run dev".into(),
        script: "serve the garden".into(),
        installs: false,
    });
    // The same command, but the script behind it is another one now.
    stage
        .memory
        .seed("package.json", r#"{"scripts":{"dev":"something else"}}"#);
    stage.press(shown);
    let mut plan = None;
    let message = tokio::time::timeout(DEADLINE, async {
        loop {
            match stage.client.events().recv().await.unwrap() {
                Event::Code(CodeEvent::Error(message)) => return message,
                Event::Code(CodeEvent::LiveOutput { live, .. }) => plan = live.plan,
                _ => {}
            }
        }
    })
    .await
    .expect("it says why nothing started");
    assert!(message.contains("changed"), "{message}");
    let plan = match plan {
        Some(plan) => plan,
        None => stage.until(|live| live.plan.is_some()).await.plan.unwrap(),
    };
    assert!(matches!(plan, RunPlan::Script(plan) if plan.script == "something else"));
    assert!(!stage.project().join("pids").exists());
    stage.close().await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_failed_start_says_why_and_the_next_one_takes_its_terminal() {
    let stage = Stage::new("echo 'sh: 1: vite: not found'; exit 127").await;
    let plan = stage.run().await;
    let failed = |live: &LiveOutput| matches!(phase(live), Some(LivePhase::Failed(_)));
    let first = stage.until(failed).await.run.unwrap();
    let LivePhase::Failed(failure) = &first.phase else {
        unreachable!("it was waited for");
    };
    assert!(failure.reason.contains("(vite)"), "{}", failure.reason);
    assert_eq!(first.console, Some(1), "its terminal stays to be read");
    stage.press(plan);
    let second = stage
        .until(|live| {
            failed(live)
                && live
                    .run
                    .as_ref()
                    .is_some_and(|run| run.number != first.number)
        })
        .await
        .run
        .unwrap();
    assert_eq!(second.console, Some(1));
    stage.close().await;
}

#[cfg(unix)]
#[tokio::test]
async fn nothing_outlives_its_terminal_its_session_or_sovra() {
    let stage = Stage::new(STUBBORN).await;
    let started = |live: &LiveOutput| {
        live.run.as_ref().is_some_and(|run| run.console.is_some()) && live.busy()
    };

    // The person closes its terminal.
    let plan = stage.run().await;
    stage.until(started).await;
    let pids = stage.pids(2).await;
    stage.send(CodeCommand::ConsoleClose {
        session_id: stage.session.id.clone(),
        console: 1,
    });
    let live = stage.until(|live| !live.busy()).await;
    assert_eq!(stopped(&live), Some(Stopped::ByPerson));
    all_gone(&pids).await;

    // The session is archived.
    stage.press(plan.clone());
    stage.until(started).await;
    let pids = stage.pids(4).await;
    stage.send(CodeCommand::Archive {
        session_id: stage.session.id.clone(),
    });
    all_gone(&pids).await;

    // Sovra closes.
    stage.send(CodeCommand::Resume {
        session_id: stage.session.id.clone(),
    });
    tokio::time::timeout(DEADLINE, async {
        while !matches!(
            stage.client.events().recv().await.unwrap(),
            Event::Code(CodeEvent::Opened(_))
        ) {}
    })
    .await
    .expect("the session opens again");
    stage.press(plan);
    stage.until(started).await;
    let pids = stage.pids(6).await;
    let _temp = stage.close().await;
    all_gone(&pids).await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_plain_page_is_shown_without_starting_a_program() {
    let stage = Stage::new(STUBBORN).await;
    stage.memory.seed("index.html", "");
    stage.memory.seed("package.json", "{}");
    std::fs::write(stage.project().join("index.html"), "<h1>Garden</h1>").unwrap();
    assert_eq!(stage.run().await, RunPlan::Page);
    let live = stage.until(running).await;
    let run = live.run.unwrap();
    assert_eq!((run.command.as_deref(), run.console), (None, None));
    assert!(run.can_stop());
    let address = run.address().unwrap().clone();
    let page = client()
        .unwrap()
        .get(address.url())
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(page, "<h1>Garden</h1>");
    assert!(!stage.project().join("pids").exists());

    stage.live(|session_id| LiveCommand::Stop { session_id });
    let live = stage.until(|live| !live.busy()).await;
    assert_eq!(stopped(&live), Some(Stopped::ByPerson));
    tokio::time::timeout(Duration::from_secs(5), async {
        while listens(&address).await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("nothing is served after Stop");
    stage.close().await;
}
