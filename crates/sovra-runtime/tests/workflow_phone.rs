//! A paired phone reads workflows and acts on them, through the real phone
//! control, desk, driver and plans. Only the network between the two is
//! stood in for: a request is handed over as it would be read off the wire.

#![allow(
    clippy::unwrap_used,
    reason = "integration tests fail loudly by design"
)]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use sovra_core::auth::{AuthCommand, AuthEvent};
use sovra_core::group::{ContentHash, DeviceId, PeerAddress, TransportError};
use sovra_core::remote_control::workflows::{PhoneAnswer, PhoneAssumption};
use sovra_core::remote_control::{
    DataQuery, ErrorCode, IncomingRequest, Press, RemoteCommand, RemoteConnection, RemoteEndpoint,
    RemoteEvent, RemoteHandshake, RemoteOperation, RemoteReply, RemoteRequest, RemoteResponse,
    WorkflowOperation,
};
use sovra_core::residency::{PresenceCommand, WindowState};
use sovra_core::workflow_builder::{ASK_AGAIN, BUILD_IT, PlanStanding};
use sovra_core::workflow_desk::{DeskCommand, DeskEvent, PersonAt, Proposer, WorkflowView};
use sovra_core::workflow_runs::WhyWaiting;
use sovra_core::workflows::{
    ActionName, AskKind, AskStep, DefinitionHash, DoStep, Edit, Input, OnExpiry, RunId,
    SequenceRef, Slot, StartTime, Step, StepId, Template, Value as Given, When, Who, WorkflowId,
};
use sovra_core::{Command, Event};
use sovra_runtime::{Client, RemoteConfig};
use tokio::sync::oneshot;

use crate::workflow_chat_tools::{Chat, Says};

const WAIT: Duration = Duration::from_secs(30);
const NAME: &str = "Sam's phone";

// ---------------------------------------------------------------------------
// The network, stood in for
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct Endpoint {
    incoming: async_channel::Receiver<Box<dyn RemoteHandshake>>,
    sender: async_channel::Sender<Box<dyn RemoteHandshake>>,
}

#[derive(Debug)]
struct Connection {
    peer: DeviceId,
    requests: async_channel::Receiver<IncomingRequest>,
}

#[derive(Debug)]
struct Handshake(Arc<Connection>);

#[derive(Debug)]
struct Reply(oneshot::Sender<RemoteResponse>);

#[async_trait::async_trait]
impl RemoteEndpoint for Endpoint {
    fn address(&self) -> PeerAddress {
        PeerAddress {
            device: DeviceId([7; 32]),
            relay: None,
            addrs: vec!["127.0.0.1:1234".into()],
        }
    }
    async fn accept(&self) -> Result<Box<dyn RemoteHandshake>, TransportError> {
        self.incoming
            .recv()
            .await
            .map_err(|_| TransportError::Closed)
    }
    async fn connect(&self, _: &PeerAddress) -> Result<Arc<dyn RemoteConnection>, TransportError> {
        Err(TransportError::Closed)
    }
    async fn close(&self) {
        self.incoming.close();
    }
}

#[async_trait::async_trait]
impl RemoteHandshake for Handshake {
    async fn complete(self: Box<Self>) -> Result<Arc<dyn RemoteConnection>, TransportError> {
        Ok(self.0)
    }
}

#[async_trait::async_trait]
impl RemoteConnection for Connection {
    fn peer(&self) -> DeviceId {
        self.peer
    }
    async fn receive(&self) -> Result<IncomingRequest, TransportError> {
        self.requests
            .recv()
            .await
            .map_err(|_| TransportError::Closed)
    }
    async fn request(&self, _: &RemoteRequest) -> Result<RemoteResponse, TransportError> {
        Err(TransportError::Closed)
    }
    fn revoke(&self) {
        self.close();
    }
    fn close(&self) {
        self.requests.close();
    }
}

#[async_trait::async_trait]
impl RemoteReply for Reply {
    async fn send(self: Box<Self>, response: RemoteResponse) -> Result<(), TransportError> {
        self.0.send(response).map_err(|_| TransportError::Closed)
    }
}

// ---------------------------------------------------------------------------
// The computer and the phone
// ---------------------------------------------------------------------------

struct Computer {
    chat: Chat,
    endpoints: async_channel::Receiver<Arc<Endpoint>>,
    folder: PathBuf,
}

impl Drop for Computer {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

impl Computer {
    /// A computer with a scripted AI, workflows, and phone control. Its window
    /// has not said that it is open.
    async fn start() -> Self {
        Self::start_kept_by(async |remote| Chat::start_beside(true, Some(remote)).await).await
    }

    /// The same, where people have accounts and can sign out.
    async fn start_with_accounts() -> Self {
        Self::start_kept_by(async |remote| Chat::start_with_accounts(Some(remote)).await).await
    }

