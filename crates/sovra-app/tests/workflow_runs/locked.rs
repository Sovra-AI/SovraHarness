//! Workflows and who may use Sovra: that local encryption can be turned on and
//! off with them, what waits while Sovra is locked or nobody is signed in, and
//! what goes on afterwards.
//!
//! Sovra is started with the app's own ways to open its database
//! (`src/memory.rs`), so that is what is tested here.

use std::path::Path;
use std::sync::atomic::AtomicI64;

use sovra_core::artifacts::{ArtifactDraft, ArtifactKind, ArtifactSource};
use sovra_core::auth::{AuthCommand, AuthEvent};
use sovra_core::vault::{
    AutoLockDuration, UnlockMode, VaultCommand, VaultEvent, is_encrypted_blob,
};
use sovra_core::workflow_runs::{STARTING_UP, WhyWaiting};
use sovra_core::workflows::{NextStart, StartTime, When};
use sovra_core::{LocalZone, SharedVaultCipher};
use sovra_providers::vault::{VaultManager, VaultMigrationState};
use sovra_runtime::VaultConfig;
use sovra_runtime::workflows::WorkflowClock;

use super::*;

const PASSPHRASE: &str = "a long enough passphrase";
const EMAIL: &str = "somebody@example.com";
const PASSWORD: &str = "a password of theirs";

/// What this Sovra runs workflows with.
enum Hands {
    /// It is the Sovra from before there were any.
    None,
    /// The test's own runner, which outlives every start.
    Scripted,
    /// The same, called through one that looks at the disk first.
    Watched(Arc<dyn Fn(&ActionCall) + Send + Sync>),
    /// The same, with a first step that does not end.
    Stuck,
    /// The app's own, which work on this computer's disk. This is called each
    /// time encryption is turned on or off, once memory is in its new form and
    /// before the records of the file steps are, with whether it is turned on.
    Real(Arc<dyn Fn(bool) + Send + Sync>),
}

struct Watching {
    before: Arc<dyn Fn(&ActionCall) + Send + Sync>,
    stuck: AtomicBool,
    runner: Runner,
}

#[async_trait]
impl ActionRunner for Watching {
    fn actions(&self) -> Vec<ActionName> {
        self.runner.actions()
    }

    async fn carry_out(&self, call: &ActionCall) -> ActionOutcome {
        (self.before)(call);
        if self.stuck.load(Ordering::SeqCst) && !call.trial {
            self.stuck.store(false, Ordering::SeqCst);
            std::future::pending::<()>().await;
        }
        self.runner.carry_out(call).await
    }

    async fn already_happened(&self, call: &ActionCall) -> ActionOutcome {
        self.runner.already_happened(call).await
    }
}

fn a_moment_ago() -> Timestamp {
    let since_1970 = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    Timestamp(i64::try_from(since_1970.as_millis()).unwrap())
}

/// Copies a folder as it is at this moment.
fn copy_folder(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let there = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_folder(&entry.path(), &there);
        } else {
            std::fs::copy(entry.path(), there).unwrap();
        }
    }
}

fn readable_in(folder: PathBuf, words: &[&str]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![folder];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let bytes = match std::fs::read(&path) {
                Ok(bytes) => bytes,
                // Sovra is running and clears its temporary files away. Nobody can
                // read one that is gone.
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => panic!("{}: {error}", path.display()),
            };
            if words.iter().any(|word| holds(&bytes, word)) {
                found.push(path);
            }
        }
    }
    found
}

fn holds(bytes: &[u8], word: &str) -> bool {
    let wide: Vec<u8> = word.encode_utf16().flat_map(u16::to_le_bytes).collect();
    [word.as_bytes(), &wide]
        .iter()
        .any(|word| bytes.windows(word.len()).any(|part| part == *word))
}

fn turn_on() -> VaultCommand {
    VaultCommand::Enable {
        passphrase: PASSPHRASE.into(),
        unlock_mode: UnlockMode::PassphraseEveryLaunch,
        auto_lock: AutoLockDuration::Off,
    }
}

