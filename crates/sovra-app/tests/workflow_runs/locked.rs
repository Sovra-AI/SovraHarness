//! Workflows and local encryption, on the app's own wiring of the database
//! (`src/memory.rs`).

use sovra_core::SharedVaultCipher;
use sovra_core::artifacts::{ArtifactDraft, ArtifactKind, ArtifactSource};
use sovra_core::auth::{AuthCommand, AuthEvent};
use sovra_core::vault::{AutoLockDuration, UnlockMode, VaultCommand, VaultEvent};
use sovra_providers::vault::VaultManager;
use sovra_runtime::VaultConfig;

use super::*;

const PASSPHRASE: &str = "a long enough passphrase";

fn turn_on() -> VaultCommand {
    VaultCommand::Enable {
        passphrase: PASSPHRASE.into(),
        unlock_mode: UnlockMode::PassphraseEveryLaunch,
        auto_lock: AutoLockDuration::Off,
    }
}

impl Computer {
    /// Starts Sovra as the app does, encryption and all. Without `workflows`
    /// it is the Sovra from before there were any.
    fn open(&self, workflows: bool) -> Sovra {
        let data = self.sovras_folder();
        std::fs::create_dir_all(&data).unwrap();
        let cipher = SharedVaultCipher::plaintext();
        let memory = crate::memory::in_folder(data.join("memory"), &cipher);
        let runs = memory.runs;
        let client = sovra_runtime::start_with_services(
            "workflow-lock-test",
            AgentConfig::default(),
            RuntimeServices {
                memory: Some(memory.open_plain),
                workflows: workflows.then(|| {
                    WorkflowServices::new(
                        runs,
                        WorkflowActions::Runner(Arc::new(Runner {
                            world: Arc::clone(&self.world),
                            life: Life::long(),
                        })),
                    )
                }),
                vault: Some(VaultConfig {
                    data_dir: data.clone(),
                    // The cheapest the vault takes: these are not its tests.
                    manager: VaultManager::new(data, None).with_kdf_params(19_456, 2, 1),
                    cipher,
                    open_encrypted_memory: memory.open_encrypted,
                    migrate_memory_to_encrypted: memory.to_encrypted,
                    migrate_memory_to_plaintext: memory.to_plaintext,
                    flush_encrypted_memory: memory.flush_encrypted,
                    migrate_adapters: Arc::new(|_| Ok(())),
                }),
                ..RuntimeServices::default()
            },
        )
        .unwrap();
        Sovra::watching(client)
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
}

/// A person who never made a workflow turns encryption on.
#[test]
fn encryption_is_turned_on_in_a_sovra_nobody_made_a_workflow_in() {
    let computer = Computer::new("encrypt-empty");
    let mut sovra = computer.open(true);
    sovra.encrypt();
    sovra.close();
}

/// Ticked while the first account is made: the window asks for encryption the
/// moment that person is signed in.
#[test]
fn encryption_is_turned_on_while_the_first_account_is_made() {
    let computer = Computer::new("encrypt-account");
    let mut sovra = computer.open(true);
    let create = AuthCommand::CreateAccount {
        email: "somebody@example.com".into(),
        password: "a password of theirs".into(),
        full_name: "Somebody".into(),
    };
    sovra.client.send(Command::Auth(create)).unwrap();
    sovra.until("somebody to be signed in", |event, _| match event {
        Event::Auth(AuthEvent::SignedIn { .. }) => Some(()),
        Event::Auth(AuthEvent::Failed { message, .. }) => panic!("{message}"),
        _ => None,
    });
    sovra.encrypt();
    sovra.close();

    // They are still signed in the next time, once Sovra is unlocked.
    let mut sovra = computer.open(true);
    let command = VaultCommand::UnlockWithPassphrase {
        passphrase: PASSPHRASE.into(),
    };
    sovra.client.send(Command::Vault(command)).unwrap();
    sovra.until("them to be signed in again", |event, _| {
        matches!(event, Event::Auth(AuthEvent::SignedIn { .. })).then_some(())
    });
    sovra.close();
}

/// Encryption that could not be turned on leaves Sovra as it was, without
/// closing it first.
#[test]
fn what_is_saved_can_still_be_used_after_encryption_could_not_be_turned_on() {
    let computer = Computer::new("encrypt-refused");
    let mut sovra = computer.open(true);
    let on = sovra.build();
    let first = sovra.runs_to_its_end(&on, "press-1");
    sovra.saves("Before");
    // The encrypted file cannot be written: a folder stands in its way.
    let in_the_way = computer.sovras_folder().join("memory/.memory.sve1.tmp");
    std::fs::create_dir_all(in_the_way.join("something")).unwrap();
    let said = sovra.encryption_is_refused();
    assert!(said.contains("Could not encrypt"), "{said}");

    sovra.saves("After");
    let library = sovra.library();
    for title in ["Before", "After"] {
        assert!(library.iter().any(|kept| kept.title == title), "{title}");
    }
    let second = sovra.runs_to_its_end(&on, "press-2");
    sovra.still_has(&on, &[&first, &second]);

    // Once nothing is in the way any more, the same Sovra turns it on.
    std::fs::remove_dir_all(in_the_way).unwrap();
    sovra.encrypt();
    let third = sovra.runs_to_its_end(&on, "press-3");
    sovra.still_has(&on, &[&first, &second, &third]);
    sovra.close();
}

/// The same without the workflow services: what a Sovra from before them does.
#[test]
fn encryption_is_turned_on_in_a_sovra_without_workflows() {
    let computer = Computer::new("encrypt-without");
    let mut sovra = computer.open(false);
    sovra.encrypt();
    sovra.close();
}

#[test]
fn a_workflow_runs_after_encryption_was_turned_on_in_the_same_sovra() {
    let computer = Computer::new("encrypt-same");
    let mut sovra = computer.open(true);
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
    let mut sovra = computer.open(true);
    let on = sovra.build();
    let first = sovra.runs_to_its_end(&on, "press-1");
    sovra.close();
    let mut sovra = computer.open(false);
    sovra.encrypt();
    sovra.close();
    (computer, on, first)
}

#[test]
fn a_workflow_runs_in_a_sovra_that_was_opened_with_encryption_on() {
    let (computer, on, first) = encrypted_already("encrypt-opened");
    let mut sovra = computer.open(true);
    sovra.unlock();
    let second = sovra.runs_to_its_end(&on, "press-2");
    sovra.still_has(&on, &[&first, &second]);
    sovra.close();
}

#[test]
fn a_workflow_runs_after_encryption_was_turned_off_again() {
    let (computer, on, first) = encrypted_already("encrypt-off");
    let mut sovra = computer.open(true);
    sovra.unlock();
    sovra.decrypt();
    let second = sovra.runs_to_its_end(&on, "press-2");
    sovra.still_has(&on, &[&first, &second]);
    sovra.close();

    // And in the next one, which opens the plain database.
    let mut sovra = computer.open(true);
    let third = sovra.runs_to_its_end(&on, "press-3");
    sovra.still_has(&on, &[&first, &second, &third]);
    sovra.close();
}
