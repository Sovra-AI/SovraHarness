//! Workflows and local encryption: what waits while Sovra is locked, what goes
//! on afterwards, and what is on the disk meanwhile.
//!
//! Sovra is started with the app's own ways to open its database
//! (`src/memory.rs`), so that is what is tested here. A computer's disk is
//! looked at as somebody would who has it in their hands: every file under
//! Sovra's folder is searched for words that only a workflow holds.

use std::path::Path;
use std::sync::atomic::AtomicI64;

use sovra_core::auth::{AuthCommand, AuthEvent};
use sovra_core::vault::{AutoLockDuration, UnlockMode, VaultCommand, VaultEvent, is_encrypted_blob};
use sovra_core::workflow_desk::DeskFailure;
use sovra_core::workflow_runs::{STARTING_UP, WhyWaiting};
use sovra_core::workflows::{NextStart, StartTime, When};
use sovra_core::{LocalZone, SharedVaultCipher};
use sovra_providers::vault::VaultManager;
use sovra_runtime::VaultConfig;
use sovra_runtime::workflows::WorkflowClock;

use super::*;

const PASSPHRASE: &str = "a long enough passphrase";

// ---------------------------------------------------------------------------
// A Sovra that can be locked
// ---------------------------------------------------------------------------

/// What this Sovra carries steps out with.
enum Hands {
    /// The test's own runner, which outlives every start.
    Scripted,
    /// The runner the app uses, on this computer's disk.
    Real,
    /// The test's own, called through one that looks at the disk first.
    Watched(Arc<dyn Fn(&ActionCall) + Send + Sync>),
}

/// Calls `before` before every step that is carried out.
struct Watching {
    before: Arc<dyn Fn(&ActionCall) + Send + Sync>,
    runner: Runner,
}

#[async_trait]
impl ActionRunner for Watching {
    fn actions(&self) -> Vec<ActionName> {
        self.runner.actions()
    }