impl Computer {
    /// Starts Sovra as the app does, encryption and all.
    fn open(&self, hands: Hands, clock: Option<WorkflowClock>) -> Sovra {
        let data = self.sovras_folder();
        std::fs::create_dir_all(&data).unwrap();
        let cipher = SharedVaultCipher::plaintext();
        let memory = crate::memory::in_folder(data.join("memory"), &cipher);
        let runner = Runner {
            world: Arc::clone(&self.world),
            life: Life::long(),
        };
        // As `main.rs` has them.
        let files = Arc::new(
            LocalWorkflowFiles::new(
                data.join("workflow-records"),
                vec![data.clone()],
                None,
                a_moment_ago(),
            )
            .with_vault(cipher.clone()),
        );
        let mut halfway: Arc<dyn Fn(bool) + Send + Sync> = Arc::new(|_| {});
        let actions = match hands {
            Hands::None => None,
            Hands::Scripted => Some(WorkflowActions::Runner(Arc::new(runner))),
            Hands::Watched(before) => Some(WorkflowActions::Runner(Arc::new(Watching {
                before,
                stuck: AtomicBool::new(false),
                runner,
            }))),
            Hands::Stuck => Some(WorkflowActions::Runner(Arc::new(Watching {
                before: Arc::new(|_| {}),
                stuck: AtomicBool::new(true),
                runner,
            }))),
            Hands::Real(seen) => {
                halfway = seen;
                let files: Arc<dyn WorkflowFiles> = files.clone();
                Some(WorkflowActions::BuiltIn { files })
            }
        };
        let runs = memory.runs;
        let client = sovra_runtime::start_with_services(
            "workflow-lock-test",
            AgentConfig::default(),
            RuntimeServices {
                memory: Some(memory.open_plain),
                workflows: actions.map(|actions| WorkflowServices {
                    clock,
                    store: runs,
                    actions,
                    settings: DriverSettings {
                        longest_nap: Duration::from_millis(200),
                        retry_nap: Duration::from_millis(50),
                        settle_wait: Duration::from_millis(500),
                        save_pause: Duration::from_millis(5),
                        clock_settles: Duration::from_millis(10),
                        between_starts: Duration::from_millis(1),
                        ..DriverSettings::default()
                    },
                }),
                vault: Some(VaultConfig {
                    data_dir: data.clone(),
                    // The cheapest the vault takes: these are not its tests.
                    manager: VaultManager::new(data, None).with_kdf_params(19_456, 2, 1),
                    cipher,
                    open_encrypted_memory: memory.open_encrypted,
                    migrate_memory_to_encrypted: memory.to_encrypted,
                    reopen_plaintext_memory: memory.reopen_plaintext,
                    migrate_memory_to_plaintext: memory.to_plaintext,
                    flush_encrypted_memory: memory.flush_encrypted,
                    migrate_adapters: Arc::new(move |encrypt| {
                        halfway(encrypt);
                        files
                            .migrate_vault(encrypt)
                            .map_err(|error| error.to_string())
                    }),
                }),
                ..RuntimeServices::default()
            },
        )
        .unwrap();
        Sovra::watching(client)
    }

    fn scripted(&self) -> Sovra {
        self.open(Hands::Scripted, None)
    }

    fn as_the_app_is(&self) -> Sovra {
        self.open(Hands::Real(Arc::new(|_| {})), None)
    }

    /// The files under Sovra's folder that hold one of `words` as anybody
    /// could read it, in either way a text is written down.
    fn readable(&self, words: &[&str]) -> Vec<PathBuf> {
        readable_in(self.sovras_folder(), words)
    }
}

impl Sovra {
    /// Sends `command` and waits for the vault to say that it is done. Fails
    /// with what a person is told when it could not.
    fn vault(&mut self, command: VaultCommand, what: &str, done: impl Fn(&VaultEvent) -> bool) {
        self.client.send(Command::Vault(command)).unwrap();
        self.until(what, |event, _| match event {
            Event::Vault(VaultEvent::Failed { message }) => panic!("{what}: {message}"),
            Event::Vault(event) => done(event).then_some(()),
            _ => None,
        });
    }

    fn encrypt(&mut self) {
        self.vault(
            turn_on(),
            "encryption is turned on",
            |event| matches!(event, VaultEvent::Status(status) if status.enabled && !status.busy),
        );
    }

    /// What a person is told when encryption cannot be turned on.
    fn encryption_is_refused(&mut self) -> String {
        self.client.send(Command::Vault(turn_on())).unwrap();
        self.until("encryption to be refused", |event, _| match event {
            Event::Vault(VaultEvent::Failed { message }) => Some(message.clone()),
            Event::Vault(VaultEvent::RecoveryKeyReady { .. }) => panic!("it was turned on"),
            _ => None,
        })
    }

    fn saves(&mut self, title: &str) {
        let draft = ArtifactDraft {
            title: title.into(),
            kind: ArtifactKind::Note,
            language: String::new(),
            content: "Something worth keeping.".into(),
            source: ArtifactSource::default(),
        };
        self.client
            .send(Command::Artifacts(ArtifactCommand::Save(draft)))
            .unwrap();
        self.until("it to be saved", |event, _| match event {
            Event::Artifacts(ArtifactEvent::Saved(kept)) => (kept.title == title).then_some(()),
            Event::Artifacts(ArtifactEvent::Error(message)) => panic!("{title}: {message}"),
            _ => None,
        });
    }

    fn decrypt(&mut self) {
        let command = VaultCommand::Disable {
            current_passphrase: PASSPHRASE.into(),
        };
        self.vault(
            command,
            "encryption is turned off",
            |event| matches!(event, VaultEvent::Status(status) if !status.enabled && !status.busy),
        );
    }

    fn lock(&mut self) {
        self.vault(VaultCommand::Lock, "Sovra is locked", |event| {
            matches!(event, VaultEvent::Locked)
        });
        // Whatever is known after this was said after unlocking.
        self.runs = RunsState::default();
    }

    fn unlock(&mut self) {
        let command = VaultCommand::UnlockWithPassphrase {
            passphrase: PASSPHRASE.into(),
        };
        self.vault(command, "Sovra is unlocked", |event| {
            matches!(event, VaultEvent::Unlocked)
        });
    }

