import sys; sys.path.insert(0,'/home/shaun/.cache/wf-main')
from lib import sub
D='crates/sovra-runtime/src/workflow_desk.rs'
sub(D,[
('''/// How many versions of workflows the definition source keeps at hand.
''','''/// How long a question waits for the saved sign-in to be read, just after Sovra
/// opened or was unlocked. Workflows are not shown before it is known that
/// somebody is signed in.
const SIGN_IN_WAIT: Duration = Duration::from_secs(10);
/// How many versions of workflows the definition source keeps at hand.
'''),
('''        live: LiveActions,
        tells: DeskTells,
        handle: &tokio::runtime::Handle,
    ) -> Self {
''','''        live: LiveActions,
        door: WorkflowDoor,
        tells: DeskTells,
        handle: &tokio::runtime::Handle,
    ) -> Self {
'''),
('''            shown_catalogue: catalogue.clone(),
            entries: None,
''','''            shown_catalogue: catalogue.clone(),
            door,
            inside: None,
            entries: None,
'''),
('''    /// `None` until the saved workflows have been read.
    entries: Option<BTreeMap<WorkflowId, Entry>>,
''','''    /// Shut while Sovra is locked or nobody is signed in.
    door: WorkflowDoor,
    /// Held for as long as anything of a workflow is kept here.
    inside: Option<Inside>,
    /// `None` until the saved workflows have been read.
    entries: Option<BTreeMap<WorkflowId, Entry>>,
'''),
('''                () = self.shortcuts.others_taken() => {
                    self.names_in_doubt = true;
''','''                () = self.door.shut(), if self.inside.is_some() => {
                    self.put_away(&inbox).await;
                    continue;
                }
                () = self.shortcuts.others_taken() => {
                    self.names_in_doubt = true;
'''),
('''            self.follow_the_list().await;
            match message {
                Message::Command(command) => self.answer(command).await,
''','''            self.take(message).await;
        }
    }

    /// The door has shut: does what was asked for before it did, and forgets
    /// everything it knows of any workflow. It is read again when it is next
    /// asked for and the door is open. What a person could take back with
    /// **Undo** goes with it, as when Sovra closes.
    async fn put_away(&mut self, inbox: &Receiver<Message>) {
        // What a person pressed a moment before Sovra was locked is done.
        for _ in 0..inbox.len() {
            let Ok(message) = inbox.try_recv() else { break };
            self.take(message).await;
        }
        self.entries = None;
        self.settling.clear();
        self.read.clear();
        self.titles.now().clear();
        self.names_in_doubt = true;
        self.inside = None;
        tracing::info!("workflows were put away");
    }

    async fn take(&mut self, message: Message) {
            self.follow_the_list().await;
            match message {
                Message::Command(command) => self.answer(command).await,
'''),
('''            // Whatever was turned on, off, renamed or deleted has its answer by now.
            self.name_shortcuts().await;
        }
    }
''','''            // Whatever was turned on, off, renamed or deleted has its answer by now.
            self.name_shortcuts().await;
    }
'''),
('''    async fn load(&mut self) -> Result<(), Stop> {
        if self.entries.is_some() {
            return Ok(());
        }
''','''    ///
    /// Nothing is read while the door is shut. This is the one way to anything
    /// that is saved of a workflow, so whoever asks is told why instead: a
    /// screen, a phone, the helper in a chat and whatever runs workflows.
    async fn load(&mut self) -> Result<(), Stop> {
        if self.inside.is_none() {
            let inside = self
                .door
                .enter_once_known(SIGN_IN_WAIT)
                .await
                .map_err(|why| Stop::failed(why.words()))?;
            self.inside = Some(inside);
        }
        if self.entries.is_some() {
            return Ok(());
        }
'''),
])