    async fn start_kept_by(chat: impl AsyncFnOnce(RemoteConfig) -> Chat) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let folder = std::env::temp_dir().join(format!(
            "sovra-workflow-phone-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let (output, endpoints) = async_channel::bounded(8);
        let remote = RemoteConfig {
            directory: folder.clone(),
            qr: Arc::new(|_| Vec::new()),
            transport: Arc::new(move |_| {
                let output = output.clone();
                Box::pin(async move {
                    let (sender, incoming) = async_channel::bounded(16);
                    let endpoint = Arc::new(Endpoint { incoming, sender });
                    output
                        .send(Arc::clone(&endpoint))
                        .await
                        .map_err(|_| "the test is over".to_owned())?;
                    Ok(endpoint as Arc<dyn RemoteEndpoint>)
                })
            }),
        };
        Self {
            chat: chat(remote).await,
            endpoints,
            folder,
        }
    }

    fn client(&self) -> &Client {
        &self.chat.client
    }

    fn window(&self, state: WindowState) {
        self.client()
            .send(Command::Presence(PresenceCommand::Window(state)))
            .unwrap();
    }

    /// Pairs a phone that then says Hello.
    async fn phone(&self) -> Phone {
        self.client()
            .send(Command::RemoteControl(RemoteCommand::Start))
            .unwrap();
        let invited = self
            .chat
            .event(|event| {
                matches!(event, Event::RemoteControl(event) if matches!(
                    &**event, RemoteEvent::State(state) if state.invitation.is_some()
                ))
            })
            .await;
        let Event::RemoteControl(event) = invited else {
            unreachable!()
        };
        let RemoteEvent::State(state) = *event else {
            unreachable!()
        };
        let endpoint = self.endpoints.recv().await.unwrap();
        let mut phone = Phone::dial(endpoint, DeviceId([6; 32])).await;
        let paired = phone
            .call(RemoteOperation::Pair {
                secret: state.invitation.unwrap().secret,
                name: NAME.into(),
            })
            .await;
        assert_eq!(paired, RemoteResponse::Paired {});
        phone.hello().await;
        phone
    }

    /// The person makes a workflow at the computer, step by step.
    async fn workflow(&self, title: &str, steps: Vec<Step>) -> Box<WorkflowView> {
        let made = self
            .desk(DeskCommand::CreateDraft {
                request_id: 1,
                title: title.into(),
                description: String::new(),
                by: Proposer::Person,
                chat: None,
            })
            .await;
        let DeskEvent::Created { view, .. } = made else {
            panic!("the workflow is made: {made:?}")
        };
        let edits = steps
            .into_iter()
            .enumerate()
            .map(|(at, step)| Edit::AddStep {
                at: Slot::new(SequenceRef::Top, at),
                step,
            })
            .collect();
        let changed = self
            .desk(DeskCommand::ApplyEdits {
                id: view.id,
                edits,
                by: Proposer::Person,
                from: PersonAt::ThisComputer,
            })
            .await;
        let DeskEvent::Changed { view, .. } = changed else {
            panic!("the steps are added: {changed:?}")
        };
        view
    }

    /// The same, and it starts by itself every day at eight, once it is on.
    async fn timed(&self, title: &str, steps: Vec<Step>) -> Box<WorkflowView> {
        let made = self.workflow(title, steps).await;
        let timed = self
            .desk(DeskCommand::ApplyEdits {
                id: made.id,
                edits: vec![Edit::SetWhen {
                    when: When::AtATime {
                        cadence: StartTime::Daily { hour: 8, minute: 0 },
                    },
                }],
                by: Proposer::Person,
                from: PersonAt::ThisComputer,
            })
            .await;
        let DeskEvent::Changed { view, .. } = timed else {
            panic!("the time is set: {timed:?}")
        };
        view
    }

    async fn desk(&self, command: DeskCommand) -> DeskEvent {
        self.client().send(Command::WorkflowDesk(command)).unwrap();
        match self
            .chat
            .event(|event| matches!(event, Event::WorkflowDesk(_)))
            .await
        {
            Event::WorkflowDesk(event) => event,
            _ => unreachable!(),
        }
    }
}

struct Phone {
    endpoint: Arc<Endpoint>,
    device: DeviceId,
    requests: async_channel::Sender<IncomingRequest>,
    generation: DeviceId,
    session: DeviceId,
    sequence: u32,
    /// How long it waits before each request. The computer takes no more than
    /// 32 of them in a second.
    waits: Duration,
}

/// The name of one press, a different one for each number.
fn press(number: u32) -> Press {
    Press::new(&format!("{number:032x}")).unwrap()
}

impl Phone {
    async fn dial(endpoint: Arc<Endpoint>, device: DeviceId) -> Self {
        let (requests, incoming) = async_channel::bounded(8);
        endpoint
            .sender
            .send(Box::new(Handshake(Arc::new(Connection {
                peer: device,
                requests: incoming,
            }))))
            .await
            .unwrap();
        Self {
            endpoint,
            device,
            requests,
            generation: DeviceId([0; 32]),
            session: DeviceId([0; 32]),
            sequence: 0,
            waits: Duration::ZERO,
        }
    }

    async fn call(&self, operation: RemoteOperation) -> RemoteResponse {
        // As it is read off the wire, so what is tested is what is sent.
        let request = RemoteRequest {
            version: 1,
            operation,
        };
        let request = serde_json::from_slice(&serde_json::to_vec(&request).unwrap()).unwrap();
        let (reply, response) = oneshot::channel();
        if !self.waits.is_zero() {
            tokio::time::sleep(self.waits).await;
        }
        self.requests
            .send(IncomingRequest {
                request,
                reply: Box::new(Reply(reply)),
            })
            .await
            .unwrap();
        tokio::time::timeout(WAIT, response).await.unwrap().unwrap()
    }

    async fn hello(&mut self) {
        let ready = self.call(RemoteOperation::Hello {}).await;
        let RemoteResponse::Ready {
            generation,
            session,
            features,
            ..
        } = ready
        else {
            panic!("ready: {ready:?}")
        };
        assert_eq!(features, ["workflows", "research"]);
        self.generation = generation;
        self.session = session;
        self.sequence = 0;
    }

    /// The connection is lost and made again.
    async fn comes_back(self) -> Self {
        self.requests.close();
        let mut again = Self::dial(Arc::clone(&self.endpoint), self.device).await;
        again.hello().await;
        again
    }

    async fn ask(&mut self, query: DataQuery) -> Value {
        self.sequence += 1;
        let answered = self
            .call(RemoteOperation::Data {
                generation: self.generation,
                session: self.session,
                sequence: self.sequence,
                query,
            })
            .await;
        match answered {
            RemoteResponse::Result { value } => value,
            other => panic!("an answer: {other:?}"),
        }
    }