    /// Presses **Run** and sees that run through to its end.
    fn runs_to_its_end(&mut self, view: &WorkflowView, press: &str) -> RunId {
        let StartAnswer::Started { run } = self.pressed(view, press) else {
            panic!("the run starts");
        };
        all_done(&self.see_through(&run));
        run
    }

    /// Every one of these is still listed, and nothing else is.
    fn still_has(&mut self, view: &WorkflowView, runs: &[&RunId]) {
        // The try that came before the first of them is a run too.
        let listed = self.every_run(view, runs.len() + 1);
        for run in runs {
            assert!(listed.iter().any(|row| row.run == **run), "{run} is gone");
        }
    }

    /// Why the next thing that is asked of the runs is refused.
    fn refusal(&mut self, command: WorkflowCommand) -> String {
        let before = self.refused.len();
        self.send(command);
        self.until("it to be refused", |_, sovra| {
            sovra.refused.get(before).cloned()
        })
    }

    fn auth(&self, command: AuthCommand) {
        self.client.send(Command::Auth(command)).unwrap();
    }

    fn until_signed_in(&mut self) {
        self.until("somebody to be signed in", |event, _| match event {
            Event::Auth(AuthEvent::SignedIn { .. }) => Some(()),
            Event::Auth(AuthEvent::Failed { message, .. }) => panic!("{message}"),
            _ => None,
        });
    }

    fn makes_an_account(&mut self) {
        self.auth(AuthCommand::CreateAccount {
            email: EMAIL.into(),
            password: PASSWORD.into(),
            full_name: "Somebody".into(),
        });
        self.until_signed_in();
    }

    fn sign_in(&mut self) {
        self.auth(AuthCommand::SignIn {
            email: EMAIL.into(),
            password: PASSWORD.into(),
        });
        self.until_signed_in();
    }

    fn sign_out(&mut self) {
        self.auth(AuthCommand::SignOut);
        self.until("them to be signed out", |event, _| {
            matches!(event, Event::Auth(AuthEvent::SignedOut)).then_some(())
        });
        // As the window does: nothing it knew is kept.
        self.runs = RunsState::default();
    }

    /// Who is signed in has been read, and it is nobody.
    fn is_told_that_nobody_is_signed_in(&mut self) {
        loop {
            let why = self.refusal(WorkflowCommand::ListQuestions);
            if why == WhyWaiting::SignedOut.words() {
                return;
            }
            assert_eq!(why, STARTING_UP);
        }
    }

    /// Everything a person can ask of a workflow or a run is refused with
    /// `why`, and nothing of any of them is said.
    fn refuses_everything(&mut self, why: &str, view: &WorkflowView, asked: Option<&QuestionRow>) {
        for command in [
            WorkflowCommand::RunNow {
                workflow: view.id.clone(),
                seen: view.hash,
                press: "while-it-is-shut".into(),
                by: PersonAt::ThisComputer,
                scheduled_too: false,
                agreed: true,
                chat: None,
            },
            WorkflowCommand::TryNow {
                workflow: view.id.clone(),
                seen: view.hash,
                press: "try-while-it-is-shut".into(),
                by: PersonAt::ThisComputer,
            },
            WorkflowCommand::ListRuns {
                workflow: view.id.clone(),
            },
            WorkflowCommand::ListQuestions,
            WorkflowCommand::ResumeEverything {
                stop: RunId::new("a-stop"),
                by: PersonAt::ThisComputer,
                unreadable_too: true,
            },
        ] {
            assert_eq!(self.refusal(command), why);
        }
        if let Some(asked) = asked {
            let answer = WorkflowCommand::Answer {
                run: asked.run.clone(),
                wait: asked.wait.clone(),
                answer: Answer::Yes,
                content: asked.content,
                by: PersonAt::ThisComputer,
            };
            assert_eq!(self.refusal(answer), why);
        }
        for command in [
            DeskCommand::List,
            DeskCommand::Open {
                id: view.id.clone(),
            },
            DeskCommand::CreateDraft {
                request_id: 9,
                title: "Another".into(),
                description: String::new(),
                by: Proposer::Helper,
                chat: None,
            },
        ] {
            match self.desk(command) {
                DeskEvent::Failed { message, .. } => assert_eq!(message, why),
                other => panic!("the desk says why instead: {other:?}"),
            }
        }
        self.says_nothing_of_a_workflow();
        assert_eq!(self.runs.questions.len(), 0);
        assert!(self.runs.listed.is_none() && self.runs.watched.is_none());
    }
}

/// A person who never made a workflow turns encryption on.
#[test]
fn encryption_is_turned_on_in_a_sovra_nobody_made_a_workflow_in() {
    let computer = Computer::new("encrypt-empty");
    let mut sovra = computer.scripted();
    sovra.encrypt();
    sovra.close();
}