    async fn carry_out(&self, call: &ActionCall) -> ActionOutcome {
        (self.before)(call);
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

impl Computer {
    /// Starts Sovra as the app does, encryption and all.
    fn open(&self, hands: Hands, clock: Option<WorkflowClock>) -> Sovra {
        let data = self.sovras_folder();
        std::fs::create_dir_all(&data).unwrap();
        let cipher = SharedVaultCipher::plaintext();
        let memory = crate::memory::in_folder(data.join("memory"), &cipher);
        let files = Arc::new(
            LocalWorkflowFiles::new(
                data.join("workflow-records"),
                vec![data.clone()],
                None,
                a_moment_ago(),
            )
            .with_vault(cipher.clone()),
        );
        let scripted = || Runner {
            world: Arc::clone(&self.world),
            life: Life::long(),
        };
        let actions = match hands {
            Hands::Real => WorkflowActions::BuiltIn {
                files: files.clone(),
            },
            Hands::Scripted => WorkflowActions::Runner(Arc::new(scripted())),
            Hands::Watched(before) => WorkflowActions::Runner(Arc::new(Watching {
                before,
                runner: scripted(),
            })),
        };
        let client = sovra_runtime::start_with_services(
            "workflow-lock-test",
            AgentConfig::default(),
            RuntimeServices {
                memory: Some(memory.open_plain),
                workflows: Some(WorkflowServices {
                    clock,
                    store: memory.runs,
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
                    migrate_memory_to_plaintext: memory.to_plaintext,
                    flush_encrypted_memory: memory.flush_encrypted,
                    migrate_adapters: Arc::new(move |encrypt| {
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

    fn snapshot(&self) -> PathBuf {
        self.sovras_folder().join("memory").join("memory.sve1")
    }

    /// The files under Sovra's folder that hold one of `words` as anybody
    /// could read it, in either way a text is written down.
    fn readable(&self, words: &[&str]) -> Vec<PathBuf> {
        readable_in(self.sovras_folder(), words)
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
                let bytes = std::fs::read(&path).unwrap();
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

impl Sovra {
    fn vault(&self, command: VaultCommand) {
        self.client.send(Command::Vault(command)).unwrap();
    }

    /// Waits for the vault to say that it is done, and fails when it says
    /// that it could not.
    fn until_the_vault(&mut self, what: &str, done: impl Fn(&VaultEvent) -> bool) {
        self.until(what, |event, _| match event {
            Event::Vault(VaultEvent::Failed { message }) => panic!("{what}: {message}"),
            Event::Vault(event) => done(event).then_some(()),
            _ => None,
        });
    }

    fn encrypt(&mut self) {
        self.vault(VaultCommand::Enable {
            passphrase: PASSPHRASE.into(),
            unlock_mode: UnlockMode::PassphraseEveryLaunch,
            auto_lock: AutoLockDuration::Off,
        });
        self.until_the_vault("encryption to be on", |event| {
            matches!(event, VaultEvent::Status(status) if status.enabled && !status.busy)
        });
    }

    fn decrypt(&mut self) {
        self.vault(VaultCommand::Disable {
            current_passphrase: PASSPHRASE.into(),
        });
        self.until_the_vault("encryption to be off", |event| {
            matches!(event, VaultEvent::Status(status) if !status.enabled && !status.busy)
        });
    }

    fn lock(&mut self) {
        self.vault(VaultCommand::Lock);
        self.until_the_vault("Sovra to be locked", |event| {
            matches!(event, VaultEvent::Locked)
        });
        // As the window does: nothing it knew is kept.
        self.runs = RunsState::default();
    }

    fn unlock(&mut self) {
        self.vault(VaultCommand::UnlockWithPassphrase {
            passphrase: PASSPHRASE.into(),
        });
        self.until_the_vault("Sovra to be unlocked", |event| {
            matches!(event, VaultEvent::Unlocked)
        });
    }

    /// Why the next thing that is asked of the runs is refused.
    fn refusal(&mut self, command: WorkflowCommand) -> String {
        let before = self.refused.len();
        self.send(command);
        self.until("it to be refused", |_, sovra| {
            sovra.refused.get(before).cloned()
        })
    }

    /// Everything a person can ask of a workflow is refused with `why`, and
    /// nothing of any workflow is said.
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
                DeskEvent::Failed { message, kind, .. } => {
                    assert_eq!(message, why);
                    assert_eq!(kind, DeskFailure::NotDone);
                }
                other => panic!("the desk says why instead: {other:?}"),
            }
        }
        assert!(self.runs.questions.is_empty());
        assert!(self.runs.listed.is_none() && self.runs.watched.is_none());
    }
}

// ---------------------------------------------------------------------------
// Locked
// ---------------------------------------------------------------------------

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
    sovra.vault(VaultCommand::UnlockWithPassphrase {
        passphrase: "not the passphrase".into(),
    });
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

#[test]
fn a_set_time_that_passes_while_sovra_is_locked_is_made_up_for_once_it_is_unlocked() {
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

    let computer = Computer::new("time-passes-locked");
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
    let used = sovra.desk(DeskCommand::PutToUse {
        id: tried.id.clone(),
        seen: tried.hash,
        agreed: true,
        chat: None,
        by: PersonAt::ThisComputer,
    });
    assert!(matches!(used, DeskEvent::PutToUse { .. }), "{used:?}");
    let next = |sovra: &mut Sovra, after: i64| {
        let id = view.id.clone();
        sovra.until("its next time", move |_, sovra| {
            match sovra.runs.set_times.get(&id)?.next {
                NextStart::At(at) if at.0 > after => Some(at.0),
                NextStart::At(_) | NextStart::Due(_) | NextStart::Over | NextStart::Passed => None,
            }
        })
    };
    let first = next(&mut sovra, 0);
    sovra.encrypt();

    // Its time comes three times, and nobody unlocks Sovra.
    sovra.lock();
    set(first + 2 * DAY + DAY / 4);
    assert_eq!(
        sovra.refusal(WorkflowCommand::ListQuestions),
        WhyWaiting::Locked.words()
    );
    clock_runs_on(&mut sovra);
    assert_eq!(computer.world.done("chat.say"), 0);

    // One run makes up for them, as after a computer that slept.
    sovra.unlock();
    assert_eq!(next(&mut sovra, first), first + 3 * DAY);
    let give_up = Instant::now() + EVENT_WAIT;
    while computer.world.done("chat.say") == 0 {
        assert!(Instant::now() < give_up, "what was missed is made up for");
        sovra.take(Duration::from_millis(50));
    }
    sovra.send(WorkflowCommand::ListRuns {
        workflow: view.id.clone(),
    });
    let missed = sovra.until("what was missed to be told", |_, sovra| {
        let listed = sovra.runs.listed.as_ref()?;
        listed.not_run.first().cloned()
    });
    assert_eq!(missed.at.0, first + DAY);
    assert!(missed.why.contains("locked"), "{}", missed.why);
    clock_runs_on(&mut sovra);
    assert_eq!(computer.world.done("chat.say"), 1);
    sovra.close();
}

/// Long enough for whatever minds the set times to have looked at the clock
/// a few times.
fn clock_runs_on(sovra: &mut Sovra) {
    let until = Instant::now() + Duration::from_secs(1);
    while Instant::now() < until {
        sovra.take(Duration::from_millis(100));
    }
}

#[test]
fn nothing_of_a_workflow_goes_on_or_is_said_while_nobody_is_signed_in() {
    let computer = Computer::new("signed-out");
    let mut sovra = computer.scripted();
    let on = sovra.build();
    let StartAnswer::Started { run } = sovra.pressed(&on, "press-1") else {
        panic!("the run starts");
    };
    let asked = sovra.until("the run to ask", |_, sovra| sovra.question(&run));
    let auth = |sovra: &Sovra, command| sovra.client.send(Command::Auth(command)).unwrap();
    let signed_in = |sovra: &mut Sovra| {
        sovra.until("somebody to be signed in", |event, _| match event {
            Event::Auth(AuthEvent::SignedIn { .. }) => Some(()),
            Event::Auth(AuthEvent::Failed { message, .. }) => panic!("{message}"),
            _ => None,
        });
    };
    auth(
        &sovra,
        AuthCommand::CreateAccount {
            email: "somebody@example.com".into(),
            password: "a password of theirs".into(),
            full_name: "Somebody".into(),
        },
    );
    signed_in(&mut sovra);
    assert!(sovra.question(&run).is_some());

    auth(&sovra, AuthCommand::SignOut);
    sovra.until("them to be signed out", |event, _| {
        matches!(event, Event::Auth(AuthEvent::SignedOut)).then_some(())
    });
    sovra.runs = RunsState::default();
    sovra.refuses_everything(WhyWaiting::SignedOut.words(), &on, Some(&asked));

    auth(
        &sovra,
        AuthCommand::SignIn {
            email: "somebody@example.com".into(),
            password: "a password of theirs".into(),
        },
    );
    signed_in(&mut sovra);
    sovra.until("the run to ask again", |_, sovra| sovra.question(&run));
    all_done(&sovra.see_through(&run));
    assert_eq!(computer.world.calls("note.save"), 1);
    sovra.close();

    // And from the start: nobody is signed in when Sovra opens again after a
    // sign-out, and nothing goes on for even a moment before that is known.
    let mut sovra = computer.scripted();
    sovra.pressed(&on, "press-2");
    auth(&sovra, AuthCommand::SignOut);
    sovra.until("them to be signed out", |event, _| {
        matches!(event, Event::Auth(AuthEvent::SignedOut)).then_some(())
    });
    sovra.close();
    let said = computer.world.calls("chat.say");
    let mut sovra = computer.scripted();
    loop {
        let why = sovra.refusal(WorkflowCommand::ListQuestions);
        if why == WhyWaiting::SignedOut.words() {
            break;
        }
        assert_eq!(why, STARTING_UP);
    }
    assert_eq!(computer.world.calls("chat.say"), said);
    sovra.close();
}

// ---------------------------------------------------------------------------
// Encrypted
// ---------------------------------------------------------------------------

/// Words nothing but these workflows holds: a title, what a step writes, a
/// question, the name of a file, and what a step gave back.
const SECRETS: [&str; 5] = [
    "Quokkaplan",
    "Numbatnotiz",
    "Bilbyfrage",
    "Dunnartordner",
    "Kowariwort",
];

fn secret_steps(documents: &str) -> Vec<Step> {
    vec![
        act(
            "folder",
            "files.make_folder",
            &[("name", "Dunnartordner"), ("folder", documents)],
        ),
        Step::AskMeFirst(AskStep {
            id: StepId::from("ask"),
            question: Template::plain("Bilbyfrage 🦘 — ça va?"),
            answer: AskKind::Approval,
            who: vec![Who::Me],
            expires_after_ms: 10 * 60_000,
            on_expiry: OnExpiry::Refuse,
        }),
        act(
            "note",
            "note.save",
            &[("title", "Numbatnotiz"), ("text", "Kowariwort 你好 \u{0}x")],
        ),
        act("line", "chat.say", &[("text", "Numbatnotiz is saved.")]),
    ]
}

#[test]
fn encryption_takes_in_everything_a_workflow_keeps_and_gives_it_all_back() {
    let computer = Computer::new("encrypted");
    // The app's own log, as talkative as a development build has it.
    let logs = computer.sovras_folder().join("logs");
    let logging = crate::logging::init(&logs).expect("this test is alone in its process");
    let documents = computer.documents();
    let folder = documents.to_str().unwrap();
    let mut sovra = computer.open(Hands::Real, None);
    let on = sovra.build_of("Quokkaplan", secret_steps(folder));
    let StartAnswer::Started { run } = sovra.pressed(&on, "press-1") else {
        panic!("the run starts");
    };
    sovra.until("the run to ask", |_, sovra| sovra.question(&run));
    // Without encryption they are there to be read, so the search finds what
    // there is to find: in the database, and in the record of the folder.
    let before = computer.readable(&SECRETS);
    assert!(
        before.iter().any(|path| path.starts_with(computer.sovras_folder().join("memory"))),
        "{before:?}"
    );
    assert!(
        before
            .iter()
            .any(|path| path.starts_with(computer.sovras_folder().join("workflow-records"))),
        "{before:?}"
    );

    // Turned on in the middle of a run, which goes on afterwards.
    sovra.encrypt();
    assert_eq!(computer.readable(&SECRETS), [PathBuf::new(); 0]);
    assert!(is_encrypted_blob(&std::fs::read(computer.snapshot()).unwrap()));
    sovra.runs = RunsState::default();
    sovra.until("the run to ask again", |_, sovra| sovra.question(&run));
    let watched = sovra.see_through(&run);
    all_done(&watched);
    assert_eq!(computer.readable(&SECRETS), [PathBuf::new(); 0]);

    // A second run writes everything while encryption is on, and is in the
    // middle of it when Sovra is closed, opened and unlocked.
    let another = documents.join("another");
    std::fs::create_dir_all(&another).unwrap();
    let second = sovra.build_of("Quokkaplan zwei", secret_steps(another.to_str().unwrap()));
    let StartAnswer::Started { run: going } = sovra.pressed(&second, "press-2") else {
        panic!("the second run starts");
    };
    sovra.until("the second run to ask", |_, sovra| sovra.question(&going));
    assert_eq!(computer.readable(&SECRETS), [PathBuf::new(); 0]);
    sovra.lock();
    assert_eq!(computer.readable(&SECRETS), [PathBuf::new(); 0]);
    sovra.close();
    let mut sovra = computer.open(Hands::Real, None);
    sovra.unlock();
    sovra.until("the second run to ask again", |_, sovra| {
        sovra.question(&going)
    });

    // Turned off in the middle of that run: everything is as it was before,
    // and nothing encrypted is left lying there.
    sovra.decrypt();
    assert!(!computer.snapshot().exists());
    sovra.runs = RunsState::default();
    sovra.until("the second run to ask once more", |_, sovra| {
        sovra.question(&going)
    });
    all_done(&sovra.see_through(&going));
    assert!(another.join("Dunnartordner").is_dir());
    sovra.close();

    let mut sovra = computer.open(Hands::Real, None);
    for (view, run) in [(&on, &run), (&second, &going)] {
        assert_eq!(
            sovra.pressed(view, if view.id == on.id { "press-1" } else { "press-2" }),
            StartAnswer::AlreadyStarted { run: run.clone() }
        );
        all_done(&sovra.see_through(run));
        let DeskEvent::Opened { view: opened } = sovra.desk(DeskCommand::Open {
            id: view.id.clone(),
        }) else {
            panic!("it is still there");
        };
        assert_eq!(opened.hash, view.hash);
        assert_eq!(opened.definition, view.definition);
    }
    let notes = sovra
        .library()
        .into_iter()
        .filter(|artifact| artifact.title == "Numbatnotiz")
        .map(|artifact| artifact.content)
        .collect::<Vec<_>>();
    assert_eq!(notes.len(), 2, "{notes:?}");
    sovra.close();

    // In all of that, nothing of it was said in the log.
    drop(logging);
    let said = std::fs::read_dir(&logs).unwrap().map(|file| {
        std::fs::metadata(file.unwrap().path()).unwrap().len()
    });
    assert!(said.sum::<u64>() > 0, "something is logged");
    assert_eq!(readable_in(logs, &SECRETS), [PathBuf::new(); 0]);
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
