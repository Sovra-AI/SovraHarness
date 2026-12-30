import sys; sys.path.insert(0,'/home/shaun/.cache/wf-main')
from lib import sub
T='crates/sovra-runtime/tests/workflow_chat_tools.rs'
sub(T,[
('''        let workflows = crate::workflow_desk::something_to_try_with();
        Self::start_on(tools, remote_control, workflows, None).await
    }
''','''        let workflows = crate::workflow_desk::something_to_try_with();
        Self::start_on(tools, remote_control, workflows, None, None).await
    }

    /// [`Self::start_beside`], on a computer where people have accounts.
    pub(crate) async fn start_with_accounts(
        remote_control: Option<sovra_runtime::RemoteConfig>,
    ) -> Self {
        let workflows = crate::workflow_desk::something_to_try_with();
        let accounts = crate::signup::nobody_yet();
        Self::start_on(true, remote_control, workflows, None, Some(accounts)).await
    }
'''),
('''        Self::start_on(true, None, workflows, Some(terminal)).await
''','''        Self::start_on(true, None, workflows, Some(terminal), None).await
'''),
('''        Self::start_on(true, None, workflows, None).await
''','''        Self::start_on(true, None, workflows, None, None).await
'''),
('''        terminal: Option<sovra_runtime::TerminalConfig>,
    ) -> Self {
        let script''','''        terminal: Option<sovra_runtime::TerminalConfig>,
        accounts: Option<sovra_runtime::MemoryFactory>,
    ) -> Self {
        let script'''),
('''        Self::start_at(ai, script, remote_control, workflows, terminal).await
''','''        Self::start_at(ai, script, remote_control, workflows, terminal, accounts).await
'''),
('''        Self::start_at(ai, Arc::default(), None, workflows, None).await
''','''        Self::start_at(ai, Arc::default(), None, workflows, None, None).await
'''),
('''        terminal: Option<sovra_runtime::TerminalConfig>,
    ) -> Self {
        static NEXT''','''        terminal: Option<sovra_runtime::TerminalConfig>,
        accounts: Option<sovra_runtime::MemoryFactory>,
    ) -> Self {
        static NEXT'''),
('''                remote_control,
                terminal,
                ..sovra_runtime::RuntimeServices::default()
''','''                remote_control,
                terminal,
                memory: accounts,
                ..sovra_runtime::RuntimeServices::default()
'''),
])
sub('crates/sovra-runtime/tests/signup.rs',[
('''#[async_trait::async_trait]
impl MemoryStore for AuthMemory {
''','''/// A database that keeps accounts and nothing else, with none in it yet, for a
/// test of what happens when somebody signs in or out.
pub(crate) fn nobody_yet() -> sovra_runtime::MemoryFactory {
    let store: Arc<dyn MemoryStore> = Arc::new(AuthMemory::holding(Mutex::default()));
    Box::new(move || Box::pin(async move { Ok(store) }))
}

#[async_trait::async_trait]
impl MemoryStore for AuthMemory {
'''),
])
P='crates/sovra-runtime/tests/workflow_phone.rs'
sub(P,[
('''    async fn start() -> Self {
        static NEXT''','''    async fn start() -> Self {
        Self::start_kept_by(async |remote| Chat::start_beside(true, Some(remote)).await).await
    }

    /// The same, where people have accounts and can sign out.
    async fn start_with_accounts() -> Self {
        Self::start_kept_by(async |remote| Chat::start_with_accounts(Some(remote)).await).await
    }

    async fn start_kept_by(chat: impl AsyncFnOnce(RemoteConfig) -> Chat) -> Self {
        static NEXT'''),
('''            chat: Chat::start_beside(true, Some(remote)).await,
''','''            chat: chat(remote).await,
'''),
('''// ---------------------------------------------------------------------------
// The whole way, with the window closed
// ---------------------------------------------------------------------------
''','''// ---------------------------------------------------------------------------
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
            "Build me a workflow",
            vec![Says::Call("workflow_create", json!({"name": "Mine"}))],
        )
        .await;
    let words = WhyWaiting::SignedOut.words();
    assert!(
        told.iter().any(|told| told.to_string().contains(words)),
        "the helper is told why: {told:?}"
    );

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
'''),
('''use serde_json::{Value, json};
''','''use serde_json::{Value, json};
use sovra_core::auth::{AuthCommand, AuthEvent};
'''),
('''use sovra_core::workflows::{
    ActionName, AskKind''','''use sovra_core::workflow_runs::WhyWaiting;
use sovra_core::workflows::{
    ActionName, AskKind'''),
])