/// Ticked while the first account is made: the window asks for encryption the
/// moment that person is signed in.
#[test]
fn encryption_is_turned_on_while_the_first_account_is_made() {
    let computer = Computer::new("encrypt-account");
    let mut sovra = computer.scripted();
    sovra.makes_an_account();
    sovra.encrypt();
    sovra.close();

    // They are still signed in the next time, once Sovra is unlocked.
    let mut sovra = computer.scripted();
    let command = VaultCommand::UnlockWithPassphrase {
        passphrase: PASSPHRASE.into(),
    };
    sovra.client.send(Command::Vault(command)).unwrap();
    sovra.until("them to be signed in again", |event, _| {
        matches!(
            event,
            Event::Auth(AuthEvent::Loaded {
                session: Some(_),
                ..
            })
        )
        .then_some(())
    });
    sovra.close();
}

/// Encryption that could not be turned on leaves Sovra as it was, without
/// closing it first, wherever it went wrong.
#[test]
fn what_is_saved_can_still_be_used_after_encryption_could_not_be_turned_on() {
    let computer = Computer::new("encrypt-refused");
    let folder = computer.sovras_folder();
    let mut sovra = computer.scripted();
    let on = sovra.build();
    let mut runs = vec![sovra.runs_to_its_end(&on, "press-0")];
    sovra.saves("Before");
    // A folder stands in the way of a file: first of the encrypted database,
    // which is not written then, and then of one that is encrypted after it.
    for (n, in_the_way) in ["memory/.memory.sve1.tmp", "schedules.json"]
        .into_iter()
        .enumerate()
    {
        let in_the_way = folder.join(in_the_way);
        std::fs::create_dir_all(in_the_way.join("something")).unwrap();
        let said = sovra.encryption_is_refused();
        assert!(said.contains("Could not"), "{said}");
        assert!(!folder.join("vault.json").exists());
        assert!(!folder.join("memory/memory.sve1").exists());

        let title = format!("After {n}");
        sovra.saves(&title);
        let library = sovra.library();
        for title in ["Before", &title] {
            assert!(library.iter().any(|kept| kept.title == title), "{title}");
        }
        runs.push(sovra.runs_to_its_end(&on, &format!("press-after-{n}")));
        sovra.still_has(&on, &runs.iter().collect::<Vec<_>>());
        std::fs::remove_dir_all(in_the_way).unwrap();
    }

    // Once nothing is in the way any more, the same Sovra turns it on.
    sovra.encrypt();
    runs.push(sovra.runs_to_its_end(&on, "press-last"));
    sovra.still_has(&on, &runs.iter().collect::<Vec<_>>());
    sovra.close();
}

/// The same without the workflow services: what a Sovra from before them does.
#[test]
fn encryption_is_turned_on_in_a_sovra_without_workflows() {
    let computer = Computer::new("encrypt-without");
    let mut sovra = computer.open(Hands::None, None);
    sovra.encrypt();
    sovra.close();
}

#[test]
fn a_workflow_runs_after_encryption_was_turned_on_in_the_same_sovra() {
    let computer = Computer::new("encrypt-same");
    let mut sovra = computer.scripted();
    let on = sovra.build();
    let first = sovra.runs_to_its_end(&on, "press-1");
    sovra.encrypt();
    let second = sovra.runs_to_its_end(&on, "press-2");
    sovra.still_has(&on, &[&first, &second]);
    sovra.close();
}

/// Encrypted by a Sovra from before workflows, with one saved already, so that
/// this says something whether or not the test above passes.
fn encrypted_already(name: &str) -> (Computer, Box<WorkflowView>, RunId) {
    let computer = Computer::new(name);
    let mut sovra = computer.scripted();
    let on = sovra.build();
    let first = sovra.runs_to_its_end(&on, "press-1");
    sovra.close();
    let mut sovra = computer.open(Hands::None, None);
    sovra.encrypt();
    sovra.close();
    (computer, on, first)
}

#[test]
fn a_workflow_runs_in_a_sovra_that_was_opened_with_encryption_on() {
    let (computer, on, first) = encrypted_already("encrypt-opened");
    let mut sovra = computer.scripted();
    sovra.unlock();
    let second = sovra.runs_to_its_end(&on, "press-2");
    sovra.still_has(&on, &[&first, &second]);
    sovra.close();
}

#[test]
fn a_workflow_runs_after_encryption_was_turned_off_again() {
    let (computer, on, first) = encrypted_already("encrypt-off");
    let mut sovra = computer.scripted();
    sovra.unlock();
    sovra.decrypt();
    let second = sovra.runs_to_its_end(&on, "press-2");
    sovra.still_has(&on, &[&first, &second]);
    sovra.close();

    // And in the next one, which opens the plain database.
    let mut sovra = computer.scripted();
    let third = sovra.runs_to_its_end(&on, "press-3");
    sovra.still_has(&on, &[&first, &second, &third]);
    sovra.close();
}