    /// Reads until `look` finds what it looks for.
    async fn until(&mut self, query: DataQuery, look: impl Fn(&Value) -> bool) -> Value {
        tokio::time::timeout(WAIT, async {
            loop {
                let value = self.ask(query.clone()).await;
                if look(&value) {
                    return value;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("it comes to that in time")
    }

    async fn send(&mut self, press: Press, request: WorkflowOperation) -> RemoteResponse {
        self.sequence += 1;
        self.call(RemoteOperation::Workflow {
            generation: self.generation,
            session: self.session,
            sequence: self.sequence,
            press,
            request: Box::new(request),
        })
        .await
    }

    async fn does(&mut self, number: u32, request: WorkflowOperation) -> Value {
        match self.send(press(number), request).await {
            RemoteResponse::Result { value } => value,
            other => panic!("an outcome: {other:?}"),
        }
    }

    async fn workflow(&mut self, id: &WorkflowId) -> Value {
        let page = self
            .ask(DataQuery::Workflow {
                id: id.as_str().into(),
                view: None,
            })
            .await;
        page["workflow"].clone()
    }

    /// Turns on a workflow that starts by itself.
    async fn turns_on(&mut self, number: u32, view: &WorkflowView) {
        let on = self
            .does(
                number,
                WorkflowOperation::TurnOn {
                    id: view.id.clone(),
                    seen: view.hash,
                    confirmed: false,
                },
            )
            .await;
        assert_eq!(on["outcome"], "done", "{on}");
    }
}

fn say(id: &str) -> Step {
    Step::Do(DoStep {
        id: StepId::from(id),
        action: ActionName::from("chat.say"),
        connection: None,
        inputs: [("text".to_owned(), Input::Value(Given::text("Good morning")))].into(),
    })
}

fn ask(id: &str) -> Step {
    Step::AskMeFirst(AskStep {
        id: StepId::from(id),
        question: Template::plain("Shall I say it?"),
        answer: AskKind::Approval,
        who: vec![Who::Me],
        expires_after_ms: 1_800_000,
        on_expiry: OnExpiry::Refuse,
    })
}

fn run_now(view: &WorkflowView) -> WorkflowOperation {
    WorkflowOperation::Run {
        id: view.id.clone(),
        seen: view.hash,
        confirmed: false,
    }
}

/// The same, with a yes to whatever was asked about it.
fn run_anyway(view: &WorkflowView) -> WorkflowOperation {
    WorkflowOperation::Run {
        id: view.id.clone(),
        seen: view.hash,
        confirmed: true,
    }
}

fn questions() -> DataQuery {
    DataQuery::WorkflowQuestions { view: None }
}

fn runs(view: &WorkflowView) -> DataQuery {
    DataQuery::WorkflowRuns {
        id: view.id.as_str().into(),
        after: None,
        limit: None,
        view: None,
    }
}

// ---------------------------------------------------------------------------
// Nobody is signed in
// ---------------------------------------------------------------------------

/// Whatever a phone asks about workflows is behind the same gate as the rest
/// of Sovra: while nobody is signed in it is told that, and nothing else. A
/// chat on the computer builds nothing either, and says why.
#[tokio::test]
async fn while_nobody_is_signed_in_neither_a_phone_nor_a_chat_reaches_a_workflow() {
    let computer = Computer::start_with_accounts().await;
    let auth = |command| computer.client().send(Command::Auth(command)).unwrap();
    auth(AuthCommand::CreateAccount {
        email: "sam@example.com".into(),
        password: "a password of Sam's".into(),
        full_name: "Sam".into(),
    });
    let signed_in = |event: &Event| matches!(event, Event::Auth(AuthEvent::SignedIn { .. }));
    computer.chat.event(signed_in).await;
    let view = computer
        .workflow("Morning note", vec![ask("ask"), say("say")])
        .await;
    let mut phone = computer.phone().await;
    let opened = DataQuery::Workflow {
        id: view.id.as_str().into(),
        view: None,
    };
    phone
        .until(DataQuery::Workflows { view: None }, |page| {
            page["runs"]["state"] == "ready"
        })
        .await;
    let ran = phone.does(1, run_now(&view)).await;
    assert_eq!(ran["outcome"], "done", "{ran}");
    let run = ran["run"].as_str().unwrap().to_owned();
    let asked = phone
        .until(questions(), |page| {
            page["questions"]
                .as_array()
                .is_some_and(|questions| !questions.is_empty())
        })
        .await;
    let question = asked["questions"][0].clone();
    let yes = || WorkflowOperation::Answer {
        question: question["question"].as_str().unwrap().into(),
        content: ContentHash::from_hex(question["content"].as_str().unwrap()).unwrap(),
        answer: PhoneAnswer::Yes {},
    };

    auth(AuthCommand::SignOut);
    computer
        .chat
        .event(|event| matches!(event, Event::Auth(AuthEvent::SignedOut)))
        .await;
    let of_the_run = DataQuery::WorkflowRun {
        run: run.clone(),
        view: None,
    };
    let refused = |response: RemoteResponse| {
        let RemoteResponse::Error { code, message, .. } = &response else {
            panic!("a workflow was reached: {response:?}")
        };
        assert_eq!(*code, ErrorCode::Disabled);
        assert_eq!(message, "Sovra is locked on this computer.");
    };
    for query in [
        DataQuery::Workflows { view: None },
        opened.clone(),
        questions(),
        runs(&view),
        of_the_run.clone(),
    ] {
        phone.sequence += 1;
        refused(
            phone
                .call(RemoteOperation::Data {
                    generation: phone.generation,
                    session: phone.session,
                    sequence: phone.sequence,
                    query,
                })
                .await,
        );
    }
    for (number, act) in [(2, run_now(&view)), (3, yes())] {
        refused(phone.send(press(number), act).await);
    }
    let told = computer
        .chat
        .person_says(
            "chat-1",
            "What do my workflows do?",
            vec![
                Says::Call("workflow_list", json!({})),
                Says::Call("workflow_read", json!({"workflow": view.id.as_str()})),
            ],
        )
        .await;
    let words = WhyWaiting::SignedOut.words();
    assert_eq!(told.len(), 2, "{told:?}");
    for told in told.iter().map(ToString::to_string) {
        assert!(told.contains(words), "the helper is told why: {told}");
        assert!(!told.contains("Morning note"), "{told}");
    }

    // Signed in again, everything is as it was: the question waits, nothing
    // that was pressed meanwhile has counted, and no second workflow is there.
    auth(AuthCommand::SignIn {
        email: "sam@example.com".into(),
        password: "a password of Sam's".into(),
    });
    computer.chat.event(signed_in).await;
    let mut phone = phone.comes_back().await;
    let list = phone
        .until(DataQuery::Workflows { view: None }, |page| {
            page["runs"]["state"] == "ready"
        })
        .await;
    assert_eq!(list["workflows"].as_array().unwrap().len(), 1, "{list}");
    let still = phone
        .until(questions(), |page| {
            page["questions"]
                .as_array()
                .is_some_and(|questions| !questions.is_empty())
        })
        .await;
    assert_eq!(still["questions"][0]["question"], question["question"]);
    assert_eq!(phone.does(4, yes()).await["outcome"], "done");
    phone
        .until(of_the_run, |page| page["run"]["in_progress"] == false)
        .await;
}

// ---------------------------------------------------------------------------
// The whole way, with the window closed
// ---------------------------------------------------------------------------

/// The attack: more that is new than a phone shows, so that a person would say yes to
/// what they never saw. Whatever the phone says, nothing is agreed to from there.
#[tokio::test]
async fn a_yes_from_a_phone_to_more_than_it_can_show_is_refused() {
    let computer = Computer::start().await;
    computer.window(WindowState::Closed);
    let reads = |at: usize| {
        let inputs = [
            ("folder", "/home/sam/Letters".to_owned()),
            ("file", format!("{} {at}.txt", "a letter ".repeat(20))),
        ];
        Step::Do(DoStep {
            id: StepId::from(format!("read-{at}").as_str()),
            action: ActionName::from("files.read_text"),
            connection: None,
            inputs: inputs
                .map(|(name, words)| (name.to_owned(), Input::Value(Given::text(words))))
                .into(),
        })
    };
    let view = computer
        .timed("Read my letters", (0..20).map(reads).collect())
        .await;
    let mut phone = computer.phone().await;
    phone
        .until(DataQuery::Workflows { view: None }, |page| {
            page["runs"]["state"] == "ready"
        })
        .await;
    let page = phone.workflow(&view.id).await;
    let too_long =
        "What is new in it is too long for a phone. Read all of it on your computer first.";
    assert_eq!(page["run"]["can"], false);
    assert_eq!(page["run"]["reason"], too_long);
    assert_eq!(page["run"]["ask"], Value::Null);
    assert_eq!(page["turn_on"]["ask"], Value::Null);

    let turn_on = |confirmed: bool| WorkflowOperation::TurnOn {
        id: view.id.clone(),
        seen: view.hash,
        confirmed,
    };
    for (number, act) in [(1, run_now(&view)), (2, run_anyway(&view))] {
        let refused = phone.does(number, act).await;
        assert_eq!(refused["kind"], "not_ready", "{refused}");
        assert_eq!(refused["reason"], too_long);
    }
    for (number, act) in [(3, turn_on(false)), (4, turn_on(true))] {
        let refused = phone.does(number, act).await;
        assert_eq!(refused["kind"], "not_ready", "{refused}");
        assert_eq!(refused["to_fix"], json!([too_long]));
    }
    // Nor does a yes to what it was before, which was short enough to show.
    let before = WorkflowOperation::Run {
        id: view.id.clone(),
        seen: DefinitionHash(ContentHash([1; 32])),
        confirmed: true,
    };
    let refused = phone.does(5, before).await;
    assert_eq!(refused["kind"], "changed", "{refused}");
    let page = phone.workflow(&view.id).await;
    assert_eq!(page["on"], false);
    assert_eq!(page["in_use"], Value::Null, "nothing was agreed to");
}

#[tokio::test]
async fn a_phone_tries_turns_on_runs_and_answers_with_the_window_closed() {
    let computer = Computer::start().await;
    computer.window(WindowState::Closed);
    let view = computer
        .timed("Good morning", vec![ask("ask"), say("say")])
        .await;
    let mut phone = computer.phone().await;

    let list = phone
        .until(DataQuery::Workflows { view: None }, |page| {
            page["runs"]["state"] == "ready"
        })
        .await;
    assert_eq!(
        list["workflows"][0]["name"],
        json!({"quoted": "Good morning"})
    );
    assert_eq!(list["workflows"][0]["next"]["kind"], "turn_on");
    // Nothing changed, so nothing is sent again.
    let same = phone
        .ask(DataQuery::Workflows {
            view: list["view"].as_str().map(str::to_owned),
        })
        .await;
    assert_eq!(same, json!({"unchanged": true, "view": list["view"]}));

    let turn_on = || WorkflowOperation::TurnOn {
        id: view.id.clone(),
        seen: view.hash,
        confirmed: false,
    };

    // A question of the try is answered like any, and is marked as one.
    let tried = phone
        .does(
            2,
            WorkflowOperation::Try {
                id: view.id.clone(),
                seen: view.hash,
            },
        )
        .await;
    assert_eq!(tried["outcome"], "done", "{tried}");
    let open = phone
        .until(questions(), |page| page["questions"][0].is_object())
        .await;
    let question = &open["questions"][0];
    assert_eq!(question["simulated"], true);
    assert_eq!(question["asks"], json!({"quoted": "Shall I say it?"}));
    assert_eq!(question["run"], tried["run"]);
    let yes = |question: &Value| WorkflowOperation::Answer {
        question: question["question"].as_str().unwrap().into(),
        content: ContentHash::from_hex(question["content"].as_str().unwrap()).unwrap(),
        answer: PhoneAnswer::Yes {},
    };
    let answered = phone.does(3, yes(question)).await;
    assert_eq!(answered["outcome"], "done", "{answered}");
    phone
        .until(
            DataQuery::Workflow {
                id: view.id.as_str().into(),
                view: None,
            },
            |page| page["workflow"]["tried"]["worked"] == true,
        )
        .await;

    // Turned on from the phone, and written down as done there.
    let on = phone.does(4, turn_on()).await;
    assert_eq!(on["outcome"], "done", "{on}");
    let shown = phone.workflow(&view.id).await;
    assert_eq!(shown["on"], true);
    assert_eq!(
        shown["in_use"]["words"],
        "You said yes to it, from \"Sam's phone\"."
    );
    // The computer's own screens show it too.
    let Event::WorkflowDesk(DeskEvent::TurnedOn { view: opened }) = computer
        .chat
        .event(|event| matches!(event, Event::WorkflowDesk(DeskEvent::TurnedOn { .. })))
        .await
    else {
        unreachable!()
    };
    assert_eq!(
        opened.in_use.unwrap().by,
        PersonAt::Phone {
            device: NAME.into()
        }
    );
    assert_eq!(phone.does(5, turn_on()).await["kind"], "already_on");

    // A real run, its question, and its end. It starts by itself at its time,
    // so a run now is asked about first.
    assert_eq!(phone.does(1, run_now(&view)).await["kind"], "confirm");
    let ran = phone.does(6, run_anyway(&view)).await;
    assert_eq!(ran["outcome"], "done", "{ran}");
    let open = phone
        .until(questions(), |page| page["questions"][0].is_object())
        .await;
    let question = open["questions"][0].clone();
    assert_eq!(question["simulated"], false);
    assert!(
        question["about"]["text"]
            .as_str()
            .is_some_and(|text| text.contains("Good morning"))
    );
    let mut other = yes(&question);
    if let WorkflowOperation::Answer { content, .. } = &mut other {
        *content = ContentHash([9; 32]);
    }
    assert_eq!(phone.does(7, other).await["kind"], "changed");
    assert_eq!(phone.does(8, yes(&question)).await["outcome"], "done");
    assert_eq!(phone.does(9, yes(&question)).await["kind"], "gone");
    let run = ran["run"].as_str().unwrap().to_owned();
    let ended = phone
        .until(DataQuery::WorkflowRun { run, view: None }, |page| {
            page["run"]["in_progress"] == false
        })
        .await;
    assert_eq!(
        ended["run"]["started"],
        "You started it, from \"Sam's phone\"."
    );
    assert_eq!(ended["run"]["same_as_now"], true);
    assert_eq!(ended["run"]["steps"][1]["state"], "done");
    let page = phone.ask(runs(&view)).await;
    let simulated: Vec<bool> = page["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|run| run["simulated"] == true)
        .collect();
    assert_eq!(simulated, [false, true], "the newest first");
}

// ---------------------------------------------------------------------------
// One press
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_phone_is_told_when_a_workflow_with_a_set_time_starts_next() {
    let computer = Computer::start().await;
    let mut phone = computer.phone().await;
    let by_hand = computer.workflow("By hand", vec![say("one")]).await;
    let timed = computer.timed("Every morning", vec![say("one")]).await;
    assert_eq!(phone.workflow(&timed.id).await.get("next_start"), None);
    phone.turns_on(3, &timed).await;

    let one = |id: &WorkflowId| DataQuery::Workflow {
        id: id.as_str().into(),
        view: None,
    };
    let page = phone
        .until(one(&timed.id), |page| {
            page["workflow"].get("next_start").is_some()
        })
        .await;
    let next = &page["workflow"]["next_start"];
    let words = next.as_str().unwrap();
    assert!(
        words.starts_with("Next: ") && words.ends_with(" at 8:00."),
        "{words}"
    );
    let list = phone.ask(DataQuery::Workflows { view: None }).await;
    let said_of = |id: &WorkflowId| {
        let rows = list["workflows"].as_array().unwrap();
        let row = rows.iter().find(|row| row["id"] == id.as_str()).unwrap();
        row.get("next_start")
    };
    assert_eq!(said_of(&timed.id), Some(next));
    assert_eq!(said_of(&by_hand.id), None);

    let off = WorkflowOperation::TurnOff {
        id: timed.id.clone(),
    };
    assert_eq!(phone.does(5, off).await["outcome"], "done");
    phone
        .until(one(&timed.id), |page| {
            page["workflow"].get("next_start").is_none()
        })
        .await;
}

#[tokio::test]
async fn one_press_is_done_once_however_often_it_is_sent() {
    let computer = Computer::start().await;
    let view = computer.timed("Good morning", vec![say("say")]).await;
    let mut phone = computer.phone().await;
    phone
        .until(DataQuery::Workflows { view: None }, |page| {
            page["runs"]["state"] == "ready"
        })
        .await;
    phone.turns_on(1, &view).await;

    let first = phone.does(10, run_anyway(&view)).await;
    assert_eq!(first["again"], false);
    let second = phone.does(10, run_anyway(&view)).await;
    assert_eq!(second["again"], true);
    // The connection was lost and the person presses Try again.
    let mut phone = phone.comes_back().await;
    let third = phone.does(10, run_anyway(&view)).await;
    for again in [&second, &third] {
        assert_eq!(again["outcome"], "done");
        assert_eq!(again["run"], first["run"]);
        assert_eq!(again["words"], first["words"]);
    }
    let page = phone.ask(runs(&view)).await;
    assert_eq!(page["runs"].as_array().map(Vec::len), Some(1), "one run");

    // The same name for something else is refused, and does nothing.
    let off = WorkflowOperation::TurnOff {
        id: view.id.clone(),
    };
    assert_eq!(phone.does(10, off.clone()).await["kind"], "press_used");
    assert_eq!(phone.workflow(&view.id).await["on"], true);
    assert_eq!(phone.does(11, off).await["outcome"], "done");
    assert_eq!(phone.workflow(&view.id).await["on"], false);

    // A refusal is an answer too, and is given again and not judged again.
    let refused = phone.does(12, run_now(&view)).await;
    assert_eq!(refused["kind"], "confirm");
    let again = phone.does(12, run_now(&view)).await;
    assert_eq!(
        (&again["kind"], &again["again"]),
        (&json!("confirm"), &json!(true))
    );
}

#[tokio::test]
async fn what_a_phone_was_not_looking_at_is_not_acted_on() {
    let computer = Computer::start().await;
    let view = computer.workflow("Good morning", vec![say("say")]).await;
    let mut phone = computer.phone().await;
    phone
        .until(DataQuery::Workflows { view: None }, |page| {
            page["runs"]["state"] == "ready"
        })
        .await;
    let older = DefinitionHash(ContentHash([1; 32]));
    for (number, act) in [
        (
            1,
            WorkflowOperation::Try {
                id: view.id.clone(),
                seen: older,
            },
        ),
        (
            2,
            WorkflowOperation::TurnOn {
                id: view.id.clone(),
                seen: older,
                confirmed: true,
            },
        ),
    ] {
        let refused = phone.does(number, act).await;
        assert_eq!(refused["kind"], "changed", "{refused}");
    }
    // Run is refused before anything else is looked at.
    let run = WorkflowOperation::Run {
        id: view.id.clone(),
        seen: older,
        confirmed: true,
    };
    let refused = phone.does(3, run).await;
    assert_eq!(refused["kind"], "changed", "{refused}");
    assert_eq!(
        refused["reason"],
        "This changed since you last looked at it. Look at it again, then decide."
    );
    // What is not there says so, and nothing else happens.
    let nowhere = WorkflowId::from("art-0-0");
    for (number, act) in [
        (
            31,
            WorkflowOperation::TurnOff {
                id: nowhere.clone(),
            },
        ),
        (
            32,
            WorkflowOperation::TurnOn {
                id: nowhere.clone(),
                seen: older,
                confirmed: true,
            },
        ),
        (
            33,
            WorkflowOperation::Try {
                id: nowhere.clone(),
                seen: older,
            },
        ),
        (
            34,
            WorkflowOperation::Run {
                id: nowhere.clone(),
                seen: older,
                confirmed: true,
            },
        ),
    ] {
        let gone = phone.does(number, act).await;
        assert_eq!(gone["kind"], "gone", "{number}: {gone}");
    }
    assert_eq!(
        phone.workflow(&WorkflowId::from("art-0-0")).await,
        Value::Null
    );
    let run = DataQuery::WorkflowRun {
        run: "run-nowhere".into(),
        view: None,
    };
    assert!(phone.ask(run).await["gone"].is_string());

    // Letting workflows run again ends the stop that was read, and no other.
    let stop = WorkflowOperation::StopEverything {};
    assert_eq!(phone.does(4, stop.clone()).await["outcome"], "done");
    let stopped = phone
        .until(DataQuery::Workflows { view: None }, |page| {
            page["overall"]["stopped"].is_object()
        })
        .await;
    let first = stopped["overall"]["stopped"].clone();
    assert!(
        first["words"]
            .as_str()
            .is_some_and(|words| words.ends_with("You stopped them, from \"Sam's phone\"."))
    );
    let again = |stop: &Value| WorkflowOperation::LetRunAgain {
        stop: stop["stop"].as_str().unwrap().into(),
    };
    assert_eq!(phone.does(5, again(&first)).await["outcome"], "done");
    assert_eq!(phone.does(6, stop).await["outcome"], "done");
    assert_eq!(phone.does(7, again(&first)).await["kind"], "changed");
    let still = phone.ask(DataQuery::Workflows { view: None }).await;
    assert!(still["overall"]["stopped"].is_object());
}

#[tokio::test]
async fn a_stranger_and_an_old_request_reach_nothing() {
    let computer = Computer::start().await;
    let view = computer.workflow("Good morning", vec![say("say")]).await;
    let mut phone = computer.phone().await;
    let off = || WorkflowOperation::TurnOff {
        id: view.id.clone(),
    };
    let stranger = Phone::dial(Arc::clone(&phone.endpoint), DeviceId([5; 32])).await;
    let as_the_phone = |sequence| RemoteOperation::Workflow {
        generation: phone.generation,
        session: phone.session,
        sequence,
        press: press(1),
        request: Box::new(off()),
    };
    assert!(matches!(
        stranger.call(as_the_phone(1)).await,
        RemoteResponse::Error {
            code: ErrorCode::NotPaired,
            ..
        }
    ));
    assert!(matches!(
        phone.call(as_the_phone(9)).await,
        RemoteResponse::Error {
            code: ErrorCode::StaleSession,
            ..
        }
    ));
    assert_eq!(phone.workflow(&view.id).await["on"], false);
}

// ---------------------------------------------------------------------------
// The plan
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_plan_is_approved_from_a_phone_only_while_the_window_is_open() {
    const CHAT: &str = "a-chat";
    let computer = Computer::start().await;
    computer.window(WindowState::Closed);
    let mut phone = computer.phone().await;
    computer
        .chat
        .person_says(
            CHAT,
            &format!("Say good morning to me every day. {ASK_AGAIN}"),
            vec![Says::Call(
                "workflow_plan",
                json!({
                    "lines": ["Every morning", "Say good morning", "Stop"],
                    "assumptions": ["Morning is nine", "In this chat"]
                }),
            )],
        )
        .await;
    let plan = computer.chat.plan_in(CHAT);
    let approve = |assumptions| WorkflowOperation::ApprovePlan {
        chat: CHAT.into(),
        plan: plan.clone(),
        assumptions,
    };
    let left = vec![
        PhoneAssumption::Changed {
            to: "Morning is eight".into(),
        },
        PhoneAssumption::TakenOut {},
    ];

    // The window is closed: nothing is approved, and the press is not used up.
    let closed = phone.send(press(1), approve(left.clone())).await;
    let RemoteResponse::Error { code, detail, .. } = closed else {
        panic!("the window is closed: {closed:?}")
    };
    assert_eq!(code, ErrorCode::Disabled);
    assert!(detail.is_some_and(|detail| detail.window_closed));

    computer.window(WindowState::Open);
    // One answer for each assumption, or it is no approval.
    let short = tokio::time::timeout(WAIT, async {
        loop {
            match phone
                .send(press(1), approve(vec![PhoneAssumption::ItWas {}]))
                .await
            {
                RemoteResponse::Error {
                    code: ErrorCode::Disabled,
                    ..
                } => tokio::time::sleep(Duration::from_millis(20)).await,
                other => return other,
            }
        }
    })
    .await
    .unwrap();
    assert!(matches!(
        short,
        RemoteResponse::Error {
            code: ErrorCode::InvalidRequest,
            ..
        }
    ));
    let approved = phone.does(1, approve(left)).await;
    assert_eq!(approved["outcome"], "done", "{approved}");
    let told = computer
        .chat
        .event(|event| {
            matches!(event, Event::WorkflowPlan(told) if told.standing == PlanStanding::Approved)
        })
        .await;
    let Event::WorkflowPlan(told) = told else {
        unreachable!()
    };
    assert_eq!(told.plan, plan);
    assert_eq!(
        told.assumptions,
        Some(vec!["Morning is eight".to_owned()]),
        "as the person left them on the phone"
    );

    // The window sends the helper on, and it builds what was approved.
    let made = computer
        .chat
        .person_says(
            CHAT,
            BUILD_IT,
            vec![
                Says::Call("workflow_edit", json!({"name": "Good morning"})),
                Says::Words("It is made."),
            ],
        )
        .await;
    assert_eq!(made[0]["result"], "applied", "{}", made[0]);
    let list = phone.ask(DataQuery::Workflows { view: None }).await;
    assert_eq!(list["workflows"].as_array().map(Vec::len), Some(1));

    // A test run would read a folder nobody said yes to. The phone says why it
    // cannot start one yet, and one that is sent all the same is refused.
    let folder = crate::workflow_chat_tools::folder("Private");
    let id = made[0]["workflow"].as_str().unwrap().to_owned();
    computer
        .chat
        .person_says(
            CHAT,
            "Say how many letters I have.",
            vec![
                Says::Call(
                    "workflow_edit",
                    json!({"workflow": &id, "edits": [{"add_step": {
                        "at": {"sequence": "top", "index": 0},
                        "step": {"do": {"id": "list", "action": "files.list", "inputs": {
                            "folder": {"value": {"text": &folder}}
                        }}}
                    }}]}),
                ),
                Says::Words("It looks there now."),
            ],
        )
        .await;
    let query = DataQuery::Workflow {
        id: id.clone(),
        view: None,
    };
    let page = phone.ask(query.clone()).await;
    let shown = &page["workflow"];
    assert_eq!(shown["try"]["can"], false);
    let why = format!(
        "This test run will: List the files in {}. Say yes to that on your computer first.",
        sovra_core::workflows::in_quotes(&folder)
    );
    assert_eq!(shown["try"]["reason"], why);
    let seen: DefinitionHash = serde_json::from_value(shown["hash"].clone()).unwrap();
    let try_it = || WorkflowOperation::Try {
        id: WorkflowId::from(id.as_str()),
        seen,
    };
    let refused = phone.does(4, try_it()).await;
    assert_eq!(
        (&refused["outcome"], &refused["kind"], &refused["reason"]),
        (&json!("refused"), &json!("confirm"), &json!(why))
    );
    // The person says yes on the computer.
    let yes = computer
        .desk(DeskCommand::LetTryRead {
            id: WorkflowId::from(id.as_str()),
            seen,
        })
        .await;
    assert!(matches!(yes, DeskEvent::TryAllowed { .. }), "{yes:?}");
    assert_eq!(phone.ask(query).await["workflow"]["try"]["can"], true);
    assert_eq!(phone.does(5, try_it()).await["outcome"], "done");

    // It has been answered: neither answer is taken any more.
    let decline = WorkflowOperation::DeclinePlan {
        chat: CHAT.into(),
        plan,
    };
    assert_eq!(phone.does(3, decline).await["kind"], "gone");
}

/// A phone cannot connect an app, so it is told where that is done, and the plan stays.
#[tokio::test]
async fn a_plan_that_needs_an_app_is_not_approved_from_a_phone_before_the_app_is_there() {
    const CHAT: &str = "a-chat";
    let computer = Computer::start().await;
    computer.window(WindowState::Open);
    let mut phone = computer.phone().await;
    let planned = vec![
        Says::Call(
            "workflow_plan",
            json!({"lines": ["Every Monday", "Look in your Notion", "Tell you"]}),
        ),
        Says::Words("The plan is on the card."),
    ];
    computer
        .chat
        .person_says(CHAT, "Every Monday check my Notion and tell me.", planned)
        .await;
    let approve = || WorkflowOperation::ApprovePlan {
        chat: CHAT.into(),
        plan: computer.chat.plan_in(CHAT),
        assumptions: Vec::new(),
    };
    let refused = tokio::time::timeout(WAIT, async {
        loop {
            match phone.send(press(1), approve()).await {
                // The window has not been noticed yet.
                RemoteResponse::Error {
                    code: ErrorCode::Disabled,
                    ..
                } => tokio::time::sleep(Duration::from_millis(20)).await,
                RemoteResponse::Result { value } => return value,
                other => panic!("an outcome: {other:?}"),
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(
        (&refused["outcome"], &refused["reason"]),
        (
            &json!("refused"),
            &json!(
                "Build it waits until Notion is connected. You can do that on the plan's card in \
                 Sovra on your computer."
            )
        )
    );
    assert_eq!(computer.chat.workflows().await, Vec::new());
}

#[tokio::test]
async fn a_plan_is_put_aside_from_a_phone_with_the_window_closed() {
    const CHAT: &str = "a-chat";
    let computer = Computer::start().await;
    computer.window(WindowState::Closed);
    let mut phone = computer.phone().await;
    computer
        .chat
        .person_says(
            CHAT,
            &format!("Say good morning to me every day. {ASK_AGAIN}"),
            vec![Says::Call(
                "workflow_plan",
                json!({"lines": ["Every morning", "Say good morning", "Stop"]}),
            )],
        )
        .await;
    let decline = || WorkflowOperation::DeclinePlan {
        chat: CHAT.into(),
        plan: computer.chat.plan_in(CHAT),
    };
    assert_eq!(phone.does(1, decline()).await["outcome"], "done");
    // Put aside once more, it is as it was.
    assert_eq!(phone.does(2, decline()).await["outcome"], "done");
    let refused = computer
        .chat
        .person_says(
            CHAT,
            BUILD_IT,
            vec![
                Says::Call("workflow_create", json!({"name": "Good morning"})),
                Says::Words("You put it aside."),
            ],
        )
        .await;
    assert!(refused[0].to_string().contains("not found"), "{refused:?}");
    assert_eq!(computer.chat.workflows().await, Vec::new());
}

// ---------------------------------------------------------------------------
// How long a look takes
// ---------------------------------------------------------------------------

/// What a phone that looks every second or two costs the computer, with a
/// hundred workflows and a thousand runs. Not run with the others: it says
/// numbers instead of yes or no, and takes some minutes.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "says how long things take on this computer"]
async fn how_long_a_look_of_the_phone_takes() {
    /// What the phone asks, given the view it holds already.
    type Look<'a> = Box<dyn Fn(Option<String>) -> DataQuery + 'a>;
    const WORKFLOWS: usize = 100;
    const RUNS_EACH: usize = 9;
    let computer = Computer::start().await;
    let mut phone = computer.phone().await;
    let pace = Duration::from_millis(35);
    phone.waits = pace;
    let mut number = 1;
    let mut made = Vec::new();
    for index in 0..WORKFLOWS {
        let steps = (0..5).map(|step| say(&format!("say-{step}"))).collect();
        let view = computer.workflow(&format!("Papers {index}"), steps).await;
        made.push(view);
    }
    let asks = computer
        .workflow("Asks first", vec![ask("ask"), say("say")])
        .await;
    for _ in 0..RUNS_EACH {
        for view in &made {
            let ran = phone.does(number, run_now(view)).await;
            assert_eq!(ran["outcome"], "done", "{ran}");
            number += 1;
        }
        phone
            .until(DataQuery::Workflows { view: None }, |page| {
                page["overall"]["running"] == 0
            })
            .await;
    }
    // One try waits for the person while the phone looks.
    let tried = phone
        .does(
            number,
            WorkflowOperation::Try {
                id: asks.id.clone(),
                seen: asks.hash,
            },
        )
        .await;
    let waits = RunId::from(tried["run"].as_str().unwrap());
    phone
        .until(DataQuery::Workflows { view: None }, |page| {
            page["overall"]["running"] == 1 && page["overall"]["questions"] == 1
        })
        .await;

    let last = made.last().unwrap();
    let page = phone.ask(runs(last)).await;
    let run = RunId::from(page["runs"][0]["run"].as_str().unwrap());
    let looks: [(&str, Look<'_>); 5] = [
        ("Workflows", Box::new(|view| DataQuery::Workflows { view })),
        (
            "Workflow",
            Box::new(|view| DataQuery::Workflow {
                id: last.id.as_str().into(),
                view,
            }),
        ),
        (
            "WorkflowRun",
            Box::new(|view| DataQuery::WorkflowRun {
                run: run.as_str().into(),
                view,
            }),
        ),
        (
            "WorkflowRun that waits",
            Box::new(|view| DataQuery::WorkflowRun {
                run: waits.as_str().into(),
                view,
            }),
        ),
        (
            "WorkflowQuestions",
            Box::new(|view| DataQuery::WorkflowQuestions { view }),
        ),
    ];
    for (name, query) in looks {
        let first = phone.ask(query(None)).await;
        let view = first["view"].as_str().unwrap().to_owned();
        for held in [None, Some(view)] {
            let mut times = Vec::new();
            let mut bytes = 0;
            for _ in 0..41 {
                phone.waits = Duration::ZERO;
                tokio::time::sleep(pace).await;
                let began = std::time::Instant::now();
                let answer = phone.ask(query(held.clone())).await;
                times.push(began.elapsed());
                bytes = answer.to_string().len();
            }
            times.sort();
            println!(
                "{WORKFLOWS} workflows, {} runs: {name:<24} {:<14} {:>8.2} ms at best {:>8.2} ms in the middle {bytes:>8} bytes",
                WORKFLOWS * (RUNS_EACH + 1),
                if held.is_some() {
                    "nothing new"
                } else {
                    "in full"
                },
                times[0].as_secs_f64() * 1_000.0,
                times[times.len() / 2].as_secs_f64() * 1_000.0,
            );
        }
    }
}