#[test]
fn everything_waits_while_sovra_is_locked_and_a_run_goes_on_after_every_unlocking() {
    let computer = Computer::new("locked");
    let mut sovra = computer.scripted();
    let on = sovra.build();
    sovra.encrypt();
    let StartAnswer::Started { run } = sovra.pressed(&on, "press-1") else {
        panic!("the run starts");
    };
    let mut asked = sovra.until("the run to ask", |_, sovra| sovra.question(&run));

    // Locked and unlocked twice: each time what was there is let go of, and
    // is there again.
    for _ in 0..2 {
        sovra.lock();
        sovra.refuses_everything(WhyWaiting::Locked.words(), &on, Some(&asked));
        assert_eq!(computer.world.done("note.save"), 0);
        sovra.unlock();
        asked = sovra.until("the run to ask again", |_, sovra| sovra.question(&run));
    }

    let watched = sovra.see_through(&run);
    all_done(&watched);
    assert_eq!(computer.world.calls("note.save"), 1);
    assert_eq!(computer.world.done("chat.say"), 2);
    // Nothing that was pressed while it was locked is done afterwards.
    assert_eq!(sovra.every_run(&on, 2).len(), 2);
    sovra.close();
}

#[test]
fn a_sovra_that_starts_locked_runs_workflows_once_it_is_unlocked() {
    let computer = Computer::new("starts-locked");
    let mut sovra = computer.scripted();
    let on = sovra.build();
    sovra.encrypt();
    let StartAnswer::Started { run } = sovra.pressed(&on, "press-1") else {
        panic!("the run starts");
    };
    sovra.until("the run to ask", |_, sovra| sovra.question(&run));
    sovra.close();

    let mut sovra = computer.scripted();
    sovra.refuses_everything(WhyWaiting::Locked.words(), &on, None);
    // Locking what is locked, and a wrong passphrase, change nothing.
    let wrong = VaultCommand::UnlockWithPassphrase {
        passphrase: "not the passphrase".into(),
    };
    sovra.client.send(Command::Vault(wrong)).unwrap();
    sovra.until("the passphrase to be refused", |event, _| {
        matches!(event, Event::Vault(VaultEvent::Failed { .. })).then_some(())
    });
    assert_eq!(
        sovra.refusal(WorkflowCommand::ListQuestions),
        WhyWaiting::Locked.words()
    );
    sovra.unlock();
    sovra.until("the run to ask again", |_, sovra| sovra.question(&run));
    all_done(&sovra.see_through(&run));
    assert_eq!(computer.world.calls("note.save"), 1);
    // The same press is still the same press.
    assert_eq!(
        sovra.pressed(&on, "press-1"),
        StartAnswer::AlreadyStarted { run }
    );
    sovra.close();
}

/// Signing out stops workflows as a lock does, with local encryption and
/// without.
#[test]
fn everything_waits_while_nobody_is_signed_in_and_a_run_goes_on_after_every_sign_in() {
    for encrypted in [false, true] {
        let computer = Computer::new(&format!("signed-out-{encrypted}"));
        let mut sovra = computer.scripted();
        let on = sovra.build();
        // Nobody has an account yet, so nobody is signed out.
        let StartAnswer::Started { run } = sovra.pressed(&on, "press-1") else {
            panic!("the run starts");
        };
        let mut asked = sovra.until("the run to ask", |_, sovra| sovra.question(&run));
        sovra.makes_an_account();
        assert!(sovra.question(&run).is_some());
        if encrypted {
            sovra.encrypt();
        }

        for _ in 0..2 {
            sovra.sign_out();
            sovra.refuses_everything(WhyWaiting::SignedOut.words(), &on, Some(&asked));
            assert_eq!(computer.world.done("note.save"), 0);
            sovra.sign_in();
            asked = sovra.until("the run to ask again", |_, sovra| sovra.question(&run));
        }
        if encrypted {
            // A lock is what is said of the two, and unlocking alone does not
            // sign anybody in.
            sovra.sign_out();
            sovra.lock();
            sovra.refuses_everything(WhyWaiting::Locked.words(), &on, Some(&asked));
            sovra.unlock();
            sovra.is_told_that_nobody_is_signed_in();
            sovra.sign_in();
            sovra.until("the run to ask again", |_, sovra| sovra.question(&run));
        }
        all_done(&sovra.see_through(&run));
        assert_eq!(computer.world.calls("note.save"), 1);
        // Nothing that was pressed meanwhile is done afterwards.
        assert_eq!(sovra.every_run(&on, 2).len(), 2);
        sovra.close();
    }
}

/// Nothing goes on for even a moment before Sovra has found out that nobody
/// is signed in.
#[test]
fn a_sovra_that_starts_signed_out_runs_nothing_before_somebody_signs_in() {
    let computer = Computer::new("starts-signed-out");
    let mut sovra = computer.open(Hands::Stuck, None);
    let on = sovra.build();
    sovra.makes_an_account();
    let StartAnswer::Started { run } = sovra.pressed(&on, "press-1") else {
        panic!("the run starts");
    };
    clock_runs_on(&mut sovra);
    // It is in the middle of a step, which a new start looks into at once.
    sovra.sign_out();
    sovra.close();
    assert_eq!(computer.world.calls("chat.say"), 0);

    let mut sovra = computer.scripted();
    sovra.is_told_that_nobody_is_signed_in();
    sovra.says_nothing_of_a_workflow();
    assert_eq!(computer.world.calls("chat.say"), 0);
    sovra.sign_in();
    all_done(&sovra.see_through(&run));
    assert_eq!(computer.world.calls("note.save"), 1);
    sovra.close();
}

/// Somebody who only visits, without an account, may use workflows too.
#[test]
fn a_guest_runs_workflows() {
    let computer = Computer::new("guest");
    let mut sovra = computer.scripted();
    let on = sovra.build();
    sovra.makes_an_account();
    sovra.sign_out();
    sovra.auth(AuthCommand::ContinueAsGuest);
    sovra.until_signed_in();
    sovra.runs_to_its_end(&on, "press-1");
    sovra.close();
}

#[test]
fn a_set_time_that_passes_while_sovra_is_locked_is_made_up_for_once_it_is_unlocked() {
    a_set_time_passes(
        "time-passes-locked",
        Sovra::lock,
        Sovra::unlock,
        WhyWaiting::Locked,
        "Sovra was locked",
    );
}

#[test]
fn a_set_time_that_passes_while_nobody_is_signed_in_is_made_up_for_once_somebody_is() {
    a_set_time_passes(
        "time-passes-signed-out",
        Sovra::sign_out,
        Sovra::sign_in,
        WhyWaiting::SignedOut,
        "Nobody was signed in to Sovra",
    );
}

/// The time of a workflow comes three times between `shut` and `open`, and
/// afterwards the person is told `held` of them.
fn a_set_time_passes(
    name: &str,
    shut: impl Fn(&mut Sovra),
    open: impl Fn(&mut Sovra),
    why: WhyWaiting,
    held: &str,
) {
    const DAY: i64 = 86_400_000;
    let on_by = Arc::new(AtomicI64::new(0));
    let now = {
        let on_by = Arc::clone(&on_by);
        move || Timestamp(a_moment_ago().0 + on_by.load(Ordering::SeqCst))
    };
    let clock = WorkflowClock::new(now.clone(), |at| Timestamp(at.0 - at.0.rem_euclid(DAY)))
        .in_zone(LocalZone::utc);
    let set = |to: i64| {
        on_by.fetch_add(to - now().0, Ordering::SeqCst);
    };

    let computer = Computer::new(name);
    let mut sovra = computer.open(Hands::Scripted, Some(clock));
    let made = sovra.make(
        "Every morning",
        vec![act("say", "chat.say", &[("text", "Hi")])],
    );
    let changed = sovra.desk(DeskCommand::ApplyEdits {
        id: made.id.clone(),
        edits: vec![Edit::SetWhen {
            when: When::AtATime {
                cadence: StartTime::Daily { hour: 8, minute: 0 },
            },
        }],
        by: Proposer::Person,
        from: PersonAt::ThisComputer,
    });
    let DeskEvent::Changed { view, .. } = changed else {
        panic!("it starts at a time: {changed:?}");
    };
    let tried = sovra.try_it(&view);
    let turned = sovra.desk(DeskCommand::TurnOn {
        id: tried.id.clone(),
        seen: tried.hash,
        agreed: true,
        by: PersonAt::ThisComputer,
    });
    assert!(matches!(turned, DeskEvent::TurnedOn { .. }), "{turned:?}");
    let next = |sovra: &mut Sovra, after: i64| {
        let known = |sovra: &Sovra| match sovra.runs.set_times.get(&view.id)?.next {
            NextStart::At(at) if at.0 > after => Some(at.0),
            NextStart::At(_) | NextStart::Due(_) | NextStart::Over | NextStart::Passed => None,
        };
        // It may have been told already.
        known(sovra).unwrap_or_else(|| {
            sovra.until(&format!("its next time after {after}"), |_, sovra| {
                known(sovra)
            })
        })
    };
    let first = next(&mut sovra, 0);
    sovra.makes_an_account();
    sovra.encrypt();

    shut(&mut sovra);
    // Whoever is told why is told after what runs workflows noted when that began. The
    // days pass only then.
    assert_eq!(sovra.refusal(WorkflowCommand::ListQuestions), why.words());
    set(first + 2 * DAY + DAY / 4);
    sovra.says_nothing_of_a_workflow();
    assert_eq!(computer.world.done("chat.say"), 0);

    // One run makes up for them, as after a computer that slept.
    open(&mut sovra);
    assert_eq!(next(&mut sovra, first), first + 3 * DAY);
    let give_up = Instant::now() + EVENT_WAIT;
    while computer.world.done("chat.say") == 0 {
        assert!(Instant::now() < give_up, "what was missed is made up for");
        sovra.take(Duration::from_millis(50));
    }
    sovra.send(WorkflowCommand::ListRuns {
        workflow: view.id.clone(),
    });
    let (missed, started_by) = sovra.until("what was missed to be told", |_, sovra| {
        let listed = sovra.runs.listed.as_ref()?;
        let run = listed.runs.iter().find(|run| !run.trial)?;
        Some((listed.not_run.first()?.clone(), run.started_by.clone()?))
    });
    assert_eq!(missed.at.0, first + DAY);
    let at_every_one = format!("{held}, at this time and at every one since ");
    assert!(missed.why.starts_with(&at_every_one), "{}", missed.why);
    let late = started_by.words_at(now(), &LocalZone::utc());
    assert!(late.ends_with(&format!(" {held} then.")), "{late}");
    clock_runs_on(&mut sovra);
    assert_eq!(computer.world.done("chat.say"), 1);
    sovra.close();
}

impl Sovra {
    /// Long enough for a run to go on or a time to come, and nobody hears of
    /// either: not a screen, and not the bell, which a phone shows too.
    fn says_nothing_of_a_workflow(&mut self) {
        let until = Instant::now() + Duration::from_secs(1);
        while Instant::now() < until {
            let heard = self.take(Duration::from_millis(100));
            assert!(
                !matches!(
                    heard,
                    Some(
                        Event::Workflow(_)
                            | Event::WorkflowDesk(_)
                            | Event::WorkflowLine(_)
                            | Event::Notifications(_)
                    )
                ),
                "{heard:?}"
            );
        }
    }
}

/// Long enough for whatever minds the set times to have looked at the clock
/// a few times.
fn clock_runs_on(sovra: &mut Sovra) {
    let until = Instant::now() + Duration::from_secs(1);
    while Instant::now() < until {
        sovra.take(Duration::from_millis(100));
    }
}

/// Locking does not wait for a step that does not end, and that step is not
/// simply carried out again afterwards.
#[test]
fn sovra_is_locked_although_a_step_does_not_end() {
    let computer = Computer::new("lock-stuck");
    let mut sovra = computer.open(Hands::Stuck, None);
    let on = sovra.build();
    sovra.encrypt();
    let StartAnswer::Started { run } = sovra.pressed(&on, "press-1") else {
        panic!("the run starts");
    };
    clock_runs_on(&mut sovra);
    let from = Instant::now();
    sovra.lock();
    let took = from.elapsed();
    assert!(took < Duration::from_secs(8), "locking took {took:?}");
    sovra.unlock();
    all_done(&sovra.see_through(&run));
    assert_eq!(computer.world.calls("note.save"), 1);
    sovra.close();
}

#[test]
fn a_step_is_carried_out_only_once_its_entry_is_on_the_disk() {
    // The power goes at the very moment the note is saved: what is on the
    // disk then is all the next Sovra has.
    let computer = Computer::new("power");
    let mut sovra = computer.scripted();
    let on = sovra.build();
    sovra.encrypt();
    sovra.close();

    let kept = computer.root.join("kept");
    let look = {
        let (from, to) = (computer.sovras_folder(), kept.clone());
        Arc::new(move |call: &ActionCall| {
            if call.action.as_str() == "note.save" && !to.exists() {
                copy_folder(&from, &to);
            }
        })
    };
    let mut sovra = computer.open(Hands::Watched(look), None);
    sovra.unlock();
    let StartAnswer::Started { run } = sovra.pressed(&on, "press-1") else {
        panic!("the run starts");
    };
    all_done(&sovra.see_through(&run));
    sovra.close();
    assert_eq!(computer.world.calls("note.save"), 1);
    std::fs::remove_dir_all(computer.sovras_folder()).unwrap();
    std::fs::rename(&kept, computer.sovras_folder()).unwrap();

    let mut sovra = computer.scripted();
    sovra.unlock();
    let watched = sovra.see_through(&run);
    all_done(&watched);
    assert_eq!(
        computer.world.calls("note.save"),
        1,
        "the note was saved again: the disk did not say that it was being saved"
    );
    assert_eq!(
        sovra.pressed(&on, "press-1"),
        StartAnswer::AlreadyStarted { run }
    );
    sovra.close();
}

/// Words that nothing but these workflows hold: a title, the name of a folder,
/// a question, and what is written down.
const SECRETS: [&str; 5] = [
    "Quokkaplan",
    "Numbatnotiz",
    "Bilbyfrage",
    "Dunnartordner",
    "Kowariwort",
];

/// Makes a folder of the person's, which leaves a record of it, asks, and then
/// saves a note.
fn secret_steps(documents: &str) -> Vec<Step> {
    vec![
        act(
            "folder",
            "files.make_folder",
            &[("name", "Dunnartordner"), ("folder", documents)],
        ),
        Step::AskMeFirst(AskStep {
            id: StepId::from("ask"),
            question: Template::plain("Bilbyfrage 🦘?"),
            answer: AskKind::Approval,
            who: vec![Who::Me],
            expires_after_ms: 10 * 60_000,
            on_expiry: OnExpiry::Refuse,
        }),
        act(
            "note",
            "note.save",
            &[("title", "Numbatnotiz"), ("text", "Kowariwort 你好")],
        ),
        act("line", "chat.say", &[("text", "Numbatnotiz is saved.")]),
    ]
}

/// Nothing at all, as the search for something readable finds it.
const NOWHERE: [PathBuf; 0] = [];

#[test]
fn nothing_a_workflow_keeps_can_be_read_with_encryption_on_and_all_of_it_comes_back() {
    let computer = Computer::new("encrypted");
    // As talkative as a development build has it.
    let logs = computer.root.join("logs");
    let logging = crate::logging::init(&logs).expect("no other test here has a log");
    let documents = computer.documents();
    let mut sovra = computer.as_the_app_is();
    let on = sovra.build_of("Quokkaplan", secret_steps(documents.to_str().unwrap()));
    let StartAnswer::Started { run } = sovra.pressed(&on, "press-1") else {
        panic!("the run starts");
    };
    sovra.until("the run to ask", |_, sovra| sovra.question(&run));
    // The search finds what there is to find while encryption is off: in the
    // database, and in the record of the folder.
    let before = computer.readable(&SECRETS);
    for kept in ["memory", "workflow-records"] {
        let kept = computer.sovras_folder().join(kept);
        assert!(
            before.iter().any(|path| path.starts_with(&kept)),
            "{before:?}"
        );
    }

    // Turned on in the middle of a run, which goes on afterwards.
    sovra.runs = RunsState::default();
    sovra.encrypt();
    assert_eq!(computer.readable(&SECRETS), NOWHERE);
    all_done(&sovra.see_through(&run));
    assert_eq!(computer.readable(&SECRETS), NOWHERE);

    // A second run writes everything while encryption is on, and is in the
    // middle of it when Sovra is locked, closed, opened and unlocked.
    let another = documents.join("another");
    std::fs::create_dir_all(&another).unwrap();
    let second = sovra.build_of("Quokkaplan zwei", secret_steps(another.to_str().unwrap()));
    let StartAnswer::Started { run: going } = sovra.pressed(&second, "press-2") else {
        panic!("the second run starts");
    };
    sovra.until("the second run to ask", |_, sovra| sovra.question(&going));
    assert_eq!(computer.readable(&SECRETS), NOWHERE);
    sovra.lock();
    sovra.close();
    assert_eq!(computer.readable(&SECRETS), NOWHERE);
    let mut sovra = computer.as_the_app_is();
    sovra.unlock();
    sovra.until("the second run to ask again", |_, sovra| {
        sovra.question(&going)
    });

    // Turned off in the middle of that run, which goes on, and does nothing
    // again that it had done.
    sovra.runs = RunsState::default();
    sovra.decrypt();
    let snapshot = computer.sovras_folder().join("memory").join("memory.sve1");
    assert!(!snapshot.exists());
    let records = computer.sovras_folder().join("workflow-records");
    let records: Vec<Vec<u8>> = std::fs::read_dir(records)
        .unwrap()
        .map(|record| std::fs::read(record.unwrap().path()).unwrap())
        .collect();
    assert_eq!(records.len(), 2);
    assert!(!records.iter().any(|record| is_encrypted_blob(record)));
    all_done(&sovra.see_through(&going));
    assert!(another.join("Dunnartordner").is_dir());
    sovra.close();

    let mut sovra = computer.as_the_app_is();
    for (view, run) in [(&on, &run), (&second, &going)] {
        all_done(&sovra.see_through(run));
        let DeskEvent::Opened { view: opened } = sovra.desk(DeskCommand::Open {
            id: view.id.clone(),
        }) else {
            panic!("it is still there");
        };
        assert_eq!(opened.definition, view.definition);
    }
    let notes = sovra.library();
    let notes = notes.iter().filter(|note| note.title == "Numbatnotiz");
    assert_eq!(notes.count(), 2);
    sovra.close();

    // In all of that, nothing of it was said in the log.
    drop(logging);
    assert_ne!(
        readable_in(logs.clone(), &["workflow run started"]),
        NOWHERE
    );
    assert_eq!(readable_in(logs, &SECRETS), NOWHERE);
}

#[test]
fn a_stop_while_encryption_is_turned_on_or_off_is_made_good_at_the_next_unlocking() {
    let computer = Computer::new("halfway");
    let half = |encrypt: bool| {
        let name = if encrypt { "half-on" } else { "half-off" };
        computer.root.join(name)
    };
    // The power goes when memory has its new form and the records do not.
    let look = {
        let (from, on, off) = (computer.sovras_folder(), half(true), half(false));
        move |encrypt: bool| copy_folder(&from, if encrypt { &on } else { &off })
    };
    let documents = computer.documents();
    let mut sovra = computer.open(Hands::Real(Arc::new(look)), None);
    let on = sovra.build_of("Quokkaplan", secret_steps(documents.to_str().unwrap()));
    let StartAnswer::Started { run } = sovra.pressed(&on, "press-1") else {
        panic!("the run starts");
    };
    sovra.until("the run to ask", |_, sovra| sovra.question(&run));
    sovra.encrypt();
    sovra.decrypt();
    sovra.close();

    for encrypt in [true, false] {
        std::fs::remove_dir_all(computer.sovras_folder()).unwrap();
        std::fs::rename(half(encrypt), computer.sovras_folder()).unwrap();
        assert_ne!(computer.readable(&SECRETS), NOWHERE, "{encrypt}");
        let mut sovra = computer.as_the_app_is();
        sovra.unlock();
        assert_eq!(computer.readable(&SECRETS), NOWHERE, "{encrypt}");
        let state = VaultManager::new(computer.sovras_folder(), None)
            .load_manifest()
            .unwrap()
            .unwrap()
            .state;
        assert_eq!(state, VaultMigrationState::Active);
        all_done(&sovra.see_through(&run));
        assert_eq!(computer.readable(&SECRETS), NOWHERE, "{encrypt}");
        // It can be turned off afterwards, and everything is there.
        sovra.decrypt();
        sovra.still_has(&on, &[&run]);
        sovra.close();
    }
}
